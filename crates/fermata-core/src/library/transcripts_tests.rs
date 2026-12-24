use std::fs;

use jiff::Timestamp;
use tempfile::TempDir;

use super::*;
use crate::MediaKind;
use crate::archive::{
    Archive, Attachment, AttachmentKind, Channel, ChannelId, GeneratedTranscript, ItemId, Live,
    Origin, Published, SourceId, Span, SpeechModel, TranscriptEdits, TranscriptSpan, VersionId,
};

const SUBTITLES: &str = "subtitles.ja.srt";
const AUTOMATIC: &str = "automatic_captions.ja.vtt";

struct Fixture {
    archive: Archive,
    workspace: Workspace,
    channel: ChannelId,
    /// Last, because Windows cannot delete files that the fields above hold open.
    dir: TempDir,
}

fn at(second: i64) -> Timestamp {
    Timestamp::from_second(second).unwrap()
}

fn srt(cues: &[(&str, &str, &str)]) -> String {
    (cues.iter().enumerate())
        .map(|(at, (start, end, text))| format!("{}\n{start} --> {end}\n{text}\n\n", at + 1))
        .collect()
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let mut archive = Archive::create(dir.path().join("archive")).unwrap();
        let mut workspace = Workspace::open(dir.path().join("workspace.db")).unwrap();
        let channel = Channel::new("Creator", vec![SourceId::youtube("UC-creator")]);
        let _ = archive.create_channel(&channel, &mut workspace).unwrap();
        Self {
            archive,
            workspace,
            channel: channel.id(),
            dir,
        }
    }

    /// A broadcast that started at `second`, whose recording's map places its first 600 seconds
    /// on the item's clock when `saved`, with caption files of `(file, kind, text)`.
    fn broadcast(
        &mut self,
        video: &str,
        second: i64,
        saved: bool,
        captions: &[(&str, AttachmentKind, String)],
    ) -> (ItemId, Option<VersionId>) {
        let mut item = Item::new(video, Some(SourceId::youtube(video)));
        item.published = Some(Published::Exact { at: at(second) });
        let media = saved.then(|| {
            item.live = Some(Live::Settled);
            let mut staged = (self.archive)
                .stage_media(MediaKind::Video, Origin::Recording)
                .unwrap();
            fs::write(staged.path(), video).unwrap();
            staged.set_map(vec![Span {
                at: 0.0,
                broadcast: 0.0,
                length: 600.0,
                estimated: false,
            }]);
            staged
        });
        let attachments: Vec<_> = (captions.iter())
            .map(|(file, kind, text)| {
                let attachment = Attachment {
                    file: (*file).into(),
                    kind: kind.clone(),
                    chat: None,
                };
                let staged = self.archive.stage_attachment(attachment).unwrap();
                fs::write(staged.path(), text).unwrap();
                staged
            })
            .collect();
        let _ = (self.archive)
            .create_item(
                self.channel,
                &item,
                media.as_ref(),
                &attachments,
                &mut self.workspace,
            )
            .unwrap();
        (item.id(), media.map(|media| media.version().id))
    }

    fn record(&self, item: ItemId) -> Item {
        self.archive.catalog().items[&item].record.clone()
    }

    /// Saves a run over `version` with segments of `(start, end, text)` on its own seconds.
    fn generate(&mut self, item: ItemId, version: VersionId, segments: &[(f64, f64, &str)]) {
        let record = self.record(item);
        let model = SpeechModel {
            name: "haas".into(),
            version: 1,
        };
        let mut run = GeneratedTranscript::new(item, model, version, at(10), at(20));
        run.segments = (segments.iter())
            .map(|(start, end, text)| {
                let span = TranscriptSpan::on_version(&record, version, *start, *end);
                Segment::new(span, *text)
            })
            .collect();
        let _ = (self.archive)
            .save_generated_transcript(&run, &mut self.workspace)
            .unwrap();
    }

    fn edit(&mut self, item: ItemId, change: impl FnOnce(&mut TranscriptEdits)) {
        let mut draft = (self.archive.read_transcript(item).unwrap().edits)
            .unwrap_or_else(|| TranscriptEdits::new(item));
        change(&mut draft);
        let _ = (self.archive)
            .save_transcript_edits(&mut draft, at(30), &mut self.workspace)
            .unwrap();
    }

    fn search(&self, text: &str) -> TranscriptResults {
        search_transcripts(&self.workspace, &SearchScope::new(text)).unwrap()
    }

    /// Each hit's text with matches in brackets.
    fn texts(&self, text: &str) -> Vec<String> {
        (self.search(text).hits.iter()).map(bracketed).collect()
    }
}

fn bracketed(hit: &TranscriptHit) -> String {
    (hit.text.iter())
        .map(|part| {
            if part.marked {
                format!("[{}]", part.text)
            } else {
                part.text.clone()
            }
        })
        .collect()
}

#[test]
fn a_phrase_split_across_two_segments_is_found_once_at_the_first() {
    let mut f = Fixture::new();
    let (item, version) = f.broadcast("split", 1000, true, &[]);
    f.generate(
        item,
        version.unwrap(),
        &[
            (10.0, 12.0, "今日もありがとう"),
            (12.5, 14.0, "ございます"),
            (20.0, 21.0, "ございます、ありがとう"),
        ],
    );
    let found = f.search("アリガトウゴザイマス");
    assert_eq!(found.count, 1);
    let hit = &found.hits[0];
    assert_eq!(bracketed(hit), "今日も[ありがとう] [ございます]");
    assert_eq!((hit.start, hit.play), (Some(10.0), Some(Play::Local)));
    assert_eq!(hit.source, GENERATED);
    assert!(hit.joined);
    assert!(!f.search("今日").hits[0].joined);

    // Every word must be in one segment or in it joined with the next.
    assert_eq!(
        f.texts("今日 ございます"),
        ["[今日]もありがとう [ございます]"]
    );
    // A segment that holds every word alone is the hit, not the one before it.
    assert_eq!(f.texts("ございます、"), ["[ございます、]ありがとう"]);
    assert!(f.search("今日 ございます、").hits.is_empty());
}

/// `beyond` adds a segment past the recording's map, so it keeps the recording's own clock and
/// hiding waits for the maps.
fn hidden(beyond: bool) {
    let mut f = Fixture::new();
    let (item, version) = f.broadcast("hidden", 1000, true, &[]);
    let mut segments = vec![
        (10.0, 11.0, "こんに"),
        (11.0, 12.0, "秘密"),
        (12.0, 13.0, "ちは"),
        (20.0, 21.0, "直す前"),
    ];
    if beyond {
        segments.push((700.0, 701.0, "地図の外"));
    }
    f.generate(item, version.unwrap(), &segments);
    assert_eq!(f.texts("秘密"), ["[秘密]"]);
    f.edit(item, |draft| {
        let span = |start, end| TranscriptSpan::new(start, end, None);
        draft.segments.push(EditSegment::new(span(11.0, 12.0), ""));
        draft
            .segments
            .push(EditSegment::new(span(19.5, 21.5), "直した"));
    });
    assert!(f.search("秘密").hits.is_empty());
    assert!(f.search("直す前").hits.is_empty());
    assert_eq!(f.texts("直した"), ["[直した]"]);
    assert_eq!(f.texts("こんにちは"), ["[こんに] [ちは]"]);
    assert_eq!(f.search("こんにちは").count, 1);
}

#[test]
fn hidden_segments_are_not_found_and_join_their_neighbours() {
    hidden(false);
}

#[test]
fn hiding_across_clocks_is_worked_out_on_read() {
    hidden(true);
}

#[test]
fn only_the_items_that_hold_a_word_are_read() {
    let mut f = Fixture::new();
    let (found, version) = f.broadcast("found", 1000, true, &[]);
    f.generate(found, version.unwrap(), &[(1.0, 2.0, "月のうた")]);
    let (other, version) = f.broadcast("other", 2000, true, &[]);
    f.generate(other, version.unwrap(), &[(1.0, 2.0, "星のうた")]);
    let db = rusqlite::Connection::open(f.dir.path().join("workspace.db")).unwrap();
    db.execute(
        "UPDATE items SET record = '' WHERE id = ?1",
        [other.to_string()],
    )
    .unwrap();
    assert_eq!(f.texts("月"), ["[月]のうた"]);
    assert_eq!(f.search("海").count, 0);
    assert!(search_transcripts(&f.workspace, &SearchScope::new("うた")).is_err());
}

#[test]
fn captions_are_found_when_shown_and_place_on_their_clock() {
    let mut f = Fixture::new();
    let captions = srt(&[
        ("00:00:05,000", "00:00:07,000", "字幕のことば"),
        ("00:11:40,000", "00:11:42,000", "地図の外のことば"),
    ]);
    let subtitles = (
        SUBTITLES,
        AttachmentKind::Subtitles(Some("ja".into())),
        captions,
    );
    let (item, version) = f.broadcast("captioned", 1000, true, &[subtitles]);
    let found = f.search("ことば");
    assert_eq!(found.count, 2);
    assert!(found.hits.iter().all(|hit| hit.source == SUBTITLES));
    let placed: Vec<_> = (found.hits.iter())
        .map(|hit| (bracketed(hit), hit.start, hit.play))
        .collect();
    // Captions of media Fermata never downloaded count the item's clock.
    assert_eq!(
        placed,
        [
            ("字幕の[ことば]".to_owned(), Some(5.0), Some(Play::Local)),
            (
                "地図の外の[ことば]".to_owned(),
                Some(700.0),
                Some(Play::Local)
            ),
        ]
    );

    // Fermata's transcript shows over captions, unless the person chose the captions.
    f.generate(item, version.unwrap(), &[(1.0, 2.0, "音声のことば")]);
    assert_eq!(f.texts("ことば"), ["音声の[ことば]"]);
    assert_eq!(f.search("ことば").hits[0].source, GENERATED);
    f.edit(item, |draft| {
        draft.source = Some(TranscriptSource::Caption(SUBTITLES.into()));
    });
    let found = f.search("ことば");
    assert_eq!(found.count, 2);
    assert!(found.hits.iter().all(|hit| hit.source == SUBTITLES));
}

#[test]
fn an_unplaced_time_is_found_without_a_place_to_play() {
    let mut f = Fixture::new();
    let (item, version) = f.broadcast("unplaced", 1000, true, &[]);
    f.generate(item, version.unwrap(), &[(700.0, 702.0, "地図の外")]);
    let hit = &f.search("地図").hits[0];
    assert_eq!((hit.start, hit.remote, hit.play), (None, None, None));
}

#[test]
fn an_item_without_saved_media_plays_its_captions_online() {
    let mut f = Fixture::new();
    let vtt = "WEBVTT\n\n00:01:40.000 --> 00:01:42.000\n自動の字幕\n".to_owned();
    let automatic = (
        AUTOMATIC,
        AttachmentKind::AutomaticCaptions("ja".into()),
        vtt,
    );
    let _ = f.broadcast("online", 1000, false, &[automatic]);
    let hit = &f.search("自動").hits[0];
    assert_eq!(
        (hit.start, hit.remote, hit.play),
        (None, Some(100.0), Some(Play::Online))
    );
    assert_eq!(hit.item.media, super::super::MediaState::MetadataOnly);
    assert_eq!(hit.source, AUTOMATIC);
}

#[test]
fn hits_come_newest_broadcast_first_then_by_start_up_to_the_limit() {
    let mut f = Fixture::new();
    let (older, version) = f.broadcast("older", 1000, true, &[]);
    f.generate(older, version.unwrap(), &[(5.0, 6.0, "古い歌")]);
    let (newer, version) = f.broadcast("newer", 2000, true, &[]);
    let many: Vec<(f64, f64, String)> = (0..=200)
        .map(|at| (at as f64 * 2.0, at as f64 * 2.0 + 1.0, format!("歌 {at}")))
        .rev()
        .collect();
    let many: Vec<(f64, f64, &str)> = (many.iter())
        .map(|(start, end, text)| (*start, *end, text.as_str()))
        .collect();
    let mut sorted = many.clone();
    sorted.sort_by(|a, b| a.0.total_cmp(&b.0));
    f.generate(newer, version.unwrap(), &sorted);

    let found = f.search("歌");
    assert_eq!(found.count, 200 + 2);
    assert_eq!(found.hits.len(), 200);
    assert!(found.hits.iter().all(|hit| hit.item.id == newer));
    let starts: Vec<f64> = found.hits.iter().filter_map(|hit| hit.start).collect();
    assert!(starts.is_sorted());
    assert_eq!(f.texts("古い")[0], "[古い]歌");
    assert!(f.search("  ").hits.is_empty());
}

/// `beyond` keeps one segment past the recording's map, so hiding waits for the maps.
fn hidden_entirely(beyond: bool) {
    let mut f = Fixture::new();
    let captions = srt(&[("00:00:05,000", "00:00:07,000", "字幕のことば")]);
    let subtitles = (
        SUBTITLES,
        AttachmentKind::Subtitles(Some("ja".into())),
        captions,
    );
    let (item, version) = f.broadcast("hidden", 1000, true, &[subtitles]);
    let version = version.unwrap();
    let mut segments = vec![(10.0, 11.0, "音声のことば")];
    if beyond {
        segments.push((700.0, 701.0, "地図の外のことば"));
    }
    f.generate(item, version, &segments);
    assert!(
        f.texts("ことば")
            .iter()
            .all(|text| !text.starts_with("字幕"))
    );
    f.edit(item, |draft| {
        let hide = |span| EditSegment::new(span, "");
        draft
            .segments
            .push(hide(TranscriptSpan::new(10.0, 11.0, None)));
        if beyond {
            let span = TranscriptSpan::new(700.0, 701.0, Some(version));
            draft.segments.push(hide(span));
        }
    });
    // With every row hidden, the captions show, though the panel would list the transcript first.
    assert_eq!(f.texts("ことば"), ["字幕の[ことば]"]);
    assert_eq!(f.search("ことば").hits[0].source, SUBTITLES);
}

#[test]
fn a_transcript_with_every_row_hidden_gives_way_to_captions() {
    hidden_entirely(false);
}

#[test]
fn a_transcript_hidden_across_clocks_gives_way_to_captions() {
    hidden_entirely(true);
}

#[test]
fn letters_with_marks_and_enclosed_letters_are_found() {
    let mut f = Fixture::new();
    let (item, version) = f.broadcast("marks", 1000, true, &[]);
    f.generate(
        item,
        version.unwrap(),
        &[
            (1.0, 2.0, "สวัสดีครับ"),
            (3.0, 4.0, "नमस्ते दोस्तो"),
            (5.0, 6.0, "血液型は🅰です"),
        ],
    );
    assert_eq!(f.texts("สวัสดี"), ["[สวัสดี]ครับ"]);
    assert_eq!(f.texts("ี"), ["สวัสด[ี]ครับ"]);
    assert_eq!(f.texts("नमस्ते"), ["[नमस्ते] दोस्तो"]);
    assert_eq!(f.texts("血液型 🅰"), ["[血液型]は[🅰]です"]);
}

#[test]
fn a_joined_hit_marks_each_segment_as_it_folds_alone() {
    let words = ["か", "と"];
    let parts = marked("か", Some("\u{3099}と"), &words);
    let text: String = (parts.iter())
        .map(|part| match part.marked {
            true => format!("[{}]", part.text),
            false => part.text.clone(),
        })
        .collect();
    assert_eq!(text, "[か] \u{3099}[と]");
}
