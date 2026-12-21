//! How summaries and translation look for the host's name where the talk opens.

/// How an introduction ends.
pub(crate) const COPULAS: [&str; 6] = [
    "と申します",
    "といいます",
    "でございます",
    "でした",
    "です",
    "だよ",
];

/// Words of channel names that are no one's name.
pub(crate) const ORDINARY: [&str; 20] = [
    "ちゃん",
    "ちゃんねる",
    "チャンネル",
    "ライブ",
    "ラジオ",
    "ゲーム",
    "ゲームズ",
    "ゲーミング",
    "ミュージック",
    "スタジオ",
    "カフェ",
    "アニメ",
    "部屋",
    "配信",
    "音楽",
    "実況",
    "公式",
    "日記",
    "日常",
    "料理",
];
