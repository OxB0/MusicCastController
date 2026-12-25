//! The small volume display above the taskbar, shown while the volume keys
//! control the rooms.

use serde::Serialize;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize, WebviewUrl, WebviewWindowBuilder};

pub const LABEL: &str = "volume";
/// Room for six rows. The empty part is invisible and lets clicks through.
const SIZE: (f64, f64) = (380.0, 340.0);
/// The page fades out shortly before this.
const SHOWN_FOR: Duration = Duration::from_millis(1800);

#[derive(Clone, Debug, Serialize)]
pub struct Row {
    pub id: String,
    /// Empty for a plain AirPlay speaker.
    pub zone: String,
    pub volume: Option<f64>,
    pub mute: bool,
}

#[derive(Clone)]
pub struct Popup {
    app: AppHandle,
    showing: Arc<AtomicU64>,
}

impl Popup {
    pub fn new(app: AppHandle) -> Self {
        Self { app, showing: Arc::default() }
    }

    /// Made ahead of time, hidden, so the first key press shows it at once.
    pub fn prepare(&self) {
        if self.app.get_webview_window(LABEL).is_some() {
            return;
        }
        let builder = WebviewWindowBuilder::new(&self.app, LABEL, WebviewUrl::App("volume.html".into()))
            .title("Volume")
            .inner_size(SIZE.0, SIZE.1)
            .visible(false)
            .decorations(false)
            .shadow(false)
            .resizable(false)
            .always_on_top(true)
            .skip_taskbar(true)
            .focused(false)
            .focusable(false);
        #[cfg(not(target_os = "macos"))]
        let builder = builder.transparent(true);
        let made = builder.build().and_then(|window| window.set_ignore_cursor_events(true));
        if let Err(error) = made {
            log::warn!("no volume display: {error}");
        }
    }

    pub fn discard(&self) {
        if let Some(window) = self.app.get_webview_window(LABEL) {
            let _ = window.destroy();
        }
    }

    /// Tells every window the new volumes, and shows them for a moment.
    pub fn show(&self, rows: Vec<Row>) {
        if rows.is_empty() {
            return;
        }
        let _ = self.app.emit("volume", rows);
        let Some(window) = self.app.get_webview_window(LABEL) else { return };
        let turn = self.showing.fetch_add(1, Ordering::Relaxed) + 1;
        if !screen::is_shown(&window) {
            self.place(&window);
            screen::show(&window);
        }
        let showing = self.showing.clone();
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(SHOWN_FOR).await;
            if showing.load(Ordering::Relaxed) == turn {
                screen::hide(&window);
            }
        });
    }

    /// Bottom centre of the main screen, just above the taskbar.
    fn place(&self, window: &tauri::WebviewWindow) {
        let Ok(Some(monitor)) = window.primary_monitor() else { return };
        let (area, scale) = (monitor.work_area(), monitor.scale_factor());
        let size = PhysicalSize::new((SIZE.0 * scale) as u32, (SIZE.1 * scale) as u32);
        let x = area.position.x + (area.size.width as i32 - size.width as i32) / 2;
        let y = area.position.y + area.size.height as i32 - size.height as i32;
        // Moving to a screen with another scale resizes the window, so size it last.
        let _ = window.set_position(PhysicalPosition::new(x, y));
        let _ = window.set_size(size);
    }
}

/// Tauri's own `show` activates a window the first time, which would take the
/// keyboard away from a game or a video. It also keeps its own record of what is
/// shown, so showing, hiding and asking must all go the same way.
#[cfg(windows)]
mod screen {
    use tauri::WebviewWindow;
    use windows_sys::Win32::UI::WindowsAndMessaging::{IsWindowVisible, ShowWindow, SW_HIDE, SW_SHOWNOACTIVATE};

    // SAFETY, for all three: plain calls that merely fail on a window that is gone.
    pub fn show(window: &WebviewWindow) {
        if let Ok(handle) = window.hwnd() {
            unsafe { ShowWindow(handle.0, SW_SHOWNOACTIVATE) };
        }
    }

    pub fn hide(window: &WebviewWindow) {
        if let Ok(handle) = window.hwnd() {
            unsafe { ShowWindow(handle.0, SW_HIDE) };
        }
    }

    pub fn is_shown(window: &WebviewWindow) -> bool {
        window.hwnd().is_ok_and(|handle| unsafe { IsWindowVisible(handle.0) } != 0)
    }
}

#[cfg(not(windows))]
mod screen {
    use tauri::WebviewWindow;

    pub fn show(window: &WebviewWindow) {
        let _ = window.show();
    }

    pub fn hide(window: &WebviewWindow) {
        let _ = window.hide();
    }

    pub fn is_shown(window: &WebviewWindow) -> bool {
        window.is_visible().unwrap_or(false)
    }
}
