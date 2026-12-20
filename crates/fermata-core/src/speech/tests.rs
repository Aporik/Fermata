use super::*;

fn chunk_ranges(audio: &[f32], skipped: &[Range]) -> Vec<(usize, usize)> {
    let mut chunks = Chunks::new(skipped);
    let mut ranges = Vec::new();
    let mut emit = |offset: usize, samples: &[f32]| {
        assert!(samples.len() <= LIMIT);
        assert_eq!(samples, &audio[offset..offset + samples.len()]);
        ranges.push((offset, offset + samples.len()));
        Ok(())
    };
    for block in audio.chunks(11713) {
        chunks.push(block, &mut emit).unwrap();
    }
    chunks.finish(emit).unwrap();
    ranges
}

#[test]
fn cuts_at_the_quietest_window_midpoint_only_when_needed() {
    let mut audio = vec![0.5; 60 * RATE];
    audio[20 * RATE..21 * RATE].fill(0.0);
    audio[28 * RATE..28 * RATE + 1600].fill(0.0);
    audio[57 * RATE..57 * RATE + 1600].fill(0.0);
    let a = 28 * RATE + 800;
    let b = 57 * RATE + 800;
    assert_eq!(
        chunk_ranges(&audio, &[]),
        [(0, a), (a, b), (b, audio.len())]
    );
    assert_eq!(chunk_ranges(&audio[..LIMIT], &[]), [(0, LIMIT)]);
}

#[test]
fn skips_at_chunk_edges_overlaps_and_eof_preserve_the_input_clock() {
    let audio = vec![1.0; 70 * RATE];
    let skip = |start, end| Range { start, end };
    let spans = [
        skip(31.0, 33.0),
        skip(0.0, 1.0),
        skip(32.0, 34.0),
        skip(64.0, 65.0),
        skip(65.0, 66.0),
        skip(69.0, 72.0),
    ];
    assert_eq!(
        chunk_ranges(&audio, &spans),
        [
            (RATE, 31 * RATE),
            (34 * RATE, 64 * RATE),
            (66 * RATE, 69 * RATE)
        ]
    );
    assert!(chunk_ranges(&audio, &[skip(0.0, 70.0)]).is_empty());
    assert!(chunk_ranges(&audio[..319], &[]).is_empty());
    assert_eq!(Chunks::new(&[]).finish(|_, _| Ok(())), Err(Error::Decode));
}

struct Decoder<F>(F);

impl<F: FnMut(Option<usize>) -> (usize, usize)> Model for Decoder<F> {
    fn encode(&mut self, _: &[f32]) -> Result<Vec<Frame>, Error> {
        unreachable!()
    }
    fn predict(&mut self, _: &Frame, label: Option<usize>) -> Result<(usize, usize), Error> {
        Ok(self.0(label))
    }
}

#[test]
fn blanks_reuse_the_projection_and_zero_duration_cannot_run_forever() {
    let mut calls = [
        (Some(BLANK), BLANK, 0),
        (None, 1, 2),
        (Some(1), BLANK, 1),
        (None, 2, 4),
    ]
    .into_iter();
    let mut model = Decoder(|label| {
        let (expected, id, duration) = calls.next().unwrap();
        assert_eq!(label, expected);
        (id, duration)
    });
    let frames = [[0.0; 640]; 5];
    let cancel = Cancel::default();
    assert_eq!(
        greedy(&mut model, &frames, &cancel).unwrap(),
        [Token { id: 1, ms: 80 }, Token { id: 2, ms: 320 }]
    );
    let mut looping = Decoder(|_| (1, 0));
    let tokens = greedy(&mut looping, &frames, &cancel).unwrap();
    assert_eq!(tokens.len(), MAX_SYMBOLS);
    assert!(tokens.iter().all(|token| token.ms == 0));
}

#[test]
fn cancellation_between_two_predictions_discards_the_chunk() {
    let cancel = Cancel::default();
    let mut count = 0;
    let mut model = Decoder(|_| {
        count += 1;
        if count == 3 {
            cancel.cancel();
        }
        (1, 0)
    });
    assert_eq!(
        greedy(&mut model, &[[0.0; 640]; 10], &cancel),
        Err(Error::Cancelled)
    );
    assert_eq!(count, 3);
}
