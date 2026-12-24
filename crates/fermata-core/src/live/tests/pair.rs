//! Recordings of a stream whose picture and sound also have a playlist each, received by yt-dlp as
//! the app does.

use std::path::Path;

use super::*;
use crate::test_media::ffprobe;

impl Fixture {
    /// The files of the item's versions, each with where it falls on the broadcast clock.
    fn versions(&self, item: ItemId) -> Vec<(PathBuf, Span)> {
        let archive = lock(&self.shared.archive);
        let entry = &archive.catalog().items[&item];
        let folder = archive.root().join(&entry.folder);
        (entry.record.versions().iter())
            .map(|version| (folder.join(version.file_name()), version.map[0]))
            .collect()
    }

    /// Records `stream` as the app does, after a probe that said `dvr`.
    fn record_pair(&self, item: ItemId, stream: &Arc<Stream>, dvr: bool) -> Running {
        Running::with(
            self,
            item,
            Arc::new(Page::new(stream, dvr)),
            self.yt_dlp(&stream.master),
            Config::default(),
        )
    }
}

/// The times of the packets of `file`'s first picture or sound stream, in order.
fn times(file: &Path, stream: &str) -> Vec<f64> {
    let output = std::process::Command::new(ffprobe())
        .args(["-v", "error", "-select_streams", stream])
        .args(["-show_entries", "packet=pts_time", "-of", "csv=p=0"])
        .arg(file)
        .output()
        .unwrap();
    let mut times: Vec<f64> = String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| line.trim_end_matches(',').parse().ok())
        .collect();
    assert!(!times.is_empty(), "{} has no {stream}", file.display());
    times.sort_by(f64::total_cmp);
    times
}

/// Seconds from the first picture of `file` to its first sound.
fn sound_after_picture(file: &Path) -> f64 {
    times(file, "a:0")[0] - times(file, "v:0")[0]
}

/// With DVR on, only the playlists of the picture alone and the sound alone reach the broadcast's
/// start, and they can open a segment apart.
#[test]
fn a_late_start_with_dvr_reaches_the_broadcast_start_with_picture_and_sound_in_sync() {
    let cases = [
        ("sound-later", First { video: 0, audio: 1 }, SEGMENT),
        ("picture-later", First { video: 1, audio: 0 }, -SEGMENT),
    ];
    each(cases, |(name, first, offset)| {
        let fixture = Fixture::new();
        let item = fixture.item(name);
        let stream = fixture.stream_with(name, 60, Some(4), Some(first));
        stream.wait_for(10.0);
        let running = fixture.record_pair(item, &stream, true);
        running.wait_for_part(1);
        stream.wait_more(3.0);
        running.control.stop();
        let (_, seen) = running.join();
        assert!(seen.contains(&Seen::Broadcast(1, 0.0)), "{name}: {seen:?}");
        let part = part::list(&fixture.folder(item)).unwrap().remove(0);
        let in_part = sound_after_picture(&part.media.unwrap());
        assert!((in_part - offset).abs() < 0.1, "{name}: {in_part}");

        assert_eq!(saved(&fixture.finalize(item)), 1);
        let (version, span) = fixture.versions(item).remove(0);
        assert_eq!(span.broadcast, 0.0);
        assert!(span.length >= 9.0, "{name}: {span:?}");
        let in_version = sound_after_picture(&version);
        assert!((in_version - offset).abs() < 0.1, "{name}: {in_version}");
    });
}

/// The muxed playlist lists only the newest segments, though the stream's pair reaches its start.
#[test]
fn a_late_start_without_dvr_records_the_muxed_playlist() {
    let fixture = Fixture::new();
    let item = fixture.item("dvr-off");
    let pair = First { video: 0, audio: 0 };
    let stream = fixture.stream_with("dvr-off", 60, Some(4), Some(pair));
    stream.wait_for(10.0);
    let running = fixture.record_pair(item, &stream, false);
    running.wait_for_part(1);
    running.control.stop();
    let (_, seen) = running.join();
    assert!(
        (seen.iter()).any(|seen| matches!(seen, Seen::Broadcast(1, at) if *at >= 6.0)),
        "{seen:?}"
    );
}

/// One failed reload of a playlist ends only that input of ffmpeg. The part must not go on with
/// the other one alone.
#[test]
fn a_playlist_that_fails_once_leaves_no_hole_in_picture_or_sound() {
    each(["video", "audio"], |failing| {
        let fixture = Fixture::new();
        let item = fixture.item(failing);
        let pair = First { video: 0, audio: 0 };
        let stream = fixture.stream_with(failing, 60, Some(4), Some(pair));
        let running = fixture.record_pair(item, &stream, true);
        running.wait_for_part(1);
        stream.wait_more(3.0);
        #[expect(clippy::cast_precision_loss, reason = "small")]
        let failed = stream.available() as f64;
        stream.fail_once(failing);
        running.wait_for_part(2);
        stream.wait_more(3.0);
        running.control.finish();
        let (_, seen) = running.join();
        assert!(gaps(&seen).is_empty(), "{failing}: {seen:?}");

        assert_eq!(saved(&fixture.finalize(item)), 2);
        for track in ["v:0", "a:0"] {
            let mut aired: Vec<f64> = (fixture.versions(item).iter())
                .flat_map(|(file, span)| {
                    let start = span.broadcast;
                    times(file, track).into_iter().map(move |at| start + at)
                })
                .collect();
            aired.sort_by(f64::total_cmp);
            let hole = (aired.windows(2)).find(|pair| pair[1] - pair[0] > 0.2);
            assert!(hole.is_none(), "{failing} failed: {track} misses {hole:?}");
            assert!(aired[0] < 0.2 && aired[aired.len() - 1] > failed + 1.0);
        }
    });
}

/// The playlists were measured opening up to one 5-second segment apart. 10 seconds leaves a margin
/// over that.
#[test]
fn a_part_whose_sound_starts_late_is_finalized_with_it() {
    let fixture = Fixture::new();
    let item = fixture.item("late-sound");
    let folder = fixture.folder(item);
    std::fs::create_dir_all(&folder).unwrap();
    let made = std::process::Command::new(ffmpeg())
        .args(["-loglevel", "error", "-f", "lavfi", "-i"])
        .args(["testsrc2=d=14:s=160x90:r=10", "-itsoffset", "10"])
        .args(["-f", "lavfi", "-i", "sine=d=4", "-f", "mpegts"])
        .arg(folder.join("001.ts"))
        .status()
        .unwrap();
    assert!(made.success());
    let record = part::Record {
        segment: Some(5.0),
        first_sequence: Some(0),
        began: Some(Timestamp::now()),
        ..part::Record::default()
    };
    part::write(&folder, 1, &record).unwrap();
    assert_eq!(saved(&fixture.finalize(item)), 1);
    let offset = sound_after_picture(&fixture.versions(item)[0].0);
    assert!((offset - 10.0).abs() < 0.1, "{offset}");
}
