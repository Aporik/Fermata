mod channel;

use tauri_specta::{Builder, ErrorHandlingMode, collect_commands};

use crate::{
    account, background, channels, chat, clips, diagnostics, language, library, live, media, music,
    promotion, quit, rules, screen_cover, speech, tools, user, window, workspace, youtube,
};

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
            media::stream::playable_item,
            media::playback::save_position,
            media::playback::version_gain,
            media::screenshots::save_screenshot,
            media::screenshots::reveal_screenshot,
            media::screenshots::delete_screenshots,
            chat::open_item_chat,
            chat::item_chat_window,
            chat::item_chat_lines,
            chat::item_chat_activity,
            chat::pictures::chat_pictures,
            chat::pictures::subscribe_chat_pictures,
            chat::live::live_chat_last,
            chat::live::live_chat_after,
            chat::online::open_online_chat,
            chat::online::close_online_chat,
            chat::online::online_chat_window,
            chat::online::online_chat_lines,
            chat::online::online_live_chat_last,
            chat::online::online_live_chat_after,
            library::search_library,
            library::search_transcripts,
            library::library_items,
            library::library_on_air,
            library::earlier_item_details,
            library::item_collaborators,
            library::item_results,
            library::youtube_item,
            library::library_tags,
            library::list_playlists,
            library::get_playlist,
            library::reveal_item,
            user::item_user_work,
            user::set_item_notes,
            user::set_item_tag,
            user::save_item_clip,
            user::delete_item_clip,
            user::hidden::hidden_items,
            user::hidden::hide_items,
            user::records::my_records,
            clips::place_clip,
            language::commands::item_summary,
            language::commands::summarize,
            language::commands::summary_jobs,
            language::commands::cancel_summary,
            language::commands::dismiss_summaries,
            language::commands::automatic_summary,
            language::commands::set_automatic_summary,
            language::model_commands::language_models,
            language::model_commands::choose_language_model,
            language::model_commands::choose_language_api,
            language::model_commands::connect_language_api,
            language::model_commands::stop_api_check,
            language::model_commands::forget_api,
            language::translator::commands::subscribe_translation,
            language::translator::commands::translated_captions,
            language::translator::commands::translated_chat,
            language::translator::commands::translated_live_chat,
            language::translator::commands::want_captions,
            language::translator::commands::want_chat,
            language::translator::commands::prepare_translation,
            language::translator::commands::retry_translation,
            language::translator::commands::watch_modes,
            language::translator::commands::set_caption_mode,
            language::translator::commands::set_chat_mode,
            speech::commands::transcribe,
            speech::commands::transcript_jobs,
            speech::commands::cancel_transcript,
            speech::commands::dismiss_transcripts,
            speech::commands::automatic_transcription,
            speech::commands::set_automatic_transcription,
            speech::transcript::item_transcript,
            speech::transcript::original_captions,
            speech::transcript::edit_transcript,
            music::detection::analyze_singing,
            music::detection::singing_jobs,
            music::detection::cancel_singing,
            music::detection::dismiss_singing,
            music::detection::singing_inputs,
            music::detection::automatic_detection,
            music::detection::set_automatic_detection,
            music::setlists::item_setlist,
            music::setlists::edit_setlist,
            music::setlists::refresh_setlist,
            music::setlists::setlist_check,
            music::setlists::suggest_songs,
            music::setlists::create_song,
            music::setlists::search_song_lines,
            music::songs::song_page,
            music::songs::channel_song_stats,
            clips::pick_export_folder,
            clips::export_clip,
            clips::cancel_export,
            user::list_collections,
            user::create_collection,
            user::update_collection,
            user::delete_collection,
            channels::list_channels,
            channels::get_channel,
            channels::home,
            channels::home_list,
            channels::posts::channel_posts,
            channels::posts::open_post_image,
            channels::posts::open_link,
            channels::find_youtube_channels,
            channels::register_channel,
            channels::remove_channel,
            channels::rename_channel,
            channels::link_channel_source,
            channels::refresh_channel,
            channels::refresh_status,
            background::set_automation,
            channels::subscribe_channel_events,
            workspace::archive_status,
            workspace::archive_connection,
            workspace::relocate_archive,
            workspace::pick_archive_folder,
            workspace::choose_archive,
            workspace::reopen_archive,
            workspace::clear_staging,
            youtube::download::save_item,
            youtube::download::save_chat,
            youtube::download::cancel_save,
            youtube::download::cancel_chat,
            youtube::download::running_saves,
            youtube::download::running_promotions,
            youtube::download::subscribe_promotion_events,
            youtube::download::subscribe_download_events,
            live::live_recordings,
            live::subscribe_live_events,
            promotion::list_trash,
            promotion::delete_media,
            promotion::restore_version,
            promotion::delete_trash,
            rules::download_plans,
            rules::channel_playlists,
            rules::set_rules,
            rules::preview_condition,
            rules::start_batches,
            rules::stop_batch,
            rules::remove_batch,
            tools::yt_dlp_status,
            tools::check_yt_dlp,
            tools::set_yt_dlp_channel,
            tools::roll_back_yt_dlp,
            tools::open_yt_dlp_release,
            tools::subscribe_yt_dlp_events,
            diagnostics::open_log_folder,
            window::minimize_window,
            window::toggle_maximize_window,
            window::close_window,
            window::drag_window,
            window::window_maximized,
            screen_cover::cover_screen,
            quit::subscribe_quit_requests,
            quit::quit_app,
            account::account_status,
            account::subscribe_account_events,
            account::sign_in,
            account::import_cookie_file,
            account::sign_out,
            account::check_account,
            account::list_youtube_channels,
            account::choose_youtube_channel,
            account::player::open_youtube_player,
            account::player::control_youtube_player,
            account::player::close_youtube_player,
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
