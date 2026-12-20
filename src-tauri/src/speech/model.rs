use super::Opened;
use fermata_core::speech::{Error, Frame, Model, Recognizer};
use ort::session::{Session, SessionOutputs};
use ort::value::TensorRef;

struct Graphs {
    encoder: Session,
    step: Session,
    joint: Session,
    state: Vec<f32>,
    projection: Frame,
}

impl Opened {
    /// Borrow the verified package for the lifetime of all three sessions.
    #[cfg_attr(not(test), expect(dead_code, reason = "P46 runs recognition"))]
    pub(crate) fn recognizer(&self) -> crate::asset::Result<Recognizer<impl Model + '_>> {
        let open = |name: &str| {
            Session::builder(&self.environment)?.commit_from_file(self.path.join(name))
        };
        let graphs = Graphs {
            encoder: open("encoder.onnx")?,
            step: open("decoder_step.onnx")?,
            joint: open("decoder_joint.onnx")?,
            state: vec![0.0; 48640],
            projection: [0.0; 640],
        };
        Ok(Recognizer::load(&self.path, self.timestamp_lag, graphs)?)
    }
}

fn integer(outputs: &SessionOutputs<'_>, name: &str) -> Result<usize, Error> {
    let (shape, values) = outputs
        .get(name)
        .ok_or(Error::Model)?
        .try_extract_tensor::<i32>()
        .map_err(|_| Error::Model)?;
    if **shape != [1] {
        return Err(Error::Model);
    }
    usize::try_from(values[0]).map_err(|_| Error::Model)
}

fn floats<'a>(
    outputs: &'a SessionOutputs<'_>,
    name: &str,
    shape: &[i64],
) -> Result<&'a [f32], Error> {
    let (dims, values) = outputs
        .get(name)
        .ok_or(Error::Model)?
        .try_extract_tensor::<f32>()
        .map_err(|_| Error::Model)?;
    if &**dims != shape || values.iter().any(|v| !v.is_finite()) {
        return Err(Error::Model);
    }
    Ok(values)
}

impl Model for Graphs {
    fn encode(&mut self, mel: &[f32]) -> Result<Vec<Frame>, Error> {
        self.state.fill(0.0);
        let frames = mel.len() / 128;
        let input =
            TensorRef::from_array_view(([1, 128, frames], mel)).map_err(|_| Error::Model)?;
        let embedding =
            TensorRef::from_array_view(([1, 192], &[0.0f32; 192][..])).map_err(|_| Error::Model)?;
        let weight = TensorRef::from_array_view(([1], &[0.0f32][..])).map_err(|_| Error::Model)?;
        let outputs = self
            .encoder
            .run(ort::inputs![input, embedding, weight])
            .map_err(|_| Error::Model)?;
        let count = integer(&outputs, "encoded_length")?;
        let values = floats(&outputs, "encoded_projected", &[1, count as i64, 640])?;
        Ok(values.as_chunks::<640>().0.to_vec())
    }

    fn predict(&mut self, frame: &Frame, label: Option<usize>) -> Result<(usize, usize), Error> {
        let encoded =
            TensorRef::from_array_view(([1, 640], frame.as_slice())).map_err(|_| Error::Model)?;
        let outputs = if let Some(label) = label {
            let id = [label as i32];
            let token =
                TensorRef::from_array_view(([1], id.as_slice())).map_err(|_| Error::Model)?;
            let state = TensorRef::from_array_view(([1, 48640], self.state.as_slice()))
                .map_err(|_| Error::Model)?;
            // Mode zero is verbatim Japanese.
            let mode = TensorRef::from_array_view(([1], &[0i32][..])).map_err(|_| Error::Model)?;
            let outputs = self
                .step
                .run(ort::inputs![token, state, mode, encoded])
                .map_err(|_| Error::Model)?;
            self.state
                .copy_from_slice(floats(&outputs, "next_decoder_state", &[1, 48640])?);
            self.projection
                .copy_from_slice(floats(&outputs, "decoder_projected", &[1, 640])?);
            outputs
        } else {
            let projection = TensorRef::from_array_view(([1, 640], self.projection.as_slice()))
                .map_err(|_| Error::Model)?;
            self.joint
                .run(ort::inputs![encoded, projection])
                .map_err(|_| Error::Model)?
        };
        Ok((integer(&outputs, "token")?, integer(&outputs, "duration")?))
    }
}
