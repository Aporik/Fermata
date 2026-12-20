use super::{Passage, Row};

/// The boundary is the start of the next row. A pause counts when any part of it lies
/// 3-5 minutes from the start. Overlapping cues do not introduce pauses while an earlier
/// cue is still active.
fn cut(rows: &[Row]) -> usize {
    use super::snapshot::whole_millis;
    let start = whole_millis(rows[0].start);
    let mut end = whole_millis(rows[0].end);
    let mut best = None;
    for (i, row) in rows.iter().enumerate().skip(1) {
        let at = whole_millis(row.start);
        let offset = at - start;
        let pause = if offset >= 180_000 && end - start <= 300_000 {
            (at - end).max(0)
        } else {
            0
        };
        let key = (-pause, offset.abs_diff(240_000), i);
        best = Some(best.map_or(key, |old| key.min(old)));
        end = end.max(whole_millis(row.end));
        if offset > 300_000 {
            break;
        }
    }
    if end - start <= 300_000 {
        rows.len()
    } else {
        best.map_or(rows.len(), |(_, _, i)| i)
    }
}

pub(super) fn windows(passage: Passage) -> Vec<Passage> {
    let mut rows = passage.rows.into_iter();
    let mut result = Vec::new();
    while !rows.as_slice().is_empty() {
        let count = cut(rows.as_slice());
        result.push(Passage {
            version: passage.version,
            rows: rows.by_ref().take(count).collect(),
        });
    }
    result
}
