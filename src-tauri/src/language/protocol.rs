use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};

use super::{BUILD, Error, Result, Session};

/// The caller supplies a formatted prompt and the grammar for this pass.
#[derive(Serialize)]
pub struct Request<'a> {
    pub prompt: &'a str,
    pub json_schema: &'a Value,
    pub temperature: f32,
    pub top_k: u32,
    pub top_p: f32,
    pub seed: u32,
    #[serde(rename = "n_predict")]
    pub output_tokens: u32,
}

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
        if props.default_generation_settings.n_ctx != self.context {
            return Err(Error::InvalidInput);
        }
        Ok(())
    }

    /// Count the exact formatted prompt, including the model's automatic special tokens.
    pub fn tokens(&mut self, prompt: &str) -> Result<usize> {
        #[derive(Deserialize)]
        struct Tokens {
            tokens: Vec<u32>,
        }
        let body = json!({"content": prompt, "add_special": true, "parse_special": true});
        let tokens: Tokens = decode(&self.server.send("tokenize", Some(encode(&body)?))?)?;
        Ok(tokens.tokens.len())
    }

    /// A schema narrows generation. Deserialize independently and leave domain
    /// checks (such as citation bounds) to the caller.
    pub fn generate<T: DeserializeOwned>(&mut self, request: &Request<'_>) -> Result<T> {
        if request.output_tokens == 0
            || request.output_tokens >= self.context
            || !request.json_schema.is_object()
            || request.prompt.is_empty()
            || !request.temperature.is_finite()
            || request.temperature < 0.
            || !(0.0..=1.0).contains(&request.top_p)
            || request.top_k > i32::MAX as u32
            || request.seed == u32::MAX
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
