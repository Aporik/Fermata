use super::*;
use crate::archive::music::{Music, Setlist, SetlistSources, UserSong};

pub(super) const SCHEMA: &str = "
    CREATE TABLE music (
        kind TEXT NOT NULL CHECK(kind IN ('sources', 'setlist', 'song')),
        id TEXT NOT NULL,
        record TEXT NOT NULL,
        PRIMARY KEY(kind, id)
    ) STRICT;
";

pub(super) fn rebuild(tx: &Transaction, music: &Music) -> Result<()> {
    tx.execute("DELETE FROM music", [])?;
    for record in music.sources.values() {
        put(tx, "sources", record.item, record)?;
    }
    for record in music.setlists.values() {
        put(tx, "setlist", record.item(), record)?;
    }
    for record in music.songs.values() {
        put(tx, "song", record.id, record)?;
    }
    Ok(())
}

fn put(
    tx: &Transaction,
    kind: &str,
    id: impl ToString,
    record: &impl serde::Serialize,
) -> Result<()> {
    tx.prepare_cached(
        "INSERT INTO music (kind, id, record) VALUES (?1, ?2, ?3)
         ON CONFLICT(kind, id) DO UPDATE SET record=excluded.record",
    )?
    .execute(params![
        kind,
        id.to_string(),
        serde_json::to_string(record)?
    ])?;
    Ok(())
}

impl Workspace {
    pub fn music(&self) -> Result<Music> {
        let mut music = Music::default();
        let mut statement = self.db.prepare("SELECT kind, id, record FROM music")?;
        let mut rows = statement.query([])?;
        while let Some(row) = rows.next()? {
            let kind: String = row.get(0)?;
            let id: String = row.get(1)?;
            let json: String = row.get(2)?;
            match kind.as_str() {
                "sources" => {
                    music
                        .sources
                        .insert(id.parse()?, serde_json::from_str(&json)?);
                }
                "setlist" => {
                    music
                        .setlists
                        .insert(id.parse()?, serde_json::from_str(&json)?);
                }
                "song" => {
                    music
                        .songs
                        .insert(id.parse()?, serde_json::from_str(&json)?);
                }
                _ => return Err(rusqlite::Error::InvalidQuery.into()),
            }
        }
        Ok(music)
    }

    pub(crate) fn save_sources(
        &mut self,
        archive: ArchiveId,
        sources: &SetlistSources,
    ) -> Result<()> {
        self.save_music(archive, "sources", sources.item, sources)
    }

    pub(crate) fn save_setlist(&mut self, archive: ArchiveId, setlist: &Setlist) -> Result<()> {
        self.save_music(archive, "setlist", setlist.item(), setlist)
    }

    pub(crate) fn save_user_song(&mut self, archive: ArchiveId, song: &UserSong) -> Result<()> {
        self.save_music(archive, "song", song.id, song)
    }

    fn save_music(
        &mut self,
        archive: ArchiveId,
        kind: &str,
        id: impl ToString,
        record: &impl serde::Serialize,
    ) -> Result<()> {
        let tx = self.write()?;
        require_archive(&tx, archive)?;
        put(&tx, kind, id, record)?;
        Ok(tx.commit()?)
    }
}
