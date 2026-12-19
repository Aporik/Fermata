//! Generate the on-demand search keys with the app's Rust and ICU versions.
use icu_normalizer::ComposingNormalizerBorrowed;
use rusqlite::{Connection, Result, functions::FunctionFlags};

fn key(text: &str) -> String {
    ComposingNormalizerBorrowed::new_nfkc()
        .normalize(text)
        .chars()
        .flat_map(char::to_lowercase)
        .map(|c| match c {
            '\u{3041}'..='\u{3096}' | '\u{309d}'..='\u{309e}' => {
                char::from_u32(u32::from(c) + 0x60).unwrap_or(c)
            }
            _ => c,
        })
        .filter(|c| c.is_alphanumeric())
        .collect()
}

/// Only a separate trailing performance label can make a Work-less recording redundant.
fn live_base(name: &str) -> Option<String> {
    let folded = ComposingNormalizerBorrowed::new_nfkc().normalize(name);
    let text = folded.trim();
    let (base, label) = if let Some(text) = text.strip_suffix(')') {
        text.rsplit_once('(')?
    } else if let Some(text) = text.strip_suffix(']') {
        text.rsplit_once('[')?
    } else {
        text.trim_end_matches(['-', '–', '—'])
            .rsplit_once(['-', '–', '—'])?
    };
    let label = label.trim().to_lowercase();
    let live = matches!(
        label.as_str(),
        "live" | "live ver." | "live ver" | "live version" | "ライブ" | "ライヴ"
    ) || label.starts_with("live at ")
        || label.starts_with("live in ")
        || label.starts_with("live from ");
    let base = key(base);
    (live && !base.is_empty()).then_some(base)
}

fn index(db: &Connection) -> Result<()> {
    let flags = FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC;
    db.create_scalar_function("song_key", 1, flags, |args| {
        Ok(key(args.get_raw(0).as_str()?))
    })?;
    db.create_scalar_function("live_base", 1, flags, |args| {
        Ok(live_base(args.get_raw(0).as_str()?))
    })?;
    db.execute_batch(include_str!("keys.sql"))
}

fn main() -> Result<()> {
    let db = Connection::open(std::env::args_os().nth(1).expect("song database path"))?;
    index(&db)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_use_scalar_lowercase_and_unicode_alphanumerics() {
        assert_eq!(key("Ａ！が-ｶﾞ 한 ΔΣ 🅰"), "aガガ한δσ🅰");
        assert_eq!(live_base("うた（Live at Home）"), Some("ウタ".into()));
        assert_eq!(live_base("ΔΣ (Live)"), Some(key("ΔΣ")));
        assert_eq!(live_base("Live and Learn"), None);
        assert_eq!(live_base("Title (Live Forever)"), None);
    }
}
