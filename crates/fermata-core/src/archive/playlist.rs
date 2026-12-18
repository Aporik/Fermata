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
    /// without a title or uploader keeps the one last seen for its video. A read whose positions
    /// are not exactly 0 to its length, that has an empty video ID, or that finished before the
    /// last one changes nothing.
    pub fn complete_read(
        &mut self,
        mut read: Vec<(u32, Entry)>,
        observed: Timestamp,
    ) -> Result<(), InvalidRead> {
        read.sort_by_key(|(position, _)| *position);
        let whole = u32::try_from(read.len())
            .is_ok_and(|len| (read.iter().map(|(position, _)| *position)).eq(0..len));
        if !whole
            || read.iter().any(|(_, entry)| entry.video.is_empty())
            || self.observed.is_some_and(|last| observed < last)
        {
            return Err(InvalidRead);
        }
        let mut entries: Vec<Entry> = read.into_iter().map(|(_, entry)| entry).collect();
        self.fill_last_seen(&mut entries);
        let listed: BTreeSet<(&str, u32)> = occurrences(&entries).collect();
        let seen = self.observed.unwrap_or(observed);
        self.removed
            .retain(|removed| !listed.contains(&(removed.video.as_str(), removed.occurrence)));
        let mut left = Vec::new();
        for ((video, occurrence), old) in occurrences(&self.entries).zip(&self.entries) {
            if !listed.contains(&(video, occurrence)) {
                left.push(Removed {
                    video: old.video.clone(),
                    occurrence,
                    title: old.title.clone(),
                    uploader: old.uploader.clone(),
                    seen,
                });
            }
        }
        self.removed.extend(left);
        self.entries = entries;
        self.observed = Some(observed);
        Ok(())
    }

    /// Fills a missing title or uploader with the one last seen for the same video: the current
    /// order first, then the entry removed most recently.
    fn fill_last_seen(&self, entries: &mut [Entry]) {
        let mut removed: Vec<&Removed> = self.removed.iter().collect();
        removed.sort_by_key(|removed| removed.seen);
        let mut last = BTreeMap::<&str, (Option<&String>, Option<&String>)>::new();
        let seen = (removed
            .into_iter()
            .map(|r| (&r.video, &r.title, &r.uploader)))
        .chain(
            self.entries
                .iter()
                .map(|e| (&e.video, &e.title, &e.uploader)),
        );
        for (video, title, uploader) in seen {
            let (last_title, last_uploader) = last.entry(video).or_default();
            *last_title = title.as_ref().or(*last_title);
            *last_uploader = uploader.as_ref().or(*last_uploader);
        }
        for entry in entries {
            if let Some((title, uploader)) = last.get(entry.video.as_str()) {
                if entry.title.is_none() {
                    entry.title = title.cloned();
                }
                if entry.uploader.is_none() {
                    entry.uploader = uploader.cloned();
                }
            }
        }
    }
}

/// A read that [`Playlist::complete_read`] refuses.
#[derive(Debug, thiserror::Error)]
#[error(
    "a playlist read has missing or repeated positions, an empty video ID, or an earlier time than the last read"
)]
pub struct InvalidRead;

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
    /// The uploader's channel ID last seen.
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
    /// The uploader's channel ID.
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
    fn a_title_comes_from_the_entry_removed_last() {
        let mut playlist = Playlist::new(SourceId::youtube("list-1"), "Songs");
        let titled = |title: &str| Entry {
            title: Some(title.into()),
            ..entry("v1")
        };
        playlist
            .complete_read(read(vec![titled("Old")]), at("2026-01-01T00:00:00Z"))
            .unwrap();
        playlist
            .complete_read(read(vec![entry("v2")]), at("2026-01-02T00:00:00Z"))
            .unwrap();
        playlist
            .complete_read(read(vec![titled("New")]), at("2026-01-03T00:00:00Z"))
            .unwrap();
        playlist
            .complete_read(read(vec![entry("v2")]), at("2026-01-04T00:00:00Z"))
            .unwrap();
        // An older removal listed first must not win.
        playlist.removed.insert(
            0,
            Removed {
                video: "v1".into(),
                occurrence: 2,
                title: Some("Oldest".into()),
                uploader: None,
                seen: at("2026-01-01T00:00:00Z"),
            },
        );
        let untitled = Entry {
            title: None,
            ..entry("v1")
        };
        playlist
            .complete_read(read(vec![untitled]), at("2026-01-05T00:00:00Z"))
            .unwrap();
        assert_eq!(playlist.entries()[0].title.as_deref(), Some("New"));
    }

    #[test]
    fn an_invalid_read_changes_nothing() {
        let mut playlist = sample();
        let before = playlist.clone();
        let later = at("2026-01-04T00:00:00Z");
        for (read, observed) in [
            (vec![(0, entry("v1")), (0, entry("v2"))], later),
            (vec![(0, entry("v1")), (2, entry("v2"))], later),
            (vec![(1, entry("v1"))], later),
            (vec![(0, entry(""))], later),
            (vec![(0, entry("v1"))], at("2026-01-02T00:00:00Z")),
        ] {
            assert!(playlist.complete_read(read, observed).is_err());
            assert_eq!(playlist, before);
        }
        let same = at("2026-01-03T00:00:00Z");
        playlist
            .complete_read(read(vec![entry("v1")]), same)
            .unwrap();
        assert!(playlist.validate().is_ok());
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
