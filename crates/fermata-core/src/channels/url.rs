use super::LookupError;

#[derive(Debug, PartialEq, Eq)]
pub enum ChannelInput {
    Id(String),
    Url(String),
}

pub fn is_channel_id(id: &str) -> bool {
    id.len() == 24
        && id.starts_with("UC")
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && !matches!(name, "." | "..")
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || "-_.%·".contains(c))
}

/// Whether `input` is a web address or a handle rather than a channel's name.
pub(super) fn is_address(input: &str) -> bool {
    let host = input.split('/').next().unwrap_or_default();
    input.starts_with('@')
        || input.contains("://")
        || (input.contains('/') && host.contains('.') && !host.contains(char::is_whitespace))
}

pub fn parse_channel_input(raw: &str) -> Result<ChannelInput, LookupError> {
    let input = raw.trim();
    if is_channel_id(input) {
        return Ok(ChannelInput::Id(input.into()));
    }
    let path = if input.starts_with('@') {
        input
    } else {
        let address = match input.split_once("://") {
            Some((scheme, rest))
                if scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https") =>
            {
                rest
            }
            Some(_) => return Err(LookupError::InvalidInput),
            None => input,
        };
        let (host, path) = address.split_once('/').ok_or(LookupError::InvalidInput)?;
        if !matches!(
            host.to_ascii_lowercase().as_str(),
            "youtube.com" | "www.youtube.com" | "m.youtube.com" | "music.youtube.com"
        ) {
            return Err(LookupError::InvalidInput);
        }
        path.split(['?', '#'])
            .next()
            .unwrap_or_default()
            .trim_end_matches('/')
    };
    let parts: Vec<_> = path.split('/').collect();
    let (base, tail) = match parts.as_slice() {
        ["channel", id, tail @ ..] if is_channel_id(id) => (ChannelInput::Id((*id).into()), tail),
        [handle, tail @ ..] if handle.strip_prefix('@').is_some_and(valid_name) => (
            ChannelInput::Url(format!("https://www.youtube.com/{handle}")),
            tail,
        ),
        [prefix @ ("c" | "user"), name, tail @ ..] if valid_name(name) => (
            ChannelInput::Url(format!("https://www.youtube.com/{prefix}/{name}")),
            tail,
        ),
        _ => return Err(LookupError::InvalidInput),
    };
    match tail {
        [] | ["videos" | "shorts" | "streams" | "featured" | "live"] => Ok(base),
        _ => Err(LookupError::InvalidInput),
    }
}
