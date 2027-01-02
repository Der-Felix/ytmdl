//! Plain lyrics from Genius, the optional last fallback. A configured token uses
//! the official search API, otherwise the public search of the website is asked.
use super::{Breaker, Lookup, PAUSE, read, unavailable};
use crate::auth::Result;
use reqwest::{Client, StatusCode};
use serde::Deserialize;
use std::time::Duration;
use tokio::{sync::Mutex, time::Instant};
use url::Url;
use ytmdl_server::matcher;

const MIN_CONFIDENCE: f64 = 0.85;
const MIN_SIMILARITY: f64 = 0.70;
/// Live, remix, instrumental, acoustic and demo must agree.
const STRICT: u32 = 1 | 2 | 4 | 8 | 1024;
const INTERVAL: Duration = Duration::from_millis(500);

pub(super) struct Genius {
    token: Option<String>,
    fixture: Option<Url>,
    state: Mutex<Breaker>,
}

#[derive(Deserialize)]
struct Reply {
    response: Hits,
}
#[derive(Deserialize)]
struct Hits {
    #[serde(default)]
    hits: Vec<Hit>,
    #[serde(default)]
    sections: Vec<Section>,
}
#[derive(Deserialize)]
struct Section {
    #[serde(default, rename = "type")]
    kind: String,
    #[serde(default)]
    hits: Vec<Hit>,
}
#[derive(Deserialize)]
struct Hit {
    #[serde(default, rename = "type")]
    kind: String,
    /// Typed only for songs, other sections describe something else.
    #[serde(default)]
    result: serde_json::Value,
}
#[derive(Deserialize)]
struct Song {
    title: String,
    url: String,
    primary_artist: Artist,
}
#[derive(Deserialize)]
struct Artist {
    name: String,
}

/// None unless title, version and artist agree.
fn confidence(track: &Lookup<'_>, title: &str, artist: &str) -> Option<f64> {
    let (wanted, found) = (
        matcher::analyze(track.title, false),
        matcher::analyze(title, false),
    );
    if (wanted.versions ^ found.versions) & STRICT != 0 {
        return None;
    }
    let same_title = matcher::similarity(&wanted.base, &found.base);
    let names: Vec<_> = track
        .artists
        .iter()
        .map(String::as_str)
        .chain([track.album_artist])
        .chain(wanted.featured.iter().map(String::as_str))
        .map(matcher::artist)
        .collect();
    let same_artist = found
        .featured
        .iter()
        .map(String::as_str)
        .chain([artist])
        .map(matcher::artist)
        .flat_map(|found| {
            names
                .iter()
                .map(move |name| matcher::similarity(name, &found))
        })
        .fold(0.0, f64::max);
    let penalty = if wanted.versions == found.versions {
        0.0
    } else {
        0.2
    };
    let score = (same_title + same_artist) / 2.0 - penalty;
    (same_title >= MIN_SIMILARITY && same_artist >= MIN_SIMILARITY && score >= MIN_CONFIDENCE)
        .then_some(score)
}

impl Genius {
    /// A loopback fixture replaces both official addresses.
    pub(super) fn new(token: Option<String>, fixture: Option<Url>) -> Self {
        Self {
            token,
            fixture,
            state: Mutex::new(Breaker::new()),
        }
    }
    fn search(&self, query: &str) -> Result<Url> {
        let (host, path) = match self.token {
            Some(_) => ("https://api.genius.com/", "/search"),
            None => ("https://genius.com/", "/api/search/song"),
        };
        let mut url = match &self.fixture {
            Some(url) => url.clone(),
            None => Url::parse(host).map_err(|_| unavailable())?,
        };
        url.set_path(path);
        url.query_pairs_mut().append_pair("q", query);
        Ok(url)
    }
    /// The song page comes from the provider's answer and must stay on its website.
    fn page(&self, raw: &str) -> Option<Url> {
        let url = Url::parse(raw).ok()?;
        let origin = match &self.fixture {
            Some(local) => url.origin() == local.origin(),
            None => {
                url.scheme() == "https"
                    && url.host_str() == Some("genius.com")
                    && url.port().is_none()
            }
        };
        (origin && url.username().is_empty() && url.password().is_none()).then_some(url)
    }
    /// One paced request at a time. None when the address does not exist.
    async fn get(&self, client: &Client, url: Url, token: Option<&str>) -> Result<Option<Vec<u8>>> {
        let mut state = self.state.lock().await;
        if state.wait() > INTERVAL {
            return Err(unavailable());
        }
        tokio::time::sleep_until(state.next).await;
        state.next = Instant::now() + INTERVAL;
        let mut request = client.get(url);
        if let Some(token) = token {
            request = request.bearer_auth(token);
        }
        let Ok(response) = request.send().await else {
            return Err(state.fail(None));
        };
        match response.status() {
            StatusCode::OK => read(response)
                .await
                .map(Some)
                .ok_or_else(|| state.fail(None)),
            StatusCode::NOT_FOUND | StatusCode::GONE => Ok(None),
            StatusCode::TOO_MANY_REQUESTS => {
                let wait = response
                    .headers()
                    .get("retry-after")
                    .and_then(|v| v.to_str().ok()?.trim().parse().ok())
                    .map_or(PAUSE, |secs: u64| Duration::from_secs(secs.clamp(1, 3600)));
                Err(state.fail(Some(wait)))
            }
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => Err(state.fail(Some(PAUSE))),
            // A moved song says nothing about the provider.
            status if status.is_redirection() => Err(unavailable()),
            _ => Err(state.fail(None)),
        }
    }
    pub(super) async fn lyrics(
        &self,
        client: &Client,
        track: &Lookup<'_>,
    ) -> Result<Option<String>> {
        let artist = track
            .artists
            .iter()
            .map(String::as_str)
            .chain([track.album_artist])
            .map(str::trim)
            .find(|name| !name.is_empty())
            .unwrap_or_default();
        if track.title.is_empty() || artist.is_empty() {
            return Ok(None);
        }
        let url = self.search(&format!("{artist} {}", track.title))?;
        let data = self.get(client, url, self.token.as_deref()).await?;
        let Some(reply) = data.and_then(|data| serde_json::from_slice::<Reply>(&data).ok()) else {
            return Err(self.state.lock().await.fail(None));
        };
        let sections = reply.response.sections.into_iter();
        let mut best: Option<(f64, Url)> = None;
        for hit in reply.response.hits.into_iter().chain(
            sections
                .filter(|s| matches!(s.kind.as_str(), "song" | "top_hit"))
                .flat_map(|s| s.hits),
        ) {
            if hit.kind != "song" {
                continue;
            }
            let Ok(song) = serde_json::from_value::<Song>(hit.result) else {
                continue;
            };
            if let Some(score) = confidence(track, &song.title, &song.primary_artist.name)
                && best.as_ref().is_none_or(|(top, _)| score > *top)
                && let Some(url) = self.page(&song.url)
            {
                best = Some((score, url));
            }
        }
        // The token belongs to the API only, never to the website.
        let page = match best {
            Some((_, url)) => self.get(client, url, None).await?,
            None => None,
        };
        let text = match page {
            Some(data) => super::html::lyrics(&String::from_utf8_lossy(&data)),
            None => Ok(None),
        };
        let mut state = self.state.lock().await;
        match text {
            Ok(text) => {
                state.failures = 0;
                Ok(text)
            }
            Err(super::html::Challenge) => Err(state.fail(Some(PAUSE))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn candidates() {
        let score = |wanted: &str, title: &str, artist: &str| {
            let names = ["Invented Band".to_owned(), "Guest".to_owned()];
            let track = Lookup {
                title: wanted,
                artists: &names,
                album_artist: "",
                album: "",
                ms: 0,
                media_id: "",
            };
            confidence(&track, title, artist).is_some()
        };
        for (wanted, title, artist, expected) in [
            ("Paper Boats", "Paper Boats", "Invented Band", true),
            (
                "Paper Boats",
                "Paper Boats (feat. Guest)",
                "The Invented Band",
                true,
            ),
            ("Paper Boats", "Paper Boats", "Guest", true),
            (
                "Paper Boats (Live)",
                "Paper Boats (Live at Nowhere)",
                "Invented Band",
                true,
            ),
            ("Paper Boats (Live)", "Paper Boats", "Invented Band", false),
            ("Paper Boats", "Paper Boats (Live)", "Invented Band", false),
            ("Paper Boats", "Paper Boats (Remix)", "Invented Band", false),
            ("Paper Boats", "Paper Boats (Demo)", "Invented Band", false),
            (
                "Paper Boats",
                "Paper Boats (Radio Edit)",
                "Invented Band",
                false,
            ),
            ("Paper Boats", "Glass Towers", "Invented Band", false),
            ("Paper Boats", "Paper Boats", "Someone Else", false),
            ("Paper Boats", "", "Invented Band", false),
            ("Paper Boats", "Paper Boats", "", false),
        ] {
            assert_eq!(
                score(wanted, title, artist),
                expected,
                "{wanted} / {title} / {artist}"
            );
        }
    }
    #[test]
    fn addresses() {
        let official = Genius::new(Some("synthetic".into()), None);
        assert_eq!(
            official.search("a b").unwrap().as_str(),
            "https://api.genius.com/search?q=a+b"
        );
        let public = Genius::new(None, None);
        assert_eq!(
            public.search("a&b").unwrap().as_str(),
            "https://genius.com/api/search/song?q=a%26b"
        );
        assert!(public.page("https://genius.com/invented-lyrics").is_some());
        for raw in [
            "http://genius.com/a",
            "https://genius.com:8443/a",
            "https://user@genius.com/a",
            "https://genius.com.example/a",
            "https://api.genius.com/a",
            "https://127.0.0.1/a",
            "/relative",
        ] {
            assert!(public.page(raw).is_none(), "{raw}");
        }
        let local = Genius::new(None, Url::parse("http://127.0.0.1:1/").ok());
        assert!(local.page("http://127.0.0.1:1/song").is_some());
        assert!(local.page("https://genius.com/a").is_none());
    }
}
