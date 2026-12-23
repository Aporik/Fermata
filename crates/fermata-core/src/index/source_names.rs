//! What YouTube calls each linked channel. Disposable: linking a channel or its next scan tells it
//! again.

use rusqlite::{OptionalExtension, params};

use super::{Result, Transaction, Workspace, provider_key};
use crate::archive::SourceId;

/// Added by schema 29.
pub(super) const SCHEMA: &str = "
    DROP TABLE IF EXISTS source_names;
    CREATE TABLE source_names (
        provider TEXT NOT NULL, source_id TEXT NOT NULL, name TEXT NOT NULL, handle TEXT,
        PRIMARY KEY (provider, source_id)
    ) STRICT;
";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceName {
    pub name: String,
    /// With its `@`.
    pub handle: Option<String>,
}

/// Forgets sources that no channel links.
pub(super) fn rebuild(tx: &Transaction) -> Result<()> {
    tx.execute(
        "DELETE FROM source_names WHERE (provider, source_id) NOT IN (
             SELECT source.value ->> '$.provider', source.value ->> '$.id'
             FROM channels, json_each(channels.record, '$.sources') AS source
         )",
        [],
    )?;
    Ok(())
}

impl Workspace {
    pub fn name_source(&mut self, source: &SourceId, named: &SourceName) -> Result<()> {
        self.db.execute(
            "INSERT INTO source_names (provider, source_id, name, handle) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT DO UPDATE SET name = excluded.name, handle = excluded.handle
             WHERE name IS NOT excluded.name OR handle IS NOT excluded.handle",
            params![
                provider_key(source.provider),
                source.id,
                named.name,
                named.handle
            ],
        )?;
        Ok(())
    }

    /// `None` until linking or a scan told it.
    pub fn source_name(&self, source: &SourceId) -> Result<Option<SourceName>> {
        Ok(self
            .db
            .query_row(
                "SELECT name, handle FROM source_names WHERE provider = ?1 AND source_id = ?2",
                [provider_key(source.provider), &source.id],
                |row| {
                    Ok(SourceName {
                        name: row.get(0)?,
                        handle: row.get(1)?,
                    })
                },
            )
            .optional()?)
    }
}
