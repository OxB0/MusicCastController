//! This computer's own speakers while it plays elsewhere.
//!
//! Windows only: there, recording the output is unaffected by its volume.

/// What the speakers should do while streaming.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LocalPlan {
    /// Keep them quiet, so nobody hears the sound twice with a delay.
    pub silent: bool,
    /// Keyboards light their mute key from the computer's own mute switch.
    /// `Some` sets that switch to match the rooms.
    pub mute_light: Option<bool>,
}

impl LocalPlan {
    /// The mute switch, or `None` to leave it as it was found.
    #[cfg_attr(not(windows), allow(dead_code))]
    fn mute(self) -> Option<bool> {
        self.mute_light.or(self.silent.then_some(true))
    }

    /// Where to put the volume, or `None` to leave it as it was found.
    ///
    /// When the switch belongs to the light, silence has to come from the
    /// volume. Otherwise it waits a little above zero, where a press of either
    /// volume key that Windows handles by itself can be seen.
    #[cfg_attr(not(windows), allow(dead_code))]
    fn volume(self) -> Option<f32> {
        self.silent.then_some(if self.mute_light.is_some() { 0.0 } else { PARKED })
    }

    fn does_nothing(self) -> bool {
        !self.silent && self.mute_light.is_none()
    }
}

#[cfg_attr(not(windows), allow(dead_code))]
const PARKED: f32 = 0.1;

/// Somebody used this computer's own volume while it was kept quiet: a key we
/// could not take over, a headset button, the slider.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Touch {
    Louder,
    Quieter,
    Mute,
}

/// Volumes closer than this are the same.
#[cfg_attr(not(windows), allow(dead_code))]
const SAME: f32 = 0.005;

/// What a change of volume and mute switch was meant to do, if anything.
#[cfg_attr(not(windows), allow(dead_code))]
fn meaning(held: (f32, bool), now: (f32, bool)) -> Option<Touch> {
    let moved = now.0 - held.0;
    if moved >= SAME {
        Some(Touch::Louder)
    } else if moved <= -SAME {
        Some(Touch::Quieter)
    } else if now.1 == held.1 {
        None
    } else if now.1 && held.0 < SAME {
        // At zero, Windows answers "volume down" by muting.
        Some(Touch::Quieter)
    } else {
        Some(Touch::Mute)
    }
}

pub type TouchSink = std::sync::Arc<dyn Fn(Touch) + Send + Sync>;

#[cfg(windows)]
pub use imp::LocalOutput;

#[cfg(windows)]
mod imp {
    use super::{meaning, LocalPlan, Touch, TouchSink, PARKED, SAME};
    use anyhow::Result;
    use serde::{Deserialize, Serialize};
    use parking_lot::Mutex;
    use std::path::PathBuf;
    use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
    use std::sync::{Arc, OnceLock};
    use std::thread::JoinHandle;
    use std::time::{Duration, Instant};
    use windows::core::{implement, GUID, HSTRING};
    use windows::Win32::Media::Audio::Endpoints::{
        IAudioEndpointVolume, IAudioEndpointVolumeCallback, IAudioEndpointVolumeCallback_Impl,
    };
    use windows::Win32::Media::Audio::{
        eConsole, eRender, IMMDeviceEnumerator, MMDeviceEnumerator, AUDIO_VOLUME_NOTIFICATION_DATA,
    };
    use windows::Win32::System::Com::*;

    static KEPT_IN: OnceLock<PathBuf> = OnceLock::new();
    /// Marks our own changes, to tell them from everyone else's.
    const OURS: GUID = GUID::from_u128(0x6d757369_6361_7374_636f_6e74726f6c31);
    /// Holding a key down steps this often.
    const STEP_EVERY: Duration = Duration::from_millis(130);
    /// "Volume up" also unmutes; wait this long to tell it from the mute key.
    const MUTE_ALONE: Duration = Duration::from_millis(60);

    /// How the speakers were before we touched them.
    #[derive(Clone, Debug, Serialize, Deserialize)]
    struct Found {
        device: String,
        volume: f32,
        muted: bool,
    }

    /// Changes the speakers while it exists and puts them back when dropped.
    pub struct LocalOutput {
        found: Found,
        plan: LocalPlan,
        /// The volume and mute switch to hold on to, while silent.
        hold: Hold,
        guard: Option<(Sender<Seen>, JoinHandle<()>)>,
    }

    type Hold = Arc<Mutex<Option<(f32, bool)>>>;

    enum Seen {
        Changed(f32, bool),
        Stop,
    }

    #[implement(IAudioEndpointVolumeCallback)]
    struct Listener(Sender<Seen>);

    impl IAudioEndpointVolumeCallback_Impl for Listener_Impl {
        fn OnNotify(&self, data: *mut AUDIO_VOLUME_NOTIFICATION_DATA) -> windows::core::Result<()> {
            if let Some(data) = unsafe { data.as_ref() } {
                if data.guidEventContext != OURS {
                    let _ = self.0.send(Seen::Changed(data.fMasterVolume, data.bMuted.as_bool()));
                }
            }
            Ok(())
        }
    }

    /// Undo at once whatever would make the speakers heard, and report what
    /// was meant by it.
    fn guard(device: &str, hold: &Hold, seen: &Receiver<Seen>, sender: Sender<Seen>, touched: &TouchSink) -> Result<()> {
        let speakers = open(device)?;
        let listener: IAudioEndpointVolumeCallback = Listener(sender).into();
        unsafe { speakers.RegisterControlChangeNotify(&listener)? };
        let mut stepped = None::<Instant>;
        let mut mute_at = None::<Instant>;
        loop {
            let next = match mute_at {
                None => seen.recv().map_err(|_| RecvTimeoutError::Disconnected),
                Some(at) => seen.recv_timeout(at.saturating_duration_since(Instant::now())),
            };
            let (volume, muted) = match next {
                Ok(Seen::Changed(volume, muted)) => (volume, muted),
                Err(RecvTimeoutError::Timeout) => {
                    mute_at = None;
                    touched(Touch::Mute);
                    continue;
                }
                Ok(Seen::Stop) | Err(RecvTimeoutError::Disconnected) => break,
            };
            let meant = {
                let hold = hold.lock();
                let Some(held) = *hold else { continue };
                let Some(meant) = meaning(held, (volume, muted)) else { continue };
                if let Err(error) = set(&speakers, Some(held.0), held.1) {
                    log::warn!("cannot keep the speakers quiet: {error:#}");
                }
                meant
            };
            let recent = |limit| stepped.is_some_and(|at: Instant| at.elapsed() < limit);
            if meant == Touch::Mute {
                if !recent(STEP_EVERY * 2) {
                    mute_at = Some(Instant::now() + MUTE_ALONE);
                }
                continue;
            }
            mute_at = None;
            if !recent(STEP_EVERY) {
                stepped = Some(Instant::now());
                touched(meant);
            }
        }
        unsafe { speakers.UnregisterControlChangeNotify(&listener)? };
        Ok(())
    }

    /// Whichever step makes it quieter comes first, so the speakers never
    /// blurt something out in between.
    fn set(speakers: &IAudioEndpointVolume, volume: Option<f32>, muted: bool) -> Result<()> {
        unsafe {
            if muted {
                speakers.SetMute(true, &OURS)?;
            }
            if let Some(volume) = volume {
                speakers.SetMasterVolumeLevelScalar(volume, &OURS)?;
            }
            if !muted {
                speakers.SetMute(false, &OURS)?;
            }
        }
        Ok(())
    }

    fn enumerator() -> Result<IMMDeviceEnumerator> {
        unsafe {
            // Fails harmlessly when the thread already initialised COM.
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            Ok(CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?)
        }
    }

    fn open(device: &str) -> Result<IAudioEndpointVolume> {
        unsafe { Ok(enumerator()?.GetDevice(&HSTRING::from(device))?.Activate(CLSCTX_ALL, None)?) }
    }

    fn default_device() -> Result<String> {
        unsafe {
            let id = enumerator()?.GetDefaultAudioEndpoint(eRender, eConsole)?.GetId()?;
            let name = id.to_string();
            CoTaskMemFree(Some(id.0 as _));
            Ok(name?)
        }
    }

    impl LocalOutput {
        pub const SUPPORTED: bool = true;

        /// Whether the computer now plays through something else.
        pub fn moved(&self) -> bool {
            default_device().is_ok_and(|now| now != self.found.device)
        }

        /// Remember the speakers' state in this file while they are changed, and
        /// put them back now if the last run ended without doing so.
        pub fn recover(file: PathBuf) {
            if let Ok(found) = std::fs::read(&file).map_err(drop).and_then(|b| serde_json::from_slice::<Found>(&b).map_err(drop)) {
                log::info!("the last run ended suddenly; putting the speakers back");
                put_back(&found, &[0.0, PARKED]);
                let _ = std::fs::remove_file(&file);
            }
            let _ = KEPT_IN.set(file);
        }

        /// `None` when there is nothing to do.
        pub fn start(plan: LocalPlan, touched: TouchSink) -> Result<Option<Self>> {
            if plan.does_nothing() {
                return Ok(None);
            }
            let device = default_device()?;
            let found = unsafe {
                let volume = open(&device)?;
                Found { device, volume: volume.GetMasterVolumeLevelScalar()?, muted: volume.GetMute()?.as_bool() }
            };
            if let Some(file) = KEPT_IN.get() {
                std::fs::write(file, serde_json::to_vec(&found)?)?;
            }
            let hold = Hold::default();
            let (sender, seen) = channel();
            let (device, held, notify) = (found.device.clone(), hold.clone(), sender.clone());
            let work = move || {
                if let Err(error) = guard(&device, &held, &seen, notify, &touched) {
                    log::warn!("cannot watch the speakers: {error:#}");
                }
            };
            let thread = std::thread::Builder::new().name("speaker guard".into()).spawn(work)?;
            let mut output = Self { found, plan: LocalPlan::default(), hold, guard: Some((sender, thread)) };
            output.change(plan)?;
            Ok(Some(output))
        }

        pub fn change(&mut self, plan: LocalPlan) -> Result<()> {
            if plan == self.plan {
                return Ok(());
            }
            let speakers = open(&self.found.device)?;
            let muted = plan.mute().unwrap_or(self.found.muted);
            let volume = plan.volume().or(self.plan.volume().map(|_| self.found.volume));
            let mut hold = self.hold.lock();
            set(&speakers, volume, muted)?;
            // Read it back: speakers round to the steps they have.
            *hold = if plan.silent { Some((unsafe { speakers.GetMasterVolumeLevelScalar()? }, muted)) } else { None };
            drop(hold);
            self.plan = plan;
            Ok(())
        }
    }

    /// Only undoes what is still the way we left it.
    fn put_back(found: &Found, ours: &[f32]) {
        let work = || -> Result<()> {
            let speakers = open(&found.device)?;
            unsafe {
                if found.muted {
                    speakers.SetMute(true, std::ptr::null())?;
                }
                let now = speakers.GetMasterVolumeLevelScalar()?;
                if ours.iter().any(|ours| (now - ours).abs() < 2.0 * SAME) {
                    speakers.SetMasterVolumeLevelScalar(found.volume, std::ptr::null())?;
                }
                if !found.muted {
                    speakers.SetMute(false, std::ptr::null())?;
                }
            }
            Ok(())
        };
        if let Err(error) = work() {
            log::warn!("cannot put the speakers back: {error:#}");
        }
    }

    impl Drop for LocalOutput {
        fn drop(&mut self) {
            if let Some((stop, thread)) = self.guard.take() {
                let _ = stop.send(Seen::Stop);
                let _ = thread.join();
            }
            put_back(&self.found, self.plan.volume().as_slice());
            if let Some(file) = KEPT_IN.get() {
                let _ = std::fs::remove_file(file);
            }
        }
    }
}

#[cfg(not(windows))]
pub struct LocalOutput;

#[cfg(not(windows))]
impl LocalOutput {
    pub const SUPPORTED: bool = false;

    pub fn recover(_file: std::path::PathBuf) {}

    pub fn start(plan: LocalPlan, _touched: TouchSink) -> anyhow::Result<Option<Self>> {
        if !plan.does_nothing() {
            log::debug!("this computer's speakers can only be controlled on Windows");
        }
        Ok(None)
    }

    pub fn moved(&self) -> bool {
        false
    }

    pub fn change(&mut self, _plan: LocalPlan) -> anyhow::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_light_follows_the_rooms_without_unsilencing_the_speakers() {
        let quiet = LocalPlan { silent: true, mute_light: None };
        assert_eq!((quiet.mute(), quiet.volume()), (Some(true), Some(PARKED)));
        // Rooms are playing: the light must be off, so the volume keeps it quiet.
        let playing = LocalPlan { silent: true, mute_light: Some(false) };
        assert_eq!((playing.mute(), playing.volume()), (Some(false), Some(0.0)));
        let light_only = LocalPlan { silent: false, mute_light: Some(true) };
        assert_eq!((light_only.mute(), light_only.volume()), (Some(true), None));
        assert!(LocalPlan::default().does_nothing());
    }

    #[test]
    fn understands_what_windows_did_with_a_key() {
        let parked = (PARKED, true);
        assert_eq!(meaning(parked, (0.12, false)), Some(Touch::Louder), "volume up also unmutes");
        assert_eq!(meaning(parked, (0.12, true)), Some(Touch::Louder));
        assert_eq!(meaning(parked, (0.08, true)), Some(Touch::Quieter));
        assert_eq!(meaning(parked, (PARKED, false)), Some(Touch::Mute));
        assert_eq!(meaning(parked, parked), None);
        let at_zero = (0.0, false);
        assert_eq!(meaning(at_zero, (0.02, false)), Some(Touch::Louder));
        assert_eq!(meaning(at_zero, (0.0, true)), Some(Touch::Quieter));
    }
}
