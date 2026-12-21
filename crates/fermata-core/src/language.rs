//! The contract between language jobs and what runs the model: the bundled llama.cpp runtime or
//! a service behind an API.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// One completion. The prompt is one message from a user, without a model's chat format.
#[derive(Clone, Copy, Debug, Serialize)]
pub struct Request<'a> {
    pub prompt: &'a str,
    pub json_schema: &'a Value,
    /// Unset where the service refuses the field.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub temperature: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub top_k: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub top_p: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seed: Option<u32>,
    #[serde(rename = "n_predict")]
    pub output_tokens: u32,
}

/// Never carries model paths, prompts, child logs, addresses, keys, a service's messages or
/// generated text, so diagnostics can keep it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Error {
    /// The runtime or the model file is missing or cannot start.
    Unavailable,
    WrongVersion,
    Cancelled,
    Timeout,
    /// The child crashed or exited, or the child or the service reported a server failure.
    Backend,
    /// The answer had a shape that the runtime or a chat completion never has.
    Protocol,
    /// The caller's arguments, or a prompt over the context.
    InvalidInput,
    /// The generated text was not JSON, or the model declined to answer.
    Rejected,
    OutputLimit,
    /// No connection to the service.
    Unreachable,
    /// The service has no chat completions at this address.
    NotFound,
    /// The service refused the key, or wants one.
    KeyRefused,
    UnknownModel,
    /// The account has no balance left.
    Unpaid,
    /// The service kept asking to slow down.
    Busy,
}

/// A loaded model for the length of one job attempt.
pub trait Model {
    /// Counts the exact formatted prompt, including the model's automatic special tokens. A
    /// service without a tokenizer never counts too few.
    fn tokens(&mut self, prompt: &str) -> Result<usize, Error>;
    /// The JSON the model generated under the request's schema. Domain checks, such as
    /// citation bounds, belong to the caller.
    fn generate(&mut self, request: &Request<'_>) -> Result<Value, Error>;
}

/// Shows each prompt as a user's turn in Gemma's chat format, for a runtime that completes raw
/// text. Keep `<` and `>` out of the data in a prompt, because the runtime parses the delimiters.
pub struct Gemma<'a, M>(pub &'a mut M);

fn turn(prompt: &str) -> String {
    format!("<|turn>user\n{prompt}<turn|>\n<|turn>model\n")
}

impl<M: Model> Model for Gemma<'_, M> {
    fn tokens(&mut self, prompt: &str) -> Result<usize, Error> {
        self.0.tokens(&turn(prompt))
    }

    fn generate(&mut self, request: &Request<'_>) -> Result<Value, Error> {
        self.0.generate(&Request {
            prompt: &turn(request.prompt),
            ..*request
        })
    }
}
