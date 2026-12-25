use super::api::{self, ApiError, Query};
use parking_lot::Mutex;
use serde::Serialize;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, HashMap};
use std::net::IpAddr;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::net::UdpSocket;
use tokio::sync::Notify;

/// What the interface shows for one receiver.
#[derive(Clone, Debug, Default, Serialize)]
pub struct DeviceState {
    pub id: String,
    pub address: String,
    pub name: String,
    pub model: String,
    pub version: String,
    pub online: bool,
    /// Status per zone: power, volume, input and so on.
    pub zones: BTreeMap<String, Value>,
    pub zone_names: BTreeMap<String, String>,
    pub input_names: BTreeMap<String, String>,
    pub program_names: BTreeMap<String, String>,
    pub features: Value,
    pub play: Value,
    pub tuner: Value,
    pub link: Value,
}

#[derive(Clone, Debug, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum HubEvent {
    Device { device: Box<DeviceState> },
    /// Playback position, sent once a second while playing.
    Progress { id: String, seconds: i64 },
    /// A list the interface may be showing has changed.
    ListChanged { id: String, list: &'static str },
}

const ZONES: u32 = 1;
const PLAY: u32 = 2;
const TUNER: u32 = 4;
const LINK: u32 = 8;
const NAMES: u32 = 16;
const EVERYTHING: u32 = ZONES | PLAY | TUNER | LINK;

pub struct Device {
    pub id: String,
    address: Mutex<IpAddr>,
    /// UPnP description, needed for the pull streaming method.
    description: Mutex<Option<String>>,
    state: Mutex<DeviceState>,
    /// These receivers drop requests that arrive in parallel, so everything
    /// sent to one device waits its turn here.
    turn: tokio::sync::Mutex<()>,
    stale: AtomicU32,
    wake: Notify,
}

impl Device {
    pub fn state(&self) -> DeviceState {
        self.state.lock().clone()
    }
    pub fn address(&self) -> IpAddr {
        *self.address.lock()
    }
    pub fn description(&self) -> Option<String> {
        self.description.lock().clone()
    }
    pub fn zone(&self, zone: &str) -> Value {
        self.state.lock().zones.get(zone).cloned().unwrap_or_default()
    }
    fn mark(&self, flags: u32) {
        self.stale.fetch_or(flags, Ordering::Relaxed);
        self.wake.notify_one();
    }
}

struct Inner {
    http: reqwest::Client,
    events: Arc<UdpSocket>,
    event_port: u16,
    devices: Mutex<HashMap<String, Arc<Device>>>,
    identifying: Mutex<Vec<IpAddr>>,
    emit: Box<dyn Fn(HubEvent) + Send + Sync>,
}

/// Every known MusicCast receiver, kept up to date.
#[derive(Clone)]
pub struct Hub(Arc<Inner>);

impl Hub {
    pub async fn new(emit: impl Fn(HubEvent) + Send + Sync + 'static) -> anyhow::Result<Self> {
        let events = Arc::new(UdpSocket::bind("0.0.0.0:0").await?);
        let hub = Self(Arc::new(Inner {
            http: api::client(),
            event_port: events.local_addr()?.port(),
            events,
            devices: Mutex::default(),
            identifying: Mutex::default(),
            emit: Box::new(emit),
        }));
        tokio::spawn(listen(hub.clone()));
        Ok(hub)
    }

    pub fn devices(&self) -> Vec<Arc<Device>> {
        self.0.devices.lock().values().cloned().collect()
    }

    pub fn device(&self, id: &str) -> Result<Arc<Device>, ApiError> {
        self.0.devices.lock().get(id).cloned().ok_or(ApiError::Invalid("That receiver is not known any more."))
    }

    /// Tell the hub about an address that may hold a receiver.
    pub async fn add(&self, address: IpAddr, description: Option<String>) -> Result<String, ApiError> {
        let known = self.devices().into_iter().find(|d| d.address() == address && d.state.lock().online);
        if let Some(device) = known {
            if description.is_some() {
                *device.description.lock() = description;
            }
            return Ok(device.id.clone());
        }
        {
            let mut identifying = self.0.identifying.lock();
            if identifying.contains(&address) {
                return Err(ApiError::Invalid("Already looking at that address."));
            }
            identifying.push(address);
        }
        let result = self.identify(address, description).await;
        self.0.identifying.lock().retain(|a| *a != address);
        result
    }

    async fn identify(&self, address: IpAddr, description: Option<String>) -> Result<String, ApiError> {
        let info = api::call(&self.0.http, address, self.0.event_port, "system/getDeviceInfo", &vec![], None).await?;
        let id = text(&info["device_id"]);
        if id.is_empty() {
            return Err(ApiError::Invalid("That is not a MusicCast receiver."));
        }
        let mut devices = self.0.devices.lock();
        if let Some(device) = devices.get(&id) {
            // Same receiver on a new address, or back online.
            *device.address.lock() = address;
            device.state.lock().address = address.to_string();
            if description.is_some() {
                *device.description.lock() = description;
            }
            device.mark(EVERYTHING);
            return Ok(id);
        }
        let device = Arc::new(Device {
            id: id.clone(),
            address: Mutex::new(address),
            description: Mutex::new(description),
            state: Mutex::new(DeviceState {
                id: id.clone(),
                address: address.to_string(),
                model: text(&info["model_name"]),
                version: info["system_version"].to_string(),
                ..Default::default()
            }),
            turn: Default::default(),
            stale: AtomicU32::new(EVERYTHING | NAMES),
            wake: Notify::new(),
        });
        devices.insert(id.clone(), device.clone());
        tokio::spawn(keep_fresh(self.clone(), device));
        Ok(id)
    }

    pub async fn get(&self, id: &str, path: &str, query: &[(&str, &str)]) -> Result<Value, ApiError> {
        let query = query.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        self.request(id, path, query, None).await
    }

    pub async fn post(&self, id: &str, path: &str, body: Value) -> Result<Value, ApiError> {
        self.request(id, path, vec![], Some(body)).await
    }

    pub async fn request(&self, id: &str, path: &str, query: Query, body: Option<Value>) -> Result<Value, ApiError> {
        let device = self.device(id)?;
        let result = self.send(&device, path, &query, body.as_ref()).await;
        if !path.contains("/get") {
            device.mark(if path.starts_with("dist/") { EVERYTHING } else { ZONES | PLAY | TUNER });
        }
        result
    }

    async fn send(&self, device: &Device, path: &str, query: &Query, body: Option<&Value>) -> Result<Value, ApiError> {
        let _turn = device.turn.lock().await;
        api::call(&self.0.http, device.address(), self.0.event_port, path, query, body).await
    }

    pub fn refresh(&self) {
        for device in self.devices() {
            device.mark(EVERYTHING | NAMES);
        }
    }

    pub(super) fn find_by_address(&self, address: &str) -> Option<Arc<Device>> {
        self.devices().into_iter().find(|d| d.address().to_string() == address)
    }

    fn emit_device(&self, device: &Device) {
        (self.0.emit)(HubEvent::Device { device: Box::new(device.state()) });
    }
}

pub(super) fn text(value: &Value) -> String {
    value.as_str().unwrap_or_default().trim().to_string()
}

async fn keep_fresh(hub: Hub, device: Arc<Device>) {
    let mut failures = 0u32;
    loop {
        let flags = device.stale.swap(0, Ordering::Relaxed);
        let started = Instant::now();
        match update(&hub, &device, flags).await {
            Ok(()) => {
                failures = 0;
                device.state.lock().online = true;
                hub.emit_device(&device);
            }
            Err(error) => {
                failures += 1;
                device.stale.fetch_or(flags, Ordering::Relaxed);
                log::debug!("{}: {error:?}", device.id);
                // One missed answer is normal on Wi-Fi; two in a row is not.
                if failures == 2 {
                    device.state.lock().online = false;
                    hub.emit_device(&device);
                }
            }
        }
        let playing = device.state.lock().zones.values().any(|z| z["power"] == "on");
        let wait = match failures {
            0 if playing => 5,
            0 => 15,
            n => (n * 2).min(20),
        };
        let sleep = tokio::time::sleep(Duration::from_secs(wait as u64));
        tokio::select! {
            _ = sleep => { device.stale.fetch_or(EVERYTHING, Ordering::Relaxed); }
            _ = device.wake.notified() => {
                // Let a burst of changes settle into one update.
                let pause = Duration::from_millis(if failures > 0 { 1000 } else { 120 });
                tokio::time::sleep(pause.saturating_sub(started.elapsed()).max(Duration::from_millis(60))).await;
            }
        }
    }
}

/// Fetch whatever is out of date. Only an unreachable receiver is an error;
/// a refused question simply leaves that part empty.
async fn update(hub: &Hub, device: &Device, flags: u32) -> Result<(), ApiError> {
    let ask = |path: String| async move {
        match hub.send(device, &path, &vec![], None).await {
            Err(ApiError::Refused(_)) => Ok(None),
            Ok(value) => Ok(Some(value)),
            Err(error) => Err(error),
        }
    };
    if flags & NAMES != 0 {
        let features = ask("system/getFeatures".into()).await?.unwrap_or_default();
        let names = ask("system/getNameText".into()).await?.unwrap_or_default();
        let table = |key: &str| -> BTreeMap<String, String> {
            let list = names[key].as_array().cloned().unwrap_or_default();
            list.iter().map(|e| (text(&e["id"]), text(&e["text"]))).collect()
        };
        let mut state = device.state.lock();
        state.zone_names = table("zone_list");
        state.input_names = table("input_list");
        state.program_names = table("sound_program_list");
        state.name = state.zone_names.get("main").cloned().unwrap_or_else(|| state.model.clone());
        let zones = features["zone"].as_array().cloned().unwrap_or_default();
        for zone in zones {
            state.zones.entry(text(&zone["id"])).or_insert(Value::Null);
        }
        state.features = features;
    }
    if flags & ZONES != 0 {
        let zones: Vec<String> = device.state.lock().zones.keys().cloned().collect();
        for zone in zones {
            if let Some(status) = ask(format!("{zone}/getStatus")).await? {
                device.state.lock().zones.insert(zone, status);
            }
        }
    }
    if flags & PLAY != 0 {
        let play = ask("netusb/getPlayInfo".into()).await?.unwrap_or_default();
        device.state.lock().play = play;
    }
    let on_tuner = device.state.lock().zones.values().any(|z| z["input"] == "tuner");
    if flags & TUNER != 0 && on_tuner {
        let tuner = ask("tuner/getPlayInfo".into()).await?.unwrap_or_default();
        device.state.lock().tuner = tuner;
    }
    if flags & LINK != 0 {
        let link = ask("dist/getDistributionInfo".into()).await?.unwrap_or_default();
        device.state.lock().link = link;
    }
    Ok(())
}

/// Receivers announce their own changes, such as someone turning the knob.
async fn listen(hub: Hub) {
    let mut buffer = vec![0u8; 8192];
    loop {
        let Ok((n, from)) = hub.0.events.recv_from(&mut buffer).await else {
            tokio::time::sleep(Duration::from_millis(50)).await;
            continue;
        };
        let Ok(event) = serde_json::from_slice::<Value>(&buffer[..n]) else { continue };
        let Some(device) = event["device_id"].as_str().and_then(|id| hub.device(id).ok()) else { continue };
        if device.address() != from.ip() {
            continue;
        }
        let outcome = apply(&mut device.state.lock(), &event);
        if let Some(seconds) = outcome.progress {
            (hub.0.emit)(HubEvent::Progress { id: device.id.clone(), seconds });
        }
        for list in outcome.lists {
            (hub.0.emit)(HubEvent::ListChanged { id: device.id.clone(), list });
        }
        if outcome.changed {
            hub.emit_device(&device);
        }
        if outcome.stale != 0 {
            device.mark(outcome.stale);
        }
    }
}

#[derive(Default, Debug, PartialEq)]
struct Outcome {
    stale: u32,
    changed: bool,
    progress: Option<i64>,
    lists: Vec<&'static str>,
}

fn apply(state: &mut DeviceState, event: &Value) -> Outcome {
    let mut out = Outcome::default();
    let none = Map::new();
    for (zone, status) in state.zones.iter_mut() {
        let Some(changes) = event[zone.as_str()].as_object() else { continue };
        for (key, value) in changes {
            // "..._updated" flags mean "ask again"; the rest are new values.
            if key.ends_with("_updated") {
                out.stale |= ZONES;
            } else if status.is_object() {
                out.changed |= status[key.as_str()] != *value;
                if key == "volume" {
                    shift_decibels(status, value);
                }
                status[key.as_str()] = value.clone();
            }
        }
        out.stale |= ZONES;
    }
    for (key, value) in event["netusb"].as_object().unwrap_or(&none) {
        match key.as_str() {
            "play_time" => {
                out.progress = value.as_i64();
                if state.play.is_object() {
                    state.play["play_time"] = json!(value);
                }
            }
            "recent_info_updated" => out.lists.push("recent"),
            "preset_info_updated" => out.lists.push("favourites"),
            "list_info_updated" => out.lists.push("browse"),
            "play_queue" => out.lists.push("queue"),
            _ => out.stale |= PLAY,
        }
    }
    if let Some(tuner) = event["tuner"].as_object() {
        out.stale |= TUNER;
        if tuner.contains_key("preset_info_updated") {
            out.lists.push("tuner");
        }
    }
    if event["dist"].is_object() {
        out.stale |= LINK;
    }
    if let Some(system) = event["system"].as_object() {
        out.stale |= if system.contains_key("name_text_updated") { NAMES } else { ZONES };
    }
    out
}

/// Notifications carry the volume step but not its dB value. Move the dB
/// along (half a dB per step) until the real figure is fetched.
fn shift_decibels(status: &mut Value, volume: &Value) {
    let (Some(old), Some(new)) = (status["volume"].as_i64(), volume.as_i64()) else { return };
    if let Some(shown) = status["actual_volume"]["value"].as_f64() {
        status["actual_volume"]["value"] = json!(shown + (new - old) as f64 * 0.5);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state() -> DeviceState {
        let mut state = DeviceState { play: json!({"play_time": 1}), ..Default::default() };
        state.zones.insert("main".into(), json!({"power": "on", "volume": 80, "actual_volume": {"value": -40.5}}));
        state.zones.insert("zone2".into(), json!({"power": "standby", "volume": 10}));
        state
    }

    #[test]
    fn volume_knob_updates_immediately() {
        let mut state = state();
        let out = apply(&mut state, &json!({"main": {"volume": 85}, "device_id": "x"}));
        assert!(out.changed);
        assert_eq!(state.zones["main"]["volume"], 85);
        assert_eq!(state.zones["main"]["actual_volume"]["value"], -38.0);
        assert_eq!(state.zones["zone2"]["volume"], 10);
    }

    #[test]
    fn progress_does_not_trigger_requests() {
        let mut state = state();
        let out = apply(&mut state, &json!({"netusb": {"play_time": 42}}));
        assert_eq!(out, Outcome { progress: Some(42), ..Default::default() });
        assert_eq!(state.play["play_time"], 42);
    }

    #[test]
    fn flags_ask_for_fresh_data() {
        let mut state = state();
        let out = apply(&mut state, &json!({"netusb": {"play_info_updated": true, "recent_info_updated": true}, "dist": {"dist_info_updated": true}}));
        assert_eq!(out.stale, PLAY | LINK);
        assert_eq!(out.lists, ["recent"]);
    }

    #[test]
    fn odd_messages_are_harmless() {
        let mut state = state();
        for event in [json!({}), json!([1]), json!({"main": 3, "netusb": null}), json!({"netusb": {"play_time": "x"}})] {
            apply(&mut state, &event);
        }
    }
}
