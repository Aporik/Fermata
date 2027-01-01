//! What one service accepts for one model. The connection check learns it from the service's
//! refusals, never from its name.
use fermata_core::translation::Request;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Limit {
    MaxTokens,
    MaxCompletionTokens,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub(super) struct Dialect {
    limit: Limit,
    /// Holds the reasoning of a model that thinks before it answers. A service charges only for
    /// what the model writes.
    output_tokens: u32,
    temperature: bool,
    top_k: bool,
    top_p: bool,
    seed: bool,
}

impl Default for Dialect {
    /// Everything a local run sends. `max_tokens` comes first because a service that wants the
    /// newer field says so, while an old one can ignore the newer field without a word.
    fn default() -> Self {
        Self {
            limit: Limit::MaxTokens,
            output_tokens: 8192,
            temperature: true,
            top_k: true,
            top_p: true,
            seed: true,
        }
    }
}

impl Dialect {
    /// Less room for a model that cannot hold the first one.
    fn shrink(&mut self) -> bool {
        let small = 2048;
        std::mem::replace(&mut self.output_tokens, small) != small
    }

    /// Drops what a refused request's lower-case `reason` names, else the least needed. `false`
    /// once nothing is left to drop.
    pub fn adapt(&mut self, reason: &str) -> bool {
        let names = |words: &[&str]| words.iter().any(|word| reason.contains(word));
        let unknown = names(&[
            "unsupported",
            "not supported",
            "unknown",
            "unrecognized",
            "unexpected",
            "not permitted",
            "not allowed",
            "extra",
        ]);
        if self.limit == Limit::MaxTokens
            && (names(&["max_completion_tokens"]) || unknown && names(&["max_tokens"]))
        {
            self.limit = Limit::MaxCompletionTokens;
            return true;
        }
        for (name, sent) in [
            ("top_k", &mut self.top_k),
            ("top_p", &mut self.top_p),
            ("seed", &mut self.seed),
            ("temperature", &mut self.temperature),
        ] {
            if *sent && reason.contains(name) {
                *sent = false;
                return true;
            }
        }
        if names(&["max_tokens", "max_completion_tokens", "context"]) && self.shrink() {
            return true;
        }
        // Few services know `top_k`, and some reasoning models take no sampling at all.
        for sent in [&mut self.top_k, &mut self.seed] {
            if std::mem::take(sent) {
                return true;
            }
        }
        if self.temperature || self.top_p {
            (self.temperature, self.top_p) = (false, false);
            return true;
        }
        if self.shrink() {
            return true;
        }
        let old = self.limit == Limit::MaxTokens;
        self.limit = Limit::MaxCompletionTokens;
        old
    }

    pub fn body(&self, model: &str, request: &Request) -> Value {
        let mut body = Map::new();
        body.insert("model".into(), json!(model));
        body.insert(
            "messages".into(),
            json!([{"role":"user", "content":request.prompt}]),
        );
        let limit = match self.limit {
            Limit::MaxTokens => "max_tokens",
            Limit::MaxCompletionTokens => "max_completion_tokens",
        };
        // Reasoning can take any request past the caller's own limit.
        body.insert(limit.into(), json!(self.output_tokens));
        for (name, sent, value) in [
            ("temperature", self.temperature, json!(request.temperature)),
            ("top_k", self.top_k, json!(request.top_k)),
            ("top_p", self.top_p, json!(request.top_p)),
            ("seed", self.seed, json!(request.seed)),
        ] {
            if sent {
                body.insert(name.into(), value);
            }
        }
        Value::Object(body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refusal_drops_what_it_names_first() {
        let after = |reason: &str| {
            let mut dialect = Dialect::default();
            assert!(dialect.adapt(reason));
            dialect
        };
        let first = Dialect::default();
        assert_eq!(
            after("unsupported parameter: 'max_tokens'. use 'max_completion_tokens' instead."),
            Dialect {
                limit: Limit::MaxCompletionTokens,
                ..first
            }
        );
        assert_eq!(
            after("'temperature' does not support 0 with this model"),
            Dialect {
                temperature: false,
                ..first
            }
        );
        assert_eq!(
            after("`temperature` and `top_p` cannot both be specified"),
            Dialect {
                top_p: false,
                ..first
            }
        );
        assert_eq!(
            after("max_tokens is too large: 8192"),
            Dialect {
                output_tokens: 2048,
                ..first
            }
        );
        assert_eq!(
            after("bad request"),
            Dialect {
                top_k: false,
                ..first
            }
        );
    }

    #[test]
    fn a_service_that_refuses_everything_runs_out_of_things_to_drop() {
        for reason in [
            "",
            "max_tokens max_completion_tokens temperature top_p seed",
        ] {
            let mut dialect = Dialect::default();
            let steps = (0..20).take_while(|_| dialect.adapt(reason)).count();
            assert!(steps < 10, "{steps}");
            assert_eq!(
                dialect,
                Dialect {
                    limit: Limit::MaxCompletionTokens,
                    output_tokens: 2048,
                    temperature: false,
                    top_k: false,
                    top_p: false,
                    seed: false,
                }
            );
        }
    }
}
