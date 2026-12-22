//! Which of a channel's tabs an item belongs to. It also names the folder that the item's first
//! save goes to, so both agree.

use super::record::{AttachmentKind, Channel, Item, Tab};

impl Tab {
    /// The tab that an info.json names. Files of older yt-dlp versions have no `media_type`.
    /// Where one has it, it decides, since a Premiere on air is `is_live` too.
    pub fn said(info: &[u8]) -> Option<Self> {
        let info: serde_json::Value = serde_json::from_slice(info).ok()?;
        let text = |key| info.get(key).and_then(serde_json::Value::as_str);
        let short = ["webpage_url", "original_url"]
            .into_iter()
            .filter_map(text)
            .any(|url| url.contains("youtube.com/shorts/"));
        match (text("media_type"), text("live_status")) {
            (Some("livestream"), _) => Some(Self::Live),
            (Some("short"), _) => Some(Self::Shorts),
            (Some("video"), _) if !short => Some(Self::Videos),
            (None, Some("is_live" | "was_live" | "post_live")) => Some(Self::Live),
            _ if short => Some(Self::Shorts),
            _ => None,
        }
    }

    /// `listed` is the channel tab that lists the item, `airing` whether a listing showed it on
    /// air or upcoming, and `said` what its info.json says, or else a feed or the members listing.
    ///
    /// A Premiere is a video, as in OshiArchive. It airs and has chat, and a Live tab can list
    /// it meanwhile, so what a Videos tab or its info.json says outranks those.
    pub fn of(item: &Item, listed: Option<Self>, airing: bool, said: Option<Self>) -> Self {
        let chat = || {
            (item.attachments().iter())
                .any(|attachment| attachment.kind == AttachmentKind::LiveChat)
        };
        match (listed, said) {
            _ if item.live.is_some() => Self::Live,
            (Some(tab @ (Self::Videos | Self::Shorts)), _) => tab,
            (_, Some(Self::Videos)) => Self::Videos,
            (Some(Self::Live), _) => Self::Live,
            _ if airing || chat() => Self::Live,
            (None, Some(tab)) => tab,
            (None, None) if item.started().is_some() => Self::Live,
            (None, None) => Self::Videos,
        }
    }

    /// The tab of `item` as its first save places it.
    pub fn of_saved(item: &Item, channel: &Channel, said: Option<Self>) -> Self {
        // A video in several tabs belongs to Live before Shorts before Videos.
        let listed = item.source().and_then(|video| {
            (channel.orders().iter())
                .filter(|order| order.videos.contains(&video.id))
                .map(|order| order.tab)
                .max()
        });
        Self::of(item, listed, false, said)
    }

    /// The folder in a channel's folder.
    pub fn folder(self) -> &'static str {
        match self {
            Self::Videos => "videos",
            Self::Live => "lives",
            Self::Shorts => "shorts",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn info_tells_a_broadcast_a_short_and_a_premiere() {
        for (info, tab) in [
            (r#"{"live_status":"was_live"}"#, Some(Tab::Live)),
            (
                r#"{"live_status":"not_live","media_type":"livestream"}"#,
                Some(Tab::Live),
            ),
            (
                r#"{"live_status":"is_live","media_type":"video"}"#,
                Some(Tab::Videos),
            ),
            (r#"{"media_type":"short"}"#, Some(Tab::Shorts)),
            (
                r#"{"webpage_url":"https://www.youtube.com/shorts/aaaaaaaaaaa"}"#,
                Some(Tab::Shorts),
            ),
            (r#"{"media_type":"video"}"#, Some(Tab::Videos)),
            (
                r#"{"webpage_url":"https://www.youtube.com/watch?v=aaaaaaaaaaa"}"#,
                None,
            ),
            ("not json", None),
        ] {
            assert_eq!(Tab::said(info.as_bytes()), tab, "{info}");
        }
    }

    #[test]
    fn a_premiere_is_a_video_while_it_airs_and_with_its_chat() {
        let mut premiere = Item::new("", None);
        premiere.keep_started("2026-01-01T00:00:00Z".parse().unwrap());
        let (videos, live) = (Some(Tab::Videos), Some(Tab::Live));
        assert_eq!(Tab::of(&premiere, videos, true, None), Tab::Videos);
        assert_eq!(Tab::of(&premiere, live, true, videos), Tab::Videos);
        assert_eq!(Tab::of(&premiere, None, true, videos), Tab::Videos);
        assert_eq!(Tab::of(&premiere, live, false, None), Tab::Live);
        assert_eq!(Tab::of(&premiere, None, true, None), Tab::Live);
    }
}
