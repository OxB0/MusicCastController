use crate::cast::{CastView, Caster};
use crate::settings::{Room, Settings};
use crate::App;
use mcc_core::audio::{list_sources, AudioSource, LocalOutput};
use mcc_core::discovery::AirplayReceiver;
use mcc_core::musiccast::DeviceState;
use serde::Serialize;
use serde_json::Value;
use std::net::IpAddr;
use tauri::{Emitter, State};

type Reply<T> = Result<T, String>;

fn say(error: impl std::fmt::Display) -> String {
    error.to_string()
}

#[derive(Serialize)]
pub struct Snapshot {
    devices: Vec<DeviceState>,
    speakers: Vec<AirplayReceiver>,
    casts: Vec<CastView>,
    capture: Option<Result<String, String>>,
    settings: Settings,
    can_mute: bool,
    can_capture: bool,
    can_take_keys: bool,
    desktop: bool,
    version: &'static str,
}

#[tauri::command]
pub fn snapshot(app: State<'_, App>) -> Snapshot {
    Snapshot {
        devices: app.caster.hub.devices().iter().map(|d| d.state()).filter(|d| !d.features.is_null()).collect(),
        speakers: app.caster.casts.receivers.lock().values().cloned().collect(),
        casts: app.caster.casts.views(),
        capture: app.capture.lock().clone(),
        settings: app.caster.store.get(),
        can_mute: LocalOutput::SUPPORTED,
        can_capture: cfg!(desktop),
        can_take_keys: crate::CAN_TAKE_KEYS,
        desktop: cfg!(desktop),
        version: env!("CARGO_PKG_VERSION"),
    }
}

/// Send one MusicCast request.
#[tauri::command]
pub async fn musiccast(
    app: State<'_, App>,
    id: String,
    path: String,
    query: Option<Vec<(String, String)>>,
    body: Option<Value>,
) -> Reply<Value> {
    app.caster.hub.request(&id, &path, query.unwrap_or_default(), body).await.map_err(say)
}

#[tauri::command]
pub async fn link(app: State<'_, App>, id: String, zone: String, rooms: Vec<Room>) -> Reply<()> {
    let rooms: Vec<_> = rooms.into_iter().map(|r| (r.device, r.zone)).collect();
    app.caster.hub.link(&id, &zone, &rooms).await.map_err(say)
}

#[tauri::command]
pub async fn unlink(app: State<'_, App>, id: String) -> Reply<()> {
    app.caster.hub.unlink(&id).await.map_err(say)
}

#[tauri::command]
pub async fn cast_room(app: State<'_, App>, id: String, zone: String, on: bool) -> Reply<()> {
    let caster = app.caster.clone();
    if on {
        caster.start_room(&id, &zone).await
    } else {
        caster.stop_room(&id, &zone).await;
        Ok(())
    }
}

#[tauri::command]
pub async fn cast_speaker(app: State<'_, App>, id: String, on: bool) -> Reply<()> {
    let caster: Caster = app.caster.clone();
    if on {
        caster.start_speaker(&id)
    } else {
        caster.streams.disconnect(&id).await;
        Ok(())
    }
}

#[tauri::command]
pub async fn stop_all(app: State<'_, App>) -> Reply<()> {
    app.caster.clone().streams.disconnect_all().await;
    Ok(())
}

#[tauri::command]
pub fn dismiss(app: State<'_, App>, id: String) {
    app.caster.casts.dismiss(&id);
}

#[tauri::command]
pub fn speaker_volume(app: State<'_, App>, id: String, percent: f32) {
    let percent = percent.clamp(0.0, 100.0);
    app.caster.casts.silenced.lock().remove(&id);
    app.caster.streams.set_volume(&id, percent);
    app.caster.store.change(|s| {
        s.volumes.insert(id, percent);
    });
}

#[tauri::command]
pub fn set_delay(app: State<'_, App>, id: String, ms: i32) -> Settings {
    let ms = ms.clamp(-500, 500);
    app.caster.streams.set_delay(&id, ms);
    app.caster.store.change(|s| {
        s.delays.insert(id, ms);
    })
}

#[tauri::command]
pub fn level(app: State<'_, App>) -> f32 {
    app.caster.streams.level()
}

#[tauri::command]
pub async fn sources() -> Reply<Vec<AudioSource>> {
    tauri::async_runtime::spawn_blocking(|| list_sources().map_err(say)).await.map_err(say)?
}

#[tauri::command]
pub async fn change_settings(app: State<'_, App>, handle: tauri::AppHandle, patch: Value) -> Reply<Settings> {
    let caster = app.caster.clone();
    let before = caster.store.get();
    let after = caster.store.merge(patch)?;
    apply(&caster, &after);
    app.check_keys();
    // The volume display follows the theme.
    let _ = handle.emit_to("volume", "settings", &after);
    if before.appearance != after.appearance {
        crate::set_appearance(&handle, &after.appearance);
    }
    if before.method != after.method {
        caster.restart().await;
    }
    Ok(after)
}

pub fn apply(caster: &Caster, settings: &Settings) {
    caster.streams.set_latency(settings.latency_ms);
    caster.streams.set_source(settings.source.clone());
    caster.update_speakers();
}

#[tauri::command]
pub async fn add_receiver(app: State<'_, App>, address: String) -> Reply<()> {
    let address: IpAddr = address.trim().parse().map_err(|_| "Enter an address like 192.168.1.20.".to_string())?;
    let description = format!("http://{address}:49154/MediaRenderer/desc.xml");
    app.caster.hub.add(address, Some(description)).await.map_err(say)?;
    Ok(())
}

#[tauri::command]
pub fn refresh(app: State<'_, App>) {
    app.caster.hub.refresh();
}

#[tauri::command]
pub async fn run_routine(app: State<'_, App>, id: String) -> Reply<()> {
    let caster = app.caster.clone();
    let routine = caster.store.get().routines.into_iter().find(|r| r.id == id).ok_or("That routine is gone.")?;
    let mut problems = Vec::new();
    for step in routine.rooms {
        if let Err(error) = run_step(&caster, &step).await {
            let device = caster.hub.device(&step.room.device).map(|d| d.state());
            let name = device.ok().and_then(|d| d.zone_names.get(&step.room.zone).cloned());
            problems.push(format!("{}: {error}", name.unwrap_or_else(|| "A room".into())));
        }
    }
    if problems.is_empty() { Ok(()) } else { Err(problems.join(" ")) }
}

async fn run_step(caster: &Caster, step: &crate::settings::RoutineRoom) -> Reply<()> {
    let (id, zone) = (&step.room.device, &step.room.zone);
    let casting = caster.casts.views().iter().any(|c| c.status.id == *id && c.zones.contains(zone));
    if casting && !step.computer_audio {
        caster.stop_room(id, zone).await;
    }
    let send = |command: &'static str, key: &'static str, value: String| async move {
        caster.hub.get(id, &format!("{zone}/{command}"), &[(key, &value)]).await.map_err(say)
    };
    if !step.power {
        send("setPower", "power", "standby".into()).await?;
        return Ok(());
    }
    // Volume first, so a room never wakes up louder than intended.
    if let Some(volume) = step.volume {
        let _ = send("setVolume", "volume", volume.to_string()).await;
    }
    send("setPower", "power", "on".into()).await?;
    if let Some(volume) = step.volume {
        send("setVolume", "volume", volume.to_string()).await?;
    }
    if step.computer_audio {
        return if casting { Ok(()) } else { caster.start_room(id, zone).await };
    }
    if let Some(input) = &step.input {
        send("setInput", "input", input.clone()).await?;
    }
    Ok(())
}

#[cfg(desktop)]
#[tauri::command]
pub fn autostart(app: tauri::AppHandle, set: Option<bool>) -> Reply<bool> {
    use tauri_plugin_autostart::ManagerExt;
    let launcher = app.autolaunch();
    match set {
        Some(true) => launcher.enable().map_err(say)?,
        Some(false) => launcher.disable().map_err(say)?,
        None => {}
    }
    launcher.is_enabled().map_err(say)
}

#[cfg(mobile)]
#[tauri::command]
pub fn autostart(_set: Option<bool>) -> Reply<bool> {
    Ok(false)
}
