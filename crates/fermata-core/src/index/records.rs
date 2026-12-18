use super::*;
use crate::archive::{PlaylistEntry, PlaylistId, PostEntry, PostId};
pub(super) const SCHEMA: &str = "
CREATE TABLE posts(id TEXT PRIMARY KEY, entry TEXT NOT NULL) STRICT;
CREATE TABLE playlists(id TEXT PRIMARY KEY, entry TEXT NOT NULL) STRICT;
";
pub(super) fn rebuild(tx: &Transaction, catalog: &Catalog) -> Result<()> {
    tx.execute_batch("DELETE FROM posts; DELETE FROM playlists;")?;
    for entry in catalog.posts.values() {
        put_post(tx, entry)?;
    }
    for entry in catalog.playlists.values() {
        put_playlist(tx, entry)?;
    }
    Ok(())
}
impl Workspace {
    pub fn posts(&self) -> Result<BTreeMap<PostId, PostEntry>> {
        let mut statement = self.db.prepare("SELECT entry FROM posts")?;
        let mut rows = statement.query([])?;
        let mut entries = BTreeMap::new();
        while let Some(row) = rows.next()? {
            let entry: PostEntry = serde_json::from_str(&row.get::<_, String>(0)?)?;
            entries.insert(entry.record.id(), entry);
        }
        Ok(entries)
    }
    pub(crate) fn save_post(&mut self, archive: ArchiveId, entry: &PostEntry) -> Result<()> {
        let tx = self.write()?;
        require_archive(&tx, archive)?;
        put_post(&tx, entry)?;
        Ok(tx.commit()?)
    }
}
fn put_post(tx: &Transaction, entry: &PostEntry) -> Result<()> {
    tx.prepare_cached("INSERT INTO posts (id,entry) VALUES (?1,?2) ON CONFLICT(id) DO UPDATE SET entry=excluded.entry")?.execute(params![entry.record.id().to_string(),serde_json::to_string(entry)?])?;
    Ok(())
}
impl Workspace {
    pub fn playlists(&self) -> Result<BTreeMap<PlaylistId, PlaylistEntry>> {
        let mut statement = self.db.prepare("SELECT entry FROM playlists")?;
        let mut rows = statement.query([])?;
        let mut entries = BTreeMap::new();
        while let Some(row) = rows.next()? {
            let entry: PlaylistEntry = serde_json::from_str(&row.get::<_, String>(0)?)?;
            entries.insert(entry.record.id(), entry);
        }
        Ok(entries)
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
fn put_playlist(tx: &Transaction, entry: &PlaylistEntry) -> Result<()> {
    tx.prepare_cached("INSERT INTO playlists (id,entry) VALUES (?1,?2) ON CONFLICT(id) DO UPDATE SET entry=excluded.entry")?.execute(params![entry.record.id().to_string(),serde_json::to_string(entry)?])?;
    Ok(())
}
