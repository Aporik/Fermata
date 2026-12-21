use super::*;
use crate::archive::music::{
    Correction, Setlist, SetlistSources, SetlistTime, Snapshot as List, SongKind, SongLink,
    SourceKind, Timebase,
};
use crate::music::{
    Layers,
    tracks::{Bar, Track, tracks},
    view,
};

fn performances(show: &Show, at: f64) -> Vec<Track> {
    let item = &show.f.archive.catalog().items[&show.id].record;
    let list = List {
        kind: SourceKind::Comment,
        id: "list".into(),
        text: "0:10 First / Ensemble\n6:12-6:30 Second / Ensemble\n6:31-6:40 Second / Ensemble"
            .into(),
        stamps: vec![],
        author_handle: None,
        author_channel_id: None,
        observed: NOW,
    };
    let hash = list.hash();
    let sources: SetlistSources = serde_json::from_value(json!({
        "format":1,"item":show.id,"snapshots":{hash.clone():list},
        "sources":[{"latest":hash,"pinned":true,"uploader":false,"absent":false}]
    }))
    .unwrap();
    let mut edits = Setlist::new(show.id);
    let links = ["First", "Third"].map(|title| SongLink {
        kind: SongKind::Work,
        id: uuid::Uuid::new_v4().to_string(),
        title: title.into(),
        artist: "Ensemble".into(),
        recording: None,
    });
    edits.corrections.push(Correction {
        snapshot: hash,
        line: 1,
        start: Some(SetlistTime {
            clock: Timebase::Item,
            seconds: at,
        }),
        non_song: None,
        removed: false,
        links: Some(links.into()),
    });
    let catalog = Layers(vec![]);
    let bar = Bar::alone(show.audio[0].version, show.audio[0].length);
    let shown = view(item, Some(&sources), Some(&edits), &catalog, &bar).unwrap();
    tracks(item, &shown.rows, &[], &bar, &catalog).unwrap()
}

#[test]
fn estimated_medley_short_breaks_and_a_late_setlist_correction() {
    let mut show = Show::new(false);
    show.audio[0].length = 420.;
    person(
        &mut show,
        &[
            (1., 2.),
            (9., 11.),
            (369., 370.5),
            (371., 372.),
            (390., 391.),
            (400., 401.),
        ],
    );
    let tracks = performances(&show, 10.);
    assert_eq!(tracks.len(), 3);
    assert_eq!(tracks[0].title, "First + Third");
    assert!(tracks[0].estimated);
    let timeline = show
        .f
        .archive
        .talk_timeline(show.id, &show.audio, &tracks)
        .unwrap()
        .unwrap();
    let frozen = show
        .f
        .archive
        .summary_snapshot(show.id, &show.audio, &tracks)
        .unwrap()
        .unwrap();
    assert_eq!(timeline.snapshot, frozen);
    assert_eq!(frozen.songs, [10.0..370.0, 372.0..390.0, 391.0..400.0]);
    assert_eq!(
        timeline
            .outside
            .iter()
            .map(|r| (r.start, r.end))
            .collect::<Vec<_>>(),
        [(9., 11.), (369., 370.5)]
    );
    assert_eq!(
        frozen
            .passages
            .iter()
            .map(|p| p.bounds().unwrap())
            .collect::<Vec<_>>(),
        [(1., 2.), (371., 372.), (390., 391.), (400., 401.)]
    );
    let record = summary(&frozen);
    show.f
        .archive
        .save_summary(&record, &frozen, Save::First, &show.audio, &tracks)
        .unwrap();
    // Even a move inside the same gaps invalidates the frozen barriers.
    let changed = performances(&show, 10.25);
    let mut next = record.clone();
    next.segments[0].heading = "변경".into();
    assert!(
        show.f
            .archive
            .save_summary(&next, &frozen, Save::Regenerate, &show.audio, &changed)
            .is_err()
    );
    assert_eq!(show.read().record, record);
    assert!(!show.read().stale);
    let later = performances(&show, 13.);
    let current = show
        .f
        .archive
        .summary_snapshot(show.id, &show.audio, &later)
        .unwrap()
        .unwrap();
    assert_ne!(current.passages, frozen.passages);
    assert_eq!(show.read().record, record);
}

#[test]
fn long_monologue_pauses_ties_and_short_tail() {
    let mut show = Show::new(false);
    show.audio[0].length = 800.;
    let rows: Vec<_> = (0..=54)
        .map(|i| {
            let at = f64::from(i * 10);
            let length = match i {
                19 | 21 | 25 => 5.,
                54 => 1.,
                _ => 10.,
            };
            Segment::new(segment(at, at + length), "話")
        })
        .collect();
    show.generate_segments(rows, vec![]);
    let snapshot = show.snapshot();
    // Equal pauses at 200, 220 and 260. Then a continuous monologue.
    assert_eq!(
        snapshot
            .passages
            .iter()
            .map(|p| p.bounds().unwrap())
            .collect::<Vec<_>>(),
        [(0., 215.), (220., 460.), (460., 541.)]
    );
    let ids = snapshot
        .passages
        .iter()
        .flat_map(|p| p.rows.iter().map(|r| r.id))
        .collect::<Vec<_>>();
    assert_eq!(
        ids,
        (1..=55)
            .map(|n| RowId::Segment(position(n)))
            .collect::<Vec<_>>()
    );
}

#[test]
fn a_pause_reaching_past_five_minutes_still_splits_there() {
    let bounds = |spans: &[(f64, f64)]| {
        let mut show = Show::new(false);
        show.audio[0].length = 600.;
        person(&mut show, spans);
        let snapshot = show.snapshot();
        (snapshot.passages.iter())
            .map(|p| p.bounds().unwrap())
            .collect::<Vec<_>>()
    };
    let mut speech: Vec<_> = (0..24)
        .map(|i| (f64::from(i * 10), f64::from(i * 10 + 10)))
        .collect();
    speech.extend([(310., 320.), (320., 330.)]);
    assert_eq!(bounds(&speech), [(0., 240.), (310., 330.)]);
    assert_eq!(
        bounds(&[(0., 5.), (5., 10.), (10., 15.), (500., 505.)]),
        [(0., 15.), (500., 505.)]
    );
}

#[test]
fn overlapping_cues_use_latest_end_and_an_overlong_quote_stays_whole() {
    let mut show = Show::with_caption(None, AttachmentKind::Subtitles(Some("ja".into())));
    show.generate(&show.run("後"));
    show.audio[0].length = 180.;
    let long = "3\n00:00:12,000 --> 00:01:27,000\n長い話\n";
    fs::write(show.path(CAPTION),format!("1\n00:00:01,000 --> 00:00:10,000\n一\n\n2\n00:00:02,000 --> 00:00:03,000\n二\n\n{long}\n4\n00:01:28,000 --> 00:01:29,000\n最後\n")).unwrap();
    let timeline = show
        .f
        .archive
        .talk_timeline(show.id, &show.audio, &[])
        .unwrap()
        .unwrap();
    let frozen = &timeline.snapshot;
    assert_eq!(frozen.passages.len(), 2);
    assert_eq!(frozen.passages[0].bounds(), Some((1., 10.)));
    assert_eq!(frozen.passages[0].evidence(0..2).unwrap().end, 10.);
    assert_eq!(timeline.outside.len(), 1);
    let outside = &timeline.outside[0];
    assert_eq!(
        (outside.start, outside.end, outside.text.as_str()),
        (12., 87., "長い話")
    );
    let mut record = summary(frozen);
    let mut gap = record.clone();
    let mut evidence = frozen.passages[0].evidence(0..2).unwrap();
    evidence.rows[1].id = RowId::Cue(position(3));
    gap.segments[0].sentences[0].evidence = evidence;
    assert!(parse::<Summary>(&serialize(&gap)).is_err());
    record.segments[0].sentences.remove(0);
    show.save(&record, Save::First).unwrap();
    let mut cropped = record.clone();
    cropped.segments[0].start = 2.;
    assert!(show.save(&cropped, Save::Regenerate).is_err());
    fs::write(show.path(CAPTION), long).unwrap();
    assert!(
        show.f
            .archive
            .summary_snapshot(show.id, &show.audio, &[])
            .unwrap()
            .is_none()
    );
    assert_eq!(show.read().record, record);
}

#[test]
fn changes_of_clock_and_skipped_singing_separate_talk() {
    let mut show = Show::new(false);
    let version = show.audio[0].version;
    show.generate_segments(vec![], vec![segment(6., 8.)]);
    person(&mut show, &[(1., 2.), (4., 5.), (5., 7.), (8., 9.)]);
    show.edit(|e| {
        e.segments.push(EditSegment::new(
            TranscriptSpan::new(2., 3., Some(version)),
            "別",
        ))
    });
    assert_eq!(starts(&show), [vec![1.], vec![2.], vec![4.], vec![8.]]);
}

#[test]
fn nested_citations_and_topics_are_checked_on_scan_and_replacement() {
    let mut show = Show::new(false);
    show.audio[0].length = 120.;
    person(
        &mut show,
        &[
            (0., 1.),
            (2., 3.),
            (4., 5.),
            (6., 7.),
            (59., 60.),
            (60., 60.001),
        ],
    );
    let frozen = show.snapshot();
    let p = &frozen.passages[0];
    assert!(p.evidence(0..6).is_none());
    let mut record = summary(&frozen);
    record.segments[0].sentences[0].evidence = p.evidence(0..5).unwrap();
    show.save(&record, Save::First).unwrap();
    let path = show.path(Summary::FILE);
    let bytes = fs::read(&path).unwrap();
    let mut duplicate = record.clone();
    duplicate.segments.push(record.segments[0].clone());
    let mut dangling = record.clone();
    dangling.topics[0].segments.push(2);
    let mut repeated = record.clone();
    let rows = &mut repeated.segments[0].sentences[0].evidence.rows;
    rows.insert(0, rows[0].clone());
    let mut overlong = record.clone();
    let citation = &mut overlong.segments[0].sentences[0].evidence;
    citation.rows.push(p.rows[5].clone());
    citation.end = 60.001;
    let mut mixed = record.clone();
    mixed.segments[0].sentences[5].evidence.version = VersionId::generate();
    let mut conflicting = record.clone();
    let mut evidence = record.segments[0].sentences[0].evidence.clone();
    evidence.rows[0].text = "別".into();
    conflicting.segments[0].sentences[1].evidence = evidence;
    for bad in [duplicate, dangling, repeated, overlong, mixed, conflicting] {
        assert!(show.save(&bad, Save::Regenerate).is_err());
        assert_eq!(fs::read(&path).unwrap(), bytes);
        fs::write(&path, serialize(&bad)).unwrap();
        show.f.archive.rescan().unwrap();
        assert!(
            show.f
                .archive
                .catalog()
                .problems
                .iter()
                .any(|p| p.folders[0].ends_with(Summary::FILE))
        );
        assert!(show.save(&record, Save::Regenerate).is_err());
        fs::write(&path, &bytes).unwrap();
    }
}

#[test]
fn publisher_captions_also_respect_skipped_singing_without_analysis() {
    let mut show = Show::with_caption(None, AttachmentKind::Subtitles(Some("ja".into())));
    let frozen = show.snapshot();
    let record = summary(&frozen);
    show.generate_segments(vec![], vec![segment(2., 2.1)]);
    let timeline = show
        .f
        .archive
        .talk_timeline(show.id, &show.audio, &[])
        .unwrap()
        .unwrap();
    assert!(timeline.snapshot.passages.is_empty());
    assert_eq!(timeline.outside[0].text, "字幕");
    assert!(
        show.f
            .archive
            .save_summary(&record, &frozen, Save::First, &show.audio, &[])
            .is_err()
    );
}

#[test]
fn an_uncited_source_edit_during_generation_preserves_the_saved_record() {
    let mut show = Show::new(false);
    show.generate(&show.run("最初"));
    let frozen = show.snapshot();
    let mut record = summary(&frozen);
    record.segments[0].sentences.remove(0);
    show.f
        .archive
        .save_summary(&record, &frozen, Save::First, &show.audio, &[])
        .unwrap();
    show.generate(&show.run("変更"));
    let mut next = record.clone();
    next.overview[0] = "바뀌었다.".into();
    assert!(matches!(
        show.f
            .archive
            .save_summary(&next, &frozen, Save::Regenerate, &show.audio, &[]),
        Err(Error::Changed(_))
    ));
    assert_eq!(show.read().record, record);
    assert!(show.read().stale);
}

#[test]
fn an_unmapped_skip_keeps_publisher_cues_readable_but_separate() {
    let mut show = Show::with_caption(None, AttachmentKind::Subtitles(Some("ja".into())));
    fs::write(
        show.path(CAPTION),
        format!("{SUBS}\n2\n00:00:04,000 --> 00:00:05,000\n次\n"),
    )
    .unwrap();
    let other = show.f.staged_from(Origin::Import, "unmapped");
    show.add(&other);
    assert_eq!(starts(&show), [vec![2., 4.]]);
    show.generate_segments(
        vec![],
        vec![TranscriptSpan::new(1., 2., Some(other.version().id))],
    );
    assert_eq!(starts(&show), [vec![2.], vec![4.]]);
}

#[test]
fn a_thin_segment_stays_original_text_beside_fuller_talk() {
    let mut show = Show::new(false);
    let talk = |letters: usize| {
        vec![
            Segment::new(segment(1., 2.), "はい"),
            Segment::new(segment(10., 11.), "話".repeat(letters - 1)),
            Segment::new(segment(11., 12.), "、話。"),
        ]
    };
    let skipped = vec![segment(4., 6.)];
    show.generate_segments(talk(40), skipped.clone());
    let timeline = |show: &Show| {
        let timeline = show.f.archive.talk_timeline(show.id, &show.audio, &[]);
        timeline.unwrap().unwrap()
    };
    let shown = timeline(&show);
    assert_eq!(starts(&show), [vec![10., 11.]]);
    assert_eq!(shown.outside.len(), 1);
    assert_eq!(shown.outside[0].text, "はい");
    let record = summary(&shown.snapshot);
    show.save(&record, Save::First).unwrap();
    assert!(!show.read().stale);
    // Where every segment is thin, all of them stay.
    show.generate_segments(talk(39), skipped);
    assert_eq!(starts(&show), [vec![1.], vec![10., 11.]]);
    assert!(timeline(&show).outside.is_empty());
}
