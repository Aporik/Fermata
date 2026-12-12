use serde::{Deserialize, Serialize};
use specta::Type;

#[derive(Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ChannelDetails {
    name: String,
    items: Vec<ChannelItem>,
}

#[derive(Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ChannelItem {
    id: String,
    title: String,
    /// Calendar date as `YYYY-MM-DD`.
    published_on: String,
    duration_seconds: u32,
}

/// The sample channel the UI preview also shows.
#[tauri::command]
#[specta::specta]
pub fn sample_channel() -> ChannelDetails {
    serde_json::from_str(include_str!("../../../src/fixtures/channel.json"))
        .expect("the bundled sample channel should match the IPC types")
}

#[cfg(test)]
mod tests {
    use super::sample_channel;

    #[test]
    fn sample_channel_keeps_its_items() {
        let channel = sample_channel();
        assert_eq!(channel.name, "느린오후 녹음실");
        assert_eq!(channel.items.len(), 2);
        assert_eq!(channel.items[0].published_on, "2026-05-17");
    }
}
