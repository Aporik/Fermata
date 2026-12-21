//! Times the translator on a disposable Archive copy with the real runtime and models:
//!
//! ```text
//! FERMATA_TRANSLATION_ARCHIVE=<Archive copy> FERMATA_TRANSLATION_WORKSPACES=<its Workspaces> \
//!   FERMATA_TRANSLATION_MODELS=<folder with translation/<ID>-<version>/<file>> \
//!   node tools/dev/run.mjs cargo test -p fermata translator::harness -- --ignored --nocapture
//! ```
//!
//! `FERMATA_TRANSLATION_MODEL` names a model of the catalog, the small one by default. Set
//! `FERMATA_SUMMARY_MODEL` to a GGUF that writes without a rest beside it, and
//! `FERMATA_TRANSLATION_API` to a server on this PC, never to a service while the copy holds a
//! real broadcast. A copy of the bundled tools without `ggml-vulkan.dll`, named by
//! `FERMATA_TOOLS` in a debug build, hides the GPU. Give each run a fresh copy, since saved
//! translations are not asked for again. It prints counts and times only, never text.
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::mpsc;
use std::thread;

use fermata_core::archive::{Archive, ItemId};
use fermata_core::language::{Model as _, Request as Prompt};
use fermata_core::music::On;
use serde_json::{Value, json};
use tauri::ipc::InvokeResponseBody;

use super::commands::WantedLines;
use super::*;
use crate::language::api::Api;
use crate::language::catalog::TRANSLATION;
use crate::language::models::Models;

fn path(variable: &str) -> PathBuf {
    let path = std::env::var_os(variable).unwrap_or_else(|| panic!("set {variable}"));
    std::path::absolute(path).unwrap()
}

struct Watch {
    translator: Translator,
    library: Library,
    item: ItemId,
    index: u32,
    chat: Arc<crate::chat::Kept>,
    lines: u32,
    /// Each event with the time it came.
    events: Mutex<mpsc::Receiver<(Instant, Value)>>,
}

impl Watch {
    fn open() -> Self {
        let archive = Archive::open(path("FERMATA_TRANSLATION_ARCHIVE")).unwrap();
        let workspaces = path("FERMATA_TRANSLATION_WORKSPACES");
        let library = Library::new(archive, &workspaces).unwrap();
        let api = tempfile::tempdir().unwrap().keep();
        let local = Models::new(&path("FERMATA_TRANSLATION_MODELS"), &TRANSLATION);
        let choice = ModelChoice::with(&TRANSLATION, local, Arc::new(Api::load(api)));
        if let Ok(address) = std::env::var("FERMATA_TRANSLATION_API") {
            assert_eq!(choice.connect(&address, None, "").unwrap().1, None);
        } else {
            let model = std::env::var("FERMATA_TRANSLATION_MODEL");
            let model = model.unwrap_or_else(|_| TRANSLATION.models[0].id.into());
            choice.choose_local(&model).unwrap();
            assert_eq!(
                choice.local.installed().map(|entry| entry.id),
                Some(&*model)
            );
        }
        let items: Vec<_> = lock(&library.archive)
            .catalog()
            .items
            .keys()
            .copied()
            .collect();
        let (item, index, chat) = (items.into_iter())
            .filter_map(|item| {
                let index = crate::chat::opened(&library, item)?;
                match crate::chat::known(&library, item, index)? {
                    crate::chat::Known::Saved(chat) => Some((item, index, chat)),
                    crate::chat::Known::Online { .. } => None,
                }
            })
            .max_by_key(|(.., chat)| chat.index.len())
            .expect("an item with chat");
        let lines = chat.index.len() as u32;
        let translator = Translator::new(choice);
        let (tx, events) = mpsc::channel();
        translator.listen(tauri::ipc::Channel::new(move |body| {
            if let InvokeResponseBody::Json(body) = body {
                let _ = tx.send((Instant::now(), serde_json::from_str(&body).unwrap()));
            }
            Ok(())
        }));
        Self {
            translator,
            library,
            item,
            index,
            chat,
            lines,
            events: Mutex::new(events),
        }
    }

    /// Plays the page beside the thread, and a model that writes all the time if one is set.
    fn run(&self, act: impl FnOnce()) {
        let stop = Cancel::default();
        /// Ends the threads after a failed assertion too.
        struct Stop<'a>(&'a Cancel);
        impl Drop for Stop<'_> {
            fn drop(&mut self) {
                self.0.cancel();
            }
        }
        thread::scope(|scope| {
            let guard = Stop(&stop);
            let run = || self.translator.run(&self.library, &stop);
            let thread = scope.spawn(move || crate::diagnostics::capture(run));
            if std::env::var_os("FERMATA_SUMMARY_MODEL").is_some() {
                let (loaded, ready) = mpsc::channel();
                let stop = &stop;
                scope.spawn(move || write_without_rest(stop, &loaded));
                ready.recv().unwrap();
            }
            act();
            drop(guard);
            for event in thread.join().unwrap() {
                println!("  {event:?}");
            }
        });
    }

    fn want(&self, from: u32, to: u32, at: i32) -> Instant {
        let start = Instant::now();
        self.translator.want_chat(Some(WantedChat {
            item: self.item,
            lines: WantedLines::Saved {
                index: self.index,
                from,
                to,
                at,
            },
        }));
        start
    }

    fn stopped(&self) -> bool {
        let state = &lock(&self.translator.desk).state;
        matches!(state, TranslationState::Stopped { .. })
    }

    /// Waits until nothing of the newest lists is left, or nothing on the screen. Returns when
    /// the last chat line and the last sentence came, and how many lines.
    fn settle(&self, screen: bool) -> (Option<Instant>, Option<Instant>, usize) {
        let done = || {
            let version = lock(&self.translator.desk).version;
            let plan = lock(&self.translator.plan);
            plan.follows(version)
                && if screen {
                    !plan.on_screen()
                } else {
                    plan.is_done()
                }
        };
        let start = Instant::now();
        while !done() {
            let state = lock(&self.translator.desk).state.clone();
            assert!(start.elapsed() < Duration::from_secs(60), "{state:?}");
            pause(2);
        }
        let (mut chat, mut captions, mut lines) = (None, None, 0);
        while let Ok((at, event)) = lock(&self.events).try_recv() {
            match event["kind"].as_str().unwrap() {
                "chat" => {
                    chat = Some(at);
                    lines += event["messages"].as_array().unwrap().len();
                }
                "captions" => captions = Some(at),
                _ => println!("  state {}", event["state"]),
            }
        }
        (chat, captions, lines)
    }

    /// `count` positions spread over the chat, always the same.
    fn spread(&self, count: u32) -> impl Iterator<Item = u32> {
        let step = self.lines / (count + 1);
        (1..=count).map(move |n| n * step)
    }
}

#[expect(clippy::disallowed_methods, reason = "polls like a page")]
fn pause(ms: u64) {
    thread::sleep(Duration::from_millis(ms));
}

fn write_without_rest(stop: &Cancel, loaded: &mpsc::Sender<()>) {
    let schema = json!({"type":"array", "items":{"type":"string"}, "minItems":30});
    let runtime = Runtime::bundled().unwrap();
    let model = path("FERMATA_SUMMARY_MODEL");
    let done = runtime.run(&model, 8192, stop, |session, _| -> Result<()> {
        let _ = loaded.send(());
        loop {
            session.generate(&Prompt {
                prompt: "Write thirty long sentences about the sea as a JSON array.",
                json_schema: &schema,
                temperature: Some(0.0),
                top_k: Some(1),
                top_p: Some(1.0),
                seed: Some(42),
                output_tokens: 6000,
            })?;
        }
    });
    println!("  the other model ended with {:?}", done.err());
}

fn report(what: &str, mut times: Vec<Duration>) {
    times.sort();
    let at = |share: f64| times[((times.len() - 1) as f64 * share).round() as usize].as_millis();
    let (count, half, most, last) = (times.len(), at(0.5), at(0.95), at(1.0));
    println!("{what}: n {count}, p50 {half} ms, p95 {most} ms, max {last} ms");
}

#[test]
#[ignore = "needs a disposable Archive copy and the local models"]
fn lines_seeks_and_playback() {
    let watch = Watch::open();
    println!("{} chat lines", watch.lines);
    let read = || {
        let captions = (watch.translator)
            .captions(&watch.library, watch.item, On::Item, None, None)
            .unwrap();
        serde_json::to_value(captions).unwrap()
    };
    let captions = read();
    let revision = captions["revision"].as_str().unwrap().to_owned();
    let sentences = captions["sentences"].as_array().unwrap().clone();
    let caption = |at: f64| {
        watch.translator.want_captions(Some(WantedCaptions {
            revision: revision.clone(),
            at,
        }));
    };
    let time = |line: u32| watch.chat.index.time(line as usize).unwrap();
    let position = |at: i32| watch.chat.index.position(at) as u32;
    /// Before every line, so none is ahead.
    const NEVER: i32 = i32::MIN / 2;
    watch.run(|| {
        // The first line pays for the load, and the host's name goes on beside the next ones.
        let start = watch.want(watch.lines / 2, watch.lines / 2 + 200, NEVER);
        while !watch.translator.waits()
            || lock(&watch.translator.desk).state != TranslationState::Ready
        {
            assert!(!watch.stopped());
            pause(2);
        }
        println!("loaded after {} ms", start.elapsed().as_millis());
        watch.settle(false);

        let mut alone = Vec::new();
        for line in watch.spread(200) {
            let start = watch.want(line, line + 1, NEVER);
            if let (Some(chat), ..) = watch.settle(true) {
                alone.push(chat - start);
            }
        }
        report("one visible line", alone);

        let (mut screens, mut cues, mut count) = (Vec::new(), Vec::new(), 0);
        for line in watch.spread(23) {
            let line = line + 7;
            let at = time(line + 19);
            let start = watch.want(line, line + 20, at);
            caption(f64::from(at) / 1000.);
            let (chat, captions, lines) = watch.settle(true);
            count += lines;
            screens.extend(chat.map(|chat| chat - start));
            cues.extend(captions.map(|captions| captions - start));
        }
        println!("{count} lines in all seeks");
        report("20 lines after a seek", screens);
        report("cues after a seek", cues);

        // The busiest minute and what follows it, at the speed of the video.
        let busiest = (0..watch.lines - 1).max_by_key(|&line| position(time(line) + 60_000) - line);
        let from = f64::from(time(busiest.unwrap())) / 1000.;
        let start = Instant::now();
        // The seeks can have brought some already.
        let mut korean: HashSet<u64> = (0..)
            .zip(read()["sentences"].as_array().unwrap())
            .filter(|(_, sentence)| !sentence["korean"].is_null())
            .map(|(index, _)| index)
            .collect();
        let mut in_time = (0, 0);
        let mut next = 0;
        while start.elapsed() < Duration::from_secs(75) {
            let at = from + start.elapsed().as_secs_f64();
            let line = position((at * 1000.) as i32);
            if start.elapsed().as_secs() >= next {
                next += 1;
                watch.want(line.saturating_sub(15), line, (at * 1000.) as i32);
                caption(at);
            }
            while let Ok((_, event)) = lock(&watch.events).try_recv() {
                for sentence in event["sentences"].as_array().into_iter().flatten() {
                    korean.insert(sentence["index"].as_u64().unwrap());
                }
            }
            pause(50);
            let later = at + 0.05;
            if start.elapsed() > Duration::from_secs(30) {
                for (index, sentence) in (0..).zip(&sentences) {
                    let begins = sentence["start"].as_f64().unwrap();
                    if (at..later).contains(&begins) {
                        in_time.0 += u32::from(korean.contains(&index));
                        in_time.1 += 1;
                    }
                }
            }
        }
        println!(
            "cues in Korean as they start: {} of {}",
            in_time.0, in_time.1
        );
    });
}

/// Ends the servers that this process started.
fn kill() {
    let filter = format!(
        "Name='llama-server.exe' and ParentProcessId={}",
        std::process::id()
    );
    let script = format!(
        "Get-CimInstance Win32_Process -Filter \"{filter}\" | ForEach-Object {{ Stop-Process -Id \
         $_.ProcessId -Force }}"
    );
    let mut command = fermata_core::process::command(std::path::Path::new("powershell.exe"));
    assert!(
        command
            .args(["-NoProfile", "-Command", &script])
            .status()
            .unwrap()
            .success()
    );
}

#[test]
#[ignore = "needs a disposable Archive copy and the local models"]
fn a_killed_server_comes_back_on_the_cpu_and_then_stops() {
    let watch = Watch::open();
    let stopped = || watch.stopped();
    watch.run(|| {
        watch.want(0, 200, i32::MAX / 2);
        while !watch.translator.on_screen() || watch.translator.crowds() {
            pause(5);
        }
        pause(1000);
        println!("killing the first server");
        kill();
        let start = Instant::now();
        while !watch.translator.crowds() {
            pause(5);
        }
        while lock(&watch.translator.desk).state != TranslationState::Ready {
            pause(5);
        }
        println!("back after {} ms", start.elapsed().as_millis());
        watch.want(1000, 1200, i32::MAX / 2);
        pause(2000);
        println!("killing the second server");
        kill();
        while !stopped() {
            pause(5);
        }
        println!("stopped");
        watch.translator.retry().unwrap();
        while stopped() {
            pause(5);
        }
        while lock(&watch.translator.desk).state != TranslationState::Ready {
            pause(5);
        }
        println!("ready again after a retry");
    });
}
