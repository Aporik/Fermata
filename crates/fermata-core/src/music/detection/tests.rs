use super::*;

#[test]
fn reflected_log_mel_matches_numpy() {
    let samples: Vec<_> = (0..1024)
        .map(|i| ((i * 37 % 101) as f32 - 50.0) / 64.0)
        .collect();
    let mut out = vec![0.0; WINDOW];
    Mel::new().window(&samples, 0, &mut out);
    // Independent rfft(periodic Hann) and HTK triangles at both edges and the interior.
    for (frame, expected) in [
        (
            0,
            [
                -12.65045, 9.05864, 9.30704, 17.33045, 2.11947, 21.46652, 8.25802, 32.86552,
            ],
        ),
        (
            3,
            [
                -49.73349, 4.05855, 10.55491, 16.78257, 5.62044, 22.50992, 9.99356, 32.43845,
            ],
        ),
        (
            6,
            [
                0.13513, 4.97326, 8.26022, 15.35307, 8.51679, 22.55542, 16.78707, 32.50647,
            ],
        ),
    ] {
        for (i, x) in expected.into_iter().enumerate() {
            let actual = out[i * 8 * mel::FRAMES + frame];
            assert!((actual - x).abs() < 0.002, "{actual} vs {x}");
        }
    }
    let peak = out.iter().copied().fold(f32::MIN, f32::max);
    assert_eq!(out[8], peak - 120.0);
}

#[test]
fn pool_averages_time_preserves_band_order_and_normalizes() {
    let mut tokens = vec![0.0; TOKENS];
    tokens[9 * 256] = 9.0;
    tokens[(63 + 11) * 256 + 7] = 12.0;
    tokens[12 * 256] = 100.0;
    let feature = pool(&tokens, 3);
    assert_eq!(feature[0], 0.6);
    assert_eq!(feature[263], 0.8);
}

#[derive(Default)]
struct Fixture {
    windows: usize,
    scored: usize,
    fingerprints: Vec<f32>,
}
impl Model for Fixture {
    fn encode(&mut self, windows: &[f32]) -> Result<Vec<f32>, Error> {
        assert!(windows.len() <= BATCH * WINDOW);
        let mut tokens = Vec::new();
        for window in windows.as_chunks::<WINDOW>().0 {
            self.fingerprints.extend(window.iter().step_by(157));
            let base = self.windows * KEEP;
            self.windows += 1;
            let mut values = vec![0.0; TOKENS];
            for i in 0..KEEP {
                values[(i + 3) * 3 * 256 + (base + i) % 256] = 1.0;
            }
            tokens.extend(values);
        }
        Ok(tokens)
    }
    fn score(&mut self, contexts: &[f32]) -> Result<Vec<f32>, Error> {
        let mut scores = vec![];
        for input in contexts.as_chunks::<{ 67 * WIDTH }>().0 {
            for (j, feature) in input.as_chunks::<WIDTH>().0.iter().enumerate() {
                let expected = (self.scored + j).saturating_sub(CONTEXT).min(126);
                assert_eq!(feature[expected], 1.0);
            }
            scores.push(1.0);
            self.scored += 1;
        }
        Ok(scores)
    }
}

#[test]
fn arbitrary_chunks_keep_the_same_middle_groups_and_repeat_both_edges() {
    let samples: Vec<_> = (0..126 * GROUP + 1)
        .map(|i| ((i * 997 % 991) as f32 - 495.0) / 500.0)
        .collect();
    let run = |chunk| {
        let cancel = Cancel::default();
        let mut model = Fixture::default();
        let batches = std::cell::Cell::new(0);
        let writing = || {
            batches.set(batches.get() + 1);
            false
        };
        let mut stats = Progress::default();
        let mut stream = Stream::new(&writing, &mut stats);
        for block in samples.chunks(chunk) {
            stream.push(block, &mut model, &cancel).unwrap();
            assert!(stream.samples.len() < STEP + 2 * MARGIN);
            assert!(stream.head.groups.len() < 2 * CONTEXT + BATCH);
        }
        let result = stream.finish(&mut model, &cancel).unwrap();
        assert_eq!(model.scored, 127);
        assert_eq!(batches.get(), 3);
        assert_eq!(
            result.spans,
            [Range {
                start: 0.0,
                end: samples.len() as f64 / RATE as f64
            }]
        );
        model.fingerprints
    };
    assert_eq!(run(503), run(samples.len()));
}

#[test]
fn cancellation_stops_before_the_next_batch() {
    let mut stats = Progress::default();
    let mut stream = Stream::new(&|| true, &mut stats);
    let cancel = Cancel::default();
    let mut model = Fixture::default();
    stream
        .push(&vec![0.0; STEP + MARGIN], &mut model, &cancel)
        .unwrap();
    cancel.cancel();
    assert_eq!(stream.finish(&mut model, &cancel), Err(Error::Cancelled));
    assert_eq!(model.windows, 4);
    assert!(stats.paused > Duration::ZERO);
    assert_eq!(stats.seconds, (STEP + MARGIN) as f64 / RATE as f64);
}

#[test]
fn positive_runs_merge_before_filtering_and_clip_to_real_duration() {
    let mut runs = Runs::default();
    for (groups, logit) in [
        (35, 0.1),
        (10, 0.0),
        (35, 1.0),
        (11, -1.0),
        (63, 1.0),
        (12, 0.0),
        (63, 1.0),
    ] {
        for _ in 0..groups {
            runs.push(logit)
        }
    }
    let result = runs.finish(229 * GROUP - 5000);
    assert_eq!(
        result.spans,
        [
            Range {
                start: 0.0,
                end: 38.4
            },
            Range {
                start: 43.68,
                end: 73.92
            }
        ]
    );
}
