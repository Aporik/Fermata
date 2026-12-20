//! The `transcript_segments` search cache: every segment of each item's transcript records, as
//! the Archive last held them. Disposable: an item whose records' stamp differs is read again.
//! Placement and hiding apply when the rows are read, since they follow the item's record.

use rusqlite::{OptionalExtension, params};

use super::{BTreeMap, Catalog, Result, Transaction, Workspace, require_archive};
use crate::archive::{
    EditSegment, ItemId, Segment, Transcript, TranscriptSegmentId, TranscriptSource, TranscriptSpan,
};

/// Added by schema 18.
pub(super) const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS transcripts (
        item TEXT PRIMARY KEY,
        stamp TEXT NOT NULL,
        generated INTEGER NOT NULL,
        source TEXT
    ) STRICT;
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

/// An item's cached transcript records.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CachedTranscript {
    /// The person's choice.
    pub source: Option<TranscriptSource>,
    /// The segments of a successful run, in their order, or `None` without one.
    pub generated: Option<Vec<Segment>>,
    /// The person's segments.
    pub edits: Vec<EditSegment>,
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
            let edits = transcript.edits.as_ref();
            let source = edits.and_then(|edits| edits.source.clone());
            tx.execute(
                "INSERT INTO transcripts (item, stamp, generated, source) VALUES (?1, ?2, ?3, ?4)",
                params![
                    id,
                    stamp,
                    transcript.generated.is_some(),
                    source.map(String::from)
                ],
            )?;
            let mut insert = tx.prepare_cached(
                "INSERT INTO transcript_segments
                 (item, position, edit, version, start, finish, text)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            )?;
            let generated = (transcript.generated.iter())
                .flat_map(|generated| &generated.segments)
                .map(|segment| (None, segment.span(), &segment.text));
            let edits = (edits.into_iter().flat_map(|edits| &edits.segments)).map(|segment| {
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
        let found: Option<(bool, Option<String>)> = self
            .db
            .prepare_cached("SELECT generated, source FROM transcripts WHERE item = ?1")?
            .query_row([&id], |row| Ok((row.get(0)?, row.get(1)?)))
            .optional()?;
        let Some((generated, source)) = found else {
            return Ok(None);
        };
        let mut cached = CachedTranscript {
            source: source.map(TranscriptSource::from),
            generated: generated.then(Vec::new),
            edits: Vec::new(),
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
                None => (cached.generated.get_or_insert_default()).push(Segment::new(span, text)),
            }
        }
        Ok(Some(cached))
    }
}
