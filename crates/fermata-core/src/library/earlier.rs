//! The titles and descriptions an item had before, from the revisions of its record.

use std::fs;
use std::io::{self, ErrorKind};
use std::path::Path;

use jiff::Timestamp;
use serde::{Deserialize, Serialize};

use crate::import::same;

/// What an item was called and described as until `until`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct EarlierDetails {
    /// When a record with other details replaced it, by the revision file's own time. A copy of
    /// the Archive may have lost it.
    #[cfg_attr(feature = "specta", specta(type = Option<String>))]
    pub until: Option<Timestamp>,
    pub title: String,
    pub description: Option<String>,
}

/// The part of a record that every format has had.
#[derive(Deserialize)]
struct Details {
    title: String,
    description: Option<String>,
}

/// Reads the `history` of the item in `folder`, whose record now has `title` and `description`,
/// newest first. Leaves out a revision that says the same as the next one, or that only lacks its
/// description, which Fermata had not read by then. A damaged revision is left out too.
pub fn earlier_details(
    folder: &Path,
    title: &str,
    description: Option<&str>,
) -> io::Result<Vec<EarlierDetails>> {
    let history = folder.join("history");
    let entries = match fs::read_dir(&history) {
        // The folder itself is gone while the Archive is disconnected.
        Err(error) if error.kind() == ErrorKind::NotFound => {
            fs::metadata(folder)?;
            return Ok(Vec::new());
        }
        entries => entries?,
    };
    let mut revisions = Vec::new();
    for entry in entries {
        let name = entry?.file_name();
        let number = (name.to_str())
            .and_then(|name| name.strip_suffix(".json"))
            .and_then(|number| number.parse::<u32>().ok());
        revisions.extend(number.map(|number| (number, history.join(name))));
    }
    revisions.sort_unstable();
    let mut found: Vec<EarlierDetails> = Vec::new();
    for (_, path) in revisions.into_iter().rev() {
        let Ok(details) = serde_json::from_slice::<Details>(&fs::read(&path)?) else {
            continue;
        };
        let (title, description) = match found.last() {
            Some(next) => (next.title.as_str(), next.description.as_deref()),
            None => (title, description),
        };
        // RSS keeps the blank ends of lines that a save trims.
        let same = (details.description.as_deref())
            .is_none_or(|earlier| description.is_some_and(|text| same::same_text(text, earlier)));
        if details.title == title && same {
            continue;
        }
        let changed = fs::metadata(&path).and_then(|file| file.modified());
        found.push(EarlierDetails {
            until: changed.ok().and_then(|at| Timestamp::try_from(at).ok()),
            title: details.title,
            description: details.description,
        });
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(folder: &Path, number: u32, record: &serde_json::Value) {
        let history = folder.join("history");
        fs::create_dir_all(&history).unwrap();
        fs::write(
            history.join(format!("{number:06}.json")),
            record.to_string(),
        )
        .unwrap();
    }

    #[test]
    fn earlier_details_list_each_change_once_and_newest_first() {
        let folder = tempfile::tempdir().unwrap();
        let folder = folder.path();
        assert_eq!(earlier_details(folder, "now", None).unwrap(), []);
        for (number, title, description) in [
            (1, "first", None),
            (2, "first", Some("one \n")),
            (3, "first", Some("one")),
            (4, "second", Some("one")),
            (5, "first", Some("one")),
            (6, "now", None),
            (7, "now", Some("two")),
        ] {
            let record = serde_json::json!({"title": title, "description": description});
            write(folder, number, &record);
        }
        fs::write(folder.join("history/000008.json"), "{").unwrap();
        fs::create_dir(folder.join("history/user")).unwrap();
        let found = earlier_details(folder, "now", Some("two")).unwrap();
        let shown: Vec<_> = (found.iter())
            .map(|details| (details.title.as_str(), details.description.as_deref()))
            .collect();
        assert_eq!(
            shown,
            [
                ("first", Some("one")),
                ("second", Some("one")),
                ("first", Some("one"))
            ]
        );
        assert!(found.iter().all(|details| details.until.is_some()));
    }

    #[test]
    fn a_missing_item_folder_is_an_error() {
        let folder = tempfile::tempdir().unwrap();
        assert!(earlier_details(&folder.path().join("gone"), "now", None).is_err());
    }
}
