//! What a language model runs on and how it fails, whether the bundled llama.cpp runtime or a
//! service behind an API runs it.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Device {
    Vulkan,
    Cpu,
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
    /// The generated text was not in the form asked for, or the model declined to answer.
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
