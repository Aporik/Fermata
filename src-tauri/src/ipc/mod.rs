mod channel;

use tauri_specta::{Builder, ErrorHandlingMode, collect_commands};

use crate::media;

pub fn builder() -> Builder<tauri::Wry> {
    Builder::new()
        .commands(collect_commands![
            channel::sample_channel,
            media::import_library,
            media::pick_import_sources,
            media::plan_import,
            media::move_import_entries,
            media::set_import_excluded,
            media::start_import,
            media::cancel_import,
            media::open_item,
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
