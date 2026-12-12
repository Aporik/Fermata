#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod ipc;

#[cfg(not(test))]
fn main() {
    tauri::Builder::default()
        .invoke_handler(ipc::builder().invoke_handler())
        .run(tauri::generate_context!())
        .expect("failed to run Fermata");
}
