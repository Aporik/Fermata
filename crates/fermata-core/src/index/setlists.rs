//! Due times and retry budgets of setlist checks. [`crate::queue::setlists`] decides what they
//! hold.

use rusqlite::{OptionalExtension, params};

use super::{Result, Workspace};
use crate::archive::ItemId;
use crate::queue::setlists::Check;

/// Added by schema 15.
pub(super) const SCHEMA: &str = "
    CREATE TABLE setlist_checks (item TEXT PRIMARY KEY, record TEXT NOT NULL) STRICT;
";

impl Workspace {
    pub fn setlist_check(&self, item: ItemId) -> Result<Option<Check>> {
        let record: Option<String> = self
            .db
            .query_row(
                "SELECT record FROM setlist_checks WHERE item = ?1",
                [item.to_string()],
                |row| row.get(0),
            )
            .optional()?;
        Ok(record
            .map(|record| serde_json::from_str(&record))
            .transpose()?)
    }

    pub fn setlist_checks(&self) -> Result<Vec<Check>> {
        let mut statement = self
            .db
            .prepare_cached("SELECT record FROM setlist_checks ORDER BY item")?;
        let rows = statement.query_map([], |row| row.get::<_, String>(0))?;
        let mut checks = Vec::new();
        for record in rows {
            checks.push(serde_json::from_str(&record?)?);
        }
        Ok(checks)
    }

    pub(crate) fn put_setlist_check(&mut self, check: &Check) -> Result<()> {
        self.db
            .prepare_cached(
                "INSERT INTO setlist_checks (item, record) VALUES (?1, ?2)
                 ON CONFLICT (item) DO UPDATE SET record = excluded.record",
            )?
            .execute(params![
                check.item.to_string(),
                serde_json::to_string(check)?
            ])?;
        Ok(())
    }

    pub(crate) fn delete_setlist_check(&mut self, item: ItemId) -> Result<()> {
        self.db.execute(
            "DELETE FROM setlist_checks WHERE item = ?1",
            [item.to_string()],
        )?;
        Ok(())
    }
}
