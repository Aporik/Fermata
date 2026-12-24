//! Saved answers of the translator. Deleting them loses nothing but the time to ask again.

use std::collections::HashMap;

use rusqlite::{OptionalExtension, params};

use super::{Result, Workspace};
use crate::translation::Key;
use crate::translation::host::Name;

/// Added by schema 23. Row IDs only grow and only the oldest rows go, so they also count the rows.
pub(super) const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS translations (
        id INTEGER PRIMARY KEY,
        key BLOB NOT NULL UNIQUE,
        korean TEXT
    ) STRICT;
";

/// About 90 broadcasts, or 60 MB.
const MOST: i64 = 500_000;

/// Runs with each save, so it seeks both ends of the IDs and reads no other row until the table is
/// full. `max` and `min` in one `SELECT` would scan the table, and a condition beside the range
/// would be checked for each row in it.
const DROP_OLDEST: &str = "
    DELETE FROM translations
    WHERE id <= iif(
        (SELECT max(id) FROM translations) - (SELECT min(id) FROM translations) >= ?1,
        (SELECT max(id) FROM translations) - ?2,
        NULL
    )";

impl Workspace {
    /// The saved answers among `keys`, `None` for a rejected one.
    pub fn translations(&self, keys: &[Key]) -> Result<HashMap<Key, Option<String>>> {
        let mut statement = self
            .db
            .prepare_cached("SELECT korean FROM translations WHERE key = ?1")?;
        let mut found = HashMap::new();
        for key in keys {
            let korean = statement.query_row([&key.0], |row| row.get(0)).optional()?;
            found.extend(korean.map(|korean| (*key, korean)));
        }
        Ok(found)
    }

    /// Saves answers, `None` for a rejected one. Drops the oldest tenth once the table is full.
    pub fn save_translations(&mut self, answers: &[(Key, Option<String>)]) -> Result<()> {
        self.save_translations_within(answers, MOST)
    }

    fn save_translations_within(
        &mut self,
        answers: &[(Key, Option<String>)],
        most: i64,
    ) -> Result<()> {
        let tx = self.write()?;
        for (key, korean) in answers {
            tx.prepare_cached(
                "INSERT INTO translations (key, korean) VALUES (?1, ?2)
                 ON CONFLICT (key) DO UPDATE SET korean = excluded.korean",
            )?
            .execute(params![key.0, korean])?;
        }
        tx.prepare_cached(DROP_OLDEST)?
            .execute([most, most - most / 10])?;
        Ok(tx.commit()?)
    }

    /// The host's names that [`crate::translation::host::Host::key`] names, if the search ended.
    pub fn host_names(&self, key: Key) -> Result<Option<Vec<Name>>> {
        let saved = self.translations(&[key])?.remove(&key).flatten();
        Ok(saved
            .map(|names| serde_json::from_str(&names))
            .transpose()?)
    }

    pub fn save_host_names(&mut self, key: Key, names: &[Name]) -> Result<()> {
        let names = serde_json::to_string(names)?;
        self.save_translations(&[(key, Some(names))])
    }
}

#[cfg(test)]
#[path = "translations_tests.rs"]
mod tests;
