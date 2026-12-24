use super::*;
use crate::archive::Record;
use crate::archive::music::{Music, Setlist, SetlistSources, UserSong, UserSongId};

pub(super) const SCHEMA: &str = "
    CREATE TABLE music (
        kind TEXT NOT NULL CHECK(kind IN ('sources', 'setlist', 'song')),
        id TEXT NOT NULL,
        record TEXT NOT NULL,
        PRIMARY KEY(kind, id)
    ) STRICT;
";

pub(crate) trait MusicRecord: Record {
    const KIND: &str;
}

impl MusicRecord for SetlistSources {
    const KIND: &str = "sources";
}
impl MusicRecord for Setlist {
    const KIND: &str = "setlist";
}
impl MusicRecord for UserSong {
    const KIND: &str = "song";
}

pub(super) fn rebuild(tx: &Transaction, music: &Music) -> Result<()> {
    rebuild_kind(tx, &music.sources)?;
    rebuild_kind(tx, &music.setlists)?;
    rebuild_kind(tx, &music.songs)
}

fn rebuild_kind<R: MusicRecord>(tx: &Transaction, records: &BTreeMap<R::Id, R>) -> Result<()>
where
    R::Id: ToString,
{
    for record in records.values() {
        put(tx, record)?;
    }
    let key = format!("kind = '{}' AND id", R::KIND);
    prune(tx, "music", &key, records.keys())
}

fn put<R: MusicRecord>(tx: &Transaction, record: &R) -> Result<()>
where
    R::Id: ToString,
{
    tx.prepare_cached(
        "INSERT INTO music (kind, id, record) VALUES (?1, ?2, ?3)
         ON CONFLICT(kind, id) DO UPDATE SET record=excluded.record",
    )?
    .execute(params![
        R::KIND,
        record.id().to_string(),
        serde_json::to_string(record)?
    ])?;
    Ok(())
}

impl Workspace {
    pub fn music(&self) -> Result<Music> {
        Ok(Music {
            sources: self.music_records()?,
            setlists: self.music_records()?,
            songs: self.music_records()?,
        })
    }

    /// The setlist edit records alone, by item.
    pub fn setlists(&self) -> Result<BTreeMap<crate::archive::ItemId, Setlist>> {
        self.music_records()
    }

    /// The person's songs alone, without the setlist records.
    pub fn user_songs(&self) -> Result<BTreeMap<UserSongId, UserSong>> {
        self.music_records()
    }

    fn music_records<R: MusicRecord>(&self) -> Result<BTreeMap<R::Id, R>> {
        let mut statement = self
            .db
            .prepare_cached("SELECT record FROM music WHERE kind = ?1")?;
        let mut rows = statement.query([R::KIND])?;
        let mut records = BTreeMap::new();
        while let Some(row) = rows.next()? {
            let record: R = serde_json::from_str(&row.get::<_, String>(0)?)?;
            record.validate()?;
            records.insert(record.id(), record);
        }
        Ok(records)
    }

    pub(crate) fn save_music<R: MusicRecord>(
        &mut self,
        archive: ArchiveId,
        record: &R,
    ) -> Result<()>
    where
        R::Id: ToString,
    {
        // The person's songs reach the lines through the catalog's stamp.
        if R::KIND != UserSong::KIND {
            self.touch_song_lines(record.id().to_string());
        }
        let tx = self.write()?;
        require_archive(&tx, archive)?;
        put(&tx, record)?;
        Ok(tx.commit()?)
    }
}
