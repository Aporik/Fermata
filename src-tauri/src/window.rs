//! What the page's own title bar does. The page gets no window permissions of its own.

use tauri::{Error, Window};
use windows::Win32::Foundation::{HWND, LPARAM, POINT, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture;
use windows::Win32::UI::WindowsAndMessaging::{
    GetCursorPos, HTCAPTION, PostMessageW, WM_NCLBUTTONDOWN,
};

fn failed(error: Error) -> String {
    error.to_string()
}

#[tauri::command]
#[specta::specta]
pub fn minimize_window(window: Window) -> Result<(), String> {
    window.minimize().map_err(failed)
}

#[tauri::command]
#[specta::specta]
pub fn toggle_maximize_window(window: Window) -> Result<(), String> {
    if window.is_maximized().map_err(failed)? {
        window.unmaximize().map_err(failed)
    } else {
        window.maximize().map_err(failed)
    }
}

/// Asks the window to close, which hides the app's own one to the tray.
#[tauri::command]
#[specta::specta]
pub fn close_window(window: Window) -> Result<(), String> {
    window.close().map_err(failed)
}

/// Moves the window with the pointer until its button goes up.
#[tauri::command]
#[specta::specta]
pub fn drag_window(window: Window) -> Result<(), String> {
    let handle = window.hwnd().map_err(failed)?.0 as isize;
    // Not `start_dragging`: a press that ends before tao handles it, as a tap does, leaves tao
    // waiting for the end of a move, and it drags no more until the app restarts.
    window
        .run_on_main_thread(move || start_move(HWND(handle as *mut _)))
        .map_err(failed)
}

/// Hands the press that the page got to the window's caption, which Windows moves it by.
fn start_move(window: HWND) {
    let mut at = POINT::default();
    // SAFETY: These take the app's own window and a point of this function. A window that closed
    // meanwhile fails the call.
    unsafe {
        let _ = GetCursorPos(&raw mut at);
        // The page's child window holds the pointer. Only the main thread can release it.
        let _ = ReleaseCapture();
        let place = LPARAM((at.y as isize) << 16 | (at.x as isize & 0xffff));
        let _ = PostMessageW(
            Some(window),
            WM_NCLBUTTONDOWN,
            WPARAM(HTCAPTION as usize),
            place,
        );
    }
}

#[tauri::command]
#[specta::specta]
pub fn window_maximized(window: Window) -> Result<bool, String> {
    window.is_maximized().map_err(failed)
}
