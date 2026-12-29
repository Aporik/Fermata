//! The tray icon. Closing the window hides it and stops playback, and monitoring and saves keep
//! running at the tray's rates until the window opens again or the person quits from the tray. Quitting asks in
//! the window first while a recording, a save, or an import runs.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;

use fermata_core::monitor::Mode;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, Window, WindowEvent};

use crate::background::Background;
use crate::live::Recorder;
use crate::media::Opened;
use crate::quit::{Quit, Running};
use crate::youtube::download::Downloads;

const OPEN: &str = "open";
const DOWNLOADS: &str = "downloads";
const QUIT: &str = "quit";
/// The app's own window. Windows on the `youtube` profile close normally and never keep the app
/// running: quitting from the tray closes them with the app.
const MAIN: &str = "main";
/// The events the page hears when closing the window hides it and when it shows again. Minimizing
/// sends neither, and playback goes on there.
const HIDDEN: &str = "fermata-hidden";
const SHOWN: &str = "fermata-shown";

pub fn install(app: &AppHandle) -> tauri::Result<()> {
    let status = MenuItem::new(app, "Fermata", false, None::<&str>)?;
    let open = MenuItem::with_id(app, OPEN, "Fermata 열기", true, None::<&str>)?;
    let downloads = MenuItem::with_id(app, DOWNLOADS, "다운로드", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, QUIT, "종료", true, None::<&str>)?;
    let mut tray = TrayIconBuilder::new()
        .tooltip("Fermata")
        .menu(&Menu::with_items(
            app,
            &[
                &status,
                &PredefinedMenuItem::separator(app)?,
                &open,
                &downloads,
                &PredefinedMenuItem::separator(app)?,
                &quit,
            ],
        )?)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id().as_ref() {
            OPEN => show(app),
            DOWNLOADS => show_downloads(app),
            QUIT => request_quit(app),
            _ => {}
        })
        .on_tray_icon_event(move |tray, event| {
            // The pointer reaches the icon before it opens the menu, so the line is never old.
            if matches!(
                event,
                TrayIconEvent::Enter { .. } | TrayIconEvent::Click { .. }
            ) {
                let counts = running(tray.app_handle()).and_then(|running| running.counts());
                let _ = status.set_text(counts.as_deref().unwrap_or("Fermata"));
            }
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

/// What quitting now would stop.
fn running(app: &AppHandle) -> Option<Running> {
    let opened = app.try_state::<Opened>()?;
    let library = opened.as_ref().ok()?;
    let recorder = app.state::<Arc<Recorder>>();
    Running::now(library, &recorder, &app.state::<Arc<Downloads>>())
}

fn show_downloads(app: &AppHandle) {
    show(app);
    if let Some(window) = app.get_webview_window(MAIN) {
        let _ = window.eval("location.hash = '#downloads'");
    }
}

fn request_quit(app: &AppHandle) {
    let opened = app.try_state::<Opened>();
    let Some(Ok(library)) = opened.as_deref() else {
        app.exit(0);
        return;
    };
    let Some(running) = running(app) else {
        app.exit(0);
        return;
    };
    show(app);
    let (app, library) = (app.clone(), library.clone());
    // Off the main thread, which must not wait for a save to let go of the Archive.
    thread::spawn(move || {
        if !app.state::<Arc<Quit>>().ask(&library, running) {
            app.exit(0);
        }
    });
}

/// Whether the page was last told that nobody sees it.
static UNSEEN: AtomicBool = AtomicBool::new(false);

/// Marks the page while its window is minimized or in the tray, since the webview goes on as if it
/// showed. The page's styles then hide what would only cost there.
fn mark_unseen(app: &AppHandle, unseen: bool) {
    if UNSEEN.swap(unseen, Ordering::Relaxed) != unseen
        && let Some(window) = app.get_webview_window(MAIN)
    {
        let _ = window.eval(format!(
            "document.documentElement.toggleAttribute('data-unseen', {unseen})"
        ));
    }
}

/// Hides the main window instead of closing it.
pub fn on_window_event(window: &Window, event: &WindowEvent) {
    if window.label() != MAIN {
        return;
    }
    let app = window.app_handle();
    match event {
        WindowEvent::CloseRequested { api, .. } => {
            api.prevent_close();
            let _ = window.hide();
            mark_unseen(app, true);
            tell(app, HIDDEN);
            set_mode(app, Mode::Tray);
        }
        // Minimizing and restoring resize it.
        WindowEvent::Resized(_) => mark_unseen(app, window.is_minimized().unwrap_or(false)),
        _ => {}
    }
}

/// Whether the person asked for the window in this run.
static ASKED: AtomicBool = AtomicBool::new(false);

/// Leaves the window hidden at launch, unless a second launch asked for it meanwhile. One can come
/// before the window exists, while the first waits for WebView2.
pub fn start_hidden(app: &AppHandle) {
    if ASKED.load(Ordering::Relaxed) {
        show(app);
    } else {
        set_mode(app, Mode::Tray);
    }
}

/// Shows the window, such as when the person launches Fermata again while it runs in the tray.
pub fn show(app: &AppHandle) {
    ASKED.store(true, Ordering::Relaxed);
    if let Some(window) = app.get_webview_window(MAIN) {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
        mark_unseen(app, false);
        tell(app, SHOWN);
    }
    set_mode(app, Mode::Foreground);
}

fn tell(app: &AppHandle, event: &str) {
    if let Some(window) = app.get_webview_window(MAIN) {
        let _ = window.eval(format!("dispatchEvent(new Event('{event}'))"));
    }
}

/// Does nothing before setup manages [`Background`], which a second launch can come before.
fn set_mode(app: &AppHandle, mode: Mode) {
    if let Some(background) = app.try_state::<Arc<Background>>() {
        background.set_mode(mode);
    }
}
