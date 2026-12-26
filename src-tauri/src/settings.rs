use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StreamMethod {
    /// AirPlay: under a second of delay.
    #[default]
    LowDelay,
    /// The receiver pulls the stream: more delay, fewer dropouts.
    Steady,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Room {
    pub device: String,
    pub zone: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// "system", "light" or "dark".
    pub appearance: String,
    pub method: StreamMethod,
    pub latency_ms: u32,
    pub source: Option<String>,
    /// Quiet this computer's speakers while a room plays it. Was `mute_local`
    /// and off by default, which played everything twice.
    pub silence_local: bool,
    pub close_to_tray: bool,
    /// The keyboard's volume keys control the rooms while they play this computer.
    pub volume_keys: bool,
    /// Show the new volume on screen when they are pressed.
    pub volume_popup: bool,
    /// Light the keyboard's mute key when the rooms are muted.
    pub mute_light: bool,
    /// Per receiver, in milliseconds, to line rooms up by ear.
    pub delays: BTreeMap<String, i32>,
    /// Volume of AirPlay speakers that are not MusicCast receivers.
    pub volumes: BTreeMap<String, f32>,
    /// Last known receiver addresses, tried first at startup.
    pub addresses: Vec<String>,
    pub scene_names: BTreeMap<String, String>,
    pub routines: Vec<Routine>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            appearance: "system".into(),
            method: StreamMethod::default(),
            latency_ms: mcc_core::stream::DEFAULT_LATENCY_MS,
            source: None,
            silence_local: true,
            close_to_tray: true,
            volume_keys: true,
            volume_popup: true,
            mute_light: true,
            delays: BTreeMap::new(),
            volumes: BTreeMap::new(),
            addresses: Vec::new(),
            scene_names: BTreeMap::new(),
            routines: Vec::new(),
        }
    }
}

/// A saved arrangement of rooms.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Routine {
    pub id: String,
    pub name: String,
    pub rooms: Vec<RoutineRoom>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RoutineRoom {
    #[serde(flatten)]
    pub room: Room,
    pub power: bool,
    #[serde(default)]
    pub volume: Option<i64>,
    #[serde(default)]
    pub input: Option<String>,
    #[serde(default)]
    pub computer_audio: bool,
}

pub struct Store {
    path: PathBuf,
    current: Mutex<Settings>,
}

impl Store {
    pub fn load(path: PathBuf) -> Self {
        let current = match std::fs::read(&path) {
            Err(_) => Settings::default(),
            Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_else(|error| {
                // Keep the unreadable file so nothing is silently lost.
                log::error!("settings are unreadable, starting fresh: {error}");
                let _ = std::fs::rename(&path, path.with_extension("broken.json"));
                Settings::default()
            }),
        };
        Self { path, current: Mutex::new(current) }
    }

    pub fn get(&self) -> Settings {
        self.current.lock().clone()
    }

    pub fn change(&self, edit: impl FnOnce(&mut Settings)) -> Settings {
        let mut current = self.current.lock();
        edit(&mut current);
        if let Err(error) = self.write(&current) {
            log::error!("cannot save settings: {error}");
        }
        current.clone()
    }

    /// Apply a partial update from the interface.
    pub fn merge(&self, patch: Value) -> Result<Settings, String> {
        let mut merged = serde_json::to_value(self.get()).map_err(|e| e.to_string())?;
        let (Some(target), Some(patch)) = (merged.as_object_mut(), patch.as_object()) else {
            return Err("invalid settings".into());
        };
        for (key, value) in patch {
            target.insert(key.clone(), value.clone());
        }
        let settings: Settings = serde_json::from_value(merged).map_err(|e| e.to_string())?;
        Ok(self.change(|current| *current = settings))
    }

    fn write(&self, settings: &Settings) -> std::io::Result<()> {
        if let Some(folder) = self.path.parent() {
            std::fs::create_dir_all(folder)?;
        }
        // Write aside, then swap in: a crash never leaves half a file.
        let temporary = self.path.with_extension("tmp");
        std::fs::write(&temporary, serde_json::to_vec_pretty(settings)?)?;
        std::fs::rename(&temporary, &self.path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn survives_partial_updates_and_damage() {
        let folder = std::env::temp_dir().join(format!("mcc-settings-{}", std::process::id()));
        let path = folder.join("settings.json");
        let store = Store::load(path.clone());
        store.merge(serde_json::json!({"latency_ms": 900})).unwrap();
        assert!(store.merge(serde_json::json!({"latency_ms": "loud"})).is_err());
        let reloaded = Store::load(path.clone()).get();
        assert_eq!((reloaded.latency_ms, reloaded.appearance.as_str()), (900, "system"));
        assert!(reloaded.silence_local);

        // Files of older versions hold the old default.
        std::fs::write(&path, r#"{"mute_local": false}"#).unwrap();
        assert!(Store::load(path.clone()).get().silence_local);

        std::fs::write(&path, "{ not json").unwrap();
        assert_eq!(Store::load(path.clone()).get().latency_ms, mcc_core::stream::DEFAULT_LATENCY_MS);
        assert!(path.with_extension("broken.json").exists());
    }
}
