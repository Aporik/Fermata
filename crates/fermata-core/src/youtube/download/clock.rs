//! Places a version the person saves again on its item's clock, by its sound.

use std::path::Path;
use std::sync::Mutex;

use super::lock;
use crate::archive::{Archive, Clock, ItemId, Live, Placement, Span};
use crate::import::Cancel;
use crate::promotion::{self, Comparator, Verdict};

/// Compares `candidate` with the representative of item `id` on the item's clock. `None` when
/// the item has no representative or none placed on the clock, when it is a live item that has
/// not settled, or when the comparison is uncertain, so the version stays unplaced. Holds the Archive's lock only to read the item.
pub(super) fn place(
    comparator: &Comparator,
    archive: &Mutex<Archive>,
    id: ItemId,
    candidate: &Path,
    cancel: &Cancel,
) -> Option<Placement> {
    let (against, path, map) = {
        let archive = lock(archive);
        let entry = archive.catalog().items.get(&id)?;
        let record = &entry.record;
        let representative = record.representative()?;
        let map = match record.clock_map(representative) {
            // The decoded sound bounds the span.
            Clock::Own if record.live.is_none() => vec![Span::identity(f64::MAX)],
            Clock::Mapped(map) if record.live != Some(Live::Provisional) => map.to_vec(),
            // [`crate::archive::Item::place`] would refuse it.
            _ => return None,
        };
        let path = (archive.root().join(&entry.folder)).join(representative.file_name());
        (representative.id, path, map)
    };
    let part = promotion::Part {
        path: &path,
        map: &map,
    };
    let comparison = comparator.compare(&[part], candidate, cancel);
    match comparison.verdict {
        Verdict::Uncertain => None,
        verdict => Some(Placement {
            against,
            // One part placed from 0 records each of its decoded seconds once.
            length: comparison.recorded,
            map: comparison.map,
            equivalent: verdict == Verdict::Equivalent,
        }),
    }
}

#[cfg(test)]
mod tests;
