//! The comparison corpus: each case's broadcast, recorded parts, candidate, expected verdict, and
//! expected defect ranges in broadcast seconds. Media is generated at test time.

use super::{Case, Piece, Why, check};
use crate::promotion::DefectKind::{Cut, Mismatch, MissingEnd, MissingStart, Reorder, Silence};
use crate::promotion::Verdict::{Defects, Equivalent, Uncertain};
use crate::test_media::synth::{Encoding, Sound, VOD};
use Piece::{Lead, Mute, Other, Take};
use Sound::{Hum, Over, Silence as Quiet, Song, Talk, Whisper};

/// A 320-second show of talk and two songs.
const SHOW: &[(Sound, f64)] = &[
    (Talk(1), 70.0),
    (Song(1), 60.0),
    (Talk(2), 80.0),
    (Song(2), 50.0),
    (Talk(3), 60.0),
];
const WHOLE: &[&[Piece]] = &[&[Take(0.0, 320.0)]];
/// The archive starts 1.5 seconds before the broadcast clock, as YouTube's do.
const ARCHIVE: &[Piece] = &[Lead(1.5), Take(0.0, 320.0)];

const fn case(
    broadcast: &'static [(Sound, f64)],
    parts: &'static [&'static [Piece]],
    vod: &'static [Piece],
) -> Case {
    Case {
        broadcast,
        parts,
        vod,
        encoding: VOD,
        speed: 1.0,
        verdict: Equivalent,
        why: None,
        defects: &[],
    }
}

const fn defects(case: Case, defects: &'static [(crate::promotion::DefectKind, f64, f64)]) -> Case {
    Case {
        verdict: Defects,
        defects,
        ..case
    }
}

macro_rules! corpus {
    ($($name:ident: $case:expr;)*) => {
        $(
            #[test]
            fn $name() {
                check(stringify!($name), &$case);
            }
        )*
    };
}

corpus! {
    clean_pair: case(SHOW, WHOLE, &[Take(0.0, 320.0)]);
    archive_a_second_and_a_half_late: case(SHOW, WHOLE, ARCHIVE);
    archive_two_seconds_late_with_video: Case {
        encoding: Encoding { video: Some(36), ..VOD },
        ..case(SHOW, WHOLE, &[Lead(2.0), Take(0.0, 320.0)])
    };
    repeated_song: case(
        &[
            (Talk(4), 40.0),
            (Song(3), 60.0),
            (Talk(5), 40.0),
            (Song(3), 60.0),
            (Talk(6), 30.0),
            (Song(3), 60.0),
            (Song(3), 60.0),
            (Talk(7), 40.0),
        ],
        &[&[Take(0.0, 390.0)]],
        &[Lead(1.5), Take(0.0, 390.0)],
    );
    same_phrase_twice: case(
        &[
            (Talk(8), 50.0),
            (Talk(9), 20.0),
            (Talk(10), 60.0),
            (Talk(9), 20.0),
            (Talk(11), 50.0),
        ],
        &[&[Take(0.0, 200.0)]],
        &[Lead(1.5), Take(0.0, 200.0)],
    );
    silence_of_one_second_is_below_the_threshold: case(
        SHOW,
        WHOLE,
        &[Lead(1.5), Take(0.0, 95.0), Mute(95.0, 96.0), Take(96.0, 320.0)],
    );
    silence_of_3_seconds: defects(
        case(SHOW, WHOLE, &[Lead(1.5), Take(0.0, 90.0), Mute(90.0, 93.0), Take(93.0, 320.0)]),
        &[(Silence, 90.0, 93.0)],
    );
    silence_of_10_seconds: defects(
        case(SHOW, WHOLE, &[Lead(1.5), Take(0.0, 240.0), Mute(240.0, 250.0), Take(250.0, 320.0)]),
        &[(Silence, 240.0, 250.0)],
    );
    silence_at_the_start: defects(
        case(SHOW, WHOLE, &[Lead(1.5), Mute(0.0, 12.0), Take(12.0, 320.0)]),
        &[(Silence, 0.0, 12.0)],
    );
    silence_of_45_seconds: defects(
        case(SHOW, WHOLE, &[Lead(1.5), Take(0.0, 100.0), Mute(100.0, 145.0), Take(145.0, 320.0)]),
        &[(Silence, 100.0, 145.0)],
    );
    cut: defects(
        case(SHOW, WHOLE, &[Lead(1.5), Take(0.0, 150.0), Take(210.0, 320.0)]),
        &[(Cut, 150.0, 210.0)],
    );
    reorder_beside_a_repeated_song: defects(
        case(
            &[
                (Song(4), 40.0),
                (Talk(12), 40.0),
                (Talk(13), 100.0),
                (Song(4), 40.0),
                (Talk(14), 50.0),
            ],
            &[&[Take(0.0, 270.0)]],
            &[Lead(1.5), Take(0.0, 40.0), Take(80.0, 180.0), Take(40.0, 80.0), Take(180.0, 270.0)],
        ),
        &[(Reorder, 40.0, 80.0)],
    );
    // The live study's edited archive: a trimmed start leaves 16 seconds before a cut.
    fragment_before_a_cut: defects(
        case(TONES, WHOLE, &[Take(4.0, 20.0), Take(30.0, 320.0)]),
        &[(MissingStart, 0.0, 4.0), (Cut, 20.0, 30.0)],
    );
    fragment_of_talk_before_a_cut: defects(
        case(SHOW, WHOLE, &[Take(4.0, 20.0), Take(30.0, 320.0)]),
        &[(MissingStart, 0.0, 4.0), (Cut, 20.0, 30.0)],
    );
    fragment_of_12_seconds_before_a_cut: defects(
        case(SHOW, WHOLE, &[Lead(1.5), Take(0.0, 12.0), Take(25.0, 320.0)]),
        &[(Cut, 12.0, 25.0)],
    );
    fragment_between_two_cuts: defects(
        case(
            SHOW,
            WHOLE,
            &[Lead(1.5), Take(0.0, 100.0), Take(120.0, 136.0), Take(150.0, 320.0)],
        ),
        &[(Cut, 100.0, 120.0), (Cut, 136.0, 150.0)],
    );
    missing_start: defects(
        case(SHOW, WHOLE, &[Take(60.0, 320.0)]),
        &[(MissingStart, 0.0, 60.0)],
    );
    recording_in_overlapping_parts_with_a_reconnect_gap: case(
        SHOW,
        &[&[Take(0.0, 120.0)], &[Take(110.0, 230.0)], &[Take(263.0, 320.0)]],
        ARCHIVE,
    );
    overlap_between_parts_counts_once: case(
        SHOW,
        &[&[Take(0.0, 170.0)], &[Take(160.0, 320.0)]],
        &[Take(0.0, 317.0)],
    );
    recording_started_late: case(SHOW, &[&[Take(90.0, 320.0)]], ARCHIVE);
    recording_ended_early: case(SHOW, &[&[Take(0.0, 250.0)]], ARCHIVE);
    gap_over_a_repeated_song: case(
        &[
            (Talk(4), 40.0),
            (Song(3), 60.0),
            (Talk(5), 50.0),
            (Song(3), 60.0),
            (Talk(6), 50.0),
        ],
        &[&[Take(0.0, 150.0)], &[Take(210.0, 260.0)]],
        &[Lead(1.5), Take(0.0, 260.0)],
    );
    near_silent_stream: case(
        WHISPERS,
        &[&[Take(0.0, 245.0)]],
        &[Lead(1.5), Take(0.0, 245.0)],
    );
    higher_quality_but_shorter: defects(
        Case {
            encoding: Encoding { codec: "libopus", bitrate: "160k", video: Some(36) },
            ..case(SHOW, WHOLE, &[Lead(1.5), Take(0.0, 290.0)])
        },
        &[(MissingEnd, 290.0, 320.0)],
    );
    replaced_song: defects(
        case(
            SHOW,
            WHOLE,
            &[Lead(1.5), Take(0.0, 85.0), Other(&[(Song(20), 30.0)]), Take(115.0, 320.0)],
        ),
        &[(Mismatch, 85.0, 115.0)],
    );
    drift: Case {
        speed: 1.002,
        ..case(SHOW, WHOLE, ARCHIVE)
    };
    unrelated_candidate: Case {
        verdict: Uncertain,
        why: Some(Why::NoAlignment),
        ..case(SHOW, WHOLE, &[Other(&[(Talk(30), 160.0), (Song(30), 160.0)])])
    };
    shared_background_with_different_voices: Case {
        verdict: Uncertain,
        why: Some(Why::NoAlignment),
        ..case(
            &[(Over { song: 5, voice: 15 }, 240.0)],
            &[&[Take(0.0, 240.0)]],
            &[Lead(1.5), Other(&[(Over { song: 5, voice: 16 }, 240.0)])],
        )
    };
    talk_replaced_across_block_edges: defects(
        case(
            SHOW,
            WHOLE,
            &[
                Lead(1.5),
                Take(0.0, 97.0),
                Other(&[(Talk(40), 3.0)]),
                Take(100.0, 186.0),
                Other(&[(Talk(41), 4.0)]),
                Take(190.0, 320.0),
            ],
        ),
        &[(Mismatch, 97.0, 100.0), (Mismatch, 186.0, 190.0)],
    );
    hum_in_place_of_a_song: defects(
        case(
            SHOW,
            WHOLE,
            &[Lead(1.5), Take(0.0, 100.0), Other(&[(Hum, 30.0)]), Take(130.0, 320.0)],
        ),
        &[(Mismatch, 100.0, 130.0)],
    );
    hum_in_place_of_talk: defects(
        case(
            SHOW,
            WHOLE,
            &[Lead(1.5), Take(0.0, 150.0), Other(&[(Hum, 30.0)]), Take(180.0, 320.0)],
        ),
        &[(Mismatch, 150.0, 180.0)],
    );
    cut_between_two_hums: defects(
        case(
            HUMS,
            &[&[Take(0.0, 240.0)]],
            &[Lead(1.5), Take(0.0, 80.0), Take(100.0, 240.0)],
        ),
        &[(Cut, 80.0, 100.0)],
    );
    mute_where_the_first_part_dropped_out: defects(
        case(
            SHOW,
            DROPOUT,
            &[Lead(1.5), Take(0.0, 160.0), Mute(160.0, 170.0), Take(170.0, 320.0)],
        ),
        &[(Silence, 160.0, 170.0)],
    );
    cut_where_the_first_part_dropped_out: defects(
        case(SHOW, DROPOUT, &[Lead(1.5), Take(0.0, 160.0), Take(170.0, 320.0)]),
        &[(Cut, 160.0, 170.0)],
    );
    part_with_a_lead_and_a_skip: case(
        SHOW,
        &[&[Lead(3.0), Take(0.0, 150.0), Take(155.0, 320.0)]],
        ARCHIVE,
    );
    mute_broken_by_short_sounds: defects(
        case(SHOW, WHOLE, &[Lead(1.5), Take(0.0, 80.0), Other(BLIPS), Take(100.4, 320.0)]),
        &[(Silence, 80.0, 100.4)],
    );
    mute_of_talk_broken_by_short_talk: defects(
        case(
            SHOW,
            WHOLE,
            &[Lead(1.5), Take(0.0, 240.0), Other(TALK_BLIPS), Take(257.1, 320.0)],
        ),
        &[(Silence, 240.0, 257.1)],
    );
    whisper_replaced_by_another: defects(
        case(
            WHISPERS,
            &[&[Take(0.0, 245.0)]],
            &[Lead(1.5), Take(0.0, 50.0), Other(&[(Whisper(9), 20.0)]), Take(70.0, 245.0)],
        ),
        &[(Mismatch, 50.0, 70.0)],
    );
    // Where pauses outnumber the different whisper, the defect reads as silence.
    whisper_replaced_by_another_later: defects(
        case(
            WHISPERS,
            &[&[Take(0.0, 245.0)]],
            &[Lead(1.5), Take(0.0, 150.0), Other(&[(Whisper(19), 20.0)]), Take(170.0, 245.0)],
        ),
        &[(Silence, 150.0, 170.0)],
    );
    mostly_other_sound: Case {
        verdict: Uncertain,
        why: Some(Why::LowMatch),
        ..case(
            SHOW,
            WHOLE,
            &[Lead(1.5), Take(0.0, 130.0), Other(&[(Talk(50), 100.0), (Song(50), 90.0)])],
        )
    };
    candidate_shorter_than_a_block: Case {
        verdict: Uncertain,
        why: Some(Why::NoAlignment),
        ..case(SHOW, WHOLE, &[Take(100.0, 103.0)])
    };
    // Ranges the alignment cannot place. Each keeps both whole.
    vod_without_any_of_a_partial_recording: Case {
        verdict: Uncertain,
        why: Some(Why::NoAlignment),
        ..case(SHOW, &[&[Take(200.0, 320.0)]], &[Lead(1.5), Take(0.0, 150.0)])
    };
    near_silent_with_two_hums: Case {
        verdict: Uncertain,
        why: Some(Why::NoAlignment),
        ..case(NEAR_SILENT, &[&[Take(0.0, 240.0)]], &[Lead(1.5), Take(0.0, 240.0)])
    };
    vod_aligned_only_in_its_first_half: Case {
        verdict: Uncertain,
        why: Some(Why::LowMatch),
        ..case(SHOW, WHOLE, &[Lead(1.5), Take(0.0, 160.0), Other(&[(Talk(9), 160.0)])])
    };
    other_sound_after_the_last_match: Case {
        verdict: Uncertain,
        why: Some(Why::Unaligned),
        ..case(SHOW, WHOLE, &[Lead(1.5), Take(0.0, 280.0), Other(&[(Talk(9), 40.0)])])
    };
}

/// The live study's generated stream for 320 seconds.
const TONES: &[(Sound, f64)] = &[(Sound::Tones, 320.0)];
/// Talk, a hum, talk, the same hum, and a song, over 240 seconds.
const HUMS: &[(Sound, f64)] = &[
    (Talk(1), 60.0),
    (Hum, 20.0),
    (Talk(2), 20.0),
    (Hum, 20.0),
    (Song(1), 60.0),
    (Talk(3), 60.0),
];
/// The first part's recorder lost the sound of its last 10 seconds, which the second part holds.
const DROPOUT: &[&[Piece]] = &[
    &[Take(0.0, 160.0), Mute(160.0, 170.0)],
    &[Take(160.0, 320.0)],
];
/// Digital silence but for two one-second hums.
const NEAR_SILENT: &[(Sound, f64)] = &[
    (Quiet, 60.0),
    (Hum, 1.0),
    (Quiet, 90.0),
    (Hum, 1.0),
    (Quiet, 88.0),
];
/// Whispers around 5 seconds of silence.
const WHISPERS: &[(Sound, f64)] = &[(Whisper(1), 120.0), (Quiet, 5.0), (Whisper(2), 120.0)];
/// Silence broken by a short hum every 1.7 seconds.
const BLIPS: &[(Sound, f64)] = &[
    (Quiet, 1.5),
    (Hum, 0.2),
    (Quiet, 1.5),
    (Hum, 0.2),
    (Quiet, 1.5),
    (Hum, 0.2),
    (Quiet, 1.5),
    (Hum, 0.2),
    (Quiet, 1.5),
    (Hum, 0.2),
    (Quiet, 1.5),
    (Hum, 0.2),
    (Quiet, 1.5),
    (Hum, 0.2),
    (Quiet, 1.5),
    (Hum, 0.2),
    (Quiet, 1.5),
    (Hum, 0.2),
    (Quiet, 1.5),
    (Hum, 0.2),
    (Quiet, 1.5),
    (Hum, 0.2),
    (Quiet, 1.5),
    (Hum, 0.2),
];
/// Silence broken by a short burst of talk every 1.9 seconds.
const TALK_BLIPS: &[(Sound, f64)] = &[
    (Quiet, 1.6),
    (Talk(60), 0.3),
    (Quiet, 1.6),
    (Talk(61), 0.3),
    (Quiet, 1.6),
    (Talk(62), 0.3),
    (Quiet, 1.6),
    (Talk(63), 0.3),
    (Quiet, 1.6),
    (Talk(64), 0.3),
    (Quiet, 1.6),
    (Talk(65), 0.3),
    (Quiet, 1.6),
    (Talk(66), 0.3),
    (Quiet, 1.6),
    (Talk(67), 0.3),
    (Quiet, 1.6),
    (Talk(68), 0.3),
];
