use super::super::fixture::{Db, Link};
use super::super::{Installed, parse};
use super::*;
use crate::archive::music::{SongKind, SourceKind};

fn catalog() -> (tempfile::TempDir, Installed) {
    let mut db = Db::new();
    let kumo = db.artist("Kumo", &[]);
    let sora = db.work("Sora", &[]);
    db.simple("Sora", (kumo, "Kumo"), &[Link::of(sora)]);
    let ame = db.work("Ame", &[]);
    db.simple("Ame", (kumo, "Kumo"), &[Link::of(ame)]);
    let one = db.artist("One", &[]);
    let two = db.artist("Two", &[]);
    let first = db.work("Hikari", &[]);
    let second = db.work("Hikari", &[]);
    db.simple("Hikari", (one, "One"), &[Link::of(first)]);
    db.simple("Hikari", (two, "Two"), &[Link::of(second)]);
    db.install()
}

fn refined(text: &str, catalog: &Installed) -> Vec<Refined> {
    refine(parse(text, &[], SourceKind::Comment), catalog).unwrap()
}

fn shown(rows: &[Refined]) -> Vec<(String, Option<String>, &'static str)> {
    rows.iter()
        .map(|row| {
            let status = match &row.status {
                Status::Song { .. } => "song",
                Status::Several => "several",
                Status::Parsed => "parsed",
                Status::NonSong => "non_song",
            };
            (
                row.display.title.clone(),
                row.display.artist.clone(),
                status,
            )
        })
        .collect()
}

fn row(
    title: &str,
    artist: Option<&str>,
    status: &'static str,
) -> (String, Option<String>, &'static str) {
    (title.into(), artist.map(Into::into), status)
}

#[test]
fn a_unique_title_and_artist_match_beats_a_talk_label() {
    let (_dir, catalog) = catalog();
    let rows = refined(
        "0:00 開始\nTALK\n1:00 Topic\n2:00 Sora / Kumo\n3:00 Ame\n4:00 Unknown / Nobody\n5:00 トーク",
        &catalog,
    );
    assert_eq!(
        shown(&rows),
        vec![
            row("開始", None, "non_song"),
            row("Topic", None, "non_song"),
            row("Sora", Some("Kumo"), "song"),
            row("Ame", None, "non_song"),
            row("Unknown / Nobody", None, "non_song"),
            row("トーク", None, "non_song"),
        ]
    );
    // A header word yields to the same unique match outside a talk section.
    let rows = refined(
        "0:00 Ame / Kumo\n1:00 【告知】Sora / Kumo\n2:00 【告知】Merch / Kumo",
        &catalog,
    );
    assert!(matches!(rows[1].status, Status::Song { .. }));
    assert_eq!(rows[2].status, Status::NonSong);
}

#[test]
fn unlinked_display_follows_the_prevailing_layout() {
    let (_dir, catalog) = catalog();
    let rows = refined(
        "0:00 Kumo / Sora\n1:00 Kumo / Ame\n2:00 Somebody (prod. X) / Unknown Song\n\
         3:00 【初】Lonely Title\n4:00 Hikari\n5:00 One / Hikari",
        &catalog,
    );
    assert_eq!(
        shown(&rows),
        vec![
            row("Sora", Some("Kumo"), "song"),
            row("Ame", Some("Kumo"), "song"),
            row("Unknown Song", Some("Somebody"), "parsed"),
            row("Lonely Title", None, "parsed"),
            row("Hikari", None, "several"),
            row("Hikari", Some("One"), "song"),
        ]
    );
    let Status::Song { link, .. } = &rows[0].status else {
        panic!()
    };
    assert_eq!(link.kind, SongKind::Work);
}

#[test]
fn queries_cover_unmatched_song_entries_once() {
    let (_dir, catalog) = catalog();
    let rows = refined(
        "0:00 New / Band\n1:00 New / Band\n2:00 Sora / Kumo\n3:00 Solo\n4:00 【雑談】近況\n5:00 Hikari",
        &catalog,
    );
    let pairs: Vec<_> = queries(&rows)
        .into_iter()
        .map(|q| (q.title, q.artist))
        .collect();
    assert_eq!(pairs, vec![("New".to_owned(), "Band".to_owned())]);
}

#[test]
fn marks_drop_before_matching_and_names_keep_their_punctuation() {
    let (_dir, catalog) = catalog();
    let rows = refined(
        "0:00 【初】Sora / Kumo\n1:00 Ame / Kumo※1\n2:00 08. -ERROR / niki\n3:00 猫 / DISH//",
        &catalog,
    );
    assert!(matches!(rows[0].status, Status::Song { .. }));
    assert!(matches!(rows[1].status, Status::Song { .. }));
    assert_eq!(
        shown(&rows[2..]),
        vec![
            row("-ERROR", Some("niki"), "parsed"),
            row("猫", Some("DISH//"), "parsed"),
        ]
    );
}
