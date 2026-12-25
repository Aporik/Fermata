//! Keeps what a model found about songs in the talk after them.

use rusqlite::{OptionalExtension, params};

use super::super::{Result, Transaction, Workspace};
use super::{
    LINE, MOMENT, MemoryItem, SAME_SOURCES, SAME_STAMP, STAMP, line, moment, put_moments, stamp,
};
use crate::archive::{ChannelId, ItemId};
use crate::memory::{MemoryLine, MemoryMoment, MemoryStamp, MomentKind, ReadAloudMatch};

/// Which model read an item's talk after songs, if any did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MemorySongTalkState {
    pub item: ItemId,
    pub stamp: MemoryStamp,
    pub song_talk_model: Option<String>,
}

/// What [`crate::memory::song_talk::extract_windows`] reads of an item, with the stamp to save its
/// results with.
pub type SongTalkInputs = (MemoryStamp, Vec<MemoryLine>, Vec<ReadAloudMatch>);

#[derive(Default)]
pub(super) struct Talked {
    pub model: Option<String>,
    pub moments: Vec<MemoryMoment>,
}

/// What stays of the item's song talk when `new` replaces it: all of it while its sources are the
/// same, with the Korean of the new lines.
pub(super) fn kept(tx: &Transaction, new: &MemoryItem) -> Result<Talked> {
    let (id, stamp) = (new.item.to_string(), new.stamp);
    let model: Option<Option<String>> = tx
        .prepare_cached(&format!(
            "SELECT song_talk_model FROM memory_items WHERE {SAME_SOURCES}"
        ))?
        .query_row(
            params![id, stamp.rules, stamp.transcript, stamp.inputs],
            |row| row.get(0),
        )
        .optional()?;
    let Some(model) = model else {
        return Ok(Talked::default());
    };
    let mut moments: Vec<MemoryMoment> = tx
        .prepare_cached(&format!(
            "SELECT {MOMENT} FROM memory_moments m WHERE m.item = ?1 AND m.kind = ?2
             ORDER BY m.idx"
        ))?
        .query_and_then([&id, MomentKind::SongTalk.key()], |row| moment(row, 0))?
        .collect::<Result<_>>()?;
    for one in &mut moments {
        let quoted = (new.talk.lines.iter())
            .find(|line| line.start_s.total_cmp(&one.t_s).is_eq() && line.text == one.quote);
        one.quote_ko = quoted.and_then(|line| line.text_ko.clone());
    }
    Ok(Talked { model, moments })
}

impl Workspace {
    /// Of each of the channel's shown items with talk after a song, newest first.
    pub fn memory_song_talk_state(&self, channel: ChannelId) -> Result<Vec<MemorySongTalkState>> {
        let items = self.newest_first(self.shown_memory(channel, None)?, |_| true)?;
        let mut statement = self.db.prepare_cached(&format!(
            "SELECT song_talk_model, {STAMP} FROM memory_items WHERE item = ?1 AND EXISTS (
                 SELECT 1 FROM memory_lines l
                 WHERE l.item = memory_items.item AND l.after_song IS NOT NULL
             )"
        ))?;
        (items.into_iter())
            .filter_map(|item| {
                let read = statement.query_row([item.to_string()], |row| {
                    Ok(MemorySongTalkState {
                        item,
                        song_talk_model: row.get(0)?,
                        stamp: stamp(row, 1)?,
                    })
                });
                read.optional().map_err(Into::into).transpose()
            })
            .collect()
    }

    pub fn memory_song_talk_inputs(&self, item: ItemId) -> Result<Option<SongTalkInputs>> {
        let id = item.to_string();
        // The rows must be of the stamp that is read with them.
        let _read = self.read()?;
        let stamp = self
            .db
            .prepare_cached(&format!("SELECT {STAMP} FROM memory_items WHERE item = ?1"))?
            .query_row([&id], |row| stamp(row, 0))
            .optional()?;
        let Some(stamp) = stamp else {
            return Ok(None);
        };
        let lines = self
            .db
            .prepare_cached(&format!(
                "SELECT {LINE} FROM memory_lines l WHERE l.item = ?1 ORDER BY l.idx"
            ))?
            .query_and_then([&id], |row| line(row, 0))?
            .collect::<Result<_>>()?;
        Ok(Some((stamp, lines, self.read_aloud_of(item)?)))
    }

    /// Replaces what was found about songs in the item, and records that `model` found it.
    /// `moments` are all [`MomentKind::SongTalk`]. Returns `false` and keeps nothing of them when
    /// the item was built from something other than `stamp` since.
    pub fn save_memory_song_talks(
        &mut self,
        item: ItemId,
        stamp: &MemoryStamp,
        model: &str,
        moments: &[MemoryMoment],
    ) -> Result<bool> {
        let id = item.to_string();
        let tx = self.write()?;
        let marked = tx.execute(
            &format!("UPDATE memory_items SET song_talk_model = ?6 WHERE {SAME_STAMP}"),
            params![
                id,
                stamp.rules,
                stamp.transcript,
                stamp.inputs,
                stamp.korean,
                model
            ],
        )?;
        if marked == 0 {
            return Ok(false);
        }
        tx.execute(
            "DELETE FROM memory_moments WHERE item = ?1 AND kind = ?2",
            [&id, MomentKind::SongTalk.key()],
        )?;
        put_moments(&tx, &id, moments)?;
        tx.commit()?;
        Ok(true)
    }
}
