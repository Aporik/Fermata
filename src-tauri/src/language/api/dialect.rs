//! What one service accepts for one model. The connection check learns it from the service's
//! refusals, never from its name.
use fermata_core::archive::summary::Decoding;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use fermata_core::language::Request;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Limit {
    MaxTokens,
    MaxCompletionTokens,
}

/// How the model learns the shape of its answer.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Format {
    /// `response_format` with every rule, down to which lines go together.
    Full,
    /// `response_format` with the fields and types alone.
    Plain,
    /// The fields and types in the prompt.
    Prompt,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub(super) struct Dialect {
    limit: Limit,
    context_tokens: u32,
    /// Holds the reasoning of a model that thinks before it answers. A service charges only for
    /// what the model writes.
    output_tokens: u32,
    temperature: bool,
    top_k: bool,
    top_p: bool,
    seed: bool,
    pub format: Format,
}

/// What a schema and its introduction take in a prompt.
const SCHEMA_TOKENS: usize = 1000;
/// The turn markers around a message.
const TURN_TOKENS: usize = 32;

impl Default for Dialect {
    /// Everything a local run sends. `max_tokens` comes first because a service that wants the
    /// newer field says so, while an old one can ignore the newer field without a word.
    fn default() -> Self {
        Self {
            limit: Limit::MaxTokens,
            context_tokens: 16384,
            output_tokens: 8192,
            temperature: true,
            top_k: true,
            top_p: true,
            seed: true,
            format: Format::Full,
        }
    }
}

impl Dialect {
    /// The settings that runs send and records keep.
    pub fn decoding(&self) -> Decoding {
        Decoding {
            temperature: self.temperature.then_some(0.0),
            top_k: self.top_k.then_some(1),
            top_p: self.top_p.then_some(1.0),
            seed: self.seed.then_some(42),
            context_tokens: self.context_tokens,
            segment_tokens: self.output_tokens,
            overview_tokens: self.output_tokens,
        }
    }

    /// The smaller window of a model that cannot hold the first one.
    fn shrink(&mut self) -> bool {
        let small = (8192, 2048);
        let shrinks = (self.context_tokens, self.output_tokens) != small;
        (self.context_tokens, self.output_tokens) = small;
        shrinks
    }

    /// Whether there was a simpler way to ask for the shape.
    pub fn simplify(&mut self) -> bool {
        let next = match self.format {
            Format::Full => Format::Plain,
            Format::Plain => Format::Prompt,
            Format::Prompt => return false,
        };
        self.format = next;
        true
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
        if names(&["response_format", "schema", "grammar"]) && self.simplify() {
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
        if self.simplify() || self.shrink() {
            return true;
        }
        let old = self.limit == Limit::MaxTokens;
        self.limit = Limit::MaxCompletionTokens;
        old
    }

    /// Counts a prompt without the model's tokenizer. Current models spend about one token on a
    /// Japanese or Korean character, and at most one on an ASCII one.
    pub fn tokens(&self, prompt: &str) -> usize {
        let text: usize = prompt
            .chars()
            .map(|c| if c.is_ascii() { 1 } else { 2 })
            .sum();
        let schema = if self.format == Format::Prompt {
            SCHEMA_TOKENS
        } else {
            0
        };
        text + schema + TURN_TOKENS
    }

    pub fn body(&self, model: &str, request: &Request<'_>) -> Value {
        let mut body = Map::new();
        body.insert("model".into(), json!(model));
        let shaped = !request.json_schema.is_null();
        let content = match self.format {
            Format::Prompt if shaped => format!(
                "Answer with only one JSON object that matches this JSON Schema:\n{}\n\n{}",
                plain(request.json_schema),
                request.prompt
            ),
            _ => request.prompt.to_owned(),
        };
        body.insert(
            "messages".into(),
            json!([{"role":"user", "content":content}]),
        );
        let schema = match self.format {
            _ if !shaped => None,
            Format::Full => Some(request.json_schema.clone()),
            Format::Plain => Some(plain(request.json_schema)),
            Format::Prompt => None,
        };
        if let Some(schema) = schema {
            let schema = json!({"name":"answer", "strict":true, "schema":schema});
            let format = json!({"type":"json_schema", "json_schema":schema});
            body.insert("response_format".into(), format);
        }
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
            if sent && !value.is_null() {
                body.insert(name.into(), value);
            }
        }
        Value::Object(body)
    }
}

/// A schema's fields and types. Services differ in which other rules they take, and all of them
/// are checked again after the reply.
fn plain(schema: &Value) -> Value {
    if let Some(options) = schema["anyOf"].as_array() {
        return options.first().map_or(Value::Null, plain);
    }
    let mut simple = Map::new();
    let sample = (schema.get("const")).or_else(|| schema["enum"].get(0));
    let kind = match sample {
        _ if schema.get("type").is_some() => schema["type"].clone(),
        Some(Value::Number(_)) => json!("integer"),
        _ => json!("string"),
    };
    simple.insert("type".into(), kind);
    if let Some(items) = schema.get("items") {
        simple.insert("items".into(), plain(items));
    }
    if let Some(properties) = schema["properties"].as_object() {
        let properties: Map<_, _> = (properties.iter())
            .map(|(name, value)| (name.clone(), plain(value)))
            .collect();
        simple.insert("properties".into(), Value::Object(properties));
        for rule in ["required", "additionalProperties"] {
            if let Some(value) = schema.get(rule) {
                simple.insert(rule.into(), value.clone());
            }
        }
    }
    Value::Object(simple)
}

#[cfg(test)]
mod tests {
    use super::*;
    use fermata_core::summaries;

    #[test]
    fn a_plain_schema_keeps_only_fields_and_types() {
        let (_, schema) = summaries::probe();
        assert_eq!(
            plain(&schema),
            json!({
                "type":"object",
                "properties":{
                    "sentences":{"type":"array", "items":{
                        "type":"object",
                        "properties":{
                            "first":{"type":"integer"},
                            "last":{"type":"integer"},
                            "text":{"type":"string"}
                        },
                        "required":["first","last","text"], "additionalProperties":false
                    }},
                    "keywords":{"type":"array", "items":{"type":"string"}}
                },
                "required":["sentences","keywords"], "additionalProperties":false
            })
        );
        assert!(plain(&schema).to_string().len() < SCHEMA_TOKENS / 2);
    }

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
                context_tokens: 8192,
                output_tokens: 2048,
                ..first
            }
        );
        assert_eq!(
            after("invalid schema for response_format 'answer'"),
            Dialect {
                format: Format::Plain,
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
            "max_tokens max_completion_tokens temperature top_p seed schema",
        ] {
            let mut dialect = Dialect::default();
            let steps = (0..20).take_while(|_| dialect.adapt(reason)).count();
            assert!(steps < 12, "{steps}");
            assert_eq!(dialect.format, Format::Prompt);
            let decoding = dialect.decoding();
            assert!(decoding.temperature.is_none() && decoding.top_k.is_none());
            assert!(decoding.top_p.is_none() && decoding.seed.is_none());
        }
    }
}
