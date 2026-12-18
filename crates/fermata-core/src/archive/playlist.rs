use std::collections::BTreeSet;

use jiff::Timestamp;
use serde::{Deserialize, Serialize};

use super::record::{Format, PlaylistId, Record, RecordError, SourceId};

/// Contents of `playlist.json`: the current order and the entries that left it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Playlist {
    format: Format,
    id: PlaylistId,
    source: SourceId,
    pub name: String,
    /// The channel ID of the publisher.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub publisher: Option<String>,
    /// When the last complete read finished. Absent until one does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    observed: Option<Timestamp>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    entries: Vec<Entry>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    removed: Vec<Removed>,
}

impl Playlist {
    pub fn new(source: SourceId, name: impl Into<String>) -> Self {
        Self {
            format: Format,
            id: PlaylistId::generate(),
            source,
            name: name.into(),
            publisher: None,
            observed: None,
            entries: Vec::new(),
            removed: Vec::new(),
        }
    }

    pub fn id(&self) -> PlaylistId {
        self.id
    }

    pub fn source(&self) -> &SourceId {
        &self.source
    }

    pub fn observed(&self) -> Option<Timestamp> {
        self.observed
    }

    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    pub fn removed(&self) -> &[Removed] {
        &self.removed
    }

    /// Takes the order of a complete read that finished at `observed`. An entry the read lacks
    /// moves to `removed`, last seen at the previous complete read, and one it lists leaves
    /// `removed`.
    pub fn complete_read(&mut self, entries: Vec<Entry>, observed: Timestamp) {
        let seen = self.observed.unwrap_or(observed);
        let listed = |entry: &str| entries.iter().any(|listed| listed.entry == entry);
        self.removed.retain(|removed| !listed(&removed.entry));
        for old in std::mem::take(&mut self.entries) {
            if !listed(&old.entry) {
                self.removed.push(Removed {
                    entry: old.entry,
                    video: old.video,
                    title: old.title,
                    uploader: old.uploader,
                    seen,
                });
            }
        }
        self.entries = entries;
        self.observed = Some(observed);
    }
}

/// A place in the order. `entry` is YouTube's `setVideoId`, so one video can appear twice.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    pub entry: String,
    pub video: String,
    /// The title last seen, kept while the video is private or deleted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uploader: Option<String>,
    pub availability: Availability,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Availability {
    Available,
    Private,
    Deleted,
    /// Members-only, region-blocked, or otherwise not playable for the reader.
    Unavailable,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Removed {
    pub entry: String,
    pub video: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uploader: Option<String>,
    /// The last complete read that listed the entry.
    pub seen: Timestamp,
}

impl Record for Playlist {
    type Id = PlaylistId;
    const FILE: &str = "playlist.json";

    fn id(&self) -> PlaylistId {
        self.id
    }

    fn validate(&self) -> Result<(), RecordError> {
        let mut entries = BTreeSet::new();
        let read = match self.observed {
            Some(observed) => self.removed.iter().all(|removed| removed.seen <= observed),
            None => self.entries.is_empty() && self.removed.is_empty(),
        };
        let valid = read
            && !self.source.id.is_empty()
            && (self.entries.iter().map(|e| (&e.entry, &e.video)))
                .chain(self.removed.iter().map(|r| (&r.entry, &r.video)))
                .all(|(entry, video)| {
                    !entry.is_empty() && !video.is_empty() && entries.insert(entry)
                });
        if valid {
            Ok(())
        } else {
            Err(RecordError::Playlist)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::archive::record::{parse, serialize};

    fn at(s: &str) -> Timestamp {
        s.parse().unwrap()
    }

    fn entry(entry: &str, video: &str) -> Entry {
        Entry {
            entry: entry.into(),
            video: video.into(),
            title: Some(format!("{video} title")),
            uploader: None,
            availability: Availability::Available,
        }
    }

    fn sample() -> Playlist {
        let mut playlist = Playlist::new(SourceId::youtube("list-1"), "Songs");
        playlist.publisher = Some("channel-1".into());
        playlist.observed = Some(at("2026-01-03T00:00:00Z"));
        playlist.entries = vec![
            Entry {
                entry: "set-1".into(),
                video: "video-1".into(),
                title: Some("First".into()),
                uploader: Some("Someone".into()),
                availability: Availability::Available,
            },
            Entry {
                entry: "set-2".into(),
                video: "video-1".into(),
                title: Some("First".into()),
                uploader: None,
                availability: Availability::Private,
            },
            Entry {
                availability: Availability::Unavailable,
                ..entry("set-4", "video-3")
            },
        ];
        playlist.removed = vec![Removed {
            entry: "set-3".into(),
            video: "video-2".into(),
            title: None,
            uploader: None,
            seen: at("2026-01-02T03:04:05Z"),
        }];
        playlist
    }

    #[test]
    fn round_trips() {
        let playlist = sample();
        assert_eq!(parse::<Playlist>(&serialize(&playlist)).unwrap(), playlist);
    }

    #[test]
    fn a_complete_read_moves_entries_in_and_out_of_removed() {
        let mut playlist = Playlist::new(SourceId::youtube("list-1"), "Songs");
        playlist.complete_read(
            vec![entry("a", "v1"), entry("b", "v2"), entry("c", "v1")],
            at("2026-01-01T00:00:00Z"),
        );
        assert!(playlist.removed().is_empty());

        playlist.complete_read(
            vec![entry("c", "v1"), entry("a", "v1")],
            at("2026-01-02T00:00:00Z"),
        );
        let order: Vec<_> = playlist
            .entries()
            .iter()
            .map(|e| e.entry.as_str())
            .collect();
        assert_eq!(order, ["c", "a"]);
        assert_eq!(
            playlist.removed(),
            [Removed {
                entry: "b".into(),
                video: "v2".into(),
                title: Some("v2 title".into()),
                uploader: None,
                seen: at("2026-01-01T00:00:00Z"),
            }]
        );
        assert_eq!(playlist.observed(), Some(at("2026-01-02T00:00:00Z")));

        playlist.complete_read(vec![entry("b", "v2")], at("2026-01-03T00:00:00Z"));
        let removed: Vec<_> = (playlist.removed().iter())
            .map(|r| (r.entry.as_str(), r.seen))
            .collect();
        assert_eq!(
            removed,
            [
                ("c", at("2026-01-02T00:00:00Z")),
                ("a", at("2026-01-02T00:00:00Z")),
            ]
        );
        assert_eq!(parse::<Playlist>(&serialize(&playlist)).unwrap(), playlist);
    }

    fn reject(edit: impl FnOnce(&mut serde_json::Value)) {
        let mut value = serde_json::to_value(sample()).unwrap();
        edit(&mut value);
        let bytes = serde_json::to_vec(&value).unwrap();
        assert!(parse::<Playlist>(&bytes).is_err(), "{value}");
    }

    #[test]
    fn rejects_unknown_and_invalid_data() {
        reject(|v| v["extra"] = 1.into());
        reject(|v| v["format"] = 2.into());
        reject(|v| v["entries"][0]["position"] = 1.into());
        reject(|v| v["entries"][0]["availability"] = "unlisted".into());
        reject(|v| v["entries"][1]["entry"] = "set-1".into());
        reject(|v| v["removed"][0]["entry"] = "set-1".into());
        reject(|v| v["entries"][0]["video"] = "".into());
        reject(|v| v["source"]["id"] = "".into());
        reject(|v| v["removed"][0]["seen"] = "2026-01-04T00:00:00Z".into());
        reject(|v| {
            v.as_object_mut().unwrap().remove("observed");
        });
    }
}
