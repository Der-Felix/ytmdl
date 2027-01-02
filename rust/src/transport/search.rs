//! Search queries and the reading of search results as recordings.
use super::{Provider, formats::Info};
use regex::Regex;
use std::sync::LazyLock;
use url::{Url, form_urlencoded::byte_serialize};
use ytmdl_server::matcher::Recording;

/// The parameter the web client sends for the "Songs" tab.
const SONGS: &str = "EgWKAQIIAWoKEAoQCRADEAQQBQ%3D%3D";

#[derive(Debug)]
pub(super) struct Candidate {
    pub recording: Recording,
    pub url: String,
}

pub(super) fn primary_artist(names: &[String]) -> Option<&str> {
    names.iter().map(|n| n.trim()).find(|n| !n.is_empty())
}

/// A live release often lists the plain song title. Its search asks for the
/// live recording, or only studio versions come back.
pub(super) fn query(track: &Recording) -> String {
    static LIVE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)(?-u:\b)live(?-u:\b)").expect("static pattern"));
    let title = track.title.trim();
    let mut parts: Vec<&str> = primary_artist(&track.artists).into_iter().collect();
    if !title.is_empty() {
        parts.push(title);
        if track.release_type == "live" && !LIVE.is_match(title) {
            parts.push("live");
        }
    }
    parts.join(" ")
}

/// Arguments of a flat search, ending with its target.
pub(super) fn arguments(provider: Provider, query: &str, limit: usize) -> (Vec<String>, String) {
    let flat = "--flat-playlist".to_owned();
    match provider {
        Provider::YtMusic => (
            vec![flat, "--playlist-items".into(), format!("1:{limit}")],
            format!(
                "https://music.youtube.com/search?q={}&sp={SONGS}",
                byte_serialize(query.as_bytes()).collect::<String>()
            ),
        ),
        Provider::YouTube => (vec![flat], format!("ytsearch{limit}:{query}")),
        Provider::SoundCloud => (vec![flat], format!("scsearch{limit}:{query}")),
    }
}

/// The video the metadata already names.
pub(super) fn direct(track: &Recording) -> Option<String> {
    let id = track.source_id.trim();
    (matches!(track.source_provider.trim(), "ytmusic" | "youtube")
        && id.len() == 11
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-')))
    .then(|| watch(id))
}
fn watch(id: &str) -> String {
    format!(
        "https://www.youtube.com/watch?v={}",
        byte_serialize(id.as_bytes()).collect::<String>()
    )
}

/// Only pages of the provider's own platform are ever handed to yt-dlp.
pub(super) fn owns(provider: Provider, raw: &str) -> bool {
    let hosts: &[&str] = match provider {
        Provider::SoundCloud => &["soundcloud.com"],
        _ => &["youtube.com", "youtu.be", "youtube-nocookie.com"],
    };
    Url::parse(raw.trim()).is_ok_and(|url| {
        matches!(url.scheme(), "http" | "https")
            && url.host_str().is_some_and(|host| {
                hosts.iter().any(|h| {
                    host.strip_suffix(h)
                        .is_some_and(|rest| rest.is_empty() || rest.ends_with('.'))
                })
            })
    })
}
fn listing(url: &str) -> bool {
    let url = url.to_lowercase();
    ["/channel/", "/c/", "/@", "/user/", "/playlist", "list="]
        .iter()
        .any(|p| url.contains(p))
}
pub(super) fn watchable(url: &str) -> bool {
    let lower = url.to_lowercase();
    owns(Provider::YouTube, url)
        && (lower.contains("watch?v=") || lower.contains("youtu.be/"))
        && !listing(url)
}

/// The public page of a result, if it belongs to the provider.
pub(super) fn page(provider: Provider, info: &Info) -> Option<String> {
    let url = if provider == Provider::SoundCloud {
        [&info.webpage_url, &info.url]
            .into_iter()
            .find(|u| owns(provider, u))?
            .clone()
    } else if info.webpage_url.is_empty() {
        watch(&info.id)
    } else {
        info.webpage_url.clone()
    };
    owns(provider, &url).then_some(url)
}
fn single(provider: Provider, url: &str) -> bool {
    if provider != Provider::SoundCloud {
        return !listing(url);
    }
    // /<user>/<track>, but not /<user>/sets/<name>
    Url::parse(url).is_ok_and(|url| {
        let mut parts = url.path().trim_matches('/').split('/');
        parts.next().is_some_and(|user| !user.is_empty())
            && parts.next().is_some_and(|s| s != "sets")
    })
}

/// "and" and "x" are often part of a name and do not separate.
pub(super) fn artists(credit: &str) -> Vec<String> {
    static SEPARATOR: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"\s*(?:,|;|·|(?-u:\b)feat(?-u:\b)\.?|(?-u:\b)ft(?-u:\b)\.?|(?-u:\b)featuring(?-u:\b)|(?-u:\b)with(?-u:\b))\s*",
        )
        .expect("static pattern")
    });
    SEPARATOR
        .split(credit.trim())
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
        .collect()
}
fn split_title(raw: &str) -> Option<(&str, &str)> {
    [" - ", " – ", " — ", " | "].iter().find_map(|separator| {
        let (artist, title) = raw.trim().split_once(separator)?;
        let (artist, title) = (artist.trim(), title.trim());
        (!artist.is_empty() && !title.is_empty()).then_some((artist, title))
    })
}
fn same(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

/// Streams that are live, channels, playlists and sets cannot be a track.
pub(super) fn candidate(provider: Provider, info: &Info) -> Option<Candidate> {
    if info.id.is_empty() || info.live {
        return None;
    }
    let soundcloud = provider == Provider::SoundCloud;
    if !soundcloud && info.id.starts_with("UC") {
        return None;
    }
    let url = page(provider, info).filter(|url| single(provider, url))?;

    let mut uploader = info.uploader(provider);
    let mut topic = false;
    if !soundcloud
        && let Some(at) = uploader.len().checked_sub(" - topic".len())
        && uploader
            .get(at..)
            .is_some_and(|s| s.eq_ignore_ascii_case(" - topic"))
    {
        uploader = uploader[..at].trim();
        topic = true;
    }
    let mut title = info.display_title();
    let mut credits = artists(&info.artist);
    if credits.is_empty()
        && let Some((mut artist, mut rest)) = split_title(&info.title)
    {
        // Artists also upload their own songs as "Title - Artist".
        if !uploader.is_empty() && same(rest, uploader) && !same(artist, uploader) {
            (artist, rest) = (rest, artist);
        }
        credits = artists(artist);
        if info.track.is_empty() {
            title = rest;
        }
    }
    if credits.is_empty() && !uploader.is_empty() && (soundcloud || topic) {
        credits = vec![uploader.to_owned()];
    }
    Some(Candidate {
        recording: Recording {
            id: info.id.clone(),
            source_provider: provider.name().into(),
            title: title.to_owned(),
            artists: credits,
            album: info.album.clone(),
            duration_ms: info.duration_ms,
            uploader: uploader.to_owned(),
            is_music_service: provider == Provider::YtMusic,
            ..Default::default()
        },
        url,
    })
}
