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

    /// When the switch belongs to the light, silence has to come from the volume.
    #[cfg_attr(not(windows), allow(dead_code))]
    fn volume_off(self) -> bool {
        self.silent && self.mute_light.is_some()
    }

    fn does_nothing(self) -> bool {
        !self.silent && self.mute_light.is_none()
    }
}

#[cfg(windows)]
pub use imp::LocalOutput;

#[cfg(windows)]
mod imp {
    use super::LocalPlan;
    use anyhow::Result;
    use serde::{Deserialize, Serialize};
    use std::path::PathBuf;
    use std::sync::OnceLock;
    use windows::core::HSTRING;
    use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
    use windows::Win32::Media::Audio::{eConsole, eRender, IMMDeviceEnumerator, MMDeviceEnumerator};
    use windows::Win32::System::Com::*;

    static KEPT_IN: OnceLock<PathBuf> = OnceLock::new();
    const OFF: f32 = 0.005;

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

    impl LocalOutput {
        pub const SUPPORTED: bool = true;

        /// Remember the speakers' state in this file while they are changed, and
        /// put them back now if the last run ended without doing so.
        pub fn recover(file: PathBuf) {
            if let Ok(found) = std::fs::read(&file).map_err(drop).and_then(|b| serde_json::from_slice::<Found>(&b).map_err(drop)) {
                log::info!("the last run ended suddenly; putting the speakers back");
                put_back(&found, true);
                let _ = std::fs::remove_file(&file);
            }
            let _ = KEPT_IN.set(file);
        }

        /// `None` when there is nothing to do.
        pub fn start(plan: LocalPlan) -> Result<Option<Self>> {
            if plan.does_nothing() {
                return Ok(None);
            }
            let found = unsafe {
                let device = enumerator()?.GetDefaultAudioEndpoint(eRender, eConsole)?;
                let id = device.GetId()?;
                let name = id.to_string();
                CoTaskMemFree(Some(id.0 as _));
                let volume: IAudioEndpointVolume = device.Activate(CLSCTX_ALL, None)?;
                Found { device: name?, volume: volume.GetMasterVolumeLevelScalar()?, muted: volume.GetMute()?.as_bool() }
            };
            if let Some(file) = KEPT_IN.get() {
                std::fs::write(file, serde_json::to_vec(&found)?)?;
            }
            let mut output = Self { found, plan: LocalPlan::default() };
            output.change(plan)?;
            Ok(Some(output))
        }

        pub fn change(&mut self, plan: LocalPlan) -> Result<()> {
            if plan == self.plan {
                return Ok(());
            }
            let speakers = open(&self.found.device)?;
            let muted = plan.mute().unwrap_or(self.found.muted);
            unsafe {
                // Whichever step makes it quieter comes first, so the speakers
                // never blurt something out in between.
                if plan.volume_off() {
                    speakers.SetMasterVolumeLevelScalar(0.0, std::ptr::null())?;
                }
                speakers.SetMute(muted, std::ptr::null())?;
                if self.plan.volume_off() && !plan.volume_off() {
                    speakers.SetMasterVolumeLevelScalar(self.found.volume, std::ptr::null())?;
                }
            }
            self.plan = plan;
            Ok(())
        }
    }

    /// Only undoes what is still the way we left it.
    fn put_back(found: &Found, volume_was_off: bool) {
        let work = || -> Result<()> {
            let speakers = open(&found.device)?;
            unsafe {
                if found.muted {
                    speakers.SetMute(true, std::ptr::null())?;
                }
                if volume_was_off && speakers.GetMasterVolumeLevelScalar()? < OFF {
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
            put_back(&self.found, self.plan.volume_off());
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

    pub fn start(plan: LocalPlan) -> anyhow::Result<Option<Self>> {
        if !plan.does_nothing() {
            log::debug!("this computer's speakers can only be controlled on Windows");
        }
        Ok(None)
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
        assert_eq!((quiet.mute(), quiet.volume_off()), (Some(true), false));
        // Rooms are playing: the light must be off, so the volume keeps it quiet.
        let playing = LocalPlan { silent: true, mute_light: Some(false) };
        assert_eq!((playing.mute(), playing.volume_off()), (Some(false), true));
        let light_only = LocalPlan { silent: false, mute_light: Some(true) };
        assert_eq!((light_only.mute(), light_only.volume_off()), (Some(true), false));
        assert!(LocalPlan::default().does_nothing());
    }
}
