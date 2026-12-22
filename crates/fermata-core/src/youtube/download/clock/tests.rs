use std::fs;

use super::super::Quality;
use super::super::tests::Fixture;
use crate::archive::{Clock, Span};
use crate::import::Cancel;
use crate::test_media::ffmpeg;
use crate::test_media::synth::{Encoding, RATE, Sound, encode, render};

/// Opus with a small picture, as a saved video holds.
const SAVED: Encoding = Encoding {
    codec: "libopus",
    bitrate: "96k",
    video: Some(48),
};
const UPLOAD: f64 = 40.0;

/// Writes `ranges` of the upload's generated talk, in order, as the next file to save.
fn upload(fixture: &Fixture, ranges: &[(f64, f64)], seed: u64) {
    let sound = render(&[(Sound::Talk(seed), UPLOAD)]);
    let sample = |seconds: f64| (seconds * RATE as f64).round() as usize;
    let samples: Vec<f32> = (ranges.iter())
        .flat_map(|&(from, to)| sound[sample(from)..sample(to)].iter().copied())
        .collect();
    encode(
        &ffmpeg(),
        &samples,
        SAVED,
        &fixture.dir.path().join("source.mkv"),
    );
}

/// Saves the media [`upload`] wrote last.
fn save(fixture: &mut Fixture) {
    let job = fixture.media(Quality::Best);
    let states = fixture.save("copy", job, &Cancel::default());
    assert!(states.last().unwrap().starts_with("Done"), "{states:?}");
}

fn format(fixture: &Fixture) -> serde_json::Value {
    let bytes = fs::read(fixture.item_dir().join("item.json")).unwrap();
    serde_json::from_slice::<serde_json::Value>(&bytes).unwrap()["format"].clone()
}

fn near(found: f64, expected: f64) -> bool {
    (found - expected).abs() < 0.25
}

/// The only measured span of a map, which `seconds` of sound fill.
fn measured(map: &[Span]) -> Span {
    let measured: Vec<_> = map.iter().filter(|span| !span.estimated).collect();
    let [span] = measured[..] else {
        panic!("{map:?}")
    };
    *span
}

#[test]
fn a_redownload_that_starts_2_seconds_later_takes_the_uploads_clock() {
    let mut fixture = Fixture::new();
    upload(&fixture, &[(0.0, UPLOAD)], 1);
    save(&mut fixture);
    upload(&fixture, &[(2.0, UPLOAD)], 1);
    save(&mut fixture);

    let record = fixture.record();
    let [old, new] = record.versions() else {
        panic!("{:?}", record.versions())
    };
    assert_eq!(record.representative(), Some(new));
    let [identity] = old.map[..] else {
        panic!("{:?}", old.map)
    };
    assert_eq!((identity.at, identity.broadcast), (0.0, 0.0));
    assert!(near(identity.length, UPLOAD), "{identity:?}");
    let span = measured(&new.map);
    assert!(near(span.broadcast - span.at, 2.0), "{:?}", new.map);
    assert_eq!(format(&fixture), 2);
    // A note at 0:30 seeks the redownload at 0:28, and the first 2 seconds play from the upload.
    let at = record.clock_map(new).to_version(30.0).unwrap();
    assert!(near(at, 28.0), "{at}");
    assert_eq!(record.clock_map(new).to_version(1.0), None);
    assert_eq!(record.clock_map(old).to_version(1.0), Some(1.0));
}

#[test]
fn a_redownload_with_a_cut_is_placed_but_keeps_the_representative() {
    let mut fixture = Fixture::new();
    upload(&fixture, &[(0.0, UPLOAD)], 1);
    save(&mut fixture);
    upload(&fixture, &[(0.0, 15.0), (27.0, UPLOAD)], 1);
    save(&mut fixture);

    let record = fixture.record();
    let [old, new] = record.versions() else {
        panic!("{:?}", record.versions())
    };
    assert_eq!(record.representative(), Some(old));
    assert_eq!(old.map.len(), 1);
    assert!(!new.map.is_empty());
    // After the cut the redownload holds the upload's second 30 at its second 18.
    let at = record.clock_map(new).to_version(30.0).unwrap();
    assert!(near(at, 18.0), "{:?}", new.map);
    assert_eq!(format(&fixture), 2);
}

#[test]
fn an_uncertain_redownload_stays_unplaced_and_changes_nothing_else() {
    let mut fixture = Fixture::new();
    upload(&fixture, &[(0.0, UPLOAD)], 1);
    save(&mut fixture);
    let before = fixture.record();
    upload(&fixture, &[(0.0, UPLOAD)], 2);
    save(&mut fixture);

    let record = fixture.record();
    let [old, new] = record.versions() else {
        panic!("{:?}", record.versions())
    };
    assert_eq!(old, &before.versions()[0]);
    assert!(new.map.is_empty());
    assert_eq!(record.representative(), Some(old));
    assert_eq!(record.clock_map(old), Clock::Own);
    assert_eq!(record.clock_map(new), Clock::Unplaced);
    assert_eq!(format(&fixture), 1);
}

#[test]
fn a_redownload_whose_representative_file_is_gone_stays_unplaced() {
    let mut fixture = Fixture::new();
    upload(&fixture, &[(0.0, UPLOAD)], 1);
    save(&mut fixture);
    let first = fixture.record().versions()[0].file_name().to_owned();
    fs::remove_file(fixture.item_dir().join(first)).unwrap();
    save(&mut fixture);
    let record = fixture.record();
    assert!(
        record
            .versions()
            .iter()
            .all(|version| version.map.is_empty())
    );
    assert_eq!(record.representative(), Some(&record.versions()[0]));
}
