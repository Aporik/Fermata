#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod account;
mod asset;
mod background;
mod channels;
mod chat;
mod clips;
mod context_menu;
mod diagnostics;
mod dpapi;
mod embed_frame;
mod ipc;
mod language;
mod library;
mod live;
mod media;
mod memory;
mod music;
mod promotion;
mod quit;
mod recycle_bin;
mod rules;
mod screen_cover;
mod speech;
mod tools;
#[cfg(not(test))]
mod tray;
mod user;
mod window;
mod workspace;
mod youtube;

/// How long quitting waits for the work it stopped.
#[cfg(not(test))]
const EXIT_WAIT: std::time::Duration = std::time::Duration::from_secs(5);

#[cfg(not(test))]
fn main() {
    use std::sync::Arc;

    use fermata_core::diagnostics::{App, Event};
    use fermata_core::youtube::catalog::members::SignedIn;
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
        .plugin(context_menu::plugin())
        .plugin(embed_frame::plugin())
        .register_asynchronous_uri_scheme_protocol("thumb", channels::thumbnail::handle)
        .register_asynchronous_uri_scheme_protocol(media::stream::SCHEME, media::stream::handle)
        .setup(|app| {
            let home = workspace::Home::new(&app.path().app_local_data_dir()?);
            diagnostics::start(home.logs());
            music::start(home.music_folder());
            app.manage(Arc::new(speech::Speech::start(
                home.music_folder().with_file_name("speech"),
            )));
            let models = home.music_folder().with_file_name("models");
            let api = Arc::new(language::api::Api::load(home.api()));
            let choose =
                |purpose| language::choice::ModelChoice::start(&models, purpose, api.clone());
            let summary = Arc::new(choose(&language::catalog::SUMMARY));
            let translator = Arc::new(language::translator::Translator::new(choose(
                &language::catalog::TRANSLATION,
            )));
            app.manage(language::model_commands::Choices::new(
                summary.clone(),
                translator.clone(),
            ));
            app.manage(Arc::new(language::embedder::Embedder::new(&models)));
            app.manage(Arc::new(memory::indexer::MemoryIndexer::default()));
            app.manage(Arc::new(memory::rag::RagRuns::default()));
            app.manage(summary);
            app.manage(translator);
            let yt_dlp = tools::YtDlp::start(home.yt_dlp_folder(), &tools::bundled_folder());
            diagnostics::emit(Event::App(App::Start {
                version: app.package_info().version.to_string(),
                yt_dlp: yt_dlp.resolve().and_then(|used| yt_dlp.tag(&used)),
            }));
            app.manage(yt_dlp);
            let account = account::start(app.handle(), home.account());
            let signed_in = Arc::new(SignedIn::new(account.clone()));
            let background = Arc::new(background::Background::default());
            let (_, anonymous) = background.innertube();
            app.manage(background.clone());
            let recorder = Arc::new(live::Recorder::default());
            app.manage(recorder.clone());
            let supervisor = recorder.clone();
            app.manage(Arc::new(channels::ChannelRuntime::new(
                signed_in.clone(),
                Box::new(move || {
                    supervisor.wake();
                    background.wake();
                }),
            )));
            app.manage(signed_in.clone());
            app.manage(Arc::new(youtube::download::Downloads::new(
                recorder, account, signed_in, anonymous,
            )));
            app.manage(workspace::Launcher::new(home));
            app.manage(Arc::new(quit::Quit::default()));
            app.manage(library::turns::Searches::default());
            tray::install(app.handle())?;
            workspace::Launcher::start(app.handle())?;
            Ok(())
        })
        .on_window_event(tray::on_window_event)
        .invoke_handler(ipc::builder().invoke_handler())
        .build(tauri::generate_context!())
        .expect("failed to build Fermata")
        .run(|app, event| {
            if !matches!(event, tauri::RunEvent::Exit) {
                return;
            }
            app.state::<workspace::Launcher>().quit();
            // A launch from now on starts a run of its own, which waits for this one to let go of
            // the Archive, instead of showing a window that closes.
            #[cfg(not(debug_assertions))]
            tauri_plugin_single_instance::destroy(app);
            if let Some(Ok(library)) = app.try_state::<media::Opened>().as_deref() {
                let library = library.clone();
                let background = app.state::<Arc<background::Background>>().inner().clone();
                let recorder = app.state::<Arc<live::Recorder>>().inner().clone();
                let embedder = app.state::<Arc<language::embedder::Embedder>>();
                let embedder = embedder.inner().clone();
                // Each recording keeps its parts and its job for the next launch.
                recorder.stop();
                // A save that quitting cancels stays queued for the next launch.
                background.stop();
                // Fetched captions stay. The next run continues after them.
                app.state::<Arc<memory::indexer::MemoryIndexer>>().stop();
                app.state::<Arc<memory::rag::RagRuns>>().stop();
                library.jobs.stop();
                // Waiting lets each save and import remove its own staged files. The next launch
                // recovers from what takes longer as from a crash.
                let ended = quit::within(EXIT_WAIT, move || {
                    recorder.join();
                    // An indexing run that waits for it ends at once.
                    embedder.stop();
                    library.jobs.join();
                    background.join();
                });
                if !ended {
                    eprintln!("quit: some work did not stop within {EXIT_WAIT:?}");
                }
            }
            diagnostics::emit(Event::App(App::Quit));
            diagnostics::flush();
        });
}
