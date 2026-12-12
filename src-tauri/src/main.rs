#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod ipc;

fn main() {
    tauri::Builder::default()
        .invoke_handler(ipc::builder().invoke_handler())
        .run(tauri::generate_context!())
        .expect("failed to run Fermata");
}
