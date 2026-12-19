use super::*;

#[test]
fn keys_use_scalar_lowercase_and_unicode_alphanumerics() {
    assert_eq!(key("Ａ！が-ｶﾞ 한 ΔΣ 🅰"), "aガガ한δσ🅰");
    assert_eq!(live_base("うた（Live at Home）"), Some("ウタ".into()));
    assert_eq!(live_base("ΔΣ (Live)"), Some(key("ΔΣ")));
    assert_eq!(live_base("Live and Learn"), None);
    assert_eq!(live_base("Title (Live Forever)"), None);
}

#[test]
fn only_known_trailing_labels_strip() {
    assert_eq!(strip_labels("Song (Piano ver.)"), "Song");
    assert_eq!(strip_labels("Song -TV size-"), "Song");
    assert_eq!(strip_labels("Song 〜アコースティックVer.〜"), "Song");
    assert_eq!(strip_labels("Song - Remastered [Live]"), "Song");
    assert_eq!(strip_labels("Song (Romaji)"), "Song (Romaji)");
    assert_eq!(strip_labels("Song - Artist"), "Song - Artist");
    assert_eq!(strip_labels("(Live)"), "(Live)");
}

#[test]
fn artist_pieces_split_credits_but_keep_plus() {
    assert_eq!(
        artist_pieces("Alpha feat. Beta & Gamma (CV: Delta)"),
        vec!["alpha", "beta", "gamma", "delta"]
    );
    assert_eq!(artist_pieces("livetune+"), Vec::<String>::new());
    assert_eq!(artist_pieces("A × Bee"), vec!["bee"]);
    assert_eq!(artist_pieces("Withered Fromage"), Vec::<String>::new());
}

#[test]
fn cover_labels_strip_whole() {
    assert_eq!(strip_labels("Sora (Cover)"), "Sora");
    assert_eq!(strip_labels("Sora (Self Cover ver.)"), "Sora");
    assert_eq!(artist_pieces("Alpha（ＣＶ：Beta）"), vec!["alpha", "beta"]);
}
