use fermata_core::language::{Error, Model, Request};
use fermata_core::translation::{self, Answer};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};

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
    tokens_predicted: u32,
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

impl translation::Writer for Session<'_> {
    fn write(&mut self, request: &translation::Request) -> Result<Answer> {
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

impl Model for Session<'_> {
    fn tokens(&mut self, prompt: &str) -> Result<usize> {
        #[derive(Deserialize)]
        struct Tokens {
            tokens: Vec<u32>,
        }
        let body = json!({"content": prompt, "add_special": true, "parse_special": true});
        let tokens: Tokens = decode(&self.server.send("tokenize", Some(encode(&body)?))?)?;
        Ok(tokens.tokens.len())
    }

    fn generate(&mut self, request: &Request<'_>) -> Result<Value> {
        if request.output_tokens == 0
            || request.output_tokens >= self.context
            || !request.json_schema.is_object()
            || request.prompt.is_empty()
            // Unset fields would take the runtime's own defaults.
            || !request.temperature.is_some_and(|t| t.is_finite() && t >= 0.)
            || !request.top_p.is_some_and(|p| (0.0..=1.0).contains(&p))
            || !request.top_k.is_some_and(|k| k <= i32::MAX as u32)
            // llama.cpp reads the largest seed as "pick one at random".
            || !request.seed.is_some_and(|seed| seed != u32::MAX)
        {
            return Err(Error::InvalidInput);
        }
        let reply: Completion = decode(&self.server.send("completion", Some(encode(request)?))?)?;
        if reply.truncated
            || reply.stop_type == "limit"
            || reply.tokens_predicted >= request.output_tokens
        {
            return Err(Error::OutputLimit);
        }
        if !reply.stop || reply.stop_type != "eos" || reply.tokens_predicted == 0 {
            return Err(Error::Protocol);
        }
        serde_json::from_str(&reply.content).map_err(|_| Error::Rejected)
    }
}

fn encode(value: &impl Serialize) -> Result<Vec<u8>> {
    serde_json::to_vec(value).map_err(|_| Error::InvalidInput)
}

fn decode<T: DeserializeOwned>(data: &[u8]) -> Result<T> {
    serde_json::from_slice(data).map_err(|_| Error::Protocol)
}
