//! A black window that fades over the monitor while the app's own window goes to fullscreen or
//! back, so no size in between shows.

use std::sync::mpsc;
use std::time::{Duration, Instant};

use tauri::Window;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::Graphics::Gdi::{
    BLACK_BRUSH, GetMonitorInfoW, GetStockObject, HBRUSH, MONITOR_DEFAULTTONEAREST, MONITORINFO,
    MonitorFromWindow,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetWindowRect, LWA_ALPHA,
    MSG, PM_REMOVE, PeekMessageW, RegisterClassExW, SPI_GETCLIENTAREAANIMATION, SW_SHOWNOACTIVATE,
    SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SetLayeredWindowAttributes, ShowWindow,
    SystemParametersInfoW, WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};
use windows::core::w;

const FADE: Duration = Duration::from_millis(100);
/// How long the page gets to draw the window's last size.
const HOLD: Duration = Duration::from_millis(60);
/// How long the window gets to change, which it never does when the page is refused.
const LIMIT: Duration = Duration::from_millis(500);

/// Returns once the monitor is black. The cover then leaves by itself after the window changed.
/// Without Windows' animation effects it returns at once.
#[tauri::command]
#[specta::specta]
pub async fn cover_screen(window: Window) -> Result<(), String> {
    let handle = window.hwnd().map_err(|error| error.to_string())?.0 as isize;
    if !animates() {
        return Ok(());
    }
    let (covered, wait) = mpsc::channel();
    std::thread::spawn(move || cover(HWND(handle as *mut _), &covered));
    // The cover's thread drops its end when it fails, and the change goes on in plain sight.
    let _ = tauri::async_runtime::spawn_blocking(move || wait.recv_timeout(LIMIT)).await;
    Ok(())
}

/// Windows' own setting for animation effects.
fn animates() -> bool {
    let mut on = windows::core::BOOL(1);
    // SAFETY: This action writes one BOOL.
    let read = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some((&raw mut on).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    read.is_err() || on.as_bool()
}

fn cover(app: HWND, covered: &mpsc::Sender<()>) {
    let Some(cover) = create(app) else { return };
    fade(cover, |shown| shown);
    let mut place = place_of(app);
    let _ = covered.send(());
    let mut until = Instant::now() + LIMIT;
    while Instant::now() < until {
        let now = place_of(app);
        if now != place {
            place = now;
            until = Instant::now() + HOLD;
        }
        next_frame();
    }
    fade(cover, |shown| 1.0 - shown);
    // SAFETY: This thread created the window.
    let _ = unsafe { DestroyWindow(cover) };
}

fn place_of(window: HWND) -> RECT {
    let mut place = RECT::default();
    // SAFETY: This writes one RECT. A window that closed meanwhile fails the call.
    let _ = unsafe { GetWindowRect(window, &raw mut place) };
    place
}

/// A clear window over the app's monitor that takes neither focus nor clicks.
fn create(app: HWND) -> Option<HWND> {
    let mut monitor = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: The structures live through the calls, and the class name is static. Registering the
    // class again fails and leaves the first one.
    unsafe {
        GetMonitorInfoW(
            MonitorFromWindow(app, MONITOR_DEFAULTTONEAREST),
            &raw mut monitor,
        )
        .ok()
        .ok()?;
        let area = monitor.rcMonitor;
        let instance = GetModuleHandleW(None).ok()?.into();
        let name = w!("FermataScreenCover");
        RegisterClassExW(&WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(handle_message),
            hInstance: instance,
            hbrBackground: HBRUSH(GetStockObject(BLACK_BRUSH).0),
            lpszClassName: name,
            ..Default::default()
        });
        let cover = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE,
            name,
            None,
            WS_POPUP,
            area.left,
            area.top,
            area.right - area.left,
            area.bottom - area.top,
            None,
            None,
            Some(instance),
            None,
        )
        .ok()?;
        let _ = SetLayeredWindowAttributes(cover, COLORREF(0), 0, LWA_ALPHA);
        let _ = ShowWindow(cover, SW_SHOWNOACTIVATE);
        Some(cover)
    }
}

extern "system" fn handle_message(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // SAFETY: Windows calls this with a message of its own.
    unsafe { DefWindowProcW(window, message, wparam, lparam) }
}

/// Runs `alpha` over how far the fade is, from 0 to 1.
fn fade(cover: HWND, alpha: impl Fn(f32) -> f32) {
    let start = Instant::now();
    loop {
        let done = (start.elapsed().as_secs_f32() / FADE.as_secs_f32()).min(1.0);
        let level = (alpha(done) * 255.0).round() as u8;
        // SAFETY: This thread created the window.
        let _ = unsafe { SetLayeredWindowAttributes(cover, COLORREF(0), level, LWA_ALPHA) };
        next_frame();
        if done >= 1.0 {
            return;
        }
    }
}

/// Answers what other programs sent the cover, and waits for the next frame.
fn next_frame() {
    let mut message = MSG::default();
    // SAFETY: The message is this function's own.
    unsafe {
        while PeekMessageW(&raw mut message, None, 0, 0, PM_REMOVE).as_bool() {
            DispatchMessageW(&raw const message);
        }
        let _ = DwmFlush();
    }
}
