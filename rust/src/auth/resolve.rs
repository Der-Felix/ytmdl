use super::Result;
use axum::http::Uri;
use percent_encoding::percent_decode_str;
use serde_json::{Value, json};
use url::Url;
use ytmdl_server::apperr::{AppError, Code};

fn invalid(message: &str) -> AppError {
    AppError::new(Code::InvalidRequest, message.to_owned())
}

fn reference(provider: &str, kind: &str, id: &str) -> Value {
    json!({"provider":provider,"kind":kind,"id":id})
}

fn catalog(provider: &str, kind: &str, id: &str) -> Result<Value> {
    let valid = match provider {
        "spotify" => id.len() == 22 && id.bytes().all(|b| b.is_ascii_alphanumeric()),
        "deezer" => (1..=32).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_digit()),
        _ => false,
    };
    if !valid {
        return Err(invalid(
            "No valid provider id could be read from this link.",
        ));
    }
    let kind = match kind {
        "artist" | "track" => kind,
        "album" => "release",
        _ => return Err(invalid("This link type is not supported.")),
    };
    Ok(reference(provider, kind, id))
}

fn youtube_id(s: &str) -> bool {
    (2..=128).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

fn browse(id: &str, bare: bool) -> Option<Value> {
    if !youtube_id(id) {
        return None;
    }
    let kind = if id.starts_with("UC") || id.starts_with("MPLA") {
        "artist"
    } else if id.starts_with("MPRE") || (bare && id.starts_with("OLAK")) {
        "release"
    } else {
        return None;
    };
    Some(reference("ytmusic", kind, id))
}

// None delegates only channel handles and legacy channel names to Go's
// configured channel lookup. All other cases require no outbound request.
fn query(uri: &Uri) -> String {
    let query = url::form_urlencoded::parse(uri.query().unwrap_or_default().as_bytes())
        .find(|(k, _)| k == "url")
        .map(|(_, v)| v)
        .unwrap_or_default();
    query.trim().to_owned()
}
pub(super) fn parse(uri: &Uri) -> Result<Option<Value>> {
    address(&query(uri))
}
pub(super) async fn resolve(uri: &Uri) -> Result<Value> {
    use std::{process::Stdio, time::Duration};
    use tokio::{io::AsyncReadExt, process::Command};
    static LIMIT: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(4);
    let text = query(uri);
    if let Some(value) = address(&text)? {
        return Ok(value);
    }
    let bad = || invalid("Invalid YouTube channel address.");
    let input = if text.contains("://") {
        text
    } else {
        format!("https://{text}")
    };
    let parsed = Url::parse(&input).map_err(|_| bad())?;
    let path = percent_decode_str(parsed.path())
        .decode_utf8()
        .map_err(|_| bad())?;
    let mut parts = path.split('/').filter(|v| !v.is_empty());
    let first = parts.next().ok_or_else(bad)?;
    let name = if first.starts_with('@') {
        first
    } else {
        parts.next().ok_or_else(bad)?
    };
    if name.len() > 128
        || matches!(name, "." | "..")
        || !name
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '@' | '_' | '-' | '.'))
    {
        return Err(bad());
    }
    let mut target = Url::parse("https://www.youtube.com/").map_err(|_| bad())?;
    {
        let mut segments = target.path_segments_mut().map_err(|_| bad())?;
        if !first.starts_with('@') {
            segments.push(first);
        }
        segments.push(name);
    }
    let unavailable = || AppError::new(Code::ToolUnavailable, "Channel lookup unavailable.");
    let _permit = LIMIT.try_acquire().map_err(|_| unavailable())?;
    let tool = std::env::var_os("MUSICDL_YTDLP").ok_or_else(unavailable)?;
    let mut child = Command::new(tool)
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .args([
            "--ignore-config",
            "--skip-download",
            "--flat-playlist",
            "--playlist-end",
            "1",
            "--print",
            "playlist:channel_id",
            "--",
            target.as_str(),
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|_| unavailable())?;
    let mut output = child.stdout.take().ok_or_else(unavailable)?.take(131);
    let id = tokio::time::timeout(Duration::from_secs(10), async {
        let mut value = String::new();
        output
            .read_to_string(&mut value)
            .await
            .map_err(|_| unavailable())?;
        if value.len() >= 131 {
            return Err(unavailable());
        }
        let id = value.trim();
        if !child.wait().await.map_err(|_| unavailable())?.success() {
            return Err(AppError::new(
                Code::ProviderUnavailable,
                "The YouTube channel could not be resolved.",
            ));
        }
        if !id.starts_with("UC") || !youtube_id(id) {
            return Err(AppError::new(
                Code::ArtistNotFound,
                "No valid YouTube channel was found.",
            ));
        }
        Ok(id.to_owned())
    })
    .await
    .map_err(|_| unavailable())??;
    Ok(reference("ytmusic", "artist", &id))
}
fn address(text: &str) -> Result<Option<Value>> {
    if text.is_empty() {
        return Err(invalid("The query parameter url is required."));
    }
    if text.len() > 2048 {
        return Err(invalid("The address is too long."));
    }
    if let Some(value) = browse(text, true) {
        return Ok(Some(value));
    }
    let mut fields = text.split(':');
    if let (Some(provider @ ("spotify" | "deezer")), Some(kind), Some(id), None) =
        (fields.next(), fields.next(), fields.next(), fields.next())
    {
        return catalog(provider, kind, id).map(Some);
    }
    let bad = || invalid("That is not a valid address.");
    if text.contains('\\') || text.chars().any(char::is_control) {
        return Err(bad());
    }
    let candidate = if text.contains("://") {
        text.to_owned()
    } else {
        format!("https://{text}")
    };
    let parsed = Url::parse(&candidate).map_err(|_| bad())?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(invalid("Only http and https addresses are supported."));
    }
    let host = parsed.host_str().ok_or_else(bad)?;
    let path = percent_decode_str(parsed.path())
        .decode_utf8()
        .map_err(|_| bad())?;
    let mut segments = path.split('/').filter(|v| !v.is_empty());
    let first = segments.next().unwrap_or_default();
    let second = segments.next().unwrap_or_default();
    match host {
        "open.spotify.com" | "play.spotify.com" | "deezer.com" | "www.deezer.com" => {
            let spotify = host.ends_with(".spotify.com");
            let localized = if spotify {
                first.starts_with("intl-")
            } else {
                first.len() == 2
            };
            let (kind, id) = if localized {
                (second, segments.next().unwrap_or_default())
            } else {
                (first, second)
            };
            catalog(if spotify { "spotify" } else { "deezer" }, kind, id).map(Some)
        }
        "music.youtube.com" | "www.youtube.com" | "youtube.com" | "m.youtube.com" | "youtu.be" => {
            let param = |name: &str| {
                parsed
                    .query_pairs()
                    .find(|(k, _)| k == name)
                    .map(|(_, v)| v)
                    .unwrap_or_default()
            };
            let list = param("list");
            if list.starts_with("OLAK") && youtube_id(&list) {
                return Ok(Some(reference("ytmusic", "release", &list)));
            }
            if first.strip_prefix('@').is_some_and(|h| {
                (1..=64).contains(&h.len())
                    && h.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
            }) || (matches!(first, "c" | "user") && !second.is_empty())
            {
                return Ok(None);
            }
            match first {
                "channel" if youtube_id(second) => {
                    return Ok(Some(reference("ytmusic", "artist", second)));
                }
                "browse" if let Some(value) = browse(second, false) => return Ok(Some(value)),
                "playlist" => {
                    return Err(invalid(
                        "This playlist is not an album; only albums, singles and EPs can be downloaded.",
                    ));
                }
                _ => {}
            }
            if !param("v").is_empty() || first == "watch" || host == "youtu.be" {
                return Err(invalid(
                    "A single track link cannot be resolved through YouTube Music; use the link of the album or the artist.",
                ));
            }
            Err(invalid(
                "No artist or album id could be read from this YouTube link.",
            ))
        }
        _ => Err(bad()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_channel_lookups_need_a_provider() {
        for path in ["@sample", "user/sample", "c/channel"] {
            assert!(
                address(&format!("https://youtube.com/{path}"))
                    .unwrap()
                    .is_none()
            );
        }
        for text in [
            "https://youtube.com.evil.invalid/@sample",
            "https://youtube.com/@",
            "ytmusic:artist:1",
            "deezer:track:1:2",
            "youtube.com/playlist?list=PLdemo",
        ] {
            assert!(address(text).is_err());
        }
    }
}
