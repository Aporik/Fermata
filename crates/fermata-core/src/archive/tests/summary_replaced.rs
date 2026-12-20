use super::*;

/// Each way a VOD can replace the post-live replay that the transcript and summary were made on
/// while the item was provisional: what the VOD's map holds, and the replay's excerpt that fills
/// what it lacks. Rows are at 2-3, 5-6, 8-9 and 12-14 on the item's clock.
#[test]
fn a_vod_replacing_the_replay_keeps_its_transcript_and_summary_playable() {
    /// Where a row's start plays: seconds into the VOD or into the replay's excerpt.
    #[derive(Debug, PartialEq)]
    enum Plays {
        Vod(f64),
        Excerpt(f64),
    }
    use Plays::{Excerpt as E, Vod as V};
    type Excerpt = Option<(DefectKind, Span)>;
    type Expected = [Plays; 4];
    let cases: [(&str, Vec<Span>, Excerpt, Expected); 5] = [
        (
            "equivalent",
            vec![map(0.0, 0.0, 60.0)],
            None,
            [V(2.0), V(5.0), V(8.0), V(12.0)],
        ),
        (
            "cut",
            vec![map(0.0, 0.0, 4.0), map(4.0, 10.0, 50.0)],
            Some((DefectKind::Cut, map(0.0, 4.0, 6.0))),
            [V(2.0), E(1.0), E(4.0), V(6.0)],
        ),
        (
            "missing start",
            vec![map(0.0, 4.0, 56.0)],
            Some((DefectKind::MissingStart, map(0.0, 0.0, 4.0))),
            [E(2.0), V(1.0), V(4.0), V(8.0)],
        ),
        (
            "missing end",
            vec![map(0.0, 0.0, 10.0)],
            Some((DefectKind::MissingEnd, map(0.0, 10.0, 50.0))),
            [V(2.0), V(5.0), V(8.0), E(2.0)],
        ),
        (
            "muted",
            vec![map(0.0, 0.0, 60.0)],
            Some((DefectKind::Silence, map(0.0, 4.0, 6.0))),
            [V(2.0), E(1.0), E(4.0), V(12.0)],
        ),
    ];
    for (case, vod_map, excerpt, expected) in cases {
        let mut show = Show::new(true);
        let recording = show.audio[0].version;
        // The post-live plan made the replay the representative of the provisional item.
        let mut replay = show.f.staged_from(Origin::PostLive, "replay");
        replay.set_map(vec![map(0.0, 0.0, 60.0)]);
        show.add(&replay);
        let replay = replay.version().id;
        indexed(show.f.archive.discard(
            show.id,
            &[recording],
            Reason::Covered,
            &mut show.f.workspace,
            |item| assert!(item.set_representative(replay)),
        ));
        let mut run = show.run("開始");
        run.input = replay;
        show.generate(&run);
        let record = summary(&show.snapshot());
        assert_eq!(record.input, replay, "{case}");
        show.save(&record, Save::First).unwrap();

        let mut vod = show.f.staged_from(Origin::Vod, "vod");
        vod.set_map(vod_map);
        show.add(&vod);
        let vod = vod.version().id;
        let excerpt = excerpt.map(|(defect, span)| {
            let mut excerpt = show.f.staged_from(Origin::Excerpt, "excerpt");
            excerpt.set_map(vec![span]);
            excerpt.set_defect(defect);
            show.add(&excerpt);
            excerpt.version().id
        });
        let reason = if excerpt.is_some() {
            Reason::Excerpted
        } else {
            Reason::Covered
        };
        indexed(show.f.archive.discard(
            show.id,
            &[replay],
            reason,
            &mut show.f.workspace,
            |item| {
                assert!(item.set_representative(vod));
                item.live = Some(Live::Settled);
            },
        ));

        let transcript = show.f.archive.read_transcript(show.id).unwrap();
        assert_eq!(transcript.generated.unwrap(), run, "{case}");
        let read = show.read();
        assert_eq!(read.record, record, "{case}");
        assert!(!read.stale, "{case}");
        let seeks: Vec<_> = (read.seeks.iter())
            .map(|seek| {
                let seek = seek.unwrap_or_else(|| panic!("{case}: {:?}", read.seeks));
                if Some(seek.version) == excerpt {
                    E(seek.start)
                } else {
                    assert_eq!(seek.version, vod, "{case}");
                    V(seek.start)
                }
            })
            .collect();
        assert_eq!(seeks, expected, "{case}");
    }
}
