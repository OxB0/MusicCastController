//! "Play this computer's sound in that room."
//!
//! A receiver has one network player shared by its zones. So the stream goes
//! to the receiver once, and each chosen zone is switched on and pointed at it.

use crate::settings::{Store, StreamMethod};
use mcc_core::audio::LocalPlan;
use mcc_core::discovery::AirplayReceiver;
use mcc_core::musiccast::{Device, Hub};
use mcc_core::stream::{DropPolicy, Method, StreamManager, Target, TargetState, TargetStatus};
use parking_lot::Mutex;
use serde::Serialize;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::Notify;

/// Percent, for AirPlay speakers used for the first time.
pub const SPEAKER_VOLUME: f32 = 30.0;
pub const STREAM_INPUTS: [&str; 2] = ["airplay", "server"];

/// Current state of one stream, for the interface.
#[derive(Clone, Debug, Serialize)]
pub struct CastView {
    #[serde(flatten)]
    pub status: TargetStatus,
    /// Zones chosen for it; empty for plain AirPlay speakers.
    pub zones: BTreeSet<String>,
    /// Those that are switched on and set to it. The others are on their way.
    pub playing: BTreeSet<String>,
}

/// How long a room may take to switch on before it no longer counts.
const JOIN_LIMIT: Duration = Duration::from_secs(30);
/// How long a press of the mute key is fresher than what receivers report.
pub const FRESH: Duration = Duration::from_millis(1500);

#[derive(Clone, Copy, Debug, PartialEq)]
enum Member {
    /// Asked for, but not seen playing yet.
    Joining(Instant),
    Playing,
}

/// The zones of one receiver that play our stream.
#[derive(Clone, Debug)]
struct Group {
    input: &'static str,
    /// Rooms still being switched on and pointed at the stream.
    settling: usize,
    zones: BTreeMap<String, Member>,
}

impl Group {
    /// Compare with what the receiver reports: rooms that were switched off or
    /// turned to something else leave, rooms that now play our stream join.
    fn follow(&mut self, reported: &BTreeMap<String, Value>, now: Instant) -> bool {
        let before = self.zones.clone();
        for (zone, status) in reported {
            if status.is_null() {
                continue;
            }
            let playing = status["power"] == "on" && status["input"] == self.input;
            match self.zones.get(zone) {
                Some(_) if playing => drop(self.zones.insert(zone.clone(), Member::Playing)),
                Some(Member::Playing) => drop(self.zones.remove(zone)),
                Some(Member::Joining(since)) if self.settling == 0 && now - *since > JOIN_LIMIT => {
                    self.zones.remove(zone);
                }
                // Streaming briefly wakes the main zone; that is sorted out first.
                None if playing && self.settling == 0 => drop(self.zones.insert(zone.clone(), Member::Playing)),
                _ => {}
            }
        }
        before != self.zones
    }
}

#[derive(Default)]
pub struct Casts {
    groups: Mutex<HashMap<String, Group>>,
    /// Plain speakers cannot say whether they are muted, so remember it.
    pub silenced: Mutex<HashSet<String>>,
    /// The last press of the mute key.
    pub muted: Mutex<Option<(bool, Instant)>>,
    /// The volume keys are ours, so Windows does not act on them.
    pub keys_taken: AtomicBool,
    /// Yet it did act on a press, from a headset say. The mute switch is then
    /// needed to tell those presses apart and cannot run the light.
    pub bypassed: AtomicBool,
    /// Something changed on a receiver or a stream.
    pub changed: Notify,
    status: Mutex<BTreeMap<String, TargetStatus>>,
    pub receivers: Mutex<BTreeMap<String, AirplayReceiver>>,
}

impl Casts {
    pub fn views(&self) -> Vec<CastView> {
        let groups = self.groups.lock();
        self.status
            .lock()
            .values()
            .map(|status| {
                let zones = groups.get(&status.id).map(|g| g.zones.clone()).unwrap_or_default();
                let playing = zones.iter().filter(|(_, m)| **m == Member::Playing).map(|(z, _)| z.clone()).collect();
                CastView { status: status.clone(), zones: zones.into_keys().collect(), playing }
            })
            .collect()
    }

    pub fn on_status(&self, status: TargetStatus) {
        if status.state == TargetState::Stopped {
            self.groups.lock().remove(&status.id);
            self.silenced.lock().remove(&status.id);
            if status.message.is_none() {
                self.status.lock().remove(&status.id);
                return;
            }
        }
        self.status.lock().insert(status.id.clone(), status);
    }

    /// Everything really playing this computer, not still connecting: receiver
    /// and zones, no zones for a plain AirPlay speaker.
    pub fn live(&self) -> BTreeMap<String, BTreeSet<String>> {
        let views = self.views().into_iter();
        views
            .filter(|c| matches!(c.status.state, TargetState::Streaming | TargetState::Reconnecting))
            .filter(|c| c.zones.is_empty() || !c.playing.is_empty())
            .map(|c| (c.status.id, c.playing))
            .collect()
    }

    pub fn dismiss(&self, id: &str) {
        let mut status = self.status.lock();
        if status.get(id).is_some_and(|s| s.state == TargetState::Stopped) {
            status.remove(id);
        }
    }

    /// Whether an AirPlay receiver is really one of our MusicCast devices.
    fn airplay_side(&self, device: &Device) -> Option<AirplayReceiver> {
        self.receivers.lock().values().find(|r| r.address == device.address()).cloned()
    }
}

/// After a dropped connection, only return if the rooms are still waiting for
/// us. Grabbing a receiver back from someone else would be rude.
pub fn drop_policy(hub: Arc<std::sync::OnceLock<Hub>>, casts: Arc<Casts>) -> DropPolicy {
    Arc::new(move |id| {
        let (hub, casts) = (hub.clone(), casts.clone());
        Box::pin(async move {
            let zones: Vec<_> = casts.groups.lock().get(&id).map(|g| g.zones.keys().cloned().collect()).unwrap_or_default();
            let Some(hub) = hub.get() else { return Ok(()) };
            let mut verdict = Ok(());
            for zone in zones {
                // Not answering means a network problem: keep trying.
                let Ok(status) = hub.get(&id, &format!("{zone}/getStatus"), &[]).await else { return Ok(()) };
                verdict = judge(&status);
                if verdict.is_ok() {
                    break;
                }
            }
            verdict
        })
    })
}

/// The receiver takes our stream, whether or not it can be heard yet.
fn connected(state: TargetState) -> bool {
    matches!(state, TargetState::Starting | TargetState::Streaming)
}

fn judge(status: &Value) -> Result<(), String> {
    let input = status["input"].as_str().unwrap_or_default();
    if status["power"] != "on" {
        Err("The room was switched off.".into())
    } else if !STREAM_INPUTS.contains(&input) {
        Err("Another source was chosen on the receiver.".into())
    } else {
        Ok(())
    }
}

#[derive(Clone)]
pub struct Caster {
    pub hub: Hub,
    pub streams: StreamManager,
    pub casts: Arc<Casts>,
    pub store: Arc<Store>,
}

impl Caster {
    pub async fn start_room(&self, id: &str, zone: &str) -> Result<(), String> {
        let device = self.hub.device(id).map_err(|e| e.to_string())?;
        let state = device.state();
        if !state.zones.contains_key(zone) {
            return Err("That room does not exist.".into());
        }
        let first = !self.streams.is_active(id);
        let (method, input) = self.method_for(&device)?;
        {
            let mut groups = self.casts.groups.lock();
            let empty = || Group { input, settling: 0, zones: BTreeMap::new() };
            let group = groups.entry(id.to_string()).or_insert_with(empty);
            group.settling += 1;
            group.zones.insert(zone.to_string(), Member::Joining(Instant::now()));
        }
        if first {
            let target = Target {
                id: id.to_string(),
                name: state.name.clone(),
                address: device.address(),
                method,
            };
            let delay = self.store.get().delays.get(id).copied().unwrap_or(0);
            // No volume is sent: the room keeps its own MusicCast volume.
            self.streams.connect(target, None, delay);
        }
        let caster = self.clone();
        let (id, zone, before) = (id.to_string(), zone.to_string(), state.zones);
        tokio::spawn(async move {
            caster.settle(&id, &zone, input, before, first).await;
            if let Some(group) = caster.casts.groups.lock().get_mut(&id) {
                group.settling = group.settling.saturating_sub(1);
            }
            caster.casts.changed.notify_one();
        });
        Ok(())
    }

    fn method_for(&self, device: &Device) -> Result<(Method, &'static str), String> {
        let airplay = self
            .casts
            .airplay_side(device)
            .filter(|r| r.unsupported.is_none())
            .map(|r| (Method::AirPlay { port: r.port, needs_auth_setup: r.needs_auth_setup }, "airplay"));
        let pull = device.description().map(|description| (Method::Pull { description }, "server"));
        let choice = match self.store.get().method {
            StreamMethod::LowDelay => airplay.or(pull),
            StreamMethod::Steady => pull.or(airplay),
        };
        choice.ok_or_else(|| "Still looking for this receiver's player. Try again in a few seconds.".into())
    }

    /// Once sound is flowing, make sure exactly the chosen zones play it, at
    /// the volume they had before.
    async fn settle(&self, id: &str, zone: &str, input: &str, before: BTreeMap<String, Value>, first: bool) {
        for _ in 0..80 {
            match self.streams.state(id) {
                Some(state) if connected(state) => break,
                None => return,
                _ => tokio::time::sleep(Duration::from_millis(250)).await,
            }
        }
        if !self.streams.state(id).is_some_and(connected) {
            return;
        }
        let set = |zone: String, command: &'static str, key: &'static str, value: String| async move {
            let path = format!("{zone}/{command}");
            if let Err(error) = self.hub.get(id, &path, &[(key, &value)]).await {
                log::warn!("{id} {path}: {error:?}");
            }
        };
        let now = |zone: &str| {
            let path = format!("{zone}/getStatus");
            async move { self.hub.get(id, &path, &[]).await.unwrap_or_default() }
        };

        if now(zone).await["power"] != "on" {
            set(zone.into(), "setPower", "power", "on".into()).await;
            tokio::time::sleep(Duration::from_millis(1200)).await;
        }
        if now(zone).await["input"] != input {
            set(zone.into(), "setInput", "input", input.into()).await;
            tokio::time::sleep(Duration::from_millis(600)).await;
        }
        // Starting a stream may raise the volume to the sender's level.
        // Never let that surprise anyone.
        if let (Some(old), Some(new)) = (before[zone]["volume"].as_i64(), now(zone).await["volume"].as_i64()) {
            if new > old {
                set(zone.into(), "setVolume", "volume", old.to_string()).await;
            }
        }
        // Streaming wakes the main zone, even when only another was asked for.
        let main_wanted = self.casts.groups.lock().get(id).is_some_and(|g| g.zones.contains_key("main"));
        let was_off = before.get("main").is_some_and(|m| m["power"] != "on");
        if first && !main_wanted && was_off {
            set("main".into(), "setPower", "power", "standby".into()).await;
        }
    }

    pub async fn stop_room(&self, id: &str, zone: &str) {
        let others = {
            let mut groups = self.casts.groups.lock();
            let Some(group) = groups.get_mut(id) else { return };
            group.zones.remove(zone);
            !group.zones.is_empty()
        };
        if others {
            // The stream continues elsewhere on this receiver, so the only
            // way to quiet this zone is to switch it off.
            let _ = self.hub.get(id, &format!("{zone}/setPower"), &[("power", "standby")]).await;
        } else {
            self.streams.disconnect(id).await;
        }
    }

    /// Keep the list of playing rooms true, whoever changed them: this app, the
    /// remote, or the receiver's own buttons. Returns whether it changed.
    pub async fn follow_receivers(&self) -> bool {
        let ids: Vec<String> = self.casts.groups.lock().keys().cloned().collect();
        let mut changed = false;
        for id in ids {
            // Before that rooms are still being set up; `drop_policy` handles drops.
            if !self.streams.state(&id).is_some_and(connected) {
                continue;
            }
            let Ok(device) = self.hub.device(&id) else { continue };
            let state = device.state();
            let deserted = {
                let mut groups = self.casts.groups.lock();
                let Some(group) = groups.get_mut(&id) else { continue };
                changed |= state.online && group.follow(&state.zones, Instant::now());
                group.zones.is_empty()
            };
            if deserted {
                log::info!("{}: every room was switched off or changed source", state.name);
                self.streams.disconnect(&id).await;
            }
        }
        changed
    }

    /// Whether everything playing this computer is muted.
    pub fn all_muted(&self) -> bool {
        if let Some((mute, _)) = self.casts.muted.lock().filter(|(_, at)| at.elapsed() < FRESH) {
            return mute;
        }
        let live = self.casts.live();
        let silenced = self.casts.silenced.lock();
        let room = |id: &str, zone: &str| {
            self.hub.device(id).is_ok_and(|d| d.state().zones.get(zone).is_some_and(|z| z["mute"] == true))
        };
        !live.is_empty()
            && live.iter().all(|(id, zones)| {
                if zones.is_empty() { silenced.contains(id) } else { zones.iter().all(|zone| room(id, zone)) }
            })
    }

    /// Tell this computer's speakers, and with them the mute key's light, what to do.
    pub fn update_speakers(&self) {
        // Until a room really plays, this computer stays the one to be heard.
        if self.casts.live().is_empty() {
            self.casts.bypassed.store(false, Ordering::Relaxed);
            return self.streams.set_local(LocalPlan::default());
        }
        let settings = self.store.get();
        let ours = self.casts.keys_taken.load(Ordering::Relaxed) && !self.casts.bypassed.load(Ordering::Relaxed);
        let light = settings.volume_keys && settings.mute_light && ours;
        self.streams.set_local(LocalPlan {
            silent: settings.silence_local,
            mute_light: light.then(|| self.all_muted()),
        });
    }

    pub fn start_speaker(&self, id: &str) -> Result<(), String> {
        let receiver = self.casts.receivers.lock().get(id).cloned().ok_or("That speaker is gone.")?;
        if let Some(reason) = receiver.unsupported {
            return Err(reason);
        }
        let settings = self.store.get();
        let target = Target {
            id: id.to_string(),
            name: receiver.name,
            address: receiver.address,
            method: Method::AirPlay { port: receiver.port, needs_auth_setup: receiver.needs_auth_setup },
        };
        let volume = settings.volumes.get(id).copied().unwrap_or(SPEAKER_VOLUME);
        self.streams.connect(target, Some(volume), settings.delays.get(id).copied().unwrap_or(0));
        Ok(())
    }

    /// The streaming method changed: move running streams over to it.
    pub async fn restart(&self) {
        let running = self.casts.groups.lock().clone();
        for (id, group) in running {
            self.streams.disconnect(&id).await;
            for zone in group.zones.into_keys() {
                if let Err(error) = self.start_room(&id, &zone).await {
                    log::warn!("{id}: {error}");
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn zones(main: (&str, &str), zone2: (&str, &str)) -> BTreeMap<String, Value> {
        let zone = |(power, input): (&str, &str)| json!({"power": power, "input": input});
        BTreeMap::from([("main".to_string(), zone(main)), ("zone2".to_string(), zone(zone2))])
    }

    #[test]
    fn rooms_leave_when_switched_off_and_join_when_switched_on() {
        let start = Instant::now();
        let mut group =
            Group { input: "airplay", settling: 1, zones: BTreeMap::from([("main".into(), Member::Joining(start))]) };
        let names = |g: &Group| g.zones.keys().cloned().collect::<Vec<_>>();

        // Still waking up: not a reason to give up on it.
        assert!(!group.follow(&zones(("standby", "airplay"), ("standby", "airplay")), start));
        assert_eq!(group.zones["main"], Member::Joining(start));
        // While settling, a zone the receiver woke by itself is not ours.
        assert!(group.follow(&zones(("on", "airplay"), ("on", "airplay")), start), "it plays now");
        assert_eq!(names(&group), ["main"]);
        group.settling = 0;
        assert!(group.follow(&zones(("on", "airplay"), ("on", "airplay")), start));
        assert_eq!(names(&group), ["main", "zone2"]);

        assert!(group.follow(&zones(("standby", "airplay"), ("on", "airplay")), start));
        assert_eq!(names(&group), ["zone2"]);
        assert!(group.follow(&zones(("on", "spotify"), ("on", "tuner")), start));
        assert!(group.zones.is_empty(), "both now play something else");
    }

    #[test]
    fn a_room_that_never_switches_on_is_dropped() {
        let start = Instant::now();
        let mut group =
            Group { input: "airplay", settling: 0, zones: BTreeMap::from([("main".into(), Member::Joining(start))]) };
        let off = zones(("standby", "airplay"), ("standby", "airplay"));
        assert!(!group.follow(&off, start + JOIN_LIMIT / 2));
        assert!(group.follow(&off, start + JOIN_LIMIT * 2));
    }

    #[test]
    fn only_reclaims_rooms_that_still_want_us() {
        assert!(judge(&json!({"power": "on", "input": "airplay"})).is_ok());
        assert!(judge(&json!({"power": "on", "input": "server"})).is_ok());
        assert!(judge(&json!({"power": "standby", "input": "airplay"})).is_err());
        assert!(judge(&json!({"power": "on", "input": "spotify"})).is_err());
    }
}
