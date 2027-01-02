//! Cover and lyrics of a track. Both are extras and never fail the track.
use super::super::{
    Auth, Result, artwork, internal,
    lyrics::{self, Outcome, Provider},
};
use crate::{
    dispatch::Settings,
    placement::{Lyrics, Text, Track},
};
use axum::body::Bytes;
use reqwest::{Client, StatusCode, redirect::Policy};
use std::{sync::LazyLock, time::Duration};
use url::Url;
use ytmdl_server::apperr::{AppError, Code};

const MAX_COVER: usize = 8 << 20;
static CLIENT: LazyLock<Option<Client>> = LazyLock::new(|| {
    Client::builder()
        .no_proxy()
        .redirect(Policy::none())
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(20))
        .build()
        .ok()
});

fn unavailable() -> AppError {
    AppError::new(Code::ProviderUnavailable, "Cover nicht verfügbar.")
}
/// Only the image hosts of the metadata providers. A loopback fixture replaces them all.
fn allowed(url: &Url, fixture: Option<&Url>) -> bool {
    if !url.username().is_empty() || url.password().is_some() {
        return false;
    }
    if let Some(local) = fixture {
        return url.origin() == local.origin();
    }
    url.scheme() == "https"
        && url.port().is_none()
        && match url.host_str() {
            Some("cdn-images.dzcdn.net" | "e-cdns-images.dzcdn.net" | "cdn-images.deezer.com") => {
                url.path().starts_with("/images/cover/")
            }
            Some("i.scdn.co") => url.path().starts_with("/image/"),
            Some("lh3.googleusercontent.com" | "yt3.googleusercontent.com" | "i.ytimg.com") => true,
            _ => false,
        }
}
async fn fetch(raw: &str, fixture: Option<&Url>) -> Result<Bytes> {
    let url = Url::parse(raw)
        .ok()
        .filter(|url| allowed(url, fixture))
        .ok_or_else(unavailable)?;
    let mut response = CLIENT
        .as_ref()
        .ok_or_else(internal)?
        .get(url)
        .header("Accept", "image/jpeg,image/png;q=0.9")
        .send()
        .await
        .map_err(|_| unavailable())?;
    if response.status() != StatusCode::OK {
        return Err(unavailable());
    }
    let mut data = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| unavailable())? {
        if data.len() + chunk.len() > MAX_COVER {
            return Err(unavailable());
        }
        data.extend_from_slice(&chunk);
    }
    Ok(Bytes::from(data))
}
pub(in crate::auth) async fn jpeg(auth: &Auth, raw: &str) -> Result<Bytes> {
    artwork::convert(fetch(raw, fixture(auth).as_ref()).await?, 4096, true).await
}
async fn cover(raw: &str, fixture: Option<&Url>) -> Result<Vec<u8>> {
    let data = fetch(raw, fixture).await?;
    // Only proves that the image decodes. Go stores the original bytes as well.
    artwork::convert(data.clone(), 4096, true).await?;
    Ok(data.into())
}

/// None when nothing was learned, so the track stays open for a later lookup.
async fn lyrics(
    provider: &Provider,
    track: &Track,
    media_id: &str,
    genius: bool,
) -> Option<Lyrics> {
    let r = &track.recording;
    let wanted = lyrics::Lookup {
        title: r.title.trim(),
        artists: &r.artists,
        album_artist: r.album_artist.trim(),
        album: r.album.trim(),
        ms: r.duration_ms.try_into().unwrap_or_default(),
        media_id,
    };
    let lookup = provider.resolve(&wanted, genius);
    let Ok(Ok((name, outcome))) = tokio::time::timeout(Duration::from_secs(15), lookup).await
    else {
        eprintln!("Lyrics could not be looked up.");
        return None;
    };
    Some(Lyrics {
        provider: name.into(),
        text: match outcome {
            Outcome::Missing => Text::NotFound,
            Outcome::Instrumental => Text::Instrumental,
            Outcome::Text(body, true) => Text::Synced(body),
            Outcome::Text(body, false) => Text::Plain(body),
        },
        checked_at: chrono::Utc::now(),
    })
}

async fn find(
    provider: Option<&Provider>,
    fixture: Option<&Url>,
    track: &Track,
    media_id: &str,
    settings: &Settings,
) -> (Option<Vec<u8>>, Option<Lyrics>) {
    tokio::join!(
        async {
            let raw = track.cover_url.trim();
            if raw.is_empty() || !(settings.embed_cover || settings.write_cover_file) {
                return None;
            }
            let found = cover(raw, fixture).await;
            if found.is_err() {
                eprintln!("A cover could not be fetched.");
            }
            found.ok()
        },
        async {
            let provider = provider.filter(|_| settings.lyrics_enabled)?;
            lyrics(provider, track, media_id, settings.lyrics_genius_enabled).await
        }
    )
}

/// The cover serves the tags and the cover file. The caller applies `embed_cover`
/// and `write_cover_file` to each of them. `media_id` is the YouTube video the audio
/// came from and empty for any other source.
pub(super) async fn lookup(
    auth: &Auth,
    track: &Track,
    settings: &Settings,
    media_id: &str,
) -> (Option<Vec<u8>>, Option<Lyrics>) {
    find(
        auth.lrclib.as_deref(),
        fixture(auth).as_ref(),
        track,
        media_id,
        settings,
    )
    .await
}
fn fixture(auth: &Auth) -> Option<Url> {
    auth.deezer
        .as_ref()
        .and_then(|_| Url::parse(&std::env::var("YTMDL_RUST_DEEZER").ok()?).ok())
        .filter(|url| url.scheme() == "http")
}

#[cfg(test)]
mod tests;
