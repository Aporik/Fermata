use std::fs;

use tempfile::TempDir;

use super::*;
use crate::MediaKind;
use crate::archive::{Attachment, Channel, ChannelId, Item, Live, Origin};

struct Fixture {
    archive: Archive,
    workspace: Workspace,
    channel: ChannelId,
    /// Last, because Windows cannot delete files that the fields above hold open.
    _dir: TempDir,
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let mut archive = Archive::create(dir.path().join("archive")).unwrap();
        let mut workspace = Workspace::open(dir.path().join("workspace.db")).unwrap();
        let channel = Channel::new("Creator", vec![]);
        let _ = archive.create_channel(&channel, &mut workspace).unwrap();
        Self {
            archive,
            workspace,
            channel: channel.id(),
            _dir: dir,
        }
    }

    /// Saves an item with media and an info.json naming `language`, as a save does.
    fn save(&mut self, language: Option<&str>, live: Option<Live>) -> ItemId {
        let media = (self.archive)
            .stage_media(MediaKind::Audio, Origin::Download)
            .unwrap();
        fs::write(media.path(), b"synthetic").unwrap();
        let info = (self.archive)
            .stage_attachment(Attachment {
                file: "info.json".into(),
                kind: AttachmentKind::Info,
                chat: None,
            })
            .unwrap();
        let fields = language.map_or(
            serde_json::json!({}),
            |l| serde_json::json!({"language": l}),
        );
        fs::write(info.path(), fields.to_string()).unwrap();
        let mut item = Item::new("Talk", None);
        item.live = live;
        let _ = (self.archive)
            .create_item(
                self.channel,
                &item,
                Some(&media),
                &[info],
                &mut self.workspace,
            )
            .unwrap();
        self.workspace.transcript_media(item.id()).unwrap();
        item.id()
    }

    fn end(&mut self, item: ItemId) {
        self.workspace.transcript_due(&self.archive, item).unwrap();
    }

    fn pending(&self) -> Vec<ItemId> {
        let pending = self.workspace.pending_transcripts().unwrap();
        pending.into_iter().map(|request| request.item).collect()
    }
}

#[test]
fn a_save_queues_once_when_it_ends() {
    let mut f = Fixture::new();
    let item = f.save(Some("ja"), None);
    assert!(f.pending().is_empty(), "the save has not ended");
    f.end(item);
    assert_eq!(f.pending(), [item]);
    f.workspace.transcript_media(item).unwrap();
    f.end(item);
    let request = f.workspace.pending_transcripts().unwrap()[0];
    assert!(!request.manual);
    assert!(f.workspace.claim_transcript(request).unwrap());
    assert!(f.workspace.end_transcript(item).unwrap());
    // Another save of the same item brings no second automatic run.
    f.workspace.transcript_media(item).unwrap();
    f.end(item);
    assert!(f.pending().is_empty());
}

#[test]
fn a_setting_off_during_or_at_the_end_of_a_save_queues_nothing() {
    let mut f = Fixture::new();
    let item = f.save(None, None);
    f.workspace.set_automatic_transcription(false).unwrap();
    f.end(item);
    f.workspace.set_automatic_transcription(true).unwrap();
    f.end(item);
    assert!(f.pending().is_empty());

    f.workspace.set_automatic_transcription(false).unwrap();
    let off = f.save(None, None);
    f.workspace.set_automatic_transcription(true).unwrap();
    f.end(off);
    assert!(
        f.pending().is_empty(),
        "the setting was off during the save"
    );
}

#[test]
fn only_japanese_or_unnamed_speech_queues() {
    let mut f = Fixture::new();
    let english = f.save(Some("en-US"), None);
    let japanese = f.save(Some("ja-JP"), None);
    let unnamed = f.save(None, None);
    for item in [english, japanese, unnamed] {
        f.end(item);
    }
    let mut pending = f.pending();
    pending.sort();
    let mut expected = vec![japanese, unnamed];
    expected.sort();
    assert_eq!(pending, expected);
}

#[test]
fn a_live_item_queues_when_it_settles() {
    let mut f = Fixture::new();
    let item = f.save(Some("ja"), Some(Live::Provisional));
    f.end(item);
    assert!(f.pending().is_empty());
    let _ = (f.archive)
        .update_item(item, None, &[], &mut f.workspace, |record| {
            record.live = Some(Live::Settled);
        })
        .unwrap();
    f.end(item);
    assert_eq!(f.pending(), [item]);
}

#[test]
fn turning_off_drops_waiting_runs_but_not_a_running_one() {
    let mut f = Fixture::new();
    let running = f.save(None, None);
    let waiting = f.save(None, None);
    let manual = f.save(None, None);
    for item in [running, waiting] {
        f.end(item);
    }
    assert!(f.workspace.request_transcript(manual).unwrap());
    let request = (f.workspace.pending_transcripts().unwrap().into_iter())
        .find(|request| request.item == running)
        .unwrap();
    assert!(f.workspace.claim_transcript(request).unwrap());
    f.workspace.set_automatic_transcription(false).unwrap();
    let mut pending = f.pending();
    pending.sort();
    let mut expected = vec![running, manual];
    expected.sort();
    assert_eq!(pending, expected);
    // At the next launch with the setting off, the interrupted automatic run is dropped too.
    f.workspace.prune_transcripts().unwrap();
    assert_eq!(f.pending(), [manual]);
}

#[test]
fn manual_requests_go_first_and_replace_automatic_ones() {
    let mut f = Fixture::new();
    let first = f.save(None, None);
    let second = f.save(None, None);
    f.end(first);
    f.end(second);
    let automatic = f.workspace.pending_transcripts().unwrap();
    assert_eq!(f.pending(), [first, second]);
    assert!(f.workspace.request_transcript(second).unwrap());
    assert!(
        !f.workspace.request_transcript(second).unwrap(),
        "already waiting"
    );
    assert_eq!(f.pending(), [second, first]);
    assert!(
        !f.workspace.claim_transcript(automatic[1]).unwrap(),
        "replaced"
    );
}

#[test]
fn a_quit_keeps_the_run_and_cancelling_spends_it() {
    let mut f = Fixture::new();
    let item = f.save(None, None);
    f.end(item);
    let request = f.workspace.pending_transcripts().unwrap()[0];
    assert!(f.workspace.claim_transcript(request).unwrap());
    // Quitting leaves the row running, so the next launch claims it again.
    f.workspace.prune_transcripts().unwrap();
    assert_eq!(f.workspace.pending_transcripts().unwrap(), [request]);
    assert!(f.workspace.claim_transcript(request).unwrap());
    assert!(!f.workspace.request_transcript(item).unwrap(), "running");
    assert!(f.workspace.end_transcript(item).unwrap());
    assert!(!f.workspace.end_transcript(item).unwrap());
    assert!(f.pending().is_empty());
    // Only `다시 생성` runs it again.
    assert!(f.workspace.request_transcript(item).unwrap());
    assert_eq!(f.pending(), [item]);
}

#[test]
fn a_failed_manual_run_leaves_the_automatic_run_to_a_later_save() {
    let mut f = Fixture::new();
    let item = f.save(None, None);
    f.workspace.set_automatic_transcription(false).unwrap();
    assert!(f.workspace.request_transcript(item).unwrap());
    assert!(f.workspace.end_transcript(item).unwrap());
    f.workspace.set_automatic_transcription(true).unwrap();
    f.workspace.transcript_media(item).unwrap();
    f.end(item);
    let pending = f.workspace.pending_transcripts().unwrap();
    assert_eq!(pending.len(), 1);
    assert!(!pending[0].manual);
}
