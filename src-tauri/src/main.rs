#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod ipc;
mod media;

#[cfg(not(test))]
fn main() {
    use std::sync::Arc;
    use tauri::Manager;

    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let app_data = app.path().app_local_data_dir()?;
            let opened: media::Opened = media::Library::open(&app_data).map(Arc::new);
            app.manage(opened);
            Ok(())
        })
        .invoke_handler(ipc::builder().invoke_handler())
        .run(tauri::generate_context!())
        .expect("failed to run Fermata");
}
