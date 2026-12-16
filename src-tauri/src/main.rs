#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod account;
mod channels;
mod ipc;
mod library;
mod media;
mod workspace;
mod youtube;

#[cfg(not(test))]
fn main() {
    use std::sync::Arc;
    use tauri::Manager;

    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .register_asynchronous_uri_scheme_protocol("thumb", channels::thumbnail::handle)
        .setup(|app| {
            let home = workspace::Home::new(&app.path().app_local_data_dir()?);
            account::start(app.handle(), home.account());
            let launcher = workspace::Launcher::start(app.handle(), home);
            app.manage(launcher);
            app.manage(Arc::new(channels::ChannelRuntime::default()));
            app.manage(Arc::new(youtube::download::Downloads::default()));
            #[cfg(debug_assertions)]
            if let Ok(spike) = std::env::var(account::spike::VARIABLE) {
                account::spike::open(app.handle(), &spike)?;
            }
            Ok(())
        })
        // Windows on the `youtube` profile would otherwise keep the app running.
        .on_window_event(|window, event| {
            if window.label() == "main" && matches!(event, tauri::WindowEvent::Destroyed) {
                window.app_handle().exit(0);
            }
        })
        .invoke_handler(ipc::builder().invoke_handler())
        .build(tauri::generate_context!())
        .expect("failed to build Fermata")
        .run(|app, event| {
            // Each save and import removes its own staged files, so only a crash leaves leftovers.
            if let tauri::RunEvent::Exit = event
                && let Some(Ok(library)) = app.try_state::<media::Opened>().as_deref()
            {
                library.jobs.stop();
            }
        });
}
