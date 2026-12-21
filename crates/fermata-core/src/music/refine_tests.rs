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

const LIST: &str = "SETLIST\n10:00 Sora / Kumo\n15:00 Second - Band\n20:00 Third by Band";

#[test]
fn a_rewound_talk_list_suppresses_even_a_unique_title_until_the_next_header() {
    let (_dir, catalog) = catalog();
    let rows = refined(
        &format!("{LIST}\n  \n\n0:10 Greeting\n5:00 Ame\n\n24:00 Plans\nENCORE\n29:00 Ame / Kumo"),
        &catalog,
    );
    assert_eq!(rows[..3], refined(LIST, &catalog));
    assert_eq!(
        shown(&rows[3..]),
        vec![
            row("Greeting", None, "non_song"),
            row("Ame", None, "non_song"),
            row("Plans", None, "non_song"),
            row("Ame", Some("Kumo"), "song"),
        ]
    );
    assert_eq!(rows[4].entry.line, 8);
    assert_eq!(rows[4].entry.talk, Some(Talk::Section));
}

#[test]
fn a_second_list_needs_a_gap_rewind_and_no_shared_time_split_or_verified_artist() {
    let (_dir, catalog) = catalog();
    for tail in [
        "\n1:00 First\n2:00 Second\n3:00 Third",
        "\n\n21:00 First\n22:00 Second\n23:00 Third",
        "\n\n1:00 First\n2:00 Second\n10:00 Third",
        "\n\n1:00 First\n2:00 Second\n3:00 Third\n\n4:00 Unknown | Band",
        "\n\n1:00 First\n2:00 Second\n3:00 Third\n4:00 Ame (Kumo)",
        "\n\n1:00 First\n2:00 Second\nENCORE\n3:00 Third",
        "\nENCORE\n\n1:00 First\n2:00 Second\n3:00 Third",
    ] {
        let rows = refined(&format!("{LIST}{tail}"), &catalog);
        assert!(rows.iter().all(|r| r.status != Status::NonSong), "{tail}");
    }
}

#[test]
fn only_a_headed_section_with_three_split_songs_and_a_verified_artist_qualifies() {
    let (_dir, catalog) = catalog();
    for prefix in [
        LIST.replace("SETLIST\n", ""),
        LIST.replace("Sora / Kumo", "Unknown / Band"),
        LIST.replace("Third by Band", "Third (Band)"),
        LIST.replace("Third by Band", "💬 Third / Band"),
    ] {
        let rows = refined(
            &format!("{prefix}\n\n1:00 First\n2:00 Second\n3:00 Third"),
            &catalog,
        );
        assert!(
            rows[3..].iter().all(|r| r.status != Status::NonSong),
            "{prefix}"
        );
    }
}

#[test]
fn choose_the_first_qualifying_gap_and_count_candidates_before_new_labels() {
    let (_dir, catalog) = catalog();
    let rows = refined(
        &format!(
            "{LIST}\n\n25:00 Fourth\n\n1:00 MC①\n2:00 Plans\n5:00 Recap\n\n3:00 A\n3:00 B\n4:00 C"
        ),
        &catalog,
    );
    assert_eq!(rows[3].status, Status::Parsed);
    assert!(rows[4..].iter().all(|r| r.status == Status::NonSong));
    let rows = refined(
        &format!("{LIST}\n\n1:00 MC①\n2:00 Plans\n3:00 Recap"),
        &catalog,
    );
    assert!(rows[3..].iter().all(|r| r.status == Status::NonSong));
    let rows = refined(
        &format!("{LIST}\n\n1:00 MC\n2:00 Plans\n3:00 Recap"),
        &catalog,
    );
    assert_eq!(rows[4].status, Status::Parsed);
}

#[test]
fn individual_performance_cues_survive_without_reopening_the_section() {
    let (_dir, catalog) = catalog();
    let rows = refined(
        &format!(
            "{LIST}\n\n1:00 Intro\n2:00 🎤 Ame\n3:00 First (TAKE ２)\n4:00 Second (retake)\n\
                  5:00 Third (サビ)\n6:00 Fourth (a cappella)\n7:00 Fifth (chorus)\n8:00 Sixth (アカペラ)\n\
                  9:00 Plans"
        ),
        &catalog,
    );
    assert_eq!(rows[3].status, Status::NonSong);
    assert!(matches!(rows[4].status, Status::Song { .. }));
    assert!(rows[5..11].iter().all(|r| r.status == Status::Parsed));
    assert_eq!(rows[11].status, Status::NonSong);
}

#[test]
fn a_verified_artist_overrides_a_bilingual_opening_label() {
    let mut db = Db::new();
    let artist = db.artist("Stream Start", &[]);
    db.simple("配信開始", (artist, "Stream Start"), &[]);
    let (_dir, catalog) = db.install();
    let rows = refined("0:00 配信開始 / Stream Start", &catalog);
    assert_eq!(rows[0].entry.talk, Some(Talk::Label));
    assert!(matches!(rows[0].status, Status::Song { .. }));
}

#[test]
fn a_bilingual_label_keeps_its_separator_for_the_rewind_check() {
    let (_dir, catalog) = catalog();
    let rows = refined(
        &format!("{LIST}\n\n0:00 配信開始 / Stream Start\n1:00 First\n2:00 Second\n3:00 Third"),
        &catalog,
    );
    assert_eq!(rows[3].status, Status::NonSong);
    assert!(rows[4..].iter().all(|r| r.status == Status::Parsed));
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

#[test]
fn first_marks_and_wrapping_brackets_stay_out_of_the_title_and_artist() {
    let (_dir, catalog) = catalog();
    let rows = refined(
        "0:00 Song C ／ Artist C【初】\n1:00 Song D ／ Artist D (初披露)\n2:00 「Song E／Artist E」\n\
         3:00 【初夏】 ／ Artist F\n4:00 [初]Sora ／ Kumo\n5:00 「初」 ／ Artist G",
        &catalog,
    );
    assert_eq!(
        shown(&rows),
        vec![
            row("Song C", Some("Artist C"), "parsed"),
            row("Song D", Some("Artist D"), "parsed"),
            row("Song E", Some("Artist E"), "parsed"),
            row("【初夏】", Some("Artist F"), "parsed"),
            row("Sora", Some("Kumo"), "song"),
            row("「初」", Some("Artist G"), "parsed"),
        ]
    );
}

#[test]
fn named_parts_of_a_broadcast_count_toward_a_talk_list() {
    let (_dir, catalog) = catalog();
    let rows = refined(
        &format!("{LIST}\n\n1:00 おまけ\n2:00 Plans\n3:00 Recap"),
        &catalog,
    );
    assert!(rows[3..].iter().all(|r| r.status == Status::NonSong));
}
