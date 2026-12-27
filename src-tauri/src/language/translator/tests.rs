//! The translator against a fake `llama-server` and a fake service, on invented lines.
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicUsize;
use std::thread;

use fermata_core::MediaKind;
use fermata_core::archive::music::{
    AuthoredList, AuthoredRow, Choice, Setlist, SongKind, SongLink,
};
use fermata_core::archive::{
    Archive, Attachment, AttachmentKind, Channel, ChatMode, ChatSource, ChatView, EditSegment,
    GeneratedTranscript, Item, ItemId, Live, Origin, Segment, Span, SpeechModel, TranscriptEdits,
    TranscriptSpan, VersionId,
};
use fermata_core::diagnostics::{MusicAsset, RuntimeOutcome};
use fermata_core::music::On;
use fermata_core::transcripts::original::{CaptionCue, Track};
use fermata_core::translation::host::Host;
use fermata_core::translation::{Glossary, Key};
use jiff::Timestamp;
use rsa::sha2::{Digest, Sha256};
use serde_json::{Value, json};
use tauri::ipc::InvokeResponseBody;

use super::commands::WantedLines;
use super::lexicon::KEPT;
use super::plan::FRESH;
use super::*;
use crate::asset::hub::{Hub, Pin};
use crate::chat::live::{self, ChatPlace};
use crate::language::api::Api;
use crate::language::api::tests::{Answer as Reply, Server as Service, refuses, said};
use crate::language::catalog::{GpuOnly, Purpose, Recommend};
use crate::language::choice::Engine as Summarizer;
use crate::language::jobs::tests::tone;
use crate::language::jobs::{self, SummaryStage};
use crate::language::models::{Models, Opened};
use crate::language::pc::Pc;
use crate::language::tests::Fixture as Server;

fn say(id: &str, ms: i64, text: &str) -> String {
    json!({ "replayChatItemAction": {
        "actions": [{ "addChatItemAction": { "item": { "liveChatTextMessageRenderer": {
            "id": id,
            "message": { "runs": [{ "text": text }] },
            "authorName": { "simpleText": "private-viewer" },
        }}}}],
        "videoOffsetTimeMsec": ms.to_string(),
    }})
    .to_string()
}

fn entry(id: &'static str, translator: translation::Translator, gpu: Option<GpuOnly>) -> Entry {
    let hash = crate::asset::hex(&Sha256::digest(id.as_bytes()));
    Entry {
        id,
        version: 1,
        name: id,
        pin: Pin {
            repository: "maker/repository",
            revision: "0123",
            file: id,
            size: id.len() as u64,
            sha256: hash.leak(),
        },
        memory: 1 << 30,
        translator: Some(translator),
        gpu_only: gpu,
        recommend: Recommend::Always,
    }
}

struct Fixture {
    translator: Translator,
    library: Library,
    item: ItemId,
    version: VersionId,
    server: Server,
    events: Arc<Mutex<Vec<Value>>>,
    purpose: &'static Purpose,
    dir: tempfile::TempDir,
}

const TALK: [(f64, f64, &str); 4] = [
    (1., 3., "今日は歌います。"),
    (5., 8., "空が好きです。"),
    (60., 63., "次はゲームです。"),
    (200., 203., "また会いましょう。"),
];

impl Fixture {
    fn new(scenario: &str) -> Self {
        Self::on(scenario, "small", &TALK)
    }

    /// `model` is the one installed: `small`, or `large`, which needs a GPU.
    fn on(scenario: &str, model: &'static str, talk: &[(f64, f64, &str)]) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let archive = Archive::create(dir.path().join("archive")).unwrap();
        let library = Library::new(archive, &dir.path().join("workspaces")).unwrap();
        let item = Item::new("private-title", None);
        let version;
        {
            let mut archive = lock(&library.archive);
            let mut workspace = lock(&library.workspace);
            let channel = Channel::new("Sora Ch.", vec![]);
            let _ = archive.create_channel(&channel, &mut workspace).unwrap();
            let media = archive
                .stage_media(MediaKind::Audio, Origin::Download)
                .unwrap();
            tone(media.path(), 300);
            let realtime = ChatSource {
                mode: ChatMode::Realtime,
                view: ChatView::Full,
                at: Timestamp::UNIX_EPOCH,
                gaps: vec![],
            };
            let files = [
                ("live_chat.json", None),
                ("live_chat.realtime.json", Some(realtime)),
            ];
            let chats = files.map(|(file, chat)| {
                let chat = Attachment {
                    file: file.into(),
                    kind: AttachmentKind::LiveChat,
                    chat,
                };
                archive.stage_attachment(chat).unwrap()
            });
            // A line a second, each of them its own text except every tenth.
            let lines: Vec<_> = (0..200)
                .map(|n| match n % 10 {
                    9 => say(&format!("m{n}"), n * 1000, "さむいね"),
                    _ => say(&format!("m{n}"), n * 1000, &format!("その{n}です")),
                })
                .collect();
            for chat in &chats {
                fs::write(chat.path(), lines.join("\n") + "\n").unwrap();
            }
            let _ = archive
                .create_item(channel.id(), &item, Some(&media), &chats, &mut workspace)
                .unwrap();
            version = media.version().id;
        }
        let gpu = GpuOnly {
            own: 0,
            free: 6 << 30,
        };
        let models = vec![
            entry("small", translation::Translator::Small, None),
            entry("large", translation::Translator::Large, Some(gpu)),
        ];
        let purpose: &'static Purpose = Box::leak(Box::new(Purpose {
            folder: "translation",
            asset: MusicAsset::Translation,
            resumes: false,
            probe: || ("private-probe".into(), Value::Null),
            models: models.leak(),
        }));
        let folder = dir.path().join(format!("models/translation/{model}-1"));
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join(model), model).unwrap();
        let server = Server::new(scenario);
        let mut f = Self {
            translator: open(dir.path(), purpose),
            library,
            item: item.id(),
            version,
            server,
            events: Arc::default(),
            purpose,
            dir,
        };
        f.transcribe(talk);
        f.launch();
        f
    }

    fn transcribe(&self, talk: &[(f64, f64, &str)]) {
        let now = Timestamp::now();
        let speech = SpeechModel {
            name: "test".into(),
            version: 1,
        };
        let mut transcript = GeneratedTranscript::new(self.item, speech, self.version, now, now);
        for &(start, end, text) in talk {
            let span = TranscriptSpan::new(start, end, None);
            transcript.segments.push(Segment::new(span, text));
        }
        let mut archive = lock(&self.library.archive);
        let mut workspace = lock(&self.library.workspace);
        let _ = archive
            .save_generated_transcript(&transcript, &mut workspace)
            .unwrap();
    }

    /// The app starts again on the same data.
    fn launch(&mut self) {
        self.translator = open(self.dir.path(), self.purpose);
        self.translator.runtime = Ok(self.server.runtime.clone());
        let events = self.events.clone();
        self.translator
            .listen(tauri::ipc::Channel::new(move |body| {
                if let InvokeResponseBody::Json(body) = body {
                    lock(&events).push(serde_json::from_str(&body).unwrap());
                }
                Ok(())
            }));
    }

    /// Runs the thread while `act` plays the page. Returns what it logged.
    fn run(&self, act: impl FnOnce()) -> Vec<Event> {
        /// Ends the thread even when an assertion fails.
        struct Stop(Cancel);
        impl Drop for Stop {
            fn drop(&mut self) {
                self.0.cancel();
            }
        }
        let stop = Cancel::default();
        thread::scope(|scope| {
            let run = || self.translator.run(&self.library, &stop);
            let thread = scope.spawn(move || crate::diagnostics::capture(run));
            {
                let _stop = Stop(stop.clone());
                act();
            }
            thread.join().unwrap()
        })
    }

    fn captions(&self) -> Value {
        let captions = (self.translator)
            .captions(&self.library, self.item, On::Item, None, None)
            .unwrap();
        serde_json::to_value(captions).unwrap()
    }

    /// Shows the captions at `at`.
    fn watch(&self, at: f64) {
        self.translator.want_captions(Some(WantedCaptions {
            revision: self.captions()["revision"].as_str().unwrap().into(),
            at,
        }));
    }

    fn index(&self) -> u32 {
        crate::chat::opened(&self.library, self.item).unwrap()
    }

    /// Shows the chat lines `from..to`, the last of which was just said.
    fn read(&self, from: u32, to: u32) {
        self.translator.want_chat(Some(WantedChat {
            item: self.item,
            lines: WantedLines::Saved {
                index: self.index(),
                from,
                to,
                at: to as i32 * 1000 - 1000,
            },
        }));
    }

    /// How many of the chat lines `from..to` the page reads in Korean.
    fn known(&self, from: u32, to: u32) -> usize {
        let index = self.index();
        let known = (self.translator).chat(&self.library, self.item, index, from, to);
        known.unwrap().len()
    }

    /// The device and text of each request to the runtime, in order.
    fn requests(&self) -> Vec<(String, String)> {
        (self.server.events().lines())
            .filter_map(|line| line.strip_prefix("line ")?.split_once(' '))
            .map(|(device, text)| (device.into(), text.into()))
            .collect()
    }

    fn asked(&self) -> Vec<String> {
        self.requests().into_iter().map(|(_, text)| text).collect()
    }

    /// The device of each server that began to load.
    fn starts(&self) -> Vec<&'static str> {
        (self.server.events().lines())
            .filter_map(|line| match line {
                line if line.starts_with("Vulkan0 ") => Some("vulkan"),
                line if line.starts_with("none ") => Some("cpu"),
                _ => None,
            })
            .collect()
    }

    /// Each state the page was told, in order.
    fn states(&self) -> Vec<String> {
        (lock(&self.events).iter())
            .filter(|event| event["kind"] == "state")
            .map(|event| {
                let state = &event["state"];
                let reason = &state["reason"];
                let words = [&state["state"], &reason["kind"], &reason["problem"]];
                let words: Vec<_> = words.into_iter().filter_map(Value::as_str).collect();
                words.join(" ")
            })
            .collect()
    }

    fn state(&self) -> String {
        self.states().pop().unwrap()
    }

    /// `name` of each entry in `list` of the page's events of `kind`, in order.
    fn sent(&self, kind: &str, list: &str, name: &str) -> Vec<u64> {
        (lock(&self.events).iter())
            .filter(|event| event["kind"] == kind)
            .flat_map(|event| event[list].as_array().unwrap().clone())
            .map(|entry| entry[name].as_u64().unwrap())
            .collect()
    }

    /// The chat lines that turned Korean, in order.
    fn turned(&self) -> Vec<u64> {
        self.sent("chat", "messages", "line")
    }

    /// The caption sentences that turned Korean, in order.
    fn sentences(&self) -> Vec<u64> {
        self.sent("captions", "sentences", "index")
    }

    fn turns(&self, lines: &[u64]) {
        until("the lines", || {
            let turned = self.turned();
            lines.iter().all(|line| turned.contains(line))
        });
    }

    /// Waits until `count` chat lines turned Korean and nothing is left to ask.
    fn settles(&self, count: usize) {
        until("the end of the lists", || {
            self.turned().len() >= count
                && !self.translator.waits()
                && lock(&self.translator.plan).is_free()
        });
    }
}

fn open(dir: &Path, purpose: &'static Purpose) -> Translator {
    let api = Arc::new(Api::load(dir.join("api")));
    // Downloads fail, since nothing listens there.
    let hub = Hub::local("http://127.0.0.1:9".into());
    let probe = || -> Pc { panic!("the device list can hang") };
    let local = Models::with(&dir.join("models"), purpose, hub, |_, _| Ok(()), probe);
    let mut translator = Translator::new(ModelChoice::with(purpose, local, api));
    translator.pause = Duration::from_millis(50);
    translator
}

#[expect(clippy::disallowed_methods, reason = "the fakes report only when read")]
fn pause(ms: u64) {
    thread::sleep(Duration::from_millis(ms));
}

fn until(what: &str, done: impl Fn() -> bool) {
    let start = Instant::now();
    while !done() {
        let waited = start.elapsed();
        assert!(waited < Duration::from_secs(60), "waiting for {what}");
        pause(10);
    }
}

fn chat(n: u32) -> String {
    format!("その{n}です")
}

#[test]
fn the_screen_comes_first_and_every_answer_is_kept() {
    let f = Fixture::new("line");
    f.watch(0.);
    f.read(0, 12);
    f.run(|| f.settles(72));
    // The cues on the screen, the visible chat from the newest, then the cues and the chat ahead.
    let mut expected = vec!["今日は歌います。".to_owned(), "空が好きです。".to_owned()];
    expected.extend([chat(11), chat(10), "さむいね".into()]);
    expected.extend((0..9).rev().map(chat));
    expected.push("次はゲームです。".into());
    expected.extend((12..72).filter(|n| n % 10 != 9).map(chat));
    assert_eq!(f.asked(), expected);
    assert_eq!(f.sentences(), [0, 1, 2]);
    let turned = f.turned();
    assert_eq!(turned.len(), 72);
    assert_eq!(turned.iter().collect::<HashSet<_>>().len(), 72, "each once");

    // The next viewing reads all of it and asks for nothing.
    let captions = f.captions();
    let korean: Vec<_> = (captions["sentences"].as_array().unwrap().iter())
        .map(|sentence| sentence["korean"].as_str())
        .collect();
    let said = Some("번역이에요");
    assert_eq!(korean, [said, said, said, None]);
    assert_eq!(
        f.known(0, 200),
        72 + 13,
        "a repeated line is known everywhere"
    );
    f.run(|| until("the plan", || f.turned().len() >= 144));
    assert_eq!(f.asked().len(), expected.len());
    assert_eq!(f.starts().len(), 1);
}

#[test]
fn chat_that_is_still_recorded_turns_korean_by_its_place_in_the_file() {
    let f = Fixture::new("line");
    let place = |byte: u32| -> ChatPlace { serde_json::from_value(json!(byte)).unwrap() };
    let messages = live::between(&f.library, f.item, place(0), place(1 << 20));
    let at = |n: usize| place(messages[n].line);
    // Three lines show, and two more arrived that wait for their turn.
    f.translator.want_chat(Some(WantedChat {
        item: f.item,
        lines: WantedLines::Live {
            from: at(100),
            to: at(103),
            end: at(105),
        },
    }));
    f.run(|| f.settles(5));
    assert_eq!(f.asked(), [102, 101, 100, 103, 104].map(chat));
    let expected = [102, 101, 100, 103, 104].map(|n: usize| u64::from(messages[n].line));
    assert_eq!(f.turned(), expected);
    let events = lock(&f.events);
    let mut chats = events.iter().filter(|event| event["kind"] == "chat");
    assert!(chats.all(|event| event["index"].is_null()));

    let read = live::between(&f.library, f.item, at(99), at(110));
    let known = (f.translator).saved(&f.library, f.item, read).unwrap();
    assert_eq!(known.len(), 5);
    // The saved chat that takes over holds the same messages.
    assert_eq!(f.known(99, 110), 5);
}

#[test]
fn chat_read_online_turns_korean_and_saves_none_of_it() {
    let f = Fixture::new("line");
    let index = crate::chat::online::tests::open_replay(&f.library, f.item);
    f.translator.want_chat(Some(WantedChat {
        item: f.item,
        lines: WantedLines::Saved {
            index,
            from: 0,
            to: 1,
            at: 0,
        },
    }));
    f.run(|| f.settles(2));
    assert_eq!(f.turned(), [0, 1]);
    // Lines that the page dropped come back in Korean until it leaves the chat.
    let known = |index| {
        let known = (f.translator).chat(&f.library, f.item, index, 0, 2);
        known.unwrap().len()
    };
    assert_eq!(known(index), 2);
    let again = crate::chat::online::tests::open_replay(&f.library, f.item);
    assert_eq!(known(again), 0);
}

#[test]
fn a_replaced_list_drops_what_was_not_asked_yet() {
    let f = Fixture::new("line-held");
    f.run(|| {
        f.read(0, 9);
        until("the first request", || !f.asked().is_empty());
        assert!(f.translator.on_screen());
        f.read(100, 103);
        f.server.release();
        f.turns(&[102, 101, 100]);
        f.translator.want_chat(None);
        f.settles(0);
    });
    // The request that ran is kept. Nothing else of the old list is asked for or sent.
    let asked = f.asked();
    assert_eq!(asked[..4], [chat(8), chat(102), chat(101), chat(100)]);
    assert!(!f.turned().contains(&8));
    assert_eq!(f.known(0, 9), 1);
}

#[test]
fn a_thousand_lists_cost_only_the_last_and_never_wait() {
    let f = Fixture::new("line-held");
    let start = Instant::now();
    f.run(|| {
        f.read(0, 1);
        until("the first request", || !f.asked().is_empty());
        let index = f.index();
        for n in 0..1000 {
            let from = n % 150;
            f.translator.want_chat(Some(WantedChat {
                item: f.item,
                lines: WantedLines::Saved {
                    index,
                    from,
                    to: from + 3,
                    at: 0,
                },
            }));
        }
        // A page that waits for the answer gets on only at the request's own limit.
        assert!(start.elapsed() < f.server.runtime.limits.request);
        f.read(180, 183);
        f.server.release();
        f.turns(&[182, 181, 180]);
    });
    assert_eq!(f.asked()[..4], [chat(0), chat(182), chat(181), chat(180)]);
}

#[test]
fn quitting_ends_a_load_at_once() {
    let f = Fixture::new("shaders");
    let start = Instant::now();
    let logged = f.run(|| {
        f.read(0, 3);
        until("the load", || !f.starts().is_empty());
        assert_eq!(f.state(), "preparing");
        assert!(f.translator.on_screen() && f.translator.crowds());
    });
    // A load that ignores the quit ends at its own limit.
    assert!(start.elapsed() < f.server.runtime.limits.start);
    assert_eq!(f.starts(), ["vulkan"]);
    let [Event::Translation(Translation::Load { outcome, .. })] = &logged[..] else {
        panic!("{logged:?}");
    };
    assert_eq!(*outcome, RuntimeOutcome::Cancelled);
    assert!(!f.translator.on_screen() && !f.translator.crowds());
}

#[test]
fn a_crash_continues_on_the_cpu_and_a_second_one_stops_until_a_retry() {
    let f = Fixture::new("line-crash");
    f.run(|| {
        f.read(0, 3);
        f.turns(&[2, 1, 0]);
    });
    assert_eq!(f.starts(), ["vulkan", "cpu"]);
    // The line that was in work is asked for again, not given up.
    let requests = f.requests();
    assert_eq!(requests[0], ("Vulkan0".into(), chat(2)));
    assert_eq!(requests[1], ("none".into(), chat(2)));

    let f = Fixture::new("line-dead");
    let logged = f.run(|| {
        f.read(0, 3);
        until("the stop", || f.state() == "stopped start");
        assert!(!f.translator.on_screen() && !f.translator.crowds());
        // Another list does not start it again.
        f.read(3, 6);
        pause(300);
        assert_eq!(f.starts(), ["vulkan", "cpu"]);
        f.translator.retry().unwrap();
        until("the next stop", || {
            f.starts().len() == 4 && f.state() == "stopped start"
        });
    });
    assert_eq!(f.starts(), ["vulkan", "cpu", "vulkan", "cpu"]);
    assert_eq!((f.known(0, 9), f.turned().len()), (0, 0));
    // A crash says nothing about its line, so the next launch asks for it again.
    let loads = logged.iter().filter_map(|event| match event {
        Event::Translation(Translation::Load { fallback, .. }) => Some(*fallback),
        _ => None,
    });
    let crash = Some(Error::Backend);
    assert_eq!(loads.collect::<Vec<_>>(), [None, crash, None, crash]);
}

#[test]
fn a_hung_line_ends_its_server_and_a_wrong_build_stops_at_once() {
    let mut f = Fixture::new("line-hang");
    f.server.hurry(Duration::from_secs(1));
    f.translator.runtime = Ok(f.server.runtime.clone());
    f.run(|| {
        f.read(0, 1);
        until("the stop", || f.state() == "stopped start");
    });
    assert_eq!(f.starts(), ["vulkan", "cpu"]);

    let f = Fixture::new("version");
    f.run(|| {
        f.read(0, 1);
        until("the stop", || f.state() == "stopped start");
    });
    assert_eq!(f.starts(), ["vulkan"]);
}

#[test]
fn a_line_that_the_server_refuses_stays_as_it_is() {
    let f = Fixture::new("line-long");
    f.read(0, 1);
    // One on the screen and 55 distinct ones ahead, each tried twice.
    let all = 56 * 2;
    f.run(|| until("the answers", || f.asked().len() >= all));
    assert_eq!(f.starts(), ["vulkan"]);
    assert!(f.turned().is_empty());
    let asked = f.asked().len();
    f.run(|| pause(500));
    assert!(
        f.asked().len() - asked <= 2,
        "only one that quitting cut off"
    );
}

#[test]
fn the_small_model_needs_no_gpu_and_the_large_one_says_what_it_lacks() {
    for scenario in ["cpu", "low"] {
        let f = Fixture::new(scenario);
        f.run(|| {
            f.read(0, 2);
            f.turns(&[0, 1]);
            assert!(f.translator.crowds(), "a summary has to wait");
        });
        assert_eq!(f.starts(), ["cpu"], "{scenario}");
        assert!(!f.translator.crowds());
    }
    for (scenario, state) in [
        ("cpu", "stopped gpu"),
        ("low", "stopped memory"),
        ("crash", "stopped start"),
        ("enumerate", "stopped start"),
    ] {
        let f = Fixture::on(scenario, "large", &TALK);
        f.run(|| {
            f.read(0, 2);
            until(state, || f.state() == state);
        });
        assert!(!f.starts().contains(&"cpu"), "{scenario}");
    }
    let f = Fixture::on("line", "large", &TALK);
    f.run(|| {
        f.read(0, 2);
        f.turns(&[0, 1]);
        assert!(!f.translator.crowds());
    });
    assert_eq!(f.starts(), ["vulkan"]);
}

#[test]
fn an_unused_model_leaves_memory_and_its_failure_is_forgotten() {
    let mut f = Fixture::new("line-crash");
    f.translator.idle = Duration::from_millis(500);
    let logged = f.run(|| {
        f.read(0, 1);
        f.settles(61);
        until("the unload", || !f.translator.crowds());
        f.read(150, 151);
        f.settles(61 + 50);
    });
    // The GPU gets another chance once the server on the CPU is gone.
    assert_eq!(f.starts(), ["vulkan", "cpu", "vulkan", "cpu"]);
    assert!(logged.contains(&Event::Translation(Translation::Unload)));
    let counts: Vec<_> = (logged.iter())
        .filter_map(|event| match event {
            Event::Translation(Translation::Lines(counts)) => Some(*counts),
            _ => None,
        })
        .collect();
    let [counts] = counts[..] else {
        panic!("{logged:?}")
    };
    // Two requests ended in the crashes.
    assert_eq!(counts.translated as usize, f.asked().len() - 2);
    assert_eq!((counts.rejected, counts.retried), (0, 0));
    let logged = format!("{logged:?}");
    assert!(!logged.contains("です") && !logged.contains("번역") && !logged.contains("private"));
}

#[test]
fn a_model_reads_the_free_memory_only_after_the_last_one_loaded() {
    let f = Server::new("turns");
    let cancel = Cancel::default();
    thread::scope(|scope| {
        for _ in 0..2 {
            scope.spawn(|| {
                let run = f.runtime.run(&f.model, 256, &cancel, |_, _| Ok(()));
                run.unwrap();
            });
        }
    });
    let events = f.events();
    let order: Vec<_> = (events.lines())
        .filter(|line| ["list", "loaded"].contains(line))
        .collect();
    assert_eq!(order, ["list", "loaded", "list", "loaded"]);
}

#[test]
fn a_manual_summary_ends_beside_constant_work_and_an_automatic_one_waits() {
    for (scenario, crowded) in [
        ("line-late", false),
        ("line-late-cpu", true),
        ("line-late-low", true),
        // It fits, but nothing else does beside it.
        ("line-late-tight", true),
    ] {
        let f = Fixture::new(scenario);
        f.run(|| {
            f.read(0, 200);
            f.turns(&[199]);
            assert_eq!(f.translator.crowds(), crowded, "{scenario}");
            let library = &f.library;
            {
                let archive = lock(&library.archive);
                let mut workspace = lock(&library.workspace);
                workspace.summary_due(&archive, f.item, f.version).unwrap();
            }
            let automatic = jobs::next(library, f.translator.crowds(), || true);
            assert_eq!(automatic.is_none(), crowded, "{scenario}");
            assert!(
                lock(&library.workspace)
                    .request_summary(f.item, false)
                    .unwrap()
            );
            let request = jobs::next(library, f.translator.crowds(), || true).unwrap();
            let run = jobs::Run::claim(library, request, &Cancel::default()).unwrap();
            let rests = AtomicUsize::new(0);
            run.execute(
                library,
                |_| {
                    Ok(Summarizer::Local {
                        opened: Opened {
                            gguf: f.server.model.clone(),
                            id: "test",
                            version: 1,
                            sha256: "a".repeat(64).leak(),
                            _hold: None,
                        },
                        runtime: f.server.runtime.clone(),
                    })
                },
                || {
                    rests.fetch_add(1, Ordering::Relaxed);
                    f.translator.on_screen()
                },
            );
            assert!(f.translator.on_screen(), "the work never paused");
            assert!(rests.into_inner() > 0);
            let ended = lock(&library.summaries).ended.front().unwrap().1.clone();
            assert!(matches!(ended, SummaryStage::Done { .. }), "{ended:?}");
        });
    }
}

#[test]
fn the_host_s_name_waits_for_the_screen_and_changes_only_its_lines() {
    let line = "初めまして、空音です。";
    let talk = [(1., 3., line), (60., 63., "次はゲームです。")];
    let mut f = Fixture::on("line", "small", &talk);
    f.run(|| {
        f.watch(0.);
        until("the lines ahead", || f.sentences().contains(&1));
        f.settles(0);
    });
    // The line on the screen, the name in it, that line again with the name, then the rest.
    assert_eq!(f.asked(), [line, line, line, "次はゲームです。"]);
    assert_eq!(f.sentences(), [0, 0, 1]);
    // The next launch knows the name.
    f.launch();
    let captions = f.captions();
    let sentences = captions["sentences"].as_array().unwrap();
    assert!(
        sentences
            .iter()
            .all(|sentence| !sentence["korean"].is_null())
    );
}

#[test]
fn lines_are_told_again_only_after_the_page_forgot_them() {
    let f = Fixture::new("line");
    f.run(|| {
        f.read(0, 1);
        f.settles(61);
        f.read(0, 2);
        f.settles(62);
        assert_eq!(f.turned().len(), 62, "one line further");
        f.translator.want_chat(None);
        f.read(0, 2);
        until("all of them", || f.turned().len() == 124);
    });
}

#[test]
fn a_later_read_of_other_captions_hides_none() {
    let f = Fixture::new("line");
    f.watch(0.);
    let wanted = lock(&f.translator.desk).captions.clone().unwrap().revision;
    f.transcribe(&TALK[1..]);
    assert_ne!(f.captions()["revision"], *wanted);
    f.run(|| until("the sentences", || f.sentences().contains(&0)));
}

/// The numbered lines of a request to a service.
fn lines(body: &Value) -> Vec<(u32, String)> {
    let prompt = body["messages"][0]["content"].as_str().unwrap();
    let lines = prompt.lines().filter_map(|line| line.split_once(": "));
    lines
        .filter_map(|(number, text)| Some((number.parse().ok()?, text.into())))
        .collect()
}

/// A service that translates each numbered line, unless `odd` answers first. It gets the
/// position of the request.
fn service(odd: impl Fn(usize) -> Option<Reply> + Send + Sync + 'static) -> Service {
    let calls = AtomicUsize::new(0);
    Service::chat(&["private-model"], move |body| {
        let lines = lines(body);
        if lines.is_empty() {
            // The connection check.
            return said("좋아요");
        }
        let call = calls.fetch_add(1, Ordering::Relaxed);
        odd(call).unwrap_or_else(|| {
            let answers = lines.into_iter().map(|(number, text)| {
                let digits: String = text.chars().filter(char::is_ascii_digit).collect();
                format!("{number}: 번역이에요 {digits}\n")
            });
            said(&answers.collect::<String>())
        })
    })
}

/// How many lines each request to a service held.
fn batches(service: &Service) -> Vec<usize> {
    (service.seen().iter())
        .filter(|seen| seen.path.ends_with("/chat/completions"))
        .map(|seen| lines(&seen.body).len())
        .filter(|lines| *lines > 0)
        .collect()
}

impl Fixture {
    fn connect(&self, service: &Service, key: Option<&str>) {
        let checked = (self.translator.choice).connect(&service.root, key, "private-model");
        assert_eq!(checked.unwrap().1, None);
        self.translator.follow();
    }
}

#[test]
fn a_service_gets_twenty_lines_at_once_and_each_line_counts_alone() {
    let f = Fixture::new("line");
    let service = service(|call| {
        (call == 0).then(|| {
            // Line 1 twice, no line 2, and one that nobody asked for.
            let mut lines = "1: 하나\n1: 둘\n21: 없음\n".to_owned();
            lines.extend((3..=20).map(|n| format!("{n}: 번역이에요\n")));
            said(&lines)
        })
    });
    f.connect(&service, None);
    let logged = f.run(|| {
        f.read(0, 45);
        f.settles(105);
        assert!(!f.translator.on_screen() && !f.translator.crowds());
    });
    let batches = batches(&service);
    let of = |size| batches.iter().filter(|lines| **lines == size).count();
    // 42 distinct lines on the screen and 54 ahead, then lines 1 and 2 alone.
    assert_eq!((of(20), of(2), of(14), of(1)), (4, 1, 1, 2), "{batches:?}");
    let counts = logged.iter().find_map(|event| match event {
        Event::Translation(Translation::Lines(counts)) => Some(*counts),
        _ => None,
    });
    assert_eq!(counts.unwrap().retried, 2);
    // The model on this PC never starts.
    assert_eq!(f.server.events(), "");
}

#[test]
fn a_refused_key_stops_until_another_connection_and_a_local_model_sends_nothing() {
    let f = Fixture::new("line");
    let refusing = service(|_| Some(refuses(401, "private-reason")));
    let working = service(|_| None);
    f.connect(&refusing, Some("private-key"));
    f.run(|| {
        f.read(0, 1);
        until("the stop", || f.state() == "stopped api key");
        let sent = batches(&refusing).len();
        f.read(1, 2);
        pause(300);
        assert_eq!(batches(&refusing).len(), sent);
        f.connect(&working, None);
        f.turns(&[1]);
        f.settles(61);
    });
    assert_eq!(f.server.events(), "");
    let sent = working.seen().len();
    f.run(|| {
        f.translator.choice.choose_local("small").unwrap();
        f.translator.follow();
        f.read(150, 151);
        f.turns(&[150]);
    });
    assert_eq!(working.seen().len(), sent);
    assert_eq!(f.starts(), ["vulkan"]);
}

#[test]
fn a_busy_or_lost_service_is_asked_again_by_itself() {
    let mut f = Fixture::new("line");
    let times: Arc<Mutex<Vec<Instant>>> = Arc::default();
    let seen = times.clone();
    let service = service(move |call| {
        lock(&seen).push(Instant::now());
        match call {
            0 => Some(Some((429, "Retry-After: 1\r\n", "{}".into()))),
            1 => Some(refuses(500, "private-reason")),
            _ => None,
        }
    });
    f.connect(&service, None);
    f.run(|| {
        // The last line alone, so requests come one after another.
        f.read(199, 200);
        f.turns(&[199]);
    });
    let times = lock(&times).clone();
    assert!(times[1] - times[0] >= Duration::from_millis(950));
    // The first failure passes without a word.
    assert_eq!(f.states(), ["ready", "stopped api server", "ready"]);

    // The same connection on a port where nothing listens.
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let root = format!("http://{}/v1", port.local_addr().unwrap());
    drop(port);
    let file = f.dir.path().join("api/connection.json");
    let saved = fs::read_to_string(&file).unwrap();
    fs::write(&file, saved.replace(&service.root, &root)).unwrap();
    f.launch();
    f.run(|| {
        f.read(0, 1);
        until("the stop", || f.state() == "stopped api unreachable");
    });
    assert_eq!(f.server.events(), "");
}

#[test]
fn a_batch_that_nobody_wants_any_more_is_not_asked_for_line_by_line() {
    let f = Fixture::new("line");
    let dropped = Arc::new(AtomicBool::new(false));
    let answers = dropped.clone();
    let service = service(move |_| {
        until("the dropped list", || answers.load(Ordering::Relaxed));
        Some(said("private-prose"))
    });
    f.connect(&service, None);
    f.run(|| {
        f.read(180, 200);
        until("the request", || !batches(&service).is_empty());
        f.translator.want_chat(None);
        dropped.store(true, Ordering::Relaxed);
        f.settles(0);
    });
    assert_eq!(batches(&service), [19]);
    // Nothing is given up either.
    f.run(|| {
        f.read(180, 200);
        until("the next request", || batches(&service).len() > 1);
    });
}

#[test]
fn a_refused_batch_goes_line_by_line_and_a_replaced_list_is_followed() {
    let f = Fixture::new("line");
    let replaced = Arc::new(AtomicBool::new(false));
    let answers = replaced.clone();
    let service = Service::chat(&["private-model"], move |body| match lines(body).len() {
        0 => said("좋아요"),
        1 => said("1: 번역이에요"),
        _ => {
            until("the replaced list", || answers.load(Ordering::Relaxed));
            refuses(400, "private-reason")
        }
    });
    f.connect(&service, None);
    f.run(|| {
        f.read(180, 200);
        until("the batch", || batches(&service) == [19]);
        f.read(0, 5);
        replaced.store(true, Ordering::Relaxed);
        f.turns(&[0, 1, 2, 3, 4]);
    });
    assert!(batches(&service).contains(&1));
}

#[test]
fn a_refusal_ends_the_request_beside_it() {
    let f = Fixture::new("line");
    // The first request never gets an answer, so only the refusal of the other one can end it.
    let service = service(|call| match call {
        0 => Some(None),
        _ => Some(refuses(401, "private-reason")),
    });
    f.connect(&service, None);
    f.run(|| {
        f.read(0, 45);
        until("the stop", || f.state() == "stopped api key");
    });
    assert_eq!(batches(&service).len(), 2);
}

#[test]
fn a_refused_search_for_the_host_s_name_saves_nothing() {
    let talk = [(60., 63., "初めまして、空音です。")];
    let f = Fixture::on("line", "small", &talk);
    let calls = AtomicUsize::new(0);
    let service = Service::chat(&["private-model"], move |_| {
        // The connection check, then the name, which goes before the lines ahead.
        match calls.fetch_add(1, Ordering::Relaxed) {
            0 => said("좋아요"),
            _ => refuses(400, "private-reason"),
        }
    });
    f.connect(&service, None);
    f.run(|| {
        f.watch(0.);
        until("the stop", || f.state().starts_with("stopped api"));
    });
    let key = lock(&f.translator.lexicons)[0].key;
    assert_eq!(lock(&f.library.workspace).host_names(key).unwrap(), None);
}

#[test]
fn a_removed_model_comes_back_only_when_the_person_asks() {
    let f = Fixture::new("line");
    let folder = f.dir.path().join("models/translation/small-1");
    f.run(|| {
        f.read(0, 1);
        f.turns(&[0]);
        f.translator.choice.local.remove("small").unwrap();
        f.translator.follow();
        // The server lets go of the file first.
        until("the stop", || {
            f.state() == "stopped removed" && !folder.exists()
        });
        f.read(1, 2);
        f.translator.follow();
        pause(300);
        assert!(!folder.exists() && f.state() == "stopped removed");
        f.translator.retry().unwrap();
        until("the attempt", || folder.join("checked").exists());
        until("the failure", || f.state() == "stopped download");
    });
    assert_eq!(f.starts(), ["vulkan"]);
}

/// Captions on the page in which `host` introduces themselves.
fn shown(item: ItemId, host: &str) -> CaptionTrack {
    let cue = CaptionCue {
        start: 1.,
        end: 3.,
        text: format!("{host}です。"),
    };
    let track = Track {
        cues: vec![cue],
        parted: vec![false],
    };
    CaptionTrack::new(item, track)
}

/// The search for the name of a `host` who introduces themselves on `channel`.
fn introduced(f: &Fixture, channel: &str, host: &str) -> Key {
    let track = shown(f.item, host).track;
    Host::new(channel, &track.cues).key(&f.translator.engine().unwrap().model)
}

impl Fixture {
    /// What the thread asks for the lines of `item`.
    fn glossary(&self, item: ItemId, shown: Option<&CaptionTrack>) -> Glossary {
        let engine = self.translator.engine().unwrap();
        (self.translator).glossary(&self.library, &engine, item, shown)
    }

    /// The search for the host's name of the fixture's item, 30 seconds after the last reading.
    fn search_later(&self, shown: Option<&CaptionTrack>) -> Key {
        for kept in lock(&self.translator.lexicons).iter_mut() {
            kept.read = Instant::now().checked_sub(FRESH).unwrap();
        }
        self.glossary(self.item, shown);
        lock(&self.translator.lexicons)[0].key
    }

    fn update(&self, attachments: &[(&str, AttachmentKind, &str)], edit: impl FnOnce(&mut Item)) {
        let mut archive = lock(&self.library.archive);
        let staged: Vec<_> = (attachments.iter())
            .map(|(file, kind, text)| {
                let attachment = Attachment {
                    file: (*file).into(),
                    kind: kind.clone(),
                    chat: None,
                };
                let staged = archive.stage_attachment(attachment).unwrap();
                fs::write(staged.path(), text).unwrap();
                staged
            })
            .collect();
        let mut workspace = lock(&self.library.workspace);
        let _ = archive
            .update_item(self.item, None, &staged, &mut workspace, edit)
            .unwrap();
    }

    fn folder(&self) -> PathBuf {
        lock(&self.library.archive).item_folder(self.item).unwrap()
    }

    /// Another item of the same channel, without files.
    fn another(&self) -> ItemId {
        let mut archive = lock(&self.library.archive);
        let mut workspace = lock(&self.library.workspace);
        let owner = archive.catalog().items[&self.item].owner;
        let item = Item::new("private-other", None);
        let _ = archive
            .create_item(owner, &item, None, &[], &mut workspace)
            .unwrap();
        item.id()
    }
}

#[test]
fn an_unchanged_item_does_not_read_its_transcript_again() {
    let f = Fixture::on("line", "small", &[(1., 3., "空音です。")]);
    let first = introduced(&f, "Sora Ch.", "空音");
    assert_eq!(f.search_later(None), first);
    // Another name of the same size and at the same time shows a reading.
    let record = f.folder().join("transcript-generated.json");
    let at = fs::metadata(&record).unwrap().modified().unwrap();
    let text = fs::read_to_string(&record).unwrap();
    fs::write(&record, text.replace("空音", "海音")).unwrap();
    let file = fs::File::options().write(true).open(&record).unwrap();
    file.set_modified(at).unwrap();
    drop(file);
    assert_eq!(f.search_later(None), first);
    // Not even once the item's turn comes again.
    f.glossary(f.another(), None);
    assert_eq!(f.search_later(None), first);
    let titled = |f: &Fixture| format!("{:?}", f.glossary(f.item, None)).contains("Kaze no Uta");
    assert!(!titled(&f));

    // The titles are read each time.
    let mut row = AuthoredRow::new("Kaze no Uta".into());
    row.links.push(SongLink {
        kind: SongKind::User,
        id: "4f2f1c1e-5d0c-4c57-9d6f-3f0f6b1f7a11".into(),
        title: "Kaze no Uta".into(),
        artist: "Fuu".into(),
        recording: None,
    });
    let list = AuthoredList::new(vec![row]);
    let mut setlist = Setlist::new(f.item);
    setlist.choice = Some(Choice::Authored(list.id()));
    setlist.authored.push(list);
    let _ = lock(&f.library.archive)
        .save_setlist(setlist, Timestamp::now(), &mut lock(&f.library.workspace))
        .unwrap();
    assert!(!titled(&f), "within 30 seconds");
    assert_eq!(f.search_later(None), first);
    assert!(titled(&f));
}

#[test]
fn a_new_channel_name_or_transcript_changes_the_search() {
    let f = Fixture::on("line", "small", &[(1., 3., "空音です。")]);
    assert_eq!(f.search_later(None), introduced(&f, "Sora Ch.", "空音"));

    let owner = lock(&f.library.archive).catalog().items[&f.item].owner;
    let _ = lock(&f.library.archive)
        .update_channel(owner, &mut lock(&f.library.workspace), |channel| {
            channel.name = "Umi Ch.".into();
        })
        .unwrap();
    assert_eq!(f.search_later(None), introduced(&f, "Umi Ch.", "空音"));

    f.transcribe(&[(1., 3., "海音です。")]);
    assert_eq!(f.search_later(None), introduced(&f, "Umi Ch.", "海音"));

    let mut edits = TranscriptEdits::new(f.item);
    let span = TranscriptSpan::new(1., 3., None);
    edits.segments.push(EditSegment::new(span, "海空です。"));
    let _ = lock(&f.library.archive)
        .save_transcript_edits(
            &mut edits,
            Timestamp::now(),
            &mut lock(&f.library.workspace),
        )
        .unwrap();
    assert_eq!(f.search_later(None), introduced(&f, "Umi Ch.", "海空"));
}

#[test]
fn new_captions_or_another_spoken_language_change_the_search() {
    let f = Fixture::on("line", "small", &[(1., 3., "空音です。")]);
    let captions = |language: &str| AttachmentKind::Subtitles(Some(language.into()));
    let srt = |host: &str| format!("1\n00:00:01,000 --> 00:00:03,000\n{host}です。\n");
    assert_eq!(f.search_later(None), introduced(&f, "Sora Ch.", "空音"));

    f.update(
        &[
            ("subtitles.ja.srt", captions("ja"), &srt("海音")),
            ("subtitles.en.srt", captions("en"), &srt("海空")),
            ("info.json", AttachmentKind::Info, "{}"),
        ],
        |_| {},
    );
    assert_eq!(f.search_later(None), introduced(&f, "Sora Ch.", "海音"));

    // Only the record changes, as nothing reads captions of this format.
    let automatic = AttachmentKind::AutomaticCaptions("en".into());
    f.update(&[("automatic.en.json3", automatic, "")], |_| {});
    assert_eq!(f.search_later(None), introduced(&f, "Sora Ch.", "海空"));

    // Only the file changes.
    fs::write(f.folder().join("info.json"), r#"{"language":"ja"}"#).unwrap();
    assert_eq!(f.search_later(None), introduced(&f, "Sora Ch.", "海音"));
    fs::write(f.folder().join("subtitles.ja.srt"), srt("海の音")).unwrap();
    assert_eq!(f.search_later(None), introduced(&f, "Sora Ch.", "海の音"));
}

#[test]
fn another_clock_or_length_changes_the_search() {
    let talk = [(1., 3., "空音です。"), (60., 63., "海音です。")];
    let f = Fixture::on("line", "small", &talk);
    let both = f.search_later(None);

    // Only the media file changes, so the player's bar ends before the second introduction.
    let media = {
        let archive = lock(&f.library.archive);
        let version = &archive.catalog().items[&f.item].record.versions()[0];
        version.file_name().to_owned()
    };
    tone(&f.folder().join(media), 30);
    assert_eq!(f.search_later(None), introduced(&f, "Sora Ch.", "空音"));

    // The file's first half minute is now a later one of the broadcast.
    let map = Span {
        at: 0.,
        broadcast: 40.,
        length: 30.,
        estimated: false,
    };
    f.update(&[], |item| {
        item.live = Some(Live::Settled);
        assert!(item.set_map(f.version, vec![map]));
    });
    assert_eq!(f.search_later(None), introduced(&f, "Sora Ch.", "海音"));
    assert_ne!(both, introduced(&f, "Sora Ch.", "海音"));
}

#[test]
fn the_page_s_captions_stand_in_for_the_files() {
    let f = Fixture::on("line", "small", &[(1., 3., "空音です。")]);
    let key = |host| introduced(&f, "Sora Ch.", host);
    assert_eq!(f.search_later(None), key("空音"));
    assert_eq!(f.search_later(Some(&shown(f.item, "海音"))), key("海音"));
    assert_eq!(f.search_later(Some(&shown(f.item, "海空"))), key("海空"));
    let other = shown(f.another(), "海音");
    assert_eq!(f.search_later(Some(&other)), key("空音"));
}

#[test]
fn a_transcript_that_could_not_be_read_is_read_again() {
    let f = Fixture::on("line", "small", &[(1., 3., "空音です。")]);
    let record = f.folder().join("transcript-generated.json");
    let bytes = fs::read(&record).unwrap();
    fs::write(&record, "{").unwrap();
    let none = Host::new("Sora Ch.", &[]).key(&f.translator.engine().unwrap().model);
    assert_eq!(f.search_later(None), none);
    fs::write(&record, bytes).unwrap();
    assert_eq!(f.search_later(None), introduced(&f, "Sora Ch.", "空音"));
}

#[test]
fn a_transcript_that_was_away_or_edited_outside_the_app_is_read_again() {
    let f = Fixture::on("line", "small", &[(1., 3., "空音です。")]);
    let record = f.folder().join("transcript-generated.json");
    let away = f.dir.path().join("away.json");
    fs::rename(&record, &away).unwrap();
    let none = Host::new("Sora Ch.", &[]).key(&f.translator.engine().unwrap().model);
    assert_eq!(f.search_later(None), none);
    fs::rename(&away, &record).unwrap();
    assert_eq!(f.search_later(None), introduced(&f, "Sora Ch.", "空音"));

    let text = fs::read_to_string(&record).unwrap();
    fs::write(&record, text.replace("空音", "海の音")).unwrap();
    assert_eq!(f.search_later(None), introduced(&f, "Sora Ch.", "海の音"));
}

/// The catalog has no stamp of a transcript beside a caption file that cannot be read.
#[test]
fn a_new_transcript_beside_an_unreadable_caption_file_changes_the_search() {
    let f = Fixture::on("line", "small", &[(1., 3., "空音です。")]);
    let automatic = AttachmentKind::AutomaticCaptions("ja".into());
    f.update(&[("automatic.ja.srt", automatic, "")], |_| {});
    let captions = f.folder().join("automatic.ja.srt");
    fs::remove_file(&captions).unwrap();
    fs::create_dir(&captions).unwrap();
    for host in ["海音", "海空"] {
        f.transcribe(&[(1., 3., &format!("{host}です。"))]);
        let archive = lock(&f.library.archive);
        assert_eq!(archive.catalog().transcripts.get(&f.item), None);
        drop(archive);
        assert_eq!(f.search_later(None), introduced(&f, "Sora Ch.", host));
    }
}

#[test]
fn items_that_take_turns_keep_their_search() {
    let f = Fixture::on("line", "small", &[(1., 3., "空音です。")]);
    f.glossary(f.item, None);
    let (first, engine) = (f.item, f.translator.engine().unwrap());

    /// Finds the name with the second request.
    struct Reader(u32);
    impl Writer for Reader {
        fn write(&mut self, _: &Request) -> std::result::Result<Answer, Error> {
            self.0 += 1;
            let text = if self.0 == 2 { "Sora" } else { "Kumo" };
            Ok(Answer {
                text: text.into(),
                cut: false,
            })
        }
    }
    let mut reader = Reader(0);
    let mut ask = |search| {
        (f.translator)
            .read_name(&f.library, &engine, &mut reader, search)
            .unwrap();
    };
    // The page goes to other items while a request runs, and the search goes on where it was.
    let search = f.translator.search(first).unwrap();
    assert!(!f.translator.searches(first));
    let others: Vec<_> = (0..KEPT - 1).map(|_| f.another()).collect();
    for item in &others {
        f.glossary(*item, None);
    }
    ask(search);
    assert!(f.translator.searches(first));
    ask(f.translator.search(first).unwrap());
    assert!(!f.translator.searches(first));
    let glossary = format!("{:?}", f.glossary(first, None));
    assert!(glossary.contains("空音"), "{glossary}");

    // The item asked for longest ago goes first.
    f.glossary(f.another(), None);
    let kept = |item| (lock(&f.translator.lexicons).iter()).any(|kept| kept.item == item);
    assert_eq!(lock(&f.translator.lexicons).len(), KEPT);
    assert!(kept(first) && !kept(others[0]) && kept(others[1]));

    // Another model reads names of its own.
    let other = super::Engine {
        model: Model::File("other".into()),
        ..engine.clone()
    };
    f.translator.glossary(&f.library, &other, first, None);
    assert_eq!(lock(&f.translator.lexicons).len(), 1);
    assert!(f.translator.searches(first));
}

#[test]
fn reading_saved_korean_leaves_the_kept_lexicons_alone() {
    let f = Fixture::on("line", "small", &[(1., 3., "空音です。")]);
    let others: Vec<_> = (0..KEPT).map(|_| f.another()).collect();
    for item in &others {
        f.glossary(*item, None);
    }
    let kept = || {
        (lock(&f.translator.lexicons).iter())
            .map(|kept| (kept.item, kept.read))
            .collect::<Vec<_>>()
    };
    let before = kept();
    for item in [f.item, others[0]] {
        let saved = f.translator.saved_captions(&f.library, item, On::Item);
        assert_eq!(saved, Some(vec![]));
    }
    assert_eq!(kept(), before);
    // It finds the names that the page's own reading does.
    let (engine, track) = (f.translator.engine().unwrap(), shown(f.item, "空音"));
    let aside = (f.translator).glossary_aside(&f.library, &engine, f.item, &track);
    assert_eq!(
        format!("{aside:?}"),
        format!("{:?}", f.glossary(f.item, Some(&track)))
    );
}

#[test]
fn a_search_ends_for_every_item_that_shares_it() {
    let f = Fixture::on("line", "small", &[(1., 3., "空音です。")]);
    let items = [f.item, f.another()];
    for item in items {
        f.glossary(item, Some(&shown(item, "空音")));
    }
    assert!(items.iter().all(|item| f.translator.searches(*item)));

    struct Reader;
    impl Writer for Reader {
        fn write(&mut self, _: &Request) -> std::result::Result<Answer, Error> {
            Ok(Answer {
                text: "Sora".into(),
                cut: false,
            })
        }
    }
    let engine = f.translator.engine().unwrap();
    let search = f.translator.search(items[0]).unwrap();
    (f.translator)
        .read_name(&f.library, &engine, &mut Reader, search)
        .unwrap();
    for item in items {
        assert!(!f.translator.searches(item));
        assert!(format!("{:?}", f.glossary(item, None)).contains("空音"));
    }
}
