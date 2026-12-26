mod cast;
mod commands;
#[cfg(desktop)]
mod keys;
#[cfg(desktop)]
mod popup;
mod settings;

use cast::{Caster, Casts};
use mcc_core::musiccast::{Hub, HubEvent};
use mcc_core::stream::StreamManager;
use parking_lot::Mutex;
use settings::Store;
use std::sync::{mpsc, Arc, OnceLock};
use tauri::{AppHandle, Emitter, Manager, RunEvent};

#[cfg(desktop)]
pub const CAN_TAKE_KEYS: bool = keys::SUPPORTED;
#[cfg(mobile)]
pub const CAN_TAKE_KEYS: bool = false;

pub struct App {
    caster: Caster,
    capture: Arc<Mutex<Option<Result<String, String>>>>,
    /// Asks for another look at who should have the volume keys.
    keys: mpsc::Sender<()>,
    /// Keeps AirPlay discovery running.
    _browser: Option<Box<dyn std::any::Any + Send + Sync>>,
}

impl App {
    pub fn check_keys(&self) {
        let _ = self.keys.send(());
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let mut builder = tauri::Builder::default();
    #[cfg(desktop)]
    let (key_plugin, presses) = keys::plugin();
    #[cfg(desktop)]
    {
        // Must come first: a second launch only brings up the first window.
        builder = builder.plugin(tauri_plugin_single_instance::init(|app, _, _| show_window(app))).plugin(
            tauri_plugin_autostart::init(
                tauri_plugin_autostart::MacosLauncher::LaunchAgent,
                Some(vec!["--background"]),
            ),
        ).plugin(key_plugin);
    }
    builder
        .plugin(
            tauri_plugin_log::Builder::new()
                .level(log::LevelFilter::Info)
                .level_for("mcc_core", log::LevelFilter::Debug)
                .level_for("app_lib", log::LevelFilter::Debug)
                .level_for("mdns_sd", log::LevelFilter::Error)
                .max_file_size(2_000_000)
                .build(),
        )
        .setup(move |app| {
            log_panics();
            let handle = app.handle().clone();
            let (check_keys, checks) = mpsc::channel();
            let state = tauri::async_runtime::block_on(start(&handle, check_keys))?;
            #[cfg(desktop)]
            keys::start(handle.clone(), state.caster.clone(), presses, checks);
            #[cfg(mobile)]
            drop(checks);
            app.manage(state);
            #[cfg(desktop)]
            desktop::setup(app)?;
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::snapshot,
            commands::musiccast,
            commands::link,
            commands::unlink,
            commands::cast_room,
            commands::cast_speaker,
            commands::stop_all,
            commands::dismiss,
            commands::speaker_volume,
            commands::set_delay,
            commands::level,
            commands::sources,
            commands::change_settings,
            commands::add_receiver,
            commands::refresh,
            commands::run_routine,
            commands::autostart,
        ])
        .build(tauri::generate_context!())
        .expect("start MusicCast Controller")
        .run(|app, event| {
            if let RunEvent::Exit = event {
                // Say goodbye to receivers and unmute the speakers.
                let streams = app.state::<App>().caster.streams.clone();
                tauri::async_runtime::block_on(streams.disconnect_all());
            }
        });
}

async fn start(handle: &AppHandle, check_keys: mpsc::Sender<()>) -> anyhow::Result<App> {
    let store = Arc::new(Store::load(handle.path().app_config_dir()?.join("settings.json")));
    let casts = Arc::new(Casts::default());
    mcc_core::audio::LocalOutput::recover(handle.path().app_config_dir()?.join("speakers.json"));
    let capture = Arc::new(Mutex::new(None));

    let hub = {
        let (handle, store, casts) = (handle.clone(), store.clone(), casts.clone());
        Hub::new(move |event| {
            if let HubEvent::Device { device } = &event {
                casts.changed.notify_one();
                if device.online && !store.get().addresses.contains(&device.address) {
                    store.change(|s| s.addresses.push(device.address.clone()));
                }
            }
            let _ = handle.emit("hub", event);
        })
        .await?
    };
    let shared_hub = Arc::new(OnceLock::from(hub.clone()));
    let streams = {
        let (on_status, on_capture) = (handle.clone(), handle.clone());
        let (status_casts, last_capture) = (casts.clone(), capture.clone());
        let (check_keys, capture_casts) = (check_keys.clone(), casts.clone());
        StreamManager::new(
            move |status| {
                status_casts.on_status(status);
                let _ = on_status.emit("casts", status_casts.views());
                let _ = check_keys.send(());
                status_casts.changed.notify_one();
            },
            move |status| {
                *last_capture.lock() = Some(status.clone());
                // The sound output may have changed, and with it what to silence.
                capture_casts.changed.notify_one();
                let _ = on_capture.emit("capture", status);
            },
            cast::drop_policy(shared_hub, casts.clone()),
        )
    };
    let caster = Caster { hub: hub.clone(), streams, casts: casts.clone(), store: store.clone() };
    commands::apply(&caster, &store.get());
    {
        let (handle, caster, check_keys) = (handle.clone(), caster.clone(), check_keys.clone());
        tauri::async_runtime::spawn(async move {
            loop {
                caster.casts.changed.notified().await;
                if caster.follow_receivers().await {
                    let _ = handle.emit("casts", caster.casts.views());
                    let _ = check_keys.send(());
                }
                caster.update_speakers();
            }
        });
    }

    for address in store.get().addresses {
        if let Ok(address) = address.parse() {
            let hub = hub.clone();
            tauri::async_runtime::spawn(async move {
                // Only a shortcut; the network search will find it anyway.
                let _ = hub.add(address, None).await;
            });
        }
    }
    tauri::async_runtime::spawn(mcc_core::discovery::browse_musiccast(Arc::new(move |address, url| {
        let hub = hub.clone();
        tauri::async_runtime::spawn(async move {
            if let Err(error) = hub.add(address, Some(url)).await {
                log::debug!("{address}: {error:?}");
            }
        });
    })));
    let speakers = handle.clone();
    let browser = mcc_core::discovery::browse_airplay(move |receiver| {
        let mut known = casts.receivers.lock();
        if known.get(&receiver.id) != Some(&receiver) {
            known.insert(receiver.id.clone(), receiver.clone());
            drop(known);
            let _ = speakers.emit("speaker", receiver);
        }
    })
    .map_err(|error| log::error!("AirPlay discovery is unavailable: {error:#}"))
    .ok();

    Ok(App { caster, capture, keys: check_keys, _browser: browser.map(|b| Box::new(b) as _) })
}

fn log_panics() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        log::error!("internal error: {info}");
        previous(info);
    }));
}

/// Colours the title bar to match. The page does the rest.
pub fn set_appearance(app: &AppHandle, appearance: &str) {
    #[cfg(desktop)]
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.set_theme(match appearance {
            "light" => Some(tauri::Theme::Light),
            "dark" => Some(tauri::Theme::Dark),
            _ => None,
        });
    }
}

#[cfg(desktop)]
fn show_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

#[cfg(desktop)]
mod desktop {
    use super::*;
    use tauri::menu::{Menu, MenuItem};
    use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
    use tauri::WindowEvent;

    pub fn setup(app: &mut tauri::App) -> tauri::Result<()> {
        let open = MenuItem::with_id(app, "open", "Open", true, None::<&str>)?;
        let stop = MenuItem::with_id(app, "stop", "Stop computer audio", true, None::<&str>)?;
        let quit = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
        let menu = Menu::with_items(app, &[&open, &stop, &quit])?;
        let mut tray = TrayIconBuilder::new()
            .tooltip("MusicCast Controller")
            .menu(&menu)
            .show_menu_on_left_click(false)
            .on_menu_event(|app, event| match event.id.as_ref() {
                "open" => show_window(app),
                "stop" => {
                    let streams = app.state::<App>().caster.streams.clone();
                    tauri::async_runtime::spawn(async move { streams.disconnect_all().await });
                }
                "quit" => app.exit(0),
                _ => {}
            })
            .on_tray_icon_event(|tray, event| {
                if let TrayIconEvent::Click {
                    button: MouseButton::Left, button_state: MouseButtonState::Up, ..
                } = event
                {
                    show_window(tray.app_handle());
                }
            });
        if let Some(icon) = app.default_window_icon() {
            tray = tray.icon(icon.clone());
        }
        let tray = tray.build(app);
        let has_tray = tray.map_err(|e| log::warn!("no tray icon: {e}")).is_ok();

        set_appearance(app.handle(), &app.state::<App>().caster.store.get().appearance);
        let window = app.get_webview_window("main").expect("main window");
        if !(has_tray && std::env::args().any(|a| a == "--background")) {
            window.show()?;
        }
        let hidden = window.clone();
        window.on_window_event(move |event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                let keep = hidden.state::<App>().caster.store.get().close_to_tray;
                // Without a tray icon there would be no way back.
                if keep && has_tray {
                    api.prevent_close();
                    let _ = hidden.hide();
                } else {
                    // The hidden volume display would keep the app alive.
                    hidden.app_handle().exit(0);
                }
            }
        });
        Ok(())
    }
}
