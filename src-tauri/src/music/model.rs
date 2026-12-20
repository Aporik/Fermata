#[cfg(test)]
#[path = "model_tests.rs"]
mod tests;
use std::path::Path;

use super::asset::Result;
use crate::asset::runtime;
use fermata_core::music::detection::{Error, Model};
use ort::session::Session;
use ort::value::TensorRef;

pub(super) use crate::asset::runtime::lower_priority;

pub(super) struct Detector {
    encoder: Session,
    head: Session,
}
impl Detector {
    /// Caller has verified the signed manifest and every file. Schema 1 pins one runtime
    /// across model versions since ort retains the first DLL for the life of the process.
    pub(super) fn load(folder: &Path) -> Result<Self> {
        let env = runtime::environment(folder)?;
        let encoder =
            Session::builder(&env)?.commit_from_file(folder.join("ced-mini-encoder.onnx"))?;
        let head = Session::builder(&env)?.commit_from_file(folder.join("b-mini2.onnx"))?;
        Ok(Self { encoder, head })
    }
    pub(super) fn validate(folder: &Path) -> Result<()> {
        let mut model = Self::load(folder)?;
        model
            .encode(&vec![0.0; 64 * 1008])
            .map_err(|_| "invalid encoder")?;
        model
            .score(&vec![0.0; 67 * 1024])
            .map_err(|_| "invalid head")?;
        Ok(())
    }
}

fn run(
    session: &mut Session,
    input: &[f32],
    shape: [usize; 3],
    expected: &[i64],
) -> std::result::Result<Vec<f32>, Error> {
    let data = TensorRef::from_array_view((shape, input)).map_err(|_| Error::Model)?;
    let outputs = session.run(ort::inputs![data]).map_err(|_| Error::Model)?;
    if outputs.len() != 1 {
        return Err(Error::Model);
    }
    let (dims, values) = outputs[0]
        .try_extract_tensor::<f32>()
        .map_err(|_| Error::Model)?;
    if &**dims != expected || values.iter().any(|v| !v.is_finite()) {
        return Err(Error::Model);
    }
    Ok(values.to_vec())
}

impl Model for Detector {
    fn encode(&mut self, input: &[f32]) -> std::result::Result<Vec<f32>, Error> {
        let n = input.len() / (64 * 1008);
        run(
            &mut self.encoder,
            input,
            [n, 64, 1008],
            &[n as i64, 252, 256],
        )
    }
    fn score(&mut self, input: &[f32]) -> std::result::Result<Vec<f32>, Error> {
        let n = input.len() / (67 * 1024);
        run(&mut self.head, input, [n, 67, 1024], &[n as i64])
    }
}

#[test]
fn staged_model_goldens() {
    let Some(folder) = std::env::var_os("FERMATA_DETECTOR_MODELS") else {
        return;
    };
    Detector::validate(Path::new(&folder)).unwrap();
    let mut model = Detector::load(Path::new(&folder)).unwrap();
    // NumPy + Python ONNX Runtime CPU, every 2016th encoder scalar and all four logits.
    let input: Vec<_> = (0..64 * 1008)
        .map(|i| (i * 37 % 101) as f32 - 80.0)
        .collect();
    let tokens = model.encode(&input).unwrap();
    let expected = [
        0.55295163,
        0.34843355,
        0.1795292,
        0.09202756,
        0.22618152,
        1.8912482,
        -1.0138261,
        1.7535344,
        -0.3833669,
        1.2314738,
        -0.2842767,
        -0.28616205,
        0.2942657,
        1.8122717,
        -0.88707983,
        1.8918384,
        -0.13565351,
        1.0806997,
        0.1613742,
        -0.34872687,
        0.41551837,
        1.690144,
        -0.94133455,
        1.6740156,
        -0.1331789,
        0.8644649,
        0.17086525,
        -0.29072896,
        0.38802382,
        1.7756766,
        -1.7147146,
        1.5022889,
    ];
    let encoder = tokens
        .iter()
        .step_by(2016)
        .zip(expected)
        .map(|(x, y)| (x - y).abs())
        .fold(0.0, f32::max);
    let mut input: Vec<_> = (0..4 * 67 * 1024)
        .map(|i| (i * 37 % 101) as f32 - 50.0)
        .collect();
    for group in input.as_chunks_mut::<1024>().0 {
        let norm = group.iter().map(|v| v * v).sum::<f32>().sqrt();
        for x in group {
            *x /= norm
        }
    }
    let logits = model.score(&input).unwrap();
    let head = logits
        .iter()
        .zip([1.9463923, 1.0262297, 1.5269251, 1.6798909])
        .map(|(x, y)| (x - y).abs())
        .fold(0.0, f32::max);
    eprintln!("maximum absolute errors: encoder {encoder:e}, head {head:e}");
    assert!(encoder < 1e-3 && head < 1e-3);
}
