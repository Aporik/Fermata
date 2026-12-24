use super::*;
use crate::archive::{PlaylistEntry, PlaylistId, PostEntry, PostId};

pub(super) const SCHEMA: &str = "
CREATE TABLE posts(id TEXT PRIMARY KEY, owner TEXT NOT NULL, folder TEXT NOT NULL, record TEXT NOT NULL, history TEXT NOT NULL, missing TEXT NOT NULL) STRICT;
CREATE TABLE playlists(id TEXT PRIMARY KEY, folder TEXT NOT NULL, record TEXT NOT NULL) STRICT;
";

const PLAYLISTS: &str = "SELECT id AS key, folder, record FROM playlists";

pub(super) fn rebuild(tx: &Transaction, catalog: &Catalog) -> Result<()> {
    for entry in catalog.posts.values() {
        put_post(tx, entry)?;
    }
    prune(tx, "posts", "id", catalog.posts.keys())?;
    for entry in catalog.playlists.values() {
        put_playlist(tx, entry)?;
    }
    prune(tx, "playlists", "id", catalog.playlists.keys())
}

impl Workspace {
    pub(crate) fn post_map(&self) -> Result<BTreeMap<PostId, PostEntry>> {
        Ok(self
            .load_posts()?
            .into_iter()
            .map(|entry| (entry.record.id(), entry))
            .collect())
    }

    /// All indexed posts in the same order as the channel tab.
    pub fn posts(&self) -> Result<Vec<PostEntry>> {
        let mut entries = self.load_posts()?;
        crate::archive::order::sort_posts_newest_first(&mut entries);
        Ok(entries)
    }

    fn load_posts(&self) -> Result<Vec<PostEntry>> {
        let mut statement = self
            .db
            .prepare("SELECT owner, folder, record, history, missing FROM posts")?;
        let mut rows = statement.query([])?;
        let mut entries = Vec::new();
        while let Some(row) = rows.next()? {
            let entry = PostEntry {
                owner: row.get::<_, String>(0)?.parse()?,
                folder: row.get(1)?,
                record: serde_json::from_str(&row.get::<_, String>(2)?)?,
                history: serde_json::from_str(&row.get::<_, String>(3)?)?,
                missing: serde_json::from_str(&row.get::<_, String>(4)?)?,
            };
            entries.push(entry);
        }
        Ok(entries)
    }

    pub(crate) fn save_post(&mut self, archive: ArchiveId, entry: &PostEntry) -> Result<()> {
        let tx = self.write()?;
        require_archive(&tx, archive)?;
        put_post(&tx, entry)?;
        Ok(tx.commit()?)
    }

    pub fn playlists(&self) -> Result<BTreeMap<PlaylistId, PlaylistEntry>> {
        self.read_rows(PLAYLISTS, None, playlist_entry)
    }

    pub fn playlist(&self, id: PlaylistId) -> Result<Option<PlaylistEntry>> {
        (self.db.prepare(&format!("{PLAYLISTS} WHERE id = ?1"))?)
            .query_and_then([id.to_string()], playlist_entry)?
            .next()
            .map(|found| Ok(found?.1))
            .transpose()
    }

    pub(crate) fn save_playlist(
        &mut self,
        archive: ArchiveId,
        entry: &PlaylistEntry,
    ) -> Result<()> {
        let tx = self.write()?;
        require_archive(&tx, archive)?;
        put_playlist(&tx, entry)?;
        Ok(tx.commit()?)
    }
}

fn playlist_entry(row: &Row) -> Result<(PlaylistId, PlaylistEntry)> {
    let entry = PlaylistEntry {
        folder: row.get(1)?,
        record: serde_json::from_str(&row.get::<_, String>(2)?)?,
    };
    Ok((entry.record.id(), entry))
}

fn put_post(tx: &Transaction, entry: &PostEntry) -> Result<()> {
    tx.prepare_cached(
        "INSERT INTO posts (id, owner, folder, record, history, missing)
VALUES (?1, ?2, ?3, ?4, ?5, ?6)
ON CONFLICT(id) DO UPDATE SET owner=excluded.owner, folder=excluded.folder,
record=excluded.record, history=excluded.history, missing=excluded.missing",
    )?
    .execute(params![
        entry.record.id().to_string(),
        entry.owner.to_string(),
        entry.folder,
        serde_json::to_string(&entry.record)?,
        serde_json::to_string(&entry.history)?,
        serde_json::to_string(&entry.missing)?
    ])?;
    Ok(())
}

fn put_playlist(tx: &Transaction, entry: &PlaylistEntry) -> Result<()> {
    tx.prepare_cached(
        "INSERT INTO playlists (id, folder, record) VALUES (?1, ?2, ?3)
ON CONFLICT(id) DO UPDATE SET folder=excluded.folder, record=excluded.record",
    )?
    .execute(params![
        entry.record.id().to_string(),
        entry.folder,
        serde_json::to_string(&entry.record)?
    ])?;
    Ok(())
}
