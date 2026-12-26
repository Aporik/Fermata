use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use fermata_core::index::Workspace;
use rusqlite::params;

use super::report::{self, Stats};
use super::*;

const CHANNEL: &str = "00000000-0000-4000-8000-000000000001";

fn item(n: u32) -> ItemId {
    format!("00000000-0000-4000-8000-00000000010{n}")
        .parse()
        .unwrap()
}

fn at(text: &str) -> Timestamp {
    format!("2026-12-10T{text}Z").parse().unwrap()
}

fn stats(values: &[i64]) -> Stats {
    Stats {
        count: values.len(),
        p50: values.first().copied(),
        p90: values.last().copied(),
        max: values.last().copied(),
    }
}

/// A Workspace with five discoveries, and an Archive where items 1 and 5 have info.json.
fn fixture(folder: &Path) -> (PathBuf, PathBuf, ArchiveId) {
    let id: ArchiveId = "00000000-0000-4000-8000-0000000000aa".parse().unwrap();
    let workspaces = folder.join("workspaces");
    let root = folder.join("archive");
    fs::create_dir_all(&workspaces).unwrap();
    let file = workspaces.join(format!("{id}.sqlite"));
    drop(Workspace::open(&file).unwrap());
    let db = Connection::open(&file).unwrap();
    db.execute(
        "INSERT INTO channels (id, folder, record) VALUES (?1, 'channels/c', '{}')",
        [CHANNEL],
    )
    .unwrap();
    let discoveries = [
        (1, "new", "10:00:00"),
        (2, "new", "13:00:00"),
        (3, "new", "15:00:00"),
        (4, "seen", "15:00:00"),
        (5, "new", "16:00:00"),
    ];
    for (n, class, first_seen) in discoveries {
        db.execute(
            "INSERT INTO discoveries (item, channel, class, first_seen) VALUES (?1, ?2, ?3, ?4)",
            params![
                item(n).to_string(),
                CHANNEL,
                class,
                at(first_seen).to_string()
            ],
        )
        .unwrap();
        let folder = format!("channels/c/items/{n}");
        db.execute(
            "INSERT INTO items (id, owner, folder, record, missing) VALUES (?1, ?2, ?3, '{}', '[]')",
            params![item(n).to_string(), CHANNEL, folder],
        )
        .unwrap();
    }
    let started = at("12:01:00").as_second();
    for (n, info) in [
        (
            1,
            format!(r#"{{"release_timestamp":{started},"duration":7000,"was_live":true}}"#),
        ),
        (
            5,
            r#"{"duration":3600.5,"live_status":"was_live"}"#.to_owned(),
        ),
    ] {
        let folder = root.join(format!("channels/c/items/{n}"));
        fs::create_dir_all(&folder).unwrap();
        fs::write(
            folder.join("item.json"),
            r#"{"attachments":[{"file":"old.info.json","kind":"info"},{"file":"media.info.json","kind":"info"}]}"#,
        )
        .unwrap();
        fs::write(folder.join("media.info.json"), info).unwrap();
    }
    let logs = folder.join("logs").join(id.to_string());
    fs::create_dir_all(&logs).unwrap();
    fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/alpha/fixture.jsonl"),
        logs.join("events-2026-12-10.jsonl"),
    )
    .unwrap();
    // Before the window.
    fs::write(
        logs.join("events-2026-12-01.jsonl"),
        r#"{"at":"2026-12-01T00:00:00Z","kind":"notify","items":1}"#,
    )
    .unwrap();
    (workspaces, root, id)
}

#[test]
fn the_report_answers_each_alpha_question_from_the_fixture_log() {
    let folder = tempfile::tempdir().unwrap();
    let (workspaces, root, id) = fixture(folder.path());
    let now = "2026-12-11T00:00:00Z".parse().unwrap();
    let inputs = read(&workspaces, &root, id, 2, now).unwrap();
    assert_eq!((inputs.lines.len(), inputs.unreadable), (30, 2));
    let report = report::report(&inputs);

    let day = &report.requests.by_day["2026-12-10"];
    let expected: BTreeMap<String, u64> = [
        ("live_tab/foreground", 2),
        ("live_tab/tray", 1),
        ("members_scan/foreground", 2),
        ("recent_scan/tray", 1),
        ("rss/foreground", 1),
        ("rss_members/foreground", 1),
        ("rss/tray", 2),
    ]
    .into_iter()
    .map(|(key, n)| (key.to_owned(), n))
    .collect();
    assert_eq!(*day, expected);
    assert_eq!(report.requests.peak_hour["foreground"], 1);
    assert_eq!(report.requests.peak_hour["tray"], 3);
    assert!((report.requests.mean_hour["tray"] - 2.0).abs() < f64::EPSILON);
    assert_eq!(report.requests.throttled["429"], 1);
    assert_eq!(report.requests.backed_off_minutes, 15);
    // A channel without a membership program, which is no failure and no idle poll.
    assert_eq!(report.requests.members_absent, 1);
    // The signed-in listing counts apart, failures and skips included.
    let listing: Vec<_> = report
        .requests
        .members_listing
        .iter()
        .map(|(outcome, n)| (outcome.as_str(), *n))
        .collect();
    assert_eq!(listing, [("absent", 1), ("parse", 1)]);

    // Seen live at 12:04 in the foreground, three minutes after it started.
    assert_eq!(report.live.delay["foreground"], stats(&[180]));
    assert_eq!(report.lead, stats(&[7200]));
    let after_end: Vec<_> = report
        .live
        .after_end
        .iter()
        .map(|seen| (seen.item, seen.length))
        .collect();
    assert_eq!(after_end, [(item(5), Some(3600))]);

    assert_eq!(report.vod.delay["rss"], stats(&[600]));
    let fallback: Vec<_> = report
        .vod
        .fallback_only
        .iter()
        .map(|seen| seen.item)
        .collect();
    assert_eq!(fallback, [item(3)]);

    let idle: Vec<_> = report
        .idle
        .iter()
        .map(|idle| (idle.source.as_str(), idle.polls, idle.empty))
        .collect();
    assert_eq!(idle, [("live_tab", 3, 1), ("rss", 2, 1)]);

    assert_eq!(report.rules.queued["1"], 2);
    assert_eq!(report.rules.queued["2"], 1);
    assert_eq!(report.rules.twice, [item(2)]);
    assert_eq!(report.rules.not_new, [(item(4), "seen".to_owned())]);

    assert_eq!(report.saves.discovery_to_saved, stats(&[1200, 16200]));
    assert_eq!(report.saves.failures["notReady"], 1);
    assert_eq!(report.saves.failures["outdated"], 1);
    assert_eq!(report.saves.retries, 2);
    assert_eq!(
        report.saves.outdated,
        [(item(2), Some("2026.12.01".to_owned()))]
    );

    assert_eq!(report.session.refreshes["keep_alive/signed_in"], 1);
    assert_eq!(report.session.refreshes["expiry_signal/signed_out"], 1);
    assert_eq!(
        (report.session.expiry_signals, report.session.signed_out),
        (1, 1)
    );

    let text = report::text(&report);
    assert!(
        text.contains("foreground: n=1 p50=3m00s p90=3m00s max=3m00s"),
        "{text}"
    );
    assert!(text.contains("queued twice: 1"), "{text}");
    assert!(text.contains("members listing: absent=1 parse=1"), "{text}");
    assert!(serde_json::to_string(&report).is_ok());
}

#[test]
fn the_report_reads_without_writing() {
    let folder = tempfile::tempdir().unwrap();
    let (workspaces, root, id) = fixture(folder.path());
    let listing = |path: &Path| {
        let mut files: Vec<_> = walk(path)
            .into_iter()
            .map(|file| (fs::read(&file).unwrap(), file))
            .collect();
        files.sort();
        files
    };
    let before = listing(folder.path());
    let now = "2026-12-11T00:00:00Z".parse().unwrap();
    read(&workspaces, &root, id, 2, now).unwrap();
    assert!(before == listing(folder.path()));
}

fn walk(path: &Path) -> Vec<PathBuf> {
    fs::read_dir(path)
        .unwrap()
        .flatten()
        .flat_map(|entry| {
            let path = entry.path();
            if path.is_dir() {
                walk(&path)
            } else {
                vec![path]
            }
        })
        .collect()
}

#[test]
fn options_take_the_days_and_reject_anything_else() {
    let parse = |args: &[&str]| options(args.iter().map(|arg| (*arg).to_owned()));
    let options = parse(&["--", "--days", "14", "--json", "--workspaces", "w"]).unwrap();
    assert_eq!((options.days, options.json), (14, true));
    assert_eq!(options.workspaces, PathBuf::from("w"));
    assert!(parse(&["--days", "0"]).is_err());
    assert!(parse(&["--workspaces", "w"]).is_err());
    assert!(parse(&["--days", "3", "--verbose"]).is_err());
}

#[test]
fn recordings_count_their_starts_reconnects_gaps_and_ends() {
    use fermata_core::diagnostics::{LiveVerdict, Recording, RecordingEnd, RecordingEvent};
    let line = |at: &str, event| Line {
        at: at.parse().unwrap(),
        event: Event::Recording(Recording {
            item: item(1),
            event,
        }),
    };
    let lines = vec![
        line(
            "2026-12-10T00:00:00Z",
            RecordingEvent::Probe {
                verdict: LiveVerdict::Live,
            },
        ),
        line(
            "2026-12-10T00:00:00Z",
            RecordingEvent::Start {
                dvr: Some(true),
                seconds: Some(45),
                signed_in: false,
            },
        ),
        line(
            "2026-12-10T00:00:00Z",
            RecordingEvent::Part { part: 1, index: 0 },
        ),
        line(
            "2026-12-10T00:30:00Z",
            RecordingEvent::Part {
                part: 2,
                index: -40,
            },
        ),
        line(
            "2026-12-10T00:30:00Z",
            RecordingEvent::Gap {
                from: 1790.0,
                to: 1800.5,
            },
        ),
        line(
            "2026-12-10T01:00:00Z",
            RecordingEvent::End {
                ended: RecordingEnd::PostLive,
                parts: 2,
            },
        ),
        line(
            "2026-12-10T01:00:00Z",
            RecordingEvent::Finalized {
                versions: 1,
                unfinalized: 1,
            },
        ),
        line("2026-12-11T00:00:00Z", RecordingEvent::Missed),
    ];
    let report = report::report(&Inputs {
        lines,
        ..Inputs::default()
    });
    let recordings = &report.recordings;
    assert_eq!((recordings.started, recordings.reconnects), (1, 1));
    assert_eq!((recordings.gaps, recordings.gap_seconds), (1, 11));
    assert_eq!(recordings.ended["post_live"], 1);
    assert_eq!((recordings.unfinalized, recordings.missed), (1, 1));
    assert_eq!(recordings.verdicts["live"], 1);
    assert_eq!(recordings.start_delay, stats(&[45]));
    assert!(report::text(&report).contains("reconnects: 1; gaps: 1 (11 s)"));
}
