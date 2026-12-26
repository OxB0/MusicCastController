//! While this computer's sound plays in rooms, the keyboard's volume and mute
//! keys control those rooms instead of the computer.

use crate::cast::Caster;
use crate::popup::{Popup, Row};
use mcc_core::audio::Touch;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::sync::mpsc;
use std::time::Duration;
use tauri::{AppHandle, Emitter, Wry};
use tauri_plugin_global_shortcut::{Code, GlobalShortcutExt, Modifiers, Shortcut, ShortcutState};
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};
use tokio::time::{timeout_at, Instant};

pub const SUPPORTED: bool = cfg!(windows);

/// Louder, quieter, mute. A copy built with MCC_SPARE_KEYS uses keys nobody
/// has, so it can be tested next to one that is in use.
const KEYS: [Code; 3] = if option_env!("MCC_SPARE_KEYS").is_some() {
    [Code::F23, Code::F22, Code::F24]
} else {
    [Code::AudioVolumeUp, Code::AudioVolumeDown, Code::AudioVolumeMute]
};
const HOLD_DELAY: Duration = Duration::from_millis(400);
const HOLD_REPEAT: Duration = Duration::from_millis(150);
/// In case the release of a key is never reported.
const HOLD_LIMIT: Duration = Duration::from_secs(8);
/// Presses piled up behind a slow receiver must not become one loud jump.
const MOST_AT_ONCE: i64 = 5;
const SPEAKER_STEP: f32 = 2.0;
/// How often to try again while another program holds the keys.
const CLAIM_AGAIN: Duration = Duration::from_secs(3);
const POPUP_LINGERS: Duration = Duration::from_secs(15);
/// How long our own count is fresher than what the receiver last reported.
const COUNT_LASTS: Duration = Duration::from_millis(1500);

#[derive(Clone, Copy, Debug, PartialEq)]
enum Key {
    /// 1 is louder, -1 is quieter.
    Press(i64),
    Release(i64),
    Mute,
}

pub struct Presses(UnboundedReceiver<Key>, UnboundedSender<Key>);

/// The keys to take over, listened to from the start but only claimed later.
pub fn plugin() -> (tauri::plugin::TauriPlugin<Wry>, Presses) {
    let (send, receive) = unbounded_channel();
    let others = send.clone();
    let plugin = tauri_plugin_global_shortcut::Builder::new()
        .with_handler(move |_, shortcut, event| {
            let down = event.state == ShortcutState::Pressed;
            let way = match KEYS.iter().position(|key| *key == shortcut.key) {
                Some(0) => 1,
                Some(1) => -1,
                Some(_) if down => 0,
                _ => return,
            };
            let key = match way {
                0 => Key::Mute,
                way if down => Key::Press(way),
                way => Key::Release(way),
            };
            let _ = send.send(key);
        })
        .build();
    (plugin, Presses(receive, others))
}

/// Claims the keys while they are wanted and gives them back afterwards.
/// `check` is signalled whenever a stream or the setting changes.
pub fn start(app: AppHandle, caster: Caster, presses: Presses, check: mpsc::Receiver<()>) {
    if !SUPPORTED {
        return;
    }
    let popup = Popup::new(app.clone());
    tauri::async_runtime::spawn(listen(app.clone(), caster.clone(), popup.clone(), presses.0));
    // Presses that Windows acted on, because another program has the keys or
    // they came from a headset or a knob, still mean the rooms.
    let (store, casts, others) = (caster.store.clone(), caster.casts.clone(), presses.1);
    caster.streams.on_touch(move |touch| {
        if store.get().volume_keys {
            log::debug!("this computer's volume was used: {touch:?}");
            if !casts.bypassed.swap(true, Ordering::Relaxed) {
                casts.changed.notify_one();
            }
            for key in from_touch(touch) {
                let _ = others.send(key);
            }
        }
    });
    // Claiming waits for the main thread, so it gets a thread of its own.
    let work = move || {
        let mut claimed = false;
        let mut complained = false;
        let mut wanted = false;
        loop {
            // A stream that stops often comes right back, so keep the display
            // a while before throwing it away.
            match check.recv_timeout(if wanted && !claimed { CLAIM_AGAIN } else { POPUP_LINGERS }) {
                Ok(()) => while check.try_recv().is_ok() {},
                Err(mpsc::RecvTimeoutError::Timeout) if wanted && !claimed => {}
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    if !wanted {
                        popup.discard();
                    }
                    continue;
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => return,
            }
            let settings = caster.store.get();
            wanted = settings.volume_keys && !caster.casts.live().is_empty();
            complained &= wanted;
            if wanted && !claimed {
                claimed = claim(&app, &mut complained, settings.silence_local);
            } else if !wanted && claimed {
                let _ = app.global_shortcut().unregister_all();
                claimed = false;
                log::info!("volume keys control the computer again");
            }
            if caster.casts.keys_taken.swap(claimed, Ordering::Relaxed) != claimed {
                caster.casts.changed.notify_one();
            }
            if !settings.volume_popup {
                popup.discard();
            } else if wanted {
                popup.prepare();
            }
        }
    };
    if let Err(error) = std::thread::Builder::new().name("volume keys".into()).spawn(work) {
        log::error!("volume keys: {error}");
    }
}

/// Every combination of keys that may be held down during a press.
fn held_modifiers() -> impl Iterator<Item = Modifiers> {
    let all = [Modifiers::SHIFT, Modifiers::CONTROL, Modifiers::ALT, Modifiers::SUPER];
    (1..16).map(move |set| (0..4).filter(|bit| set & (1 << bit) != 0).map(|bit| all[bit]).collect())
}

fn from_touch(touch: Touch) -> Vec<Key> {
    match touch {
        Touch::Louder => vec![Key::Press(1), Key::Release(1)],
        Touch::Quieter => vec![Key::Press(-1), Key::Release(-1)],
        Touch::Mute => vec![Key::Mute],
    }
}

fn claim(app: &AppHandle, complained: &mut bool, silent: bool) -> bool {
    let shortcuts = app.global_shortcut();
    let Err(error) = KEYS.iter().try_for_each(|key| shortcuts.register(Shortcut::new(None, *key))) else {
        // Windows treats Shift + volume as a different key. Without these, a
        // press while typing or gaming would change the computer instead.
        for modifiers in held_modifiers() {
            for key in KEYS {
                if let Err(error) = shortcuts.register(Shortcut::new(Some(modifiers), key)) {
                    log::debug!("{modifiers:?} with a volume key: {error}");
                }
            }
        }
        log::info!("volume keys control the rooms");
        return true;
    };
    // All or nothing: half a set of keys would be confusing.
    let _ = shortcuts.unregister_all();
    if !std::mem::replace(complained, true) {
        log::warn!("cannot take over the volume keys: {error}");
        if silent {
            // The presses are noticed on the speakers instead.
            return false;
        }
        let _ = app.emit("notice", "Another program is using the volume keys, so they still control this computer.");
    }
    false
}

/// Presses waiting to be acted on, and a key being held down.
#[derive(Default)]
struct Pending {
    steps: i64,
    mute: bool,
    held: Option<(i64, Instant)>,
}

impl Pending {
    fn add(&mut self, key: Key, now: Instant) {
        match key {
            Key::Press(way) => {
                self.steps = (self.steps + way).clamp(-MOST_AT_ONCE, MOST_AT_ONCE);
                self.held = Some((way, now));
            }
            Key::Release(way) => self.held = self.held.filter(|(held, _)| *held != way),
            Key::Mute => self.mute = !self.mute,
        }
    }
}

/// What the rooms should be at after the presses so far.
#[derive(Default)]
struct Known {
    volumes: HashMap<(String, String), (i64, Instant)>,
}

impl Known {
    fn count(&mut self, id: &str, zone: &str, reported: &Value, change: i64) -> Option<f64> {
        let now = Instant::now();
        let key = (id.to_string(), zone.to_string());
        let counted = self.volumes.get(&key).filter(|(_, at)| now - *at < COUNT_LASTS).map(|(volume, _)| *volume);
        let volume = counted.or(reported["volume"].as_i64())? + change;
        let volume = volume.clamp(0, reported["max_volume"].as_i64().unwrap_or(161));
        self.volumes.insert(key, (volume, now));
        Some(volume as f64)
    }
}

async fn listen(app: AppHandle, caster: Caster, popup: Popup, mut keys: UnboundedReceiver<Key>) {
    let mut pending = Pending::default();
    let mut known = Known::default();
    let mut repeat_at = Instant::now();
    loop {
        let next = match pending.held {
            None => Ok(keys.recv().await),
            Some(_) => timeout_at(repeat_at, keys.recv()).await,
        };
        let now = Instant::now();
        match next {
            Ok(None) => return,
            Ok(Some(key)) => {
                pending.add(key, now);
                while let Ok(key) = keys.try_recv() {
                    pending.add(key, now);
                }
                repeat_at = now + HOLD_DELAY;
            }
            Err(_) => {
                let Some((way, since)) = pending.held else { continue };
                if now - since > HOLD_LIMIT {
                    pending.held = None;
                    continue;
                }
                pending.steps = way;
                repeat_at = now + HOLD_REPEAT;
            }
        }
        if std::mem::take(&mut pending.mute) {
            toggle_mute(&caster, &popup).await;
        }
        let steps = std::mem::take(&mut pending.steps);
        if steps != 0 {
            nudge(&app, &caster, &popup, &mut known, steps).await;
        }
    }
}

/// About 1 dB for a receiver with 161 half-decibel steps, and a similar share
/// of the range for others.
fn receiver_steps(max_volume: Option<i64>, presses: i64) -> i64 {
    (max_volume.unwrap_or(161) / 80).max(1) * presses.abs()
}

async fn nudge(app: &AppHandle, caster: &Caster, popup: &Popup, known: &mut Known, presses: i64) {
    let mut rows = Vec::new();
    let mut rooms = Vec::new();
    let mut speakers = Vec::new();
    for (id, zones) in caster.casts.live() {
        if zones.is_empty() {
            speakers.push(id);
            continue;
        }
        let Ok(device) = caster.hub.device(&id) else { continue };
        let state = device.state();
        for zone in zones {
            let status = state.zones.get(&zone).cloned().unwrap_or_default();
            let steps = receiver_steps(status["max_volume"].as_i64(), presses);
            let volume = known.count(&id, &zone, &status, steps * presses.signum());
            rows.push(Row { id: id.clone(), zone: zone.clone(), volume, mute: status["mute"] == true });
            // Relative, so it is right even if someone just turned the knob.
            let way = if presses > 0 { "up" } else { "down" };
            rooms.push((id.clone(), zone, "setVolume", vec![("volume", way.to_string()), ("step", steps.to_string())]));
        }
    }
    if !speakers.is_empty() {
        let settings = caster.store.change(|s| {
            for id in &speakers {
                let volume = s.volumes.entry(id.clone()).or_insert(crate::cast::SPEAKER_VOLUME);
                *volume = (*volume + presses as f32 * SPEAKER_STEP).clamp(0.0, 100.0);
            }
        });
        for id in &speakers {
            caster.casts.silenced.lock().remove(id);
            caster.streams.set_volume(id, settings.volumes[id]);
            rows.push(Row { id: id.clone(), zone: String::new(), volume: Some(settings.volumes[id] as f64), mute: false });
        }
        let _ = app.emit("settings", settings);
    }
    popup.show(rows);
    tell(caster, rooms).await;
}

/// Silence everything, or if everything is silent already, bring it back.
async fn toggle_mute(caster: &Caster, popup: &Popup) {
    let mute = !caster.all_muted();
    *caster.casts.muted.lock() = Some((mute, std::time::Instant::now()));
    caster.update_speakers();
    let live = caster.casts.live();
    let volumes = caster.store.get().volumes;
    let mut rows = Vec::new();
    let mut rooms = Vec::new();
    for (id, zones) in live {
        if zones.is_empty() {
            let volume = volumes.get(&id).copied().unwrap_or(crate::cast::SPEAKER_VOLUME);
            caster.streams.set_volume(&id, if mute { 0.0 } else { volume });
            let mut silenced = caster.casts.silenced.lock();
            if mute { silenced.insert(id.clone()) } else { silenced.remove(&id) };
            rows.push(Row { id, zone: String::new(), volume: Some(volume as f64), mute });
            continue;
        }
        rows.extend(zones.iter().map(|zone| Row { id: id.clone(), zone: zone.clone(), volume: None, mute }));
        rooms.extend(zones.into_iter().map(|zone| (id.clone(), zone, "setMute", vec![("enable", mute.to_string())])));
    }
    popup.show(rows);
    tell(caster, rooms).await;
}

type Request = (String, String, &'static str, Vec<(&'static str, String)>);

/// All rooms at once, so they change together.
async fn tell(caster: &Caster, requests: Vec<Request>) {
    let mut tasks = tokio::task::JoinSet::new();
    for (id, zone, command, query) in requests {
        let hub = caster.hub.clone();
        tasks.spawn(async move {
            let query: Vec<_> = query.iter().map(|(k, v)| (*k, v.as_str())).collect();
            if let Err(error) = hub.get(&id, &format!("{zone}/{command}"), &query).await {
                log::warn!("{id} {zone}/{command}: {error:?}");
            }
        });
    }
    tasks.join_all().await;
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn a_press_is_about_one_decibel() {
        assert_eq!(receiver_steps(Some(161), 1), 2);
        assert_eq!(receiver_steps(Some(161), -3), 6);
        assert_eq!(receiver_steps(Some(60), 1), 1);
    }

    #[test]
    fn covers_every_modifier_combination() {
        let sets: HashSet<_> = held_modifiers().map(|m| m.bits()).collect();
        assert_eq!(sets.len(), 15);
        assert!(sets.contains(&(Modifiers::SHIFT | Modifiers::CONTROL).bits()));
    }

    #[test]
    fn counts_ahead_of_the_receiver() {
        let mut known = Known::default();
        let reported = serde_json::json!({"volume": 80, "max_volume": 161});
        assert_eq!(known.count("a", "main", &reported, 2), Some(82.0));
        assert_eq!(known.count("a", "main", &reported, 2), Some(84.0), "the receiver has not reported back yet");
        assert_eq!(known.count("a", "zone2", &reported, 200), Some(161.0));
        assert_eq!(known.count("b", "main", &Value::Null, 2), None);
    }

    #[test]
    fn piled_up_presses_stay_gentle() {
        let now = Instant::now();
        let mut pending = Pending::default();
        for _ in 0..40 {
            pending.add(Key::Press(1), now);
        }
        assert_eq!(pending.steps, MOST_AT_ONCE);
        pending.add(Key::Release(-1), now);
        assert!(pending.held.is_some(), "the other key was released");
        pending.add(Key::Release(1), now);
        assert!(pending.held.is_none());
        pending.add(Key::Mute, now);
        pending.add(Key::Mute, now);
        assert!(!pending.mute, "muting twice changes nothing");
    }
}
