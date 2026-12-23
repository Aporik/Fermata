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
