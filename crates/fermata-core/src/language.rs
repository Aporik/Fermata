//! The contract between language jobs and the bundled llama.cpp runtime that the app runs.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// One completion. The caller formats the prompt and supplies the grammar for this pass.
#[derive(Debug, Serialize)]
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

/// Never carries model paths, prompts, child logs or generated text, so diagnostics can keep it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Error {
    /// The runtime or the model file is missing or cannot start.
    Unavailable,
    WrongVersion,
    Cancelled,
    Timeout,
    /// The child crashed, exited or reported a server failure.
    Backend,
    /// The child answered in a shape this build never sends.
    Protocol,
    /// The caller's arguments, or a prompt over the context.
    InvalidInput,
    /// The generated text was not JSON.
    Rejected,
    OutputLimit,
}

/// A loaded model for the length of one job attempt.
pub trait Model {
    /// Counts the exact formatted prompt, including the model's automatic special tokens.
    fn tokens(&mut self, prompt: &str) -> Result<usize, Error>;
    /// The JSON the model generated under the request's schema. Domain checks, such as
    /// citation bounds, belong to the caller.
    fn generate(&mut self, request: &Request<'_>) -> Result<Value, Error>;
}
