use jiff::Timestamp;

use super::super::fixture::{Credit, Db, Link};
use super::super::{Installed, Layers, UserSongs};
use super::*;
use crate::archive::music::UserSong;

fn link(found: Match) -> SongLink {
    match found {
        Match::Song { link, .. } => link,
        other => panic!("expected one song, got {other:?}"),
    }
}

fn matched(catalog: &Installed, body: &str) -> Match {
    match_body(body, catalog).unwrap()
}

#[test]
fn a_studio_original_represents_its_work() {
    let mut db = Db::new();
    let singer = db.artist("Kumo", &["くも"]);
    let work = db.work("Sora", &[]);
    let live = db.recording(
        "Sora",
        "Kumo",
        &[Credit {
            artist: singer,
            credited_as: None,
        }],
        Some(300_000),
        &[Link {
            work,
            cover: false,
            live: true,
        }],
    );
    let studio = db.simple("Sora", (singer, "Kumo"), &[Link::of(work)]);
    let (_dir, catalog) = db.install();
    for body in [
        "Sora / Kumo",
        "Kumo - Sora",
        "「Sora」くも",
        "Sora (piano ver.) / Kumo",
        "sora／KUMO",
    ] {
        let found = link(matched(&catalog, body));
        assert_eq!(
            (found.kind, found.id.as_str(), found.recording),
            (SongKind::Work, work.to_string().as_str(), Some(studio)),
            "{body}"
        );
        assert_eq!(
            (found.title.as_str(), found.artist.as_str()),
            ("Sora", "Kumo")
        );
    }
    assert_ne!(live, studio);
    let Match::Song { length, .. } = matched(&catalog, "Sora / Kumo") else {
        panic!()
    };
    assert_eq!(length, Some(200_000));
}

#[test]
fn a_recording_without_a_work_links_by_artist_and_base_title() {
    let mut db = Db::new();
    let singer = db.artist("Kumo", &[]);
    db.simple("Ame", (singer, "Kumo"), &[]);
    let (_dir, catalog) = db.install();
    let id = format!("{singer}:{}", key("Ame"));
    for body in ["Ame / Kumo", "Ame (Acoustic Version) / Kumo", "Ame"] {
        let found = link(matched(&catalog, body));
        assert_eq!(
            (found.kind, found.id.as_str()),
            (SongKind::ArtistTitle, id.as_str()),
            "{body}"
        );
    }
}

#[test]
fn a_conflicting_artist_never_links() {
    let mut db = Db::new();
    let singer = db.artist("Kumo", &[]);
    db.artist("Other", &[]);
    let work = db.work("Sora", &[]);
    db.simple("Sora", (singer, "Kumo"), &[Link::of(work)]);
    let (_dir, catalog) = db.install();
    for body in [
        "Sora / Other",
        "Sora (Other)",
        "Sora - Someone Else",
        "Sora by Nobody",
    ] {
        assert_eq!(matched(&catalog, body), Match::None, "{body}");
    }
    // A bracketed reading is dropped only after the artist is confirmed.
    assert!(matches!(
        matched(&catalog, "Sora (Sora) / Kumo"),
        Match::Song { .. }
    ));
}

#[test]
fn covers_link_the_covered_work() {
    let mut db = Db::new();
    let original = db.artist("Origin", &[]);
    let coverer = db.artist("Coverer", &[]);
    let work = db.work("Hoshi", &[original]);
    let first = db.simple("Hoshi", (original, "Origin"), &[Link::of(work)]);
    let cover = db.simple(
        "Hoshi",
        (coverer, "Coverer"),
        &[Link {
            work,
            cover: true,
            live: false,
        }],
    );
    let (_dir, catalog) = db.install();
    let rows = [
        ("Hoshi / Origin", first, "Origin"),
        ("Hoshi / Coverer", cover, "Coverer"),
        ("Hoshi", first, "Origin"),
    ];
    for (body, recording, artist) in rows {
        let found = link(matched(&catalog, body));
        assert_eq!(found.id, work.to_string(), "{body}");
        assert_eq!(
            (found.recording, found.artist.as_str()),
            (Some(recording), artist),
            "{body}"
        );
    }
}

#[test]
fn a_unique_work_absorbs_work_less_variants_of_its_artist() {
    let mut db = Db::new();
    let singer = db.artist("Kumo", &[]);
    let stranger = db.artist("Stranger", &[]);
    let work = db.work("Niji", &[]);
    let original = db.simple("Niji", (singer, "Kumo"), &[Link::of(work)]);
    db.simple("Niji", (singer, "Kumo"), &[]);
    db.simple("Niji", (stranger, "Stranger"), &[]);
    let (_dir, catalog) = db.install();
    let found = link(matched(&catalog, "Niji / Kumo"));
    assert_eq!(
        (found.id, found.recording),
        (work.to_string(), Some(original))
    );
    // Without a written artist, only the Work's own artist joins it.
    assert_eq!(
        matched(&catalog, "Niji"),
        Match::Several {
            title: Some("Niji".into())
        }
    );
    let found = link(matched(&catalog, "Niji / Stranger"));
    assert_eq!(found.kind, SongKind::ArtistTitle);
}

#[test]
fn competing_works_stay_unlinked() {
    let mut db = Db::new();
    let one = db.artist("One", &[]);
    let two = db.artist("Two", &[]);
    let first = db.work("Hikari", &[]);
    let second = db.work("Hikari", &[]);
    let third = db.work("Kage", &[]);
    let fourth = db.work("Kage", &[]);
    db.simple("Hikari", (one, "One"), &[Link::of(first)]);
    db.simple("Hikari", (two, "Two"), &[Link::of(second)]);
    db.simple("Kage", (one, "One"), &[Link::of(third)]);
    db.simple("Kage", (one, "One"), &[Link::of(fourth)]);
    let (_dir, catalog) = db.install();
    assert_eq!(
        link(matched(&catalog, "Hikari / Two")).id,
        second.to_string()
    );
    assert_eq!(
        matched(&catalog, "Hikari"),
        Match::Several {
            title: Some("Hikari".into())
        }
    );
    // Two Works of one artist with one title stay unlinked.
    assert!(matches!(
        matched(&catalog, "Kage / One"),
        Match::Several { .. }
    ));
}

#[test]
fn multi_work_recordings_are_not_one_song() {
    let mut db = Db::new();
    let singer = db.artist("Kumo", &[]);
    let first = db.work("Part One", &[]);
    let second = db.work("Part Two", &[]);
    db.simple(
        "Suite",
        (singer, "Kumo"),
        &[Link::of(first), Link::of(second)],
    );
    let (_dir, catalog) = db.install();
    assert_eq!(
        matched(&catalog, "Suite / Kumo"),
        Match::Several { title: None }
    );
}

#[test]
fn exact_names_rank_before_shortened_names_and_works() {
    let mut db = Db::new();
    let singer = db.artist("Kumo", &[]);
    let alias = db.work("Tsuki", &[]);
    let named = db.work("Other Name", &[]);
    db.simple("Something Else", (singer, "Kumo"), &[Link::of(alias)]);
    let exact = db.simple("Tsuki", (singer, "Kumo"), &[Link::of(named)]);
    let live = db.work("Yoru", &[]);
    db.simple("Yoru (Live)", (singer, "Kumo"), &[Link::of(live)]);
    let yoru = db.work("Yoru", &[]);
    db.simple("Yoru", (singer, "Kumo"), &[Link::of(yoru)]);
    let (_dir, catalog) = db.install();
    let found = link(matched(&catalog, "Tsuki / Kumo"));
    assert_eq!(
        (found.recording, found.title.as_str()),
        (Some(exact), "Other Name")
    );
    assert_eq!(link(matched(&catalog, "Yoru / Kumo")).id, yoru.to_string());
}

#[test]
fn writers_and_aliases_confirm_the_artist() {
    let mut db = Db::new();
    let writer = db.artist("Composer", &["作曲家"]);
    let singer = db.artist("Singer", &[]);
    let work = db.work("Umi", &[writer]);
    let sung = db.simple("Umi", (singer, "Singer"), &[Link::of(work)]);
    let (_dir, catalog) = db.install();
    let found = link(matched(&catalog, "Umi / 作曲家"));
    assert_eq!((found.id, found.recording), (work.to_string(), Some(sung)));
    // A piece of a written credit is enough, and a whole match outranks it.
    assert_eq!(
        link(matched(&catalog, "Umi / Singer feat. Guest")).id,
        work.to_string()
    );
}

#[test]
fn the_name_written_in_the_credit_breaks_a_tie() {
    let mut db = Db::new();
    let mio = db.artist("Mio", &["ミオ"]);
    let first = db.work("Hana", &[]);
    let second = db.work("Hana", &[]);
    db.simple("Hana", (mio, "ミオ"), &[Link::of(first)]);
    db.simple("Hana", (mio, "Mio & Friends"), &[Link::of(second)]);
    let (_dir, catalog) = db.install();
    assert_eq!(link(matched(&catalog, "Hana / Mio")).id, second.to_string());
}

#[test]
fn length_falls_back_to_another_studio_recording() {
    let mut db = Db::new();
    let singer = db.artist("Kumo", &[]);
    let other = db.artist("Other", &[]);
    let work = db.work("Kaze", &[]);
    let credit = |artist| {
        [Credit {
            artist,
            credited_as: None,
        }]
    };
    db.recording("Kaze", "Kumo", &credit(singer), None, &[Link::of(work)]);
    db.recording(
        "Kaze",
        "Kumo",
        &credit(singer),
        Some(250_000),
        &[Link {
            work,
            cover: false,
            live: true,
        }],
    );
    db.recording(
        "Kaze",
        "Other",
        &credit(other),
        Some(210_000),
        &[Link {
            work,
            cover: true,
            live: false,
        }],
    );
    let (_dir, catalog) = db.install();
    let Match::Song { length, .. } = matched(&catalog, "Kaze / Kumo") else {
        panic!()
    };
    assert_eq!(length, Some(210_000));
}

#[test]
fn user_songs_link_by_title_and_artist() {
    let (_dir, installed) = Db::new().install();
    let song = UserSong::new("Original".into(), "Me & You".into(), Timestamp::UNIX_EPOCH);
    let users = UserSongs::new([&song]);
    let layers = Layers(vec![&installed, &users]);
    for body in ["Original / Me & You", "Original / Me", "Original"] {
        let found = link(match_body(body, &layers).unwrap());
        assert_eq!(
            (found.kind, found.id),
            (SongKind::User, song.id().to_string())
        );
        assert_eq!(found.recording, None);
    }
    assert_eq!(match_body("Original / Them", &layers).unwrap(), Match::None);
}

#[test]
fn interpretations_try_quotes_separators_and_parentheses() {
    let read: Vec<_> = interpretations("「A／B」C")
        .into_iter()
        .map(|i| (i.title, i.artist))
        .collect();
    assert_eq!(read[0], ("A／B".into(), Some("C".into())));
    assert!(read.contains(&("A".into(), Some("B".into()))));
    let read: Vec<_> = interpretations("T by X (Y)")
        .into_iter()
        .map(|i| (i.title, i.artist, i.layout))
        .collect();
    assert!(read.contains(&("T".into(), Some("X (Y)".into()), Layout::By)));
    assert!(read.contains(&("T by X".into(), Some("Y".into()), Layout::Paren)));
    assert_eq!(
        read.last(),
        Some(&("T by X (Y)".into(), None, Layout::Whole))
    );
}

#[test]
fn a_body_without_letters_matches_nothing() {
    let (_dir, catalog) = Db::new().install();
    assert_eq!(matched(&catalog, "♪ / ★"), Match::None);
    assert_eq!(matched(&catalog, ""), Match::None);
}

#[test]
fn a_work_absorbs_only_its_own_reading() {
    let mut db = Db::new();
    let kumo = db.artist("Kumo", &[]);
    let niji = db.artist("Niji", &[]);
    let work = db.work("Kumo", &[]);
    db.simple("Niji", (kumo, "Kumo"), &[]);
    db.simple("Kumo", (niji, "Niji"), &[Link::of(work)]);
    let (_dir, catalog) = db.install();
    assert_eq!(
        matched(&catalog, "Niji / Kumo"),
        Match::Several { title: None }
    );
}

#[test]
fn a_title_with_by_splits_at_the_last_by_too() {
    let mut db = Db::new();
    let singer = db.artist("Ben", &[]);
    let work = db.work("Stand by Me", &[]);
    db.simple("Stand by Me", (singer, "Ben"), &[Link::of(work)]);
    let (_dir, catalog) = db.install();
    assert_eq!(
        link(matched(&catalog, "Stand by Me by Ben")).id,
        work.to_string()
    );
}

#[test]
fn credits_glued_to_a_name_and_names_joined_by_a_dot_still_match() {
    let mut db = Db::new();
    let singer = db.artist("雲の人", &[]);
    let work = db.work("空の歌", &[]);
    db.simple("空の歌", (singer, "雲の人"), &[Link::of(work)]);
    let dotted = db.artist("アメ・フル", &[]);
    let rain = db.work("Rain", &[]);
    db.simple("Rain", (dotted, "アメ・フル"), &[Link::of(rain)]);
    let (_dir, catalog) = db.install();
    for (body, id) in [
        ("空の歌 / 雲の人feat.星の人", work),
        ("空の歌feat.星の人 / 雲の人", work),
        ("空の歌 / 星の人・雲の人", work),
        ("空の歌 / 『雲の人』", work),
        ("Rain / アメ・フル", rain),
        ("Rain / アメ･フル feat. 星の人", rain),
    ] {
        assert_eq!(link(matched(&catalog, body)).id, id.to_string(), "{body}");
    }
}

#[test]
fn a_wave_subtitle_drops_only_with_a_verified_artist() {
    let mut db = Db::new();
    let singer = db.artist("Kumo", &[]);
    let work = db.work("Sora", &[]);
    db.simple("Sora", (singer, "Kumo"), &[Link::of(work)]);
    let (_dir, catalog) = db.install();
    assert_eq!(
        link(matched(&catalog, "Sora ～blue sky～ / Kumo")).id,
        work.to_string()
    );
    assert_eq!(matched(&catalog, "Sora ～blue sky～"), Match::None);
}
