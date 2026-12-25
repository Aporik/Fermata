//! Quitting from the tray. It asks first while it would stop a recording, a save, or an import.

use std::collections::HashSet;
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::Duration;

use fermata_core::archive::ItemId;
use serde::Serialize;
use specta::Type;
use tauri::ipc::Channel as Events;
use tauri::{AppHandle, State};

use crate::live::Recorder;
use crate::media::{Library, lock};
use crate::youtube::download::Downloads;

/// The windows that can ask.
#[derive(Default)]
pub struct Quit {
    listeners: Mutex<Vec<Events<RunningWorkDto>>>,
}

/// What quitting now would stop.
#[derive(Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct RunningWorkDto {
    /// The titles of the items being recorded.
    recordings: Vec<String>,
    /// How many items are being saved.
    saves: u32,
    importing: bool,
}

/// The work that runs now, before its titles are read.
pub struct Running {
    recordings: Vec<ItemId>,
    saves: HashSet<ItemId>,
    importing: bool,
}

#[cfg_attr(test, expect(dead_code, reason = "only the tray calls it"))]
impl Running {
    /// `None` when quitting would stop nothing.
    pub fn now(library: &Library, recorder: &Recorder, downloads: &Downloads) -> Option<Self> {
        let running = Self {
            recordings: recorder.recording(),
            saves: downloads.saving(),
            importing: library.importing(),
        };
        let idle = running.recordings.is_empty() && running.saves.is_empty() && !running.importing;
        (!idle).then_some(running)
    }

    /// How many recordings and saves run, such as `녹화 중 1 · 다운로드 중 5`. `None` without either.
    pub fn counts(&self) -> Option<String> {
        let counts = [
            ("녹화 중", self.recordings.len()),
            ("다운로드 중", self.saves.len()),
        ];
        let shown: Vec<_> = (counts.iter())
            .filter(|(_, count)| *count > 0)
            .map(|(label, count)| format!("{label} {count}"))
            .collect();
        (!shown.is_empty()).then(|| shown.join(" · "))
    }

    /// Reads the titles, which waits for the Archive's lock.
    fn describe(self, library: &Library) -> RunningWorkDto {
        let archive = lock(&library.archive);
        let items = &archive.catalog().items;
        let mut recordings: Vec<_> = (self.recordings.iter())
            .map(|item| match items.get(item) {
                Some(entry) => entry.record.title.clone(),
                None => item.to_string(),
            })
            .collect();
        recordings.sort();
        RunningWorkDto {
            recordings,
            saves: u32::try_from(self.saves.len()).unwrap_or(u32::MAX),
            importing: self.importing,
        }
    }
}

#[cfg_attr(test, expect(dead_code, reason = "only the tray calls it"))]
impl Quit {
    /// Asks in the window whether to stop `running` and quit. `false` when no window can ask.
    pub fn ask(&self, library: &Library, running: Running) -> bool {
        let work = running.describe(library);
        let mut listeners = lock(&self.listeners);
        listeners.retain(|listener| listener.send(work.clone()).is_ok());
        !listeners.is_empty()
    }
}

#[tauri::command]
#[specta::specta]
pub fn subscribe_quit_requests(
    on_request: Events<RunningWorkDto>,
    quit: State<'_, Arc<Quit>>,
) -> Result<(), String> {
    lock(&quit.listeners).push(on_request);
    Ok(())
}

/// Quits after the person agreed to stop what runs.
#[tauri::command]
#[specta::specta]
pub fn quit_app(app: AppHandle) -> Result<(), String> {
    app.exit(0);
    Ok(())
}

/// Runs `finish` on a thread of its own and waits at most `limit` for its end. Returns whether it
/// ended by then, and leaves it running when not.
pub fn within(limit: Duration, finish: impl FnOnce() + Send + 'static) -> bool {
    let (ends, ended) = mpsc::channel();
    thread::spawn(move || {
        finish();
        let _ = ends.send(());
    });
    ended.recv_timeout(limit).is_ok()
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use fermata_core::archive::Item;

    use super::*;

    #[test]
    fn counts_name_only_what_runs() {
        let item = || Item::new("Broadcast", None).id();
        let running = |recordings, saves| Running {
            recordings: (0..recordings).map(|_| item()).collect(),
            saves: (0..saves).map(|_| item()).collect(),
            importing: true,
        };
        assert_eq!(running(1, 5).counts().unwrap(), "녹화 중 1 · 다운로드 중 5");
        assert_eq!(running(0, 2).counts().unwrap(), "다운로드 중 2");
        assert_eq!(running(0, 0).counts(), None);
    }

    #[test]
    fn quitting_waits_for_what_ends_in_time_and_no_longer_for_the_rest() {
        let (hold, held) = mpsc::channel::<()>();
        let limit = Duration::from_millis(100);
        let began = Instant::now();
        assert!(!within(limit, move || {
            let _ = held.recv();
        }));
        assert!((limit..limit * 20).contains(&began.elapsed()));
        drop(hold);

        let began = Instant::now();
        assert!(within(Duration::from_secs(60), || {}));
        assert!(began.elapsed() < Duration::from_secs(30));
    }
}

#[test]
fn planted() {
    panic!("planted");
}
