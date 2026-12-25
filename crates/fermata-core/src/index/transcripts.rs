//! The `transcript_segments` search cache: every segment of each item's transcript records and
//! every cue of its caption files, as the Archive last held them. Disposable: an item whose stamp
//! differs is read again. Placement and hiding apply when the rows are read, since they follow
//! the item's record.
//!
//! `transcript_grams` indexes each row's folded text joined with the next row's as overlapping
//! pairs of letters and digits, so a word of any length narrows a search to the rows that may
//! hold it before `instr` checks them. A single character finds the pairs it starts, and each
//! row's last character stands alone for it.

use std::borrow::Cow;
use std::collections::HashMap;

use rusqlite::{OptionalExtension, params, params_from_iter};

use super::{BTreeMap, BTreeSet, Catalog, Result, Transaction, Workspace, require_archive};
use crate::archive::{
    ArchiveId, Cached, EditSegment, ItemId, Segment, TranscriptSegmentId, TranscriptSource,
    TranscriptSpan,
};
use crate::library::fold;
use crate::transcripts::captions::Cue;
use crate::transcripts::{self, Pick};

/// Added by schema 20, which replaced schema 18's tables.
pub(super) const SCHEMA: &str = "
    DROP TABLE IF EXISTS transcript_grams;
    DROP TABLE IF EXISTS transcript_segments;
    DROP TABLE IF EXISTS transcripts;
    CREATE TABLE transcripts (
        item TEXT PRIMARY KEY,
        stamp TEXT NOT NULL,
        generated INTEGER NOT NULL,
        source TEXT,
        fermata INTEGER NOT NULL,
        deferred INTEGER NOT NULL,
        captions TEXT NOT NULL
    ) STRICT;
    CREATE TABLE transcript_segments (
        item TEXT NOT NULL REFERENCES transcripts (item) ON DELETE CASCADE,
        position INTEGER NOT NULL,
        caption TEXT,
        edit TEXT,
        version TEXT,
        start REAL NOT NULL,
        finish REAL NOT NULL,
        text TEXT NOT NULL,
        folded TEXT NOT NULL,
        shown INTEGER NOT NULL,
        next INTEGER,
        PRIMARY KEY (item, position)
    ) STRICT;
    CREATE VIRTUAL TABLE transcript_grams USING fts5(
        grams,
        content = '',
        contentless_delete = 1,
        tokenize = 'unicode61 remove_diacritics 0 categories ''L* N* M* So Co''',
        prefix = '1'
    );
";

/// An item's cached transcript records and caption files.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CachedTranscript {
    /// The person's choice.
    pub source: Option<TranscriptSource>,
    /// The segments of a successful run, in their order, or `None` without one.
    pub generated: Option<Vec<Segment>>,
    /// The person's segments.
    pub edits: Vec<EditSegment>,
    /// Each caption file's name and cues on its own seconds, in the item's order.
    pub captions: Vec<(String, Vec<Cue>)>,
}

/// What search needs to know of an item's cached transcripts before it reads any row.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct TranscriptHead {
    pub source: Option<TranscriptSource>,
    /// Fermata's transcript has a segment with text.
    pub fermata: bool,
    /// Which of Fermata's segments are shown and which follow each other depends on the maps,
    /// so search works it out as it reads them.
    pub deferred: bool,
    /// The caption files that hold rows.
    pub captions: Vec<String>,
}

/// An item's source: a caption file, or `None` for Fermata's transcript.
pub(crate) type Source = (ItemId, Option<String>);

/// A cached row as search reads it, with its text folded.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SearchRow {
    pub edit: Option<TranscriptSegmentId>,
    pub span: TranscriptSpan,
    pub text: String,
    pub folded: String,
    /// The text and folded text of the next row of its source on its clock, where read with it.
    pub next: Option<(String, String)>,
}

/// Drops the rows of items whose records changed or left the catalog since they were cached.
pub(super) fn rebuild(tx: &Transaction, catalog: &Catalog) -> Result<()> {
    for (item, stamp) in stamps(tx)? {
        if catalog.transcripts.get(&item) != Some(&stamp) {
            delete(tx, &item.to_string())?;
        }
    }
    Ok(())
}

/// Drops the item's rows and their grams.
fn delete(tx: &Transaction, item: &str) -> Result<()> {
    tx.prepare_cached(
        "DELETE FROM transcript_grams WHERE rowid IN
         (SELECT rowid FROM transcript_segments WHERE item = ?1)",
    )?
    .execute([item])?;
    tx.prepare_cached("DELETE FROM transcripts WHERE item = ?1")?
        .execute([item])?;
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

/// Generated segments count from 0, the cues of each caption file from the next multiple of this,
/// and the person's segments from [`EDITS`]. Each source has positions of its own, so a segment
/// more or less in one moves no row of another.
const CAPTIONS: i64 = 1 << 32;
const EDITS: i64 = 1 << 48;

/// A row of `transcript_segments` without its item and position.
#[derive(PartialEq)]
struct Row<'a> {
    caption: Option<Cow<'a, str>>,
    edit: Option<String>,
    version: Option<String>,
    start: f64,
    finish: f64,
    text: Cow<'a, str>,
    folded: String,
    /// Whether search finds it.
    shown: bool,
    /// Position of the row that follows it in its source.
    next: Option<i64>,
}

impl<'a> Row<'a> {
    fn new(span: TranscriptSpan, text: &'a str) -> Self {
        Self {
            caption: None,
            edit: None,
            version: span.version().map(|version| version.to_string()),
            start: span.start(),
            finish: span.end(),
            text: text.into(),
            folded: fold(text),
            shown: true,
            next: None,
        }
    }
}

/// An item's rows by position.
#[derive(Default)]
struct Rows<'a> {
    rows: BTreeMap<i64, Row<'a>>,
    /// As in [`TranscriptHead`].
    deferred: bool,
}

impl<'a> Rows<'a> {
    /// The rows of `read`. A cue is followed by the next cue of its file. Fermata's segments are
    /// shown and followed as [`transcripts::shown_sequence`] says, unless the person's hide across
    /// clocks, when that waits for the maps and search works it out as it reads them.
    fn of(read: &'a Cached) -> Self {
        let generated = (read.transcript.generated.as_ref()).map_or(&[][..], |run| &run.segments);
        let edits = (read.transcript.edits.as_ref()).map_or(&[][..], |edits| &edits.segments);
        let mut rows: BTreeMap<i64, Row> = (0..)
            .zip(generated)
            .map(|(at, segment)| (at, Row::new(segment.span(), &segment.text)))
            .collect();
        for (from, (file, cues)) in (1..).map(|file| file * CAPTIONS).zip(&read.captions) {
            rows.extend((from..).zip(cues).map(|(at, cue)| {
                let row = Row {
                    caption: Some(file.into()),
                    next: (at + 1 < from + cues.len() as i64).then_some(at + 1),
                    ..Row::new(TranscriptSpan::new(cue.start, cue.end, None), &cue.text)
                };
                (at, row)
            }));
        }
        rows.extend((EDITS..).zip(edits).map(|(at, segment)| {
            let row = Row {
                edit: Some(segment.id().to_string()),
                ..Row::new(segment.span(), &segment.text)
            };
            (at, row)
        }));
        let deferred = transcripts::hides_across_clocks(generated, edits);
        if !deferred {
            for row in rows.values_mut().filter(|row| row.caption.is_none()) {
                row.shown = false;
            }
            let position = |pick| match pick {
                Pick::Generated(at) => at as i64,
                Pick::Edited(at) => EDITS + at as i64,
            };
            for (pick, next) in transcripts::shown_sequence(&read.item, generated, edits) {
                if let Some(row) = rows.get_mut(&position(pick)) {
                    row.shown = true;
                    row.next = next.map(position);
                }
            }
        }
        Self { rows, deferred }
    }

    /// The item's rows as cached, and the rowid of each by its position.
    fn cached(tx: &Transaction, item: &str) -> Result<(Self, HashMap<i64, i64>)> {
        let mut cached = Self::default();
        let mut rowids = HashMap::new();
        let deferred = tx
            .prepare_cached("SELECT deferred FROM transcripts WHERE item = ?1")?
            .query_row([item], |row| row.get(0))
            .optional()?;
        let Some(deferred) = deferred else {
            return Ok((cached, rowids));
        };
        cached.deferred = deferred;
        let mut statement = tx.prepare_cached(
            "SELECT position, caption, edit, version, start, finish, text, folded, shown, next, rowid
             FROM transcript_segments WHERE item = ?1",
        )?;
        let mut rows = statement.query([item])?;
        while let Some(row) = rows.next()? {
            let position = row.get(0)?;
            rowids.insert(position, row.get(10)?);
            let row = Row {
                caption: row.get::<_, Option<String>>(1)?.map(Cow::Owned),
                edit: row.get(2)?,
                version: row.get(3)?,
                start: row.get(4)?,
                finish: row.get(5)?,
                text: Cow::Owned(row.get(6)?),
                folded: row.get(7)?,
                shown: row.get(8)?,
                next: row.get(9)?,
            };
            cached.rows.insert(position, row);
        }
        Ok((cached, rowids))
    }

    /// The folded texts whose grams `transcript_grams` holds for `row`: its own and the next
    /// row's. `None` when search finds the row without them or not at all.
    fn indexed<'b>(&'b self, row: &'b Row) -> Option<[&'b str; 2]> {
        let indexed = row.shown && (row.caption.is_some() || !self.deferred);
        indexed.then(|| {
            let next = row.next.and_then(|next| self.rows.get(&next));
            [row.folded.as_str(), next.map_or("", |next| &next.folded)]
        })
    }

    /// Whether Fermata's transcript shows a segment with text, or may once the maps say.
    fn fermata(&self) -> bool {
        (self.rows.values()).any(|row| {
            row.caption.is_none() && (row.shown || self.deferred) && !row.text.trim().is_empty()
        })
    }
}

/// Makes the item's cached rows those of `read`, or drops them. Writes only the rows and the grams
/// that differ. The item's row in `transcripts` stays, because deleting it deletes the others.
fn put_transcript(tx: &Transaction, item: ItemId, read: Option<&Cached>) -> Result<()> {
    let item = item.to_string();
    let Some(read) = read else {
        return delete(tx, &item);
    };
    let transcript = &read.transcript;
    let source = (transcript.edits.as_ref()).and_then(|edits| edits.source.clone());
    let captions: Vec<&str> = (read.captions.iter())
        .filter(|(_, cues)| !cues.is_empty())
        .map(|(file, _)| file.as_str())
        .collect();
    let rows = Rows::of(read);
    let (cached, rowids) = Rows::cached(tx, &item)?;
    tx.prepare_cached(
        "INSERT INTO transcripts (item, stamp, generated, source, fermata, deferred, captions)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
         ON CONFLICT (item) DO UPDATE SET stamp = excluded.stamp, generated = excluded.generated,
            source = excluded.source, fermata = excluded.fermata, deferred = excluded.deferred,
            captions = excluded.captions",
    )?
    .execute(params![
        item,
        read.stamp,
        transcript.generated.is_some(),
        source.map(String::from),
        rows.fermata(),
        rows.deferred,
        serde_json::to_string(&captions)?,
    ])?;
    let mut put = tx.prepare_cached(
        "INSERT INTO transcript_segments
         (item, position, caption, edit, version, start, finish, text, folded, shown, next)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
         ON CONFLICT (item, position) DO UPDATE SET caption = excluded.caption,
            edit = excluded.edit, version = excluded.version, start = excluded.start,
            finish = excluded.finish, text = excluded.text, folded = excluded.folded,
            shown = excluded.shown, next = excluded.next",
    )?;
    let mut remove = tx.prepare_cached("DELETE FROM transcript_segments WHERE rowid = ?1")?;
    let mut index =
        tx.prepare_cached("INSERT INTO transcript_grams (rowid, grams) VALUES (?1, ?2)")?;
    let mut unindex = tx.prepare_cached("DELETE FROM transcript_grams WHERE rowid = ?1")?;
    for (position, row) in &rows.rows {
        let before = cached.rows.get(position);
        if before != Some(row) {
            put.execute(params![
                item,
                position,
                row.caption,
                row.edit,
                row.version,
                row.start,
                row.finish,
                row.text,
                row.folded,
                row.shown,
                row.next,
            ])?;
        }
        let rowid = (rowids.get(position).copied()).unwrap_or_else(|| tx.last_insert_rowid());
        // The next row's text may differ where the row itself does not.
        let (before, now) = (
            before.and_then(|row| cached.indexed(row)),
            rows.indexed(row),
        );
        if before == now {
            continue;
        }
        if before.is_some() {
            unindex.execute([rowid])?;
        }
        if let Some(texts) = now {
            index.execute(params![rowid, grams(&texts.concat())])?;
        }
    }
    for (position, row) in &cached.rows {
        if rows.rows.contains_key(position) {
            continue;
        }
        if cached.indexed(row).is_some() {
            unindex.execute([rowids[position]])?;
        }
        remove.execute([rowids[position]])?;
    }
    Ok(())
}

/// Letters and digits of `text` in overlapping pairs, then its last one alone, as
/// `transcript_grams` holds them.
pub(super) fn grams(text: &str) -> String {
    let kept: Vec<char> = text.chars().filter(|c| c.is_alphanumeric()).collect();
    let mut grams = pairs(&kept);
    if let Some(last) = kept.last() {
        grams.push(' ');
        grams.push(*last);
    }
    grams
}

fn pairs(kept: &[char]) -> String {
    let mut pairs = String::new();
    for pair in kept.windows(2) {
        if !pairs.is_empty() {
            pairs.push(' ');
        }
        pairs.extend(pair);
    }
    pairs
}

/// A `transcript_grams` query for rows whose grams may hold every word: a phrase of each word's
/// pairs, or a prefix for a word of one letter or digit. `None` when no word has one, so the
/// index narrows nothing.
pub(super) fn grams_query(words: &[&str]) -> Option<String> {
    let phrases: Vec<String> = (words.iter())
        .filter_map(|word| {
            let kept: Vec<char> = word.chars().filter(|c| c.is_alphanumeric()).collect();
            match kept.as_slice() {
                [] => None,
                [single] => Some(format!("\"{single}\"*")),
                _ => Some(format!("\"{}\"", pairs(&kept))),
            }
        })
        .collect();
    (!phrases.is_empty()).then(|| phrases.join(" AND "))
}

/// `instr` conditions that every word, bound from `?{from}`, is in `text`.
fn all_in(text: &str, words: usize, from: usize) -> String {
    (from..from + words)
        .map(|at| format!("instr({text}, ?{at}) > 0"))
        .collect::<Vec<_>>()
        .join(" AND ")
}

/// Shown rows of table alias `s`, followed by `n`, that are hits: every word, bound from `?{from}`, is
/// in the row, or in it joined with the next row while the next row alone does not hold them
/// all, which makes that one the hit.
fn hit(words: usize, from: usize) -> String {
    let next = "coalesce(n.folded, '')";
    // The row alone is checked first, which settles most rows that hold a common word.
    format!(
        "s.shown AND (({}) OR ({} AND NOT ({})))",
        all_in("s.folded", words, from),
        all_in(&format!("s.folded || {next}"), words, from),
        all_in(next, words, from),
    )
}

/// Narrows rows of alias `s` through `transcript_grams` with the query bound at `?{at}`.
fn narrowed(query: Option<&String>, at: usize) -> String {
    match query {
        Some(_) => format!(
            "s.rowid IN (SELECT rowid FROM transcript_grams WHERE transcript_grams MATCH ?{at}) AND"
        ),
        None => String::new(),
    }
}

impl Workspace {
    /// The stamp of each item's cached transcripts.
    pub(crate) fn transcript_stamps(&self) -> Result<BTreeMap<ItemId, String>> {
        stamps(&self.db)
    }

    /// Makes the cached rows of each item those of what was read with it, or drops them, in one
    /// transaction.
    pub(crate) fn save_transcripts<'a>(
        &mut self,
        archive: ArchiveId,
        read: impl IntoIterator<Item = (ItemId, Option<&'a Cached>)>,
    ) -> Result<()> {
        let tx = self.write()?;
        require_archive(&tx, archive)?;
        for (item, read) in read {
            put_transcript(&tx, item, read)?;
        }
        Ok(tx.commit()?)
    }

    /// The item's cached transcript, read without the Archive or the model. `None` when the
    /// Archive held neither a readable transcript record nor a caption file for it.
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
            ..CachedTranscript::default()
        };
        let mut statement = self.db.prepare_cached(
            "SELECT caption, edit, version, start, finish, text FROM transcript_segments
             WHERE item = ?1 ORDER BY position",
        )?;
        let mut rows = statement.query([&id])?;
        while let Some(row) = rows.next()? {
            let version = (row.get::<_, Option<String>>(2)?)
                .map(|version| version.parse())
                .transpose()?;
            let span = TranscriptSpan::new(row.get(3)?, row.get(4)?, version);
            let text: String = row.get(5)?;
            match (
                row.get::<_, Option<String>>(0)?,
                row.get::<_, Option<String>>(1)?,
            ) {
                (Some(file), _) => {
                    let cue = Cue {
                        start: span.start(),
                        end: span.end(),
                        text,
                    };
                    match cached.captions.last_mut() {
                        Some((last, cues)) if *last == file => cues.push(cue),
                        _ => cached.captions.push((file, vec![cue])),
                    }
                }
                (None, Some(edit)) => {
                    let edit: TranscriptSegmentId = edit.parse()?;
                    cached.edits.push(EditSegment::with_id(edit, span, text));
                }
                (None, None) => {
                    (cached.generated.get_or_insert_default()).push(Segment::new(span, text));
                }
            }
        }
        Ok(Some(cached))
    }

    /// What search needs of the cached transcripts of `items`, and of every item whose Fermata
    /// transcript it works out itself, since [`Self::transcript_hit_counts`] leaves those out.
    pub(crate) fn transcript_heads(
        &self,
        items: &BTreeSet<ItemId>,
    ) -> Result<BTreeMap<ItemId, TranscriptHead>> {
        let mut statement = self.db.prepare_cached(
            "SELECT item, source, fermata, deferred, captions FROM transcripts
             WHERE (deferred AND fermata) OR item IN (SELECT value FROM json_each(?1))",
        )?;
        let mut rows = statement.query([serde_json::to_string(items)?])?;
        let mut found = BTreeMap::new();
        while let Some(row) = rows.next()? {
            found.insert(
                row.get::<_, String>(0)?.parse()?,
                TranscriptHead {
                    source: row.get::<_, Option<String>>(1)?.map(TranscriptSource::from),
                    fermata: row.get(2)?,
                    deferred: row.get(3)?,
                    captions: serde_json::from_str(&row.get::<_, String>(4)?)?,
                },
            );
        }
        Ok(found)
    }

    /// How many rows of each item's source hold every folded word, alone or joined with the
    /// next row, as [`hit`] counts them. `None` names Fermata's transcript, which is left out
    /// for deferred items.
    pub(crate) fn transcript_hit_counts(
        &self,
        words: &[&str],
    ) -> Result<Vec<(ItemId, Option<String>, u32)>> {
        let query = grams_query(words);
        let mut statement = self.db.prepare_cached(&format!(
            "SELECT s.item, s.caption, count(*) FROM transcript_segments s
             LEFT JOIN transcript_segments n ON n.item = s.item AND n.position = s.next
             WHERE {} {} AND (s.caption IS NOT NULL
                OR s.item NOT IN (SELECT item FROM transcripts WHERE deferred))
             GROUP BY s.item, s.caption",
            narrowed(query.as_ref(), words.len() + 1),
            hit(words.len(), 1),
        ))?;
        let bound = (words.iter().map(|word| (*word).to_owned())).chain(query);
        let mut rows = statement.query(params_from_iter(bound))?;
        let mut found = Vec::new();
        while let Some(row) = rows.next()? {
            found.push((row.get::<_, String>(0)?.parse()?, row.get(1)?, row.get(2)?));
        }
        Ok(found)
    }

    /// The rows of each item's source in `sources` that [`Self::transcript_hit_counts`] counts,
    /// in their order, each with the row that follows it.
    /// `narrow` reads them through `transcript_grams`, which costs more than reading every row
    /// of a few items when the words are common.
    pub(crate) fn transcript_hits(
        &self,
        sources: &[Source],
        words: &[&str],
        narrow: bool,
    ) -> Result<HashMap<Source, Vec<SearchRow>>> {
        if sources.is_empty() {
            return Ok(HashMap::new());
        }
        let query = grams_query(words).filter(|_| narrow);
        let at = words.len();
        let mut statement = self.db.prepare_cached(&format!(
            "SELECT s.item, s.caption, s.version, s.start, s.finish, s.text, s.folded,
                n.text, n.folded
             FROM transcript_segments s
             LEFT JOIN transcript_segments n ON n.item = s.item AND n.position = s.next
             WHERE {} s.item IN (SELECT value FROM json_each(?{})) AND {}
             ORDER BY s.item, s.position",
            narrowed(query.as_ref(), at + 2),
            at + 1,
            hit(at, 1)
        ))?;
        let items: Vec<String> = sources.iter().map(|(item, _)| item.to_string()).collect();
        let bound = (words.iter().map(|word| (*word).to_owned()))
            .chain([serde_json::to_string(&items)?])
            .chain(query);
        let mut found: HashMap<_, Vec<SearchRow>> = (sources.iter().cloned())
            .map(|source| (source, Vec::new()))
            .collect();
        let mut rows = statement.query(params_from_iter(bound))?;
        while let Some(row) = rows.next()? {
            let source = (row.get::<_, String>(0)?.parse()?, row.get(1)?);
            let Some(hits) = found.get_mut(&source) else {
                continue;
            };
            let version = (row.get::<_, Option<String>>(2)?)
                .map(|version| version.parse())
                .transpose()?;
            let next = match (row.get(7)?, row.get(8)?) {
                (Some(text), Some(folded)) => Some((text, folded)),
                _ => None,
            };
            hits.push(SearchRow {
                edit: None,
                span: TranscriptSpan::new(row.get(3)?, row.get(4)?, version),
                text: row.get(5)?,
                folded: row.get(6)?,
                next,
            });
        }
        Ok(found)
    }

    /// Every row of the item's Fermata transcript, generated segments first, without what
    /// follows them.
    pub(crate) fn fermata_rows(&self, item: ItemId) -> Result<Vec<SearchRow>> {
        let mut statement = self.db.prepare_cached(
            "SELECT edit, version, start, finish, text, folded FROM transcript_segments
             WHERE item = ?1 AND caption IS NULL ORDER BY position",
        )?;
        let mut rows = statement.query([item.to_string()])?;
        let mut found = Vec::new();
        while let Some(row) = rows.next()? {
            let edit = (row.get::<_, Option<String>>(0)?)
                .map(|edit| edit.parse())
                .transpose()?;
            let version = (row.get::<_, Option<String>>(1)?)
                .map(|version| version.parse())
                .transpose()?;
            found.push(SearchRow {
                edit,
                span: TranscriptSpan::new(row.get(2)?, row.get(3)?, version),
                text: row.get(4)?,
                folded: row.get(5)?,
                next: None,
            });
        }
        Ok(found)
    }
}

#[cfg(test)]
#[path = "transcripts_tests.rs"]
mod tests;
