//! An attempt survives cancellation and restart. Only a successful run replaces a result.
use super::{Result, Workspace};
use crate::archive::VersionId;
use crate::music::detection::Analysis;
use crate::music::tracks::Analyzed;
use std::collections::HashMap;

use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};

pub(super) const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS singing_audio(
        input TEXT NOT NULL, revision TEXT NOT NULL, result TEXT,
        PRIMARY KEY(input, revision)
    ) STRICT;
";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AudioInput {
    // Version IDs already identify immutable files, including imports.
    Local(VersionId),
    Remote {
        video: String,
        duration: Option<u32>,
    },
}

impl AudioInput {
    fn key(&self) -> (String, String) {
        match self {
            Self::Local(id) => (format!("media:{id}"), "1".into()),
            Self::Remote { video, duration } => (
                format!("vod:{video}"),
                duration.map_or_else(String::new, |d| d.to_string()),
            ),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct AudioResult {
    pub model_version: u32,
    pub audio: Analysis,
}

impl Workspace {
    /// Saved audio results of the item, in order of trust: the representative, the other versions,
    /// then the online video, where its length is near `remote`.
    pub fn track_audio(
        &self,
        record: &crate::archive::Item,
        remote: Option<f64>,
    ) -> Result<Vec<(Analyzed, Analysis)>> {
        let mut versions: Vec<_> = record.versions().iter().collect();
        versions.sort_by_key(|v| record.representative().is_none_or(|r| r.id != v.id));
        let mut found = Vec::new();
        for version in versions {
            let input = AudioInput::Local(version.id);
            if let Some(result) = self.audio_result(&input, None)? {
                found.push((Analyzed::Version(version.id), result.audio));
            }
        }
        if let Some(source) = record.youtube_source() {
            let input = AudioInput::Remote {
                video: source.id.clone(),
                duration: record.duration,
            };
            if let Some(result) = self.audio_result(&input, remote)? {
                found.push((Analyzed::Remote, result.audio));
            }
        }
        Ok(found)
    }

    pub fn automatic_detection(&self) -> Result<bool> {
        Ok(self.setting("automatic_detection")?.as_deref() != Some("off"))
    }

    /// Read only candidates. The caller checks the current Archive tag, representative
    /// and file availability again before claiming the input.
    pub fn pending_audio(&self) -> Result<Vec<crate::archive::ItemId>> {
        let mut query = self.db.prepare_cached(
            "SELECT c.item FROM setlist_checks c JOIN items i ON i.id=c.item
             WHERE json_extract(c.record,'$.on') AND NOT json_extract(c.record,'$.airing')
               AND json_extract(i.record,'$.representative') IS NOT NULL
               AND NOT EXISTS (SELECT 1 FROM singing_audio a WHERE a.revision='1'
                 AND a.input='media:' || json_extract(i.record,'$.representative'))
             ORDER BY c.item",
        )?;
        let rows = query.query_map([], |r| r.get::<_, String>(0))?;
        rows.map(|row| Ok(row?.parse()?)).collect()
    }

    pub fn audio_attempted(&self, input: &AudioInput) -> Result<bool> {
        self.db
            .query_one(
                "SELECT EXISTS(SELECT 1 FROM singing_audio WHERE input=? AND revision=?)",
                input.key(),
                |r| r.get(0),
            )
            .map_err(Into::into)
    }

    /// Claim before fetching or decoding. No automatic retries even when the process exits.
    pub fn begin_audio(&mut self, input: &AudioInput, manual: bool) -> Result<bool> {
        let inserted = self.db.execute(
            "INSERT OR IGNORE INTO singing_audio(input,revision) VALUES (?,?)",
            input.key(),
        )?;
        Ok(inserted == 1 || manual)
    }

    pub fn save_audio(&mut self, input: &AudioInput, result: &AudioResult) -> Result<()> {
        let (key, revision) = input.key();
        self.db.execute(
            "INSERT INTO singing_audio (input, revision, result) VALUES (?,?,?)
             ON CONFLICT(input,revision) DO UPDATE SET result=excluded.result",
            params![key, revision, serde_json::to_string(result)?],
        )?;
        Ok(())
    }

    pub fn audio_result(
        &self,
        input: &AudioInput,
        embed_seconds: Option<f64>,
    ) -> Result<Option<AudioResult>> {
        let json:Option<String>=self.db.query_row(
            "SELECT result FROM singing_audio WHERE input=? AND revision=? AND result IS NOT NULL",
            input.key(),
            |r| r.get(0),
        ).optional()?;
        let result: Option<AudioResult> = json.map(|s| serde_json::from_str(&s)).transpose()?;
        Ok(result.filter(|r| {
            matches!(input, AudioInput::Local(_))
                || embed_seconds.is_none_or(|s| (s - r.audio.duration).abs() <= 5.0)
        }))
    }
}

/// Saved audio results, read at once for counts across many items.
#[derive(Debug, Default)]
pub struct AudioResults(HashMap<(String, String), Analysis>);

impl AudioResults {
    pub fn get(&self, input: &AudioInput) -> Option<&Analysis> {
        self.0.get(&input.key())
    }
}

impl Workspace {
    /// The saved results of `inputs`.
    pub fn audio_results(
        &self,
        inputs: impl IntoIterator<Item = AudioInput>,
    ) -> Result<AudioResults> {
        let inputs: Vec<String> = inputs.into_iter().map(|input| input.key().0).collect();
        let mut query = self.db.prepare(
            "SELECT input, revision, result FROM singing_audio
             WHERE result IS NOT NULL AND input IN (SELECT value FROM json_each(?1))",
        )?;
        let mut rows = query.query([serde_json::to_string(&inputs)?])?;
        let mut found = HashMap::new();
        while let Some(row) = rows.next()? {
            let result: AudioResult = serde_json::from_str(&row.get::<_, String>(2)?)?;
            found.insert((row.get(0)?, row.get(1)?), result.audio);
        }
        Ok(AudioResults(found))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn upgrade_attempts_and_manual_replacement() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("test.db");
        let w = Workspace::open(&path).unwrap();
        w.db.execute_batch("DROP TABLE singing_audio; PRAGMA user_version=16;")
            .unwrap();
        drop(w);
        let mut w = Workspace::open(&path).unwrap();
        assert!(w.automatic_detection().unwrap());
        let input = AudioInput::Remote {
            video: "synthetic".into(),
            duration: Some(60),
        };
        assert!(w.begin_audio(&input, false).unwrap());
        drop(w);
        let mut w = Workspace::open(&path).unwrap();
        assert!(!w.begin_audio(&input, false).unwrap());
        for version in [2, 3] {
            assert!(w.begin_audio(&input, true).unwrap());
            let result = AudioResult {
                model_version: version,
                audio: Analysis {
                    duration: 60.0,
                    spans: vec![],
                },
            };
            w.save_audio(&input, &result).unwrap();
            assert!(!w.begin_audio(&input, false).unwrap());
            assert!(w.begin_audio(&input, true).unwrap());
            w.set_setting("automatic_detection", "off").unwrap();
            assert!(!w.automatic_detection().unwrap());
            assert_eq!(w.audio_result(&input, Some(65.0)).unwrap(), Some(result));
            assert_eq!(w.audio_result(&input, Some(66.0)).unwrap(), None);
        }
        let revised = AudioInput::Remote {
            video: "synthetic".into(),
            duration: Some(70),
        };
        assert!(!w.audio_attempted(&revised).unwrap());
    }
}
