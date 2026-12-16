#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod account;
mod background;
mod channels;
mod ipc;
mod library;
mod media;
mod rules;
mod tools;
#[cfg(not(test))]
mod tray;
mod workspace;
mod youtube;

#[cfg(not(test))]
fn main() {
    use std::sync::Arc;
    use tauri::Manager;

    let builder = tauri::Builder::default();
    // Every checkout shares the identifier, and development runs several checkouts at once.
    #[cfg(not(debug_assertions))]
    let builder = builder.plugin(tauri_plugin_single_instance::init(|app, _, _| {
        tray::show(app)
    }));
    builder
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_notification::init())
        .register_asynchronous_uri_scheme_protocol("thumb", channels::thumbnail::handle)
        .setup(|app| {
            app.manage(Arc::new(background::Background::default()));
            app.manage(Arc::new(channels::ChannelRuntime::default()));
            app.manage(Arc::new(youtube::download::Downloads::default()));
            let home = workspace::Home::new(&app.path().app_local_data_dir()?);
            app.manage(tools::YtDlp::start(
                home.yt_dlp_folder(),
                &tools::bundled_folder(),
            ));
            account::start(app.handle(), home.account());
            let launcher = workspace::Launcher::start(app.handle(), home);
            app.manage(launcher);
            tray::install(app.handle())?;
            #[cfg(debug_assertions)]
            if let Ok(spike) = std::env::var(account::spike::VARIABLE) {
                account::spike::open(app.handle(), &spike)?;
            }
            Ok(())
        })
        .on_window_event(tray::on_window_event)
        .invoke_handler(ipc::builder().invoke_handler())
        .build(tauri::generate_context!())
        .expect("failed to build Fermata")
        .run(|app, event| {
            // Each save and import removes its own staged files, so only a crash leaves leftovers.
            if let tauri::RunEvent::Exit = event
                && let Some(Ok(library)) = app.try_state::<media::Opened>().as_deref()
            {
                // A save that quitting cancels stays queued for the next launch.
                let background = app.state::<Arc<background::Background>>();
                background.stop();
                library.jobs.stop();
                background.join();
            }
        });
}
