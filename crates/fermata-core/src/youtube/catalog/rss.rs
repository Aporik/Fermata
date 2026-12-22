//! The channel feed lists recent uploads with exact publication times.

use jiff::Timestamp;
use roxmltree::{Document, Node};

use super::{Listing, Observation, canonical_thumbnail};
use crate::archive::{Published, SourceId, Tab};
use crate::index::Seen;

const ATOM: &str = "http://www.w3.org/2005/Atom";
const YT: &str = "http://www.youtube.com/xml/schemas/2015";
const MEDIA: &str = "http://search.yahoo.com/mrss/";

pub(super) fn parse(body: &str, seen: Timestamp) -> Result<Listing, String> {
    let document = Document::parse(body).map_err(|error| error.to_string())?;
    let feed = document.root_element();
    if !feed.has_tag_name((ATOM, "feed")) {
        return Err("not an Atom feed".to_owned());
    }
    let observations = feed
        .children()
        .filter(|node| node.has_tag_name((ATOM, "entry")))
        .map(|entry| observation(entry, seen))
        .collect::<Result<_, _>>()?;
    Ok(Listing {
        observations,
        ..Listing::default()
    })
}

fn observation(entry: Node, seen: Timestamp) -> Result<Observation, String> {
    let video = text(entry, (YT, "videoId"))
        .filter(|id| !id.trim().is_empty())
        .ok_or("an entry has no video ID")?;
    let published = text(entry, (ATOM, "published"))
        .map(|at| at.parse().map_err(|error| format!("{video}: {error}")))
        .transpose()?
        .map(|at| Published::Exact { at });
    let group = child(entry, (MEDIA, "group"));
    // Any other video has a `/watch` link, whether it was streamed or not.
    let short = child(entry, (ATOM, "link"))
        .and_then(|link| link.attribute("href"))
        .is_some_and(|url| url.contains("/shorts/"));
    Ok(Observation {
        video: SourceId::youtube(video),
        title: text(entry, (ATOM, "title"))
            .filter(|title| !title.trim().is_empty())
            .unwrap_or_default()
            .to_owned(),
        original_title: true,
        description: group
            .and_then(|group| text(group, (MEDIA, "description")))
            .map(str::to_owned),
        published,
        duration: None,
        thumbnails: group
            .and_then(|group| child(group, (MEDIA, "thumbnail")))
            .and_then(|thumbnail| thumbnail.attribute("url"))
            .map(canonical_thumbnail)
            .into_iter()
            .collect(),
        broadcast: None,
        marks: Seen {
            tab: short.then_some(Tab::Shorts),
            ..Seen::default()
        },
        seen,
    })
}

fn child<'a, 'input>(node: Node<'a, 'input>, name: (&str, &str)) -> Option<Node<'a, 'input>> {
    node.children().find(|child| child.has_tag_name(name))
}

fn text<'a>(node: Node<'a, '_>, name: (&str, &str)) -> Option<&'a str> {
    child(node, name).and_then(|child| child.text())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_exact_dates_descriptions_and_thumbnails() {
        let seen = "2026-12-13T00:00:00Z".parse().unwrap();
        let listing = parse(include_str!("fixtures/feed.xml"), seen).unwrap();
        let first = &listing.observations[0];
        assert_eq!(first.video, SourceId::youtube("vid-recent1"));
        assert_eq!(first.title, "Recent & upcoming");
        assert_eq!(
            first.description.as_deref(),
            Some("First line\nSecond line")
        );
        assert_eq!(
            first.published,
            Some(Published::Exact {
                at: "2026-12-10T09:30:00Z".parse().unwrap()
            })
        );
        assert_eq!(
            first.thumbnails,
            ["https://i.ytimg.com/vi/vid-recent1/hqdefault.jpg"]
        );
        assert_eq!(listing.observations.len(), 2);
        assert_eq!(listing.observations[1].description, None);
        assert_eq!(first.marks.tab, None);
        assert_eq!(listing.observations[1].marks.tab, Some(Tab::Shorts));
        assert!(listing.next.is_none());
    }

    #[test]
    fn rejects_an_error_page() {
        assert!(parse("<html><body>Not found</body></html>", Timestamp::UNIX_EPOCH).is_err());
    }
}
