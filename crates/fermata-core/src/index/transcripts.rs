//! The `transcript_segments` search cache: every segment of each item's transcript records, as
//! the Archive last held them. Disposable: an item whose records' stamp differs is read again.
//! Placement and hiding apply when the rows are read, since they follow the item's record.

use rusqlite::params;

use super::{BTreeMap, Catalog, Result, Transaction, Workspace, require_archive};
use crate::archive::{
    EditSegment, ItemId, Segment, Transcript, TranscriptSegmentId, TranscriptSource, TranscriptSpan,
};

/// Added by schema 18.
pub(super) const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS transcripts (item TEXT PRIMARY KEY, stamp TEXT NOT NULL, source TEXT) STRICT;
    CREATE TABLE IF NOT EXISTS transcript_segments (
        item TEXT NOT NULL REFERENCES transcripts (item) ON DELETE CASCADE,
        position INTEGER NOT NULL,
        edit TEXT,
        version TEXT,
        start REAL NOT NULL,
        finish REAL NOT NULL,
        text TEXT NOT NULL,
        PRIMARY KEY (item, position)
    ) STRICT;
";

/// An item's cached transcript: the generated segments in their order, then the person's.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CachedTranscript {
    pub source: Option<TranscriptSource>,
    pub generated: Vec<Segment>,
    pub edits: Vec<EditSegment>,
}

impl From<&Transcript> for CachedTranscript {
    fn from(transcript: &Transcript) -> Self {
        let edits = transcript.edits.as_ref();
        Self {
            source: edits.and_then(|edits| edits.source.clone()),
            generated: (transcript.generated.as_ref())
                .map(|generated| generated.segments.clone())
                .unwrap_or_default(),
            edits: edits
                .map(|edits| edits.segments.clone())
                .unwrap_or_default(),
        }
    }
}

/// Drops the rows of items whose records changed or left the catalog since they were cached.
pub(super) fn rebuild(tx: &Transaction, catalog: &Catalog) -> Result<()> {
    for (item, stamp) in stamps(tx)? {
        if catalog.transcripts.get(&item) != Some(&stamp) {
            tx.execute(
                "DELETE FROM transcripts WHERE item = ?1",
                [item.to_string()],
            )?;
        }
    }
    Ok(())
}

fn stamps(db: &rusqlite::Connection) -> Result<BTreeMap<ItemId, String>> {
    let mut statement = db.prepare_cached("SELECT item, stamp FROM transcripts")?;
    let mut rows = statement.query([])?;
    let mut found = BTreeMap::new();
    while let Some(row) = rows.next()? {
        found.insert(row.get::<_, String>(0)?.parse()?, row.get(1)?);
    }
    Ok(found)
}

impl Workspace {
    /// The stamp of each item's cached transcript records.
    pub(crate) fn transcript_stamps(&self) -> Result<BTreeMap<ItemId, String>> {
        stamps(&self.db)
    }

    /// Replaces the item's cached segments with `read`, or drops them.
    pub(crate) fn save_transcript(
        &mut self,
        archive: crate::archive::ArchiveId,
        item: ItemId,
        read: Option<&(String, Transcript)>,
    ) -> Result<()> {
        let tx = self.write()?;
        require_archive(&tx, archive)?;
        let id = item.to_string();
        tx.execute("DELETE FROM transcripts WHERE item = ?1", [&id])?;
        if let Some((stamp, transcript)) = read {
            let cached = CachedTranscript::from(transcript);
            tx.execute(
                "INSERT INTO transcripts (item, stamp, source) VALUES (?1, ?2, ?3)",
                params![id, stamp, cached.source.map(String::from)],
            )?;
            let mut insert = tx.prepare_cached(
                "INSERT INTO transcript_segments
                 (item, position, edit, version, start, finish, text)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            )?;
            let generated =
                (cached.generated.iter()).map(|segment| (None, segment.span(), &segment.text));
            let edits = (cached.edits.iter()).map(|segment| {
                (
                    Some(segment.id().to_string()),
                    segment.span(),
                    &segment.text,
                )
            });
            for (position, (edit, span, text)) in generated.chain(edits).enumerate() {
                insert.execute(params![
                    id,
                    position as i64,
                    edit,
                    span.version().map(|version| version.to_string()),
                    span.start(),
                    span.end(),
                    text,
                ])?;
            }
        }
        Ok(tx.commit()?)
    }

    /// The item's cached transcript, read without the Archive or the model. `None` when the
    /// Archive held no readable transcript records for it.
    pub fn transcript(&self, item: ItemId) -> Result<Option<CachedTranscript>> {
        let id = item.to_string();
        let source: Option<Option<String>> = self
            .db
            .prepare_cached("SELECT source FROM transcripts WHERE item = ?1")?
            .query_row([&id], |row| row.get(0))
            .map(Some)
            .or_else(|error| match error {
                rusqlite::Error::QueryReturnedNoRows => Ok(None),
                error => Err(error),
            })?;
        let Some(source) = source else {
            return Ok(None);
        };
        let mut cached = CachedTranscript {
            source: source.map(TranscriptSource::from),
            ..CachedTranscript::default()
        };
        let mut statement = self.db.prepare_cached(
            "SELECT edit, version, start, finish, text FROM transcript_segments
             WHERE item = ?1 ORDER BY position",
        )?;
        let mut rows = statement.query([&id])?;
        while let Some(row) = rows.next()? {
            let version = (row.get::<_, Option<String>>(1)?)
                .map(|version| version.parse())
                .transpose()?;
            let span = TranscriptSpan::new(row.get(2)?, row.get(3)?, version);
            let text: String = row.get(4)?;
            match row.get::<_, Option<String>>(0)? {
                Some(edit) => {
                    let edit: TranscriptSegmentId = edit.parse()?;
                    cached.edits.push(EditSegment::with_id(edit, span, text));
                }
                None => cached.generated.push(Segment::new(span, text)),
            }
        }
        Ok(Some(cached))
    }
}
