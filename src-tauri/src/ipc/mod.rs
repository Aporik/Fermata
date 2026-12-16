mod channel;

use tauri_specta::{Builder, ErrorHandlingMode, collect_commands};

use crate::{account, channels, library, media, workspace, youtube};

pub fn builder() -> Builder<tauri::Wry> {
    Builder::new()
        .commands(collect_commands![
            channel::sample_channel,
            media::import_library,
            media::pick_import_sources,
            media::plan_import,
            media::start_import,
            media::cancel_import,
            media::open_item,
            library::search_library,
            library::reveal_item,
            channels::list_channels,
            channels::get_channel,
            channels::lookup_youtube_channel,
            channels::register_channel,
            channels::rename_channel,
            channels::link_channel_source,
            channels::refresh_channel,
            channels::refresh_subscribed,
            channels::set_refresh_paused,
            channels::refresh_status,
            channels::subscribe_channel_events,
            workspace::archive_status,
            workspace::pick_archive_folder,
            workspace::choose_archive,
            workspace::clear_staging,
            youtube::download::save_item,
            youtube::download::cancel_save,
            youtube::download::running_saves,
            youtube::download::subscribe_download_events,
            account::account_status,
            account::subscribe_account_events,
            account::sign_in,
            account::import_cookie_file,
            account::sign_out,
            account::check_account,
            account::list_youtube_channels,
            account::choose_youtube_channel,
        ])
        .error_handling(ErrorHandlingMode::Throw)
}

#[cfg(test)]
mod tests {
    use std::{env, fs, path::Path};

    use specta_typescript::Typescript;

    const BINDINGS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../src/desktop/bindings.ts");

    fn export(path: impl AsRef<Path>) {
        super::builder()
            .export(Typescript::default(), path)
            .expect("bindings should export");
    }

    #[test]
    fn committed_bindings_match_the_commands() {
        let path = env::temp_dir().join(format!("fermata-bindings-{}.ts", std::process::id()));
        export(&path);
        let generated = fs::read_to_string(&path).unwrap();
        fs::remove_file(&path).unwrap();
        assert!(
            generated == fs::read_to_string(BINDINGS).unwrap_or_default(),
            "src/desktop/bindings.ts is stale. Run `mise run bindings`"
        );
    }

    #[test]
    #[ignore = "writes src/desktop/bindings.ts for `mise run bindings`"]
    fn regenerate_bindings() {
        export(BINDINGS);
    }
}
