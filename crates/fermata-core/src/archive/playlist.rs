use std::collections::{BTreeMap, BTreeSet};

use jiff::Timestamp;
use serde::{Deserialize, Serialize};

use super::record::{FolderRecord, Format, PlaylistId, Record, RecordError, SourceId};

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

    /// Takes the order of a complete read that finished at `observed`, each entry with its
    /// 0-based position in the read. An occurrence the read lacks moves to `removed`, last seen at
    /// the previous complete read, and one it lists leaves `removed`. An entry the read shows
    /// without a title or uploader keeps the one last seen for its video. Repeated positions
    /// change nothing.
    pub fn complete_read(
        &mut self,
        mut read: Vec<(u32, Entry)>,
        observed: Timestamp,
    ) -> Result<(), RecordError> {
        read.sort_by_key(|(position, _)| *position);
        if read.windows(2).any(|pair| pair[0].0 == pair[1].0) {
            return Err(RecordError::Playlist);
        }
        let mut entries: Vec<Entry> = read.into_iter().map(|(_, entry)| entry).collect();
        for entry in &mut entries {
            let known = (self
                .entries
                .iter()
                .map(|e| (&e.video, &e.title, &e.uploader)))
            .chain(
                self.removed
                    .iter()
                    .map(|r| (&r.video, &r.title, &r.uploader)),
            )
            .filter(|(video, ..)| **video == entry.video);
            for (_, title, uploader) in known {
                if entry.title.is_none() {
                    entry.title.clone_from(title);
                }
                if entry.uploader.is_none() {
                    entry.uploader.clone_from(uploader);
                }
            }
        }
        let listed: BTreeSet<_> = occurrences(&entries)
            .map(|(video, occurrence)| (video.to_owned(), occurrence))
            .collect();
        let seen = self.observed.unwrap_or(observed);
        self.removed
            .retain(|removed| !listed.contains(&(removed.video.clone(), removed.occurrence)));
        let old = std::mem::take(&mut self.entries);
        let occurrence: Vec<u32> = occurrences(&old).map(|(_, n)| n).collect();
        for (old, occurrence) in old.into_iter().zip(occurrence) {
            if !listed.contains(&(old.video.clone(), occurrence)) {
                self.removed.push(Removed {
                    video: old.video,
                    occurrence,
                    title: old.title,
                    uploader: old.uploader,
                    seen,
                });
            }
        }
        self.entries = entries;
        self.observed = Some(observed);
        Ok(())
    }
}

/// Each entry's video with which occurrence of that video it is in the order, counted from 1.
fn occurrences(entries: &[Entry]) -> impl Iterator<Item = (&str, u32)> {
    let mut counts = BTreeMap::<&str, u32>::new();
    entries.iter().map(move |entry| {
        let count = counts.entry(&entry.video).or_default();
        *count += 1;
        (entry.video.as_str(), *count)
    })
}

/// A place in the order. YouTube serves no ID per place, so a place is its video and which
/// occurrence of that video it is.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    pub video: String,
    /// The title last seen, kept while the video is unavailable.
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
    /// Private, deleted, or otherwise hidden from the reader. A read cannot tell these apart.
    Unavailable,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Removed {
    pub video: String,
    /// Which occurrence of the video it was in the order, counted from 1.
    #[serde(default = "first", skip_serializing_if = "is_first")]
    pub occurrence: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uploader: Option<String>,
    /// The last complete read that listed the entry.
    pub seen: Timestamp,
}

fn first() -> u32 {
    1
}

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde passes a reference"
)]
fn is_first(occurrence: &u32) -> bool {
    *occurrence == 1
}

impl FolderRecord for Playlist {
    const FILE: &str = "playlist.json";
}

impl Record for Playlist {
    type Id = PlaylistId;

    fn id(&self) -> PlaylistId {
        self.id
    }

    fn validate(&self) -> Result<(), RecordError> {
        let mut places = BTreeSet::new();
        let read = match self.observed {
            Some(observed) => self.removed.iter().all(|removed| removed.seen <= observed),
            None => self.entries.is_empty() && self.removed.is_empty(),
        };
        let valid = read
            && !self.source.id.is_empty()
            && occurrences(&self.entries)
                .chain(
                    self.removed
                        .iter()
                        .map(|r| (r.video.as_str(), r.occurrence)),
                )
                .all(|(video, occurrence)| {
                    !video.is_empty() && occurrence >= 1 && places.insert((video, occurrence))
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

    fn entry(video: &str) -> Entry {
        Entry {
            video: video.into(),
            title: Some(format!("{video} title")),
            uploader: None,
            availability: Availability::Available,
        }
    }

    /// A read in order, positions counted from 0.
    fn read(entries: Vec<Entry>) -> Vec<(u32, Entry)> {
        (0..).zip(entries).collect()
    }

    fn sample() -> Playlist {
        let mut playlist = Playlist::new(SourceId::youtube("list-1"), "Songs");
        playlist.publisher = Some("channel-1".into());
        playlist.observed = Some(at("2026-01-03T00:00:00Z"));
        playlist.entries = vec![
            Entry {
                video: "video-1".into(),
                title: Some("First".into()),
                uploader: Some("Someone".into()),
                availability: Availability::Available,
            },
            Entry {
                video: "video-1".into(),
                title: Some("First".into()),
                uploader: None,
                availability: Availability::Available,
            },
            Entry {
                title: None,
                availability: Availability::Unavailable,
                ..entry("video-3")
            },
        ];
        playlist.removed = vec![
            Removed {
                video: "video-2".into(),
                occurrence: 1,
                title: None,
                uploader: None,
                seen: at("2026-01-02T03:04:05Z"),
            },
            Removed {
                video: "video-1".into(),
                occurrence: 3,
                title: Some("First".into()),
                uploader: None,
                seen: at("2026-01-02T03:04:05Z"),
            },
        ];
        playlist
    }

    #[test]
    fn round_trips() {
        let playlist = sample();
        let bytes = serialize(&playlist);
        assert_eq!(parse::<Playlist>(&bytes).unwrap(), playlist);
        let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(value["removed"][0].get("occurrence"), None);
        assert_eq!(value["removed"][1]["occurrence"], 3);
    }

    fn places(playlist: &Playlist) -> Vec<(&str, u32)> {
        occurrences(playlist.entries()).collect()
    }

    fn removed(playlist: &Playlist) -> Vec<(&str, u32, Timestamp)> {
        (playlist.removed().iter())
            .map(|r| (r.video.as_str(), r.occurrence, r.seen))
            .collect()
    }

    #[test]
    fn a_complete_read_moves_occurrences_in_and_out_of_removed() {
        let first = at("2026-01-01T00:00:00Z");
        let second = at("2026-01-02T00:00:00Z");
        let mut playlist = Playlist::new(SourceId::youtube("list-1"), "Songs");
        playlist
            .complete_read(read(vec![entry("v1"), entry("v2"), entry("v1")]), first)
            .unwrap();
        assert!(playlist.removed().is_empty());

        // One of two copies of v1 leaves, so its second occurrence is removed.
        playlist
            .complete_read(read(vec![entry("v1"), entry("v2")]), second)
            .unwrap();
        assert_eq!(places(&playlist), [("v1", 1), ("v2", 1)]);
        assert_eq!(removed(&playlist), [("v1", 2, first)]);
        assert_eq!(playlist.observed(), Some(second));

        // A reorder removes nothing. A copy that returns leaves `removed`.
        playlist
            .complete_read(
                read(vec![entry("v2"), entry("v1"), entry("v1")]),
                at("2026-01-03T00:00:00Z"),
            )
            .unwrap();
        assert_eq!(places(&playlist), [("v2", 1), ("v1", 1), ("v1", 2)]);
        assert!(playlist.removed().is_empty());

        playlist
            .complete_read(read(vec![entry("v3")]), at("2026-01-04T00:00:00Z"))
            .unwrap();
        let third = at("2026-01-03T00:00:00Z");
        assert_eq!(
            removed(&playlist),
            [("v2", 1, third), ("v1", 1, third), ("v1", 2, third)]
        );
        assert_eq!(playlist.removed()[0].title.as_deref(), Some("v2 title"));
        assert_eq!(parse::<Playlist>(&serialize(&playlist)).unwrap(), playlist);
    }

    #[test]
    fn a_read_orders_by_position_and_keeps_titles_last_seen() {
        let mut playlist = Playlist::new(SourceId::youtube("list-1"), "Songs");
        let named = Entry {
            uploader: Some("Someone".into()),
            ..entry("v1")
        };
        playlist
            .complete_read(read(vec![named, entry("v2")]), at("2026-01-01T00:00:00Z"))
            .unwrap();
        let gone = Entry {
            video: "v1".into(),
            title: None,
            uploader: None,
            availability: Availability::Unavailable,
        };
        playlist
            .complete_read(
                vec![(1, gone), (0, entry("v3"))],
                at("2026-01-02T00:00:00Z"),
            )
            .unwrap();
        assert_eq!(places(&playlist), [("v3", 1), ("v1", 1)]);
        let kept = &playlist.entries()[1];
        assert_eq!(kept.title.as_deref(), Some("v1 title"));
        assert_eq!(kept.uploader.as_deref(), Some("Someone"));
        assert_eq!(kept.availability, Availability::Unavailable);

        // A removed entry's title also carries over when its video returns untitled.
        playlist
            .complete_read(read(vec![entry("v3")]), at("2026-01-03T00:00:00Z"))
            .unwrap();
        let untitled = Entry {
            title: None,
            ..entry("v1")
        };
        playlist
            .complete_read(read(vec![untitled]), at("2026-01-04T00:00:00Z"))
            .unwrap();
        assert_eq!(playlist.entries()[0].title.as_deref(), Some("v1 title"));
    }

    #[test]
    fn a_read_with_repeated_positions_changes_nothing() {
        let mut playlist = sample();
        let before = playlist.clone();
        let read = vec![(0, entry("v1")), (0, entry("v2"))];
        assert!(
            playlist
                .complete_read(read, at("2026-01-04T00:00:00Z"))
                .is_err()
        );
        assert_eq!(playlist, before);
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
        reject(|v| v["entries"][0]["entry"] = "set-1".into());
        reject(|v| v["entries"][0]["availability"] = "private".into());
        reject(|v| v["entries"][0]["availability"] = "deleted".into());
        reject(|v| v["removed"][0]["video"] = "video-3".into());
        reject(|v| v["removed"][1]["occurrence"] = 2.into());
        reject(|v| v["removed"][1]["occurrence"] = 0.into());
        reject(|v| v["removed"][0]["video"] = "video-1".into());
        reject(|v| v["entries"][0]["video"] = "".into());
        reject(|v| v["source"]["id"] = "".into());
        reject(|v| v["removed"][0]["seen"] = "2026-01-04T00:00:00Z".into());
        reject(|v| {
            v.as_object_mut().unwrap().remove("observed");
        });
    }
}
