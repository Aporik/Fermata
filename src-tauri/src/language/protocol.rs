use fermata_core::language::Error;
use fermata_core::translation::{Answer, Request, Writer};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::json;

use super::{BUILD, Result, Session};

#[derive(Deserialize)]
struct Properties {
    build_info: String,
    default_generation_settings: Settings,
}

#[derive(Deserialize)]
struct Settings {
    n_ctx: u32,
}

#[derive(Deserialize)]
struct Completion {
    stop: bool,
    stop_type: String,
    truncated: bool,
    content: String,
}

impl Session<'_> {
    pub(super) fn verify(&mut self) -> Result<()> {
        let props: Properties = decode(&self.server.send("props", None)?)?;
        if props.build_info != BUILD {
            return Err(Error::WrongVersion);
        }
        // The server caps the context at what the model was trained on.
        if props.default_generation_settings.n_ctx != self.context {
            return Err(Error::InvalidInput);
        }
        Ok(())
    }

    /// One vector per input, in their order.
    pub(super) fn embed(&mut self, inputs: &[String]) -> Result<Vec<Vec<f32>>> {
        #[derive(Deserialize)]
        struct Reply {
            data: Vec<Vector>,
        }
        #[derive(Deserialize)]
        struct Vector {
            index: usize,
            embedding: Vec<f32>,
        }
        let body = encode(&json!({ "input": inputs }))?;
        let Reply { mut data } = decode(&self.server.send("v1/embeddings", Some(body))?)?;
        data.sort_by_key(|vector| vector.index);
        let whole = data.iter().map(|vector| vector.index).eq(0..inputs.len())
            && data.iter().all(|vector| {
                !vector.embedding.is_empty()
                    && vector.embedding.len() == data[0].embedding.len()
                    && vector.embedding.iter().all(|value| value.is_finite())
            });
        if !whole {
            return Err(Error::Protocol);
        }
        Ok(data.into_iter().map(|vector| vector.embedding).collect())
    }
}

impl Writer for Session<'_> {
    fn write(&mut self, request: &Request) -> Result<Answer> {
        let body = json!({
            "prompt": request.prompt,
            "n_predict": request.output_tokens,
            "temperature": request.temperature,
            "top_k": request.top_k,
            "top_p": request.top_p,
            "min_p": request.min_p,
            "seed": request.seed,
        });
        let reply = match self.server.send("completion", Some(encode(&body)?)) {
            Ok(reply) => decode::<Completion>(&reply)?,
            // A line that no context holds. Every other argument is a constant.
            Err(Error::InvalidInput) => return Ok(Answer::unanswered()),
            Err(error) => return Err(error),
        };
        if !reply.stop {
            return Err(Error::Protocol);
        }
        Ok(Answer {
            cut: reply.truncated || reply.stop_type != "eos",
            text: reply.content,
        })
    }
}

fn encode(value: &impl Serialize) -> Result<Vec<u8>> {
    serde_json::to_vec(value).map_err(|_| Error::InvalidInput)
}

fn decode<T: DeserializeOwned>(data: &[u8]) -> Result<T> {
    serde_json::from_slice(data).map_err(|_| Error::Protocol)
}
