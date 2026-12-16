//! The tray icon. Closing the window hides it, and monitoring and saves keep running at the
//! tray's rates until the window opens again or the person quits from the tray.

use std::sync::Arc;

use fermata_core::monitor::Mode;
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, Window, WindowEvent};

use crate::background::Background;

const OPEN: &str = "open";
const QUIT: &str = "quit";
/// The app's own window. Windows on the `youtube` profile close normally and never keep the app
/// running: quitting from the tray closes them with the app.
const MAIN: &str = "main";

pub fn install(app: &AppHandle) -> tauri::Result<()> {
    let open = MenuItem::with_id(app, OPEN, "Fermata 열기", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, QUIT, "종료", true, None::<&str>)?;
    let mut tray = TrayIconBuilder::new()
        .tooltip("Fermata")
        .menu(&Menu::with_items(app, &[&open, &quit])?)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id().as_ref() {
            OPEN => show(app),
            QUIT => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                show(tray.app_handle());
            }
        });
    if let Some(icon) = app.default_window_icon() {
        tray = tray.icon(icon.clone());
    }
    tray.build(app)?;
    Ok(())
}

/// Hides the main window instead of closing it.
pub fn on_window_event(window: &Window, event: &WindowEvent) {
    if window.label() != MAIN {
        return;
    }
    if let WindowEvent::CloseRequested { api, .. } = event {
        api.prevent_close();
        let _ = window.hide();
        set_mode(window.app_handle(), Mode::Tray);
    }
}

/// Shows the window, such as when the person launches Fermata again while it runs in the tray.
pub fn show(app: &AppHandle) {
    if let Some(window) = app.get_webview_window(MAIN) {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
    set_mode(app, Mode::Foreground);
}

/// Does nothing before setup manages [`Background`], which a second launch can come before.
fn set_mode(app: &AppHandle, mode: Mode) {
    if let Some(background) = app.try_state::<Arc<Background>>() {
        background.set_mode(mode);
    }
}
