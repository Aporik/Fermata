use crate::archive::{Item, Published};

use super::Observation;

/// Applies an observation to a stored item. Merging the same observation again changes nothing.
///
/// Blank titles and absent fields keep their stored values, thumbnails
/// accumulate, and the first observation time stays.
pub(crate) fn merge(item: &mut Item, seen: &Observation) {
    if !seen.title.trim().is_empty() {
        item.title.clone_from(&seen.title);
    }
    if seen.description.is_some() {
        item.description.clone_from(&seen.description);
    }
    if let Some(published) = &seen.published
        && refines(item.published.as_ref(), published)
    {
        item.published = Some(published.clone());
    }
    if seen.duration.is_some() {
        item.duration = seen.duration;
    }
    for url in &seen.thumbnails {
        if !item.thumbnails.contains(url) {
            item.thumbnails.push(url.clone());
        }
    }
    item.discovered.get_or_insert(seen.seen);
}

/// An exact date replaces anything. An approximate one replaces only a coarser approximation,
/// so the same relative text read on a later day leaves the record alone.
fn refines(stored: Option<&Published>, observed: &Published) -> bool {
    matches!(observed, Published::Exact { .. })
        || stored.is_none_or(|previous| observed.precision() > previous.precision())
}

#[cfg(test)]
mod tests {
    use jiff::Timestamp;

    use super::*;
    use crate::archive::{SourceId, TimeUnit};

    fn at(text: &str) -> Timestamp {
        text.parse().unwrap()
    }

    fn exact(day: &str) -> Published {
        Published::Exact {
            at: at(&format!("2026-{day}T10:00:00Z")),
        }
    }

    fn approximate(ago: u32, unit: TimeUnit, day: &str) -> Published {
        Published::Approximate {
            ago,
            unit,
            observed: at(&format!("2026-{day}T12:00:00Z")),
        }
    }

    fn observation(published: Option<Published>) -> Observation {
        Observation {
            video: SourceId::youtube("video"),
            title: "Title".to_owned(),
            description: None,
            published,
            duration: None,
            thumbnails: Vec::new(),
            broadcast: None,
            seen: at("2026-12-01T00:00:00Z"),
        }
    }

    #[test]
    fn dates_never_lose_precision() {
        use TimeUnit::{Day, Hour, Month, Week};
        let rows = [
            // (stored, observed, kept)
            (
                Some(Published::Day {
                    on: "2026-11-10".parse().unwrap(),
                }),
                Some(approximate(1, Hour, "11-10")),
                Some(Published::Day {
                    on: "2026-11-10".parse().unwrap(),
                }),
            ),
            (
                Some(exact("11-10")),
                Some(Published::Day {
                    on: "2026-11-10".parse().unwrap(),
                }),
                Some(exact("11-10")),
            ),
            (
                None,
                Some(approximate(3, Week, "12-01")),
                Some(approximate(3, Week, "12-01")),
            ),
            (None, Some(exact("11-10")), Some(exact("11-10"))),
            (Some(exact("11-10")), None, Some(exact("11-10"))),
            (
                Some(exact("11-10")),
                Some(approximate(3, Week, "12-01")),
                Some(exact("11-10")),
            ),
            (
                Some(approximate(3, Week, "12-01")),
                Some(exact("11-10")),
                Some(exact("11-10")),
            ),
            (
                Some(exact("11-10")),
                Some(exact("11-12")),
                Some(exact("11-12")),
            ),
            (
                Some(approximate(2, Day, "11-12")),
                Some(approximate(3, Week, "12-01")),
                Some(approximate(2, Day, "11-12")),
            ),
            (
                Some(approximate(3, Week, "12-01")),
                Some(approximate(4, Week, "12-08")),
                Some(approximate(3, Week, "12-01")),
            ),
            (
                Some(approximate(1, Month, "12-01")),
                Some(approximate(5, Hour, "11-01")),
                Some(approximate(5, Hour, "11-01")),
            ),
        ];
        for (stored, observed, kept) in rows {
            let mut item = Item::new("Title", Some(SourceId::youtube("video")));
            item.published.clone_from(&stored);
            merge(&mut item, &observation(observed.clone()));
            assert_eq!(
                item.published, kept,
                "stored {stored:?}, observed {observed:?}"
            );
        }
    }

    #[test]
    fn absent_fields_keep_stored_values_and_thumbnails_accumulate() {
        let mut item = Item::new("Old title", Some(SourceId::youtube("video")));
        item.description = Some("Description".to_owned());
        item.duration = Some(90);
        item.thumbnails = vec!["https://i.ytimg.com/vi/video/hqdefault.jpg".to_owned()];
        item.discovered = Some(at("2026-11-01T00:00:00Z"));
        let mut seen = observation(None);
        seen.thumbnails = vec![
            "https://i.ytimg.com/vi/video/hq720.jpg".to_owned(),
            "https://i.ytimg.com/vi/video/hqdefault.jpg".to_owned(),
        ];

        merge(&mut item, &seen);
        assert_eq!(item.title, "Title");
        assert_eq!(item.description.as_deref(), Some("Description"));
        assert_eq!(item.duration, Some(90));
        assert_eq!(
            item.thumbnails,
            [
                "https://i.ytimg.com/vi/video/hqdefault.jpg",
                "https://i.ytimg.com/vi/video/hq720.jpg"
            ]
        );
        assert_eq!(item.discovered, Some(at("2026-11-01T00:00:00Z")));
        let expected = item.clone();
        seen.title = "  ".into();
        merge(&mut item, &seen);
        assert_eq!(item, expected);
    }
}
