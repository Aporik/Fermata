//! Who a video was made with, from the `info.json` saved with it.

use std::fs;
use std::io;
use std::path::Path;

use serde::Deserialize;

use crate::archive::{AttachmentKind, Channel, Item, SourceId};

/// The names of the channels that YouTube lists on a collaboration, in its order, without `owner`,
/// which holds the item. Empty when the newest `info.json` of the item in `folder` lists none, is
/// damaged, or was never saved.
pub fn collaborators(folder: &Path, item: &Item, owner: &Channel) -> io::Result<Vec<String>> {
    let info = (item.attachments().iter().rev())
        .find(|attachment| attachment.kind == AttachmentKind::Info);
    let Some(info) = info else {
        return Ok(Vec::new());
    };
    Ok(parse(&fs::read(folder.join(&info.file))?, owner))
}

/// yt-dlp lists the uploader among the `creators` of a collaboration, by its name in `channel`.
/// Without it they are something else, such as the credits of a song. The person may have renamed
/// the uploader, or imported the video under another channel.
fn parse(info: &[u8], owner: &Channel) -> Vec<String> {
    #[derive(Deserialize)]
    struct Json {
        channel: Option<String>,
        channel_id: Option<String>,
        creators: Option<Vec<String>>,
    }
    let Ok(Json {
        channel: Some(channel),
        channel_id,
        creators: Some(mut creators),
    }) = serde_json::from_slice(info)
    else {
        return Vec::new();
    };
    if creators.len() < 2 || !creators.contains(&channel) {
        return Vec::new();
    }
    let uploaded = channel_id.is_some_and(|id| owner.sources().contains(&SourceId::youtube(id)));
    let own = if uploaded { &channel } else { &owner.name };
    if let Some(own) = creators.iter().position(|name| name == own) {
        creators.remove(own);
    }
    creators
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_list_with_the_uploader_names_collaborators() {
        let owner = Channel::new("Aoi", Vec::new());
        for (info, names) in [
            (
                r#"{"channel":"Aoi","creators":["Aoi","Beni","Aoi"]}"#,
                &["Beni", "Aoi"][..],
            ),
            (r#"{"channel":"Aoi","creators":["Beni","Aoi"]}"#, &["Beni"]),
            (r#"{"channel":"Aoi","creators":["Aoi"]}"#, &[]),
            (r#"{"channel":"Aoi","creators":["Beni","Chika"]}"#, &[]),
            (r#"{"channel":"Aoi","creators":null}"#, &[]),
            (r#"{"creators":["Aoi","Beni"]}"#, &[]),
            ("not json", &[]),
        ] {
            assert_eq!(parse(info.as_bytes(), &owner), names, "{info}");
        }
    }

    #[test]
    fn the_channel_that_holds_the_item_is_left_out() {
        let info = br#"{"channel":"Aoi","channel_id":"UC-aoi","creators":["Aoi","Beni","Chika"]}"#;
        let uploader = Channel::new("Renamed", vec![SourceId::youtube("UC-aoi")]);
        assert_eq!(parse(info, &uploader), ["Beni", "Chika"]);
        let guest = Channel::new("Beni", vec![SourceId::youtube("UC-beni")]);
        assert_eq!(parse(info, &guest), ["Aoi", "Chika"]);
        let own = Channel::new("Collected", Vec::new());
        assert_eq!(parse(info, &own), ["Aoi", "Beni", "Chika"]);
    }
}
