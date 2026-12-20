//! An item's clock, and how a version saved again joins it.

use serde::{Deserialize, Serialize};

use super::{Item, Live, Span, Version, VersionId};
use crate::MediaKind;

/// How far a time kept in whole milliseconds, as transcripts and citations keep them, can sit
/// from the unrounded edge of a measured span it falls in.
pub(crate) const ROUNDING: f64 = 0.000_500_001;

/// Below this, neighbouring spans of a map continue each other.
const CONTINUOUS: f64 = 1e-9;

/// Where a version's seconds fall on its item's clock: the broadcast clock on a live item, and on
/// any other item the first representative's own time.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Clock<'a> {
    /// The version's own seconds are the clock.
    Own,
    /// These spans place the version. Estimated ones only guess.
    Mapped(&'a [Span]),
    /// Nothing places the version.
    Unplaced,
}

impl Clock<'_> {
    /// Seconds on the item's clock at `seconds` into the version, where a measured span holds
    /// them.
    pub fn to_item(self, seconds: f64) -> Option<f64> {
        match self {
            Self::Own => Some(seconds),
            Self::Mapped(map) => (map.iter())
                .filter(|span| !span.estimated)
                .find(|span| span.at <= seconds && seconds < span.at + span.length)
                .map(|span| span.broadcast + seconds - span.at),
            Self::Unplaced => None,
        }
    }

    /// Like [`Self::to_item`] for an exclusive end, which maps through the span it closes, so at
    /// a cut it differs from the next span's start.
    pub fn end_to_item(self, seconds: f64) -> Option<f64> {
        match self {
            Self::Mapped(map) => (map.iter())
                .filter(|span| !span.estimated)
                .find(|span| span.at < seconds && seconds <= span.at + span.length)
                .map(|span| span.broadcast + seconds - span.at),
            clock => clock.to_item(seconds),
        }
    }

    /// Like [`Self::to_version`] for an exclusive end.
    pub fn end_to_version(self, seconds: f64) -> Option<f64> {
        match self {
            Self::Mapped(map) => (map.iter())
                .filter(|span| !span.estimated)
                .find(|span| span.broadcast < seconds && seconds <= span.broadcast + span.length)
                .map(|span| span.at + seconds - span.broadcast),
            clock => clock.to_version(seconds),
        }
    }

    /// The measured spans, with neighbours that continue on both clocks joined, so no cut falls
    /// inside one. Empty unless a map places the version.
    pub fn measured(self) -> Vec<Span> {
        let Self::Mapped(map) = self else {
            return Vec::new();
        };
        let mut joined: Vec<Span> = Vec::new();
        for &span in map.iter().filter(|span| !span.estimated) {
            if let Some(last) = joined.last_mut()
                && (last.at + last.length - span.at).abs() < CONTINUOUS
                && (last.broadcast + last.length - span.broadcast).abs() < CONTINUOUS
            {
                last.length += span.length;
            } else {
                joined.push(span);
            }
        }
        joined
    }

    /// Seconds on the item's clock from `start` to `end` into the version, where one stretch of
    /// [`Self::measured`] holds the whole interval within [`ROUNDING`]. Both ends alone could
    /// place across a cut.
    pub fn interval_to_item(self, start: f64, end: f64) -> Option<(f64, f64)> {
        if !(start.is_finite() && end.is_finite() && start <= end) {
            return None;
        }
        if self == Self::Own {
            return Some((start, end));
        }
        let span = (self.measured().into_iter())
            .find(|span| span.at - ROUNDING <= start && end <= span.at + span.length + ROUNDING)?;
        let to_item = |seconds| span.broadcast + seconds - span.at;
        Some((to_item(start), to_item(end)))
    }

    /// Seconds into the version at `seconds` on the item's clock, where a measured span holds
    /// them.
    pub fn to_version(self, seconds: f64) -> Option<f64> {
        match self {
            Self::Own => Some(seconds),
            Self::Mapped(map) => (map.iter())
                .filter(|span| !span.estimated)
                .find(|span| span.broadcast <= seconds && seconds < span.broadcast + span.length)
                .map(|span| span.at + seconds - span.broadcast),
            Self::Unplaced => None,
        }
    }
}

/// What a comparison of a version saved again with the representative found, for
/// [`crate::archive::Archive::add_download`].
#[derive(Clone, Debug, PartialEq)]
pub struct Placement {
    /// The representative the version was compared with.
    pub against: VersionId,
    /// Seconds of the representative's decoded sound. Read only while the representative's own
    /// time is the clock, as the length of its identity map.
    pub length: f64,
    /// The version's map to the item's clock.
    pub map: Vec<Span>,
    /// The version holds every audible second of the representative, in order.
    pub equivalent: bool,
}

impl Span {
    /// `length` seconds of a version's own time, which is the clock.
    pub(crate) fn identity(length: f64) -> Self {
        Self {
            at: 0.0,
            broadcast: 0.0,
            length,
            estimated: false,
        }
    }
}

impl Item {
    /// Where `version`'s seconds fall on the item's clock. While the representative has no map,
    /// its own time is the clock and no other version is placed. Otherwise a version's map places
    /// it, and one without a map is unplaced.
    pub fn clock_map<'a>(&self, version: &'a Version) -> Clock<'a> {
        if self.representative().is_some_and(|r| !r.map.is_empty()) {
            if version.map.is_empty() {
                Clock::Unplaced
            } else {
                Clock::Mapped(&version.map)
            }
        } else if self.representative == Some(version.id) {
            Clock::Own
        } else {
            Clock::Unplaced
        }
    }

    /// Places the listed `download` or `import` version `id` on the item's clock by a comparison
    /// with the representative, in one edit. Places nothing when the representative is no longer
    /// the one compared, or when the clock it was compared on no longer holds.
    ///
    /// On a live item only the version's map changes, and only once the item has settled. On any other item the version takes the
    /// map, a representative whose own time was the clock takes the identity map, and a version
    /// that holds everything the representative does replaces it, unless it is sound alone and
    /// the representative has video.
    pub(in crate::archive) fn place(&mut self, id: VersionId, placement: &Placement) {
        if !self.placeable(id, placement) {
            return;
        }
        let representative = placement.against;
        let own_time = self.versions[self.index(representative)].map.is_empty();
        let sound_alone = self.versions[self.index(id)].kind == MediaKind::Audio
            && self.versions[self.index(representative)].kind == MediaKind::Video;
        if self.live.is_none() {
            self.format = ItemFormat::CLOCK;
            if own_time {
                let at = self.index(representative);
                self.versions[at].map = vec![Span::identity(placement.length)];
            }
            if placement.equivalent && !sound_alone {
                self.representative = Some(id);
            }
        }
        let at = self.index(id);
        self.versions[at].map.clone_from(&placement.map);
    }

    fn index(&self, id: VersionId) -> usize {
        (self.versions.iter())
            .position(|version| version.id == id)
            .expect("a placeable version is listed")
    }

    fn placeable(&self, id: VersionId, placement: &Placement) -> bool {
        let Some(representative) = self.representative() else {
            return false;
        };
        let clock = match self.clock_map(representative) {
            // Promotion compares every mapped version of a provisional item, and keeps all of
            // them whole when one is not from a live capture.
            Clock::Mapped(_) => self.live != Some(Live::Provisional),
            // A live item's clock is the broadcast, which only a map places.
            Clock::Own => {
                self.live.is_none() && placement.length > 0.0 && placement.length.is_finite()
            }
            Clock::Unplaced => false,
        };
        // A map elsewhere while the representative's own time is the clock was edited outside
        // the app, and its clock is unknown.
        let stray = (self.versions.iter())
            .chain(self.trash.iter().map(|trashed| &trashed.version))
            .any(|version| version.id != representative.id && !version.map.is_empty());
        let own_time = representative.map.is_empty();
        representative.id == placement.against
            && id != placement.against
            && clock
            && !(own_time && stray)
            && !placement.map.is_empty()
            && Span::is_valid_map(&placement.map)
            && (self.versions.iter()).any(|version| version.id == id && !version.origin.is_live())
    }
}

/// The format of `item.json`. [`Self::CLOCK`] marks an item that never was live whose versions
/// hold maps, which a build that knows only [`Self::FIRST`] reports as newer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "u32", into = "u32")]
pub(super) struct ItemFormat(pub(super) u32);

impl ItemFormat {
    pub(super) const FIRST: Self = Self(1);
    pub(super) const CLOCK: Self = Self(2);
}

impl TryFrom<u32> for ItemFormat {
    type Error = String;

    /// [`super::parse`] reports a format above [`Self::CLOCK`] as newer before this runs.
    fn try_from(format: u32) -> Result<Self, String> {
        if (Self::FIRST.0..=Self::CLOCK.0).contains(&format) {
            Ok(Self(format))
        } else {
            Err(format!("unsupported record format {format}"))
        }
    }
}

impl From<ItemFormat> for u32 {
    fn from(format: ItemFormat) -> Self {
        format.0
    }
}
