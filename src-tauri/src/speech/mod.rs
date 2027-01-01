//! Japanese captions made on this PC, on request.
pub mod commands;
#[cfg(test)]
mod goldens;
#[cfg_attr(not(test), expect(dead_code, reason = "nothing opens the model yet"))]
mod model;
#[cfg_attr(not(test), expect(dead_code, reason = "nothing opens the model yet"))]
pub(crate) mod package;
