pub mod account;
mod backoff;
pub mod catalog;
pub mod chat;
pub mod download;
mod pacer;
pub mod playlists;
pub mod posts;
pub mod setlists;

pub use backoff::Backoff;
pub use pacer::Pacer;
pub(crate) mod http;

use serde_json::Value;

fn array(value: Option<&Value>) -> &[Value] {
    value.and_then(Value::as_array).map_or(&[], Vec::as_slice)
}

/// An image's address with its scheme, which YouTube leaves out of some.
pub(crate) fn with_scheme(url: &str) -> String {
    match url.strip_prefix("//") {
        Some(rest) => format!("https://{rest}"),
        None => url.to_owned(),
    }
}

/// Whether YouTube served `response` to a signed-out viewer.
fn logged_out(response: &Value) -> bool {
    response.pointer("/responseContext/mainAppWebResponseContext/loggedOut")
        == Some(&Value::Bool(true))
}

/// `None` for an invalid escape or bytes that are not UTF-8. A `+` stays, as in a URL's path.
fn percent_decode(text: &str) -> Option<String> {
    let mut parts = text.split('%');
    let mut out = parts.next()?.as_bytes().to_vec();
    for part in parts {
        let (hex, rest) = part.split_at_checked(2)?;
        // `from_str_radix` also takes a sign.
        if !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return None;
        }
        out.push(u8::from_str_radix(hex, 16).ok()?);
        out.extend(rest.as_bytes());
    }
    String::from_utf8(out).ok()
}
