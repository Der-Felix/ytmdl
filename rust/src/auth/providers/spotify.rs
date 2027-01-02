//! Spotify Web API with client credentials. Catalogue data only, never audio.
use super::{Release, Track, body, endpoint, invalid, setting, title_kind, unavailable};
use crate::auth::Result;
use regex::Regex;
use reqwest::{Client, StatusCode, header};
use serde_json::{Value, json};
use std::{collections::HashSet, sync::LazyLock, time::Duration};
use tokio::{sync::Mutex, time::Instant};
use url::Url;
use ytmdl_server::{
    apperr::{AppError, Code},
    layout::album_artist,
};

pub(super) const NAME: &str = "spotify";
const LIMIT: usize = 8 << 20;
const PAGE: usize = 50;

pub(super) struct Spotify {
    client: Client,
    api: String,
    accounts: String,
    id: String,
    secret: String,
    market: String,
    token: Mutex<Option<(String, Instant)>>,
}

fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or_default()
}
fn num(v: &Value, key: &str) -> i64 {
    v[key].as_i64().unwrap_or_default()
}
fn array<'a>(v: &'a Value, key: &str) -> Result<&'a Vec<Value>> {
    v[key].as_array().ok_or_else(unavailable)
}
fn key(id: &str) -> Result<&str> {
    if id.len() > 128 || !id.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return Err(invalid("Ungültige Spotify-Kennung."));
    }
    Ok(id)
}
fn image(v: &Value) -> &str {
    let mut best = ("", 0);
    for image in v["images"].as_array().into_iter().flatten() {
        let (url, width) = (text(image, "url"), num(image, "width"));
        if !url.is_empty() && (best.0.is_empty() || width > best.1) {
            best = (url, width)
        }
    }
    best.0
}
/// The non-empty values of one field across an item's artists.
fn people(v: &Value, field: &str) -> Vec<String> {
    v["artists"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|a| text(a, field).trim())
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect()
}
fn artist(v: &Value) -> Result<Value> {
    let id = text(v, "id");
    if id.is_empty() {
        return Err(unavailable());
    }
    let mut out = json!({"id":id,"name":text(v,"name"),"provider":NAME,"source_id":id,
        "source_url":text(&v["external_urls"],"spotify")});
    if !image(v).is_empty() {
        out["image_url"] = json!(image(v))
    }
    if v["genres"].as_array().is_some_and(|g| !g.is_empty()) {
        out["genres"] = v["genres"].clone()
    }
    if num(v, "popularity") != 0 {
        out["popularity"] = json!(num(v, "popularity"))
    }
    Ok(out)
}
fn kind(v: &Value) -> &'static str {
    static EP: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\bep\b").unwrap());
    let declared = [text(v, "album_type"), text(v, "album_group")]
        .into_iter()
        .find(|s| !s.is_empty())
        .unwrap_or_default()
        .trim()
        .to_lowercase();
    let title = text(v, "name");
    if declared == "compilation" {
        return "compilation";
    }
    if let Some(marked) = title_kind(title) {
        return marked;
    }
    match declared.as_str() {
        _ if EP.is_match(title) => "ep",
        "single" if num(v, "total_tracks") >= 4 => "ep",
        "single" => "single",
        _ => "album",
    }
}
fn release(v: &Value) -> Result<Release> {
    let id = text(v, "id");
    if id.is_empty() {
        return Err(unavailable());
    }
    let names = people(v, "name");
    let date = text(v, "release_date");
    Ok(Release {
        id: id.into(),
        title: text(v, "name").into(),
        album_artist: album_artist(names.first().map_or("", String::as_str), &names),
        artists: Some(names),
        artist_ids: people(v, "id"),
        release_type: kind(v),
        compilation: false,
        year: date
            .trim()
            .get(..4)
            .and_then(|y| y.parse().ok())
            .filter(|y| (1000..=3000).contains(y))
            .unwrap_or(0),
        track_count: num(v, "total_tracks"),
        cover_url: image(v).into(),
        provider: NAME,
        source_id: id.into(),
        source_url: text(&v["external_urls"], "spotify").into(),
        release_date: date.into(),
    })
}
fn track(v: &Value) -> Track {
    Track {
        id: text(v, "id").into(),
        title: text(v, "name").into(),
        artists: Some(people(v, "name")),
        track_number: num(v, "track_number"),
        disc_number: num(v, "disc_number"),
        duration_ms: num(v, "duration_ms"),
        isrc: text(&v["external_ids"], "isrc").trim().into(),
        source_url: text(&v["external_urls"], "spotify").into(),
        ..Default::default()
    }
}

impl Spotify {
    /// Without credentials the provider is not registered, like in the Go server.
    pub(super) fn load(client: Client) -> Result<Option<Self>> {
        if !super::enabled(&["YTDM_SPOTIFY_ENABLED"])? {
            return Ok(None);
        }
        let (Some(id), Some(secret)) = (
            setting(&["YTDM_SPOTIFY_CLIENT_ID"]),
            setting(&["YTDM_SPOTIFY_CLIENT_SECRET"]),
        ) else {
            return Ok(None);
        };
        Ok(Some(Self {
            client,
            api: endpoint(
                setting(&["YTDM_SPOTIFY_API_BASE_URL"]),
                "https://api.spotify.com/v1",
            )?,
            accounts: endpoint(
                setting(&["YTDM_SPOTIFY_AUTH_URL"]),
                "https://accounts.spotify.com/api/token",
            )?,
            id,
            secret,
            market: setting(&["YTDM_SPOTIFY_MARKET"])
                .unwrap_or_else(|| "DE".into())
                .to_uppercase(),
            token: Default::default(),
        }))
    }
    /// Returns the cached token unless it is expired or the one just rejected.
    async fn token(&self, rejected: Option<&str>) -> Result<String> {
        let mut cached = self.token.lock().await;
        if let Some((token, until)) = &*cached
            && Instant::now() < *until
            && rejected != Some(token)
        {
            return Ok(token.clone());
        }
        let response = self
            .client
            .post(&self.accounts)
            .basic_auth(&self.id, Some(&self.secret))
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .body("grant_type=client_credentials")
            .send()
            .await;
        if matches!(&response, Ok(r) if matches!(r.status().as_u16(), 400 | 401 | 403)) {
            return Err(AppError::new(
                Code::ProviderUnavailable,
                "Spotify hat die Zugangsdaten abgelehnt.",
            ));
        }
        let data = body(response, LIMIT, Code::ProviderUnavailable).await?;
        let token = text(&data, "access_token");
        if token.is_empty() {
            return Err(unavailable());
        }
        // Renew early so that no request travels with an almost expired token.
        let life = num(&data, "expires_in").saturating_sub(30).clamp(30, 3600) as u64;
        *cached = Some((token.into(), Instant::now() + Duration::from_secs(life)));
        Ok(token.into())
    }
    pub(super) async fn available(&self) -> Result<()> {
        self.token(None).await.map(drop)
    }
    async fn get(&self, path: &str, query: &[(&str, &str)], missing: Code) -> Result<Value> {
        let mut url = Url::parse(&format!("{}{path}", self.api)).map_err(|_| unavailable())?;
        if !query.is_empty() {
            url.query_pairs_mut().extend_pairs(query);
        }
        let mut token = self.token(None).await?;
        for last in [false, true] {
            let response = self
                .client
                .get(url.clone())
                .bearer_auth(&token)
                .send()
                .await;
            if !last && matches!(&response, Ok(r) if r.status() == StatusCode::UNAUTHORIZED) {
                token = self.token(Some(&token)).await?;
                continue;
            }
            return body(response, LIMIT, missing).await;
        }
        Err(unavailable())
    }
    /// Walks a paged collection up to a hard limit that keeps one request bounded.
    async fn pages(
        &self,
        path: &str,
        query: &[(&str, &str)],
        limit: usize,
        missing: Code,
    ) -> Result<Vec<Value>> {
        let mut rows = Vec::new();
        while rows.len() < limit {
            let offset = rows.len().to_string();
            let mut params = query.to_vec();
            params.extend([("limit", "50"), ("offset", &offset)]);
            let page = self.get(path, &params, missing).await?;
            let items = array(&page, "items")?;
            rows.extend_from_slice(items);
            if items.len() < PAGE || text(&page, "next").is_empty() {
                break;
            }
        }
        Ok(rows)
    }
    pub(super) async fn search(&self, q: &str) -> Result<Vec<Value>> {
        let query = [
            ("market", self.market.as_str()),
            ("q", q),
            ("type", "artist"),
            ("limit", "20"),
        ];
        let data = self.get("/search", &query, Code::ProviderNotFound).await?;
        array(&data["artists"], "items")?
            .iter()
            .filter(|v| !text(v, "id").is_empty())
            .take(20)
            .map(artist)
            .collect()
    }
    pub(super) async fn artist(&self, id: &str) -> Result<Value> {
        let path = format!("/artists/{}", key(id)?);
        artist(&self.get(&path, &[], Code::ArtistNotFound).await?)
    }
    /// The artist's own catalogue. Releases they only appear on are not requested.
    pub(super) async fn discography(&self, id: &str) -> Result<Vec<Release>> {
        let path = format!("/artists/{}/albums", key(id)?);
        let query = [
            ("market", self.market.as_str()),
            ("include_groups", "album,single,compilation"),
        ];
        let mut seen = HashSet::new();
        self.pages(&path, &query, 1000, Code::ArtistNotFound)
            .await?
            .iter()
            .filter(|v| !text(v, "id").is_empty() && seen.insert(text(v, "id").to_owned()))
            .map(release)
            .collect()
    }
    pub(super) async fn track_album(&self, id: &str) -> Result<String> {
        let row = self
            .get(
                &format!("/tracks/{}", key(id)?),
                &[("market", self.market.as_str())],
                Code::TrackNotFound,
            )
            .await?;
        if text(&row, "id") != id || text(&row["album"], "id").is_empty() {
            return Err(unavailable());
        }
        Ok(key(text(&row["album"], "id"))?.to_owned())
    }
    pub(super) async fn release(&self, id: &str) -> Result<(Release, Vec<Track>)> {
        let path = format!("/albums/{}", key(id)?);
        let market = [("market", self.market.as_str())];
        let album = release(&self.get(&path, &market, Code::ReleaseNotFound).await?)?;
        let mut tracks: Vec<_> = self
            .pages(
                &format!("{path}/tracks"),
                &market,
                300,
                Code::ReleaseNotFound,
            )
            .await?
            .iter()
            .filter(|v| !text(v, "id").is_empty() && v["is_local"] != true)
            .map(track)
            .collect();
        // The album listing carries no ISRC, which matching and deduplication rely on.
        for batch in tracks.chunks_mut(PAGE) {
            let ids: Vec<_> = batch
                .iter()
                .filter(|t| t.isrc.is_empty())
                .map(|t| t.id.as_str())
                .collect();
            if ids.is_empty() {
                continue;
            }
            let query = [market[0], ("ids", &ids.join(","))];
            let full = self.get("/tracks", &query, Code::ProviderNotFound).await?;
            for item in array(&full, "tracks")? {
                let isrc = text(&item["external_ids"], "isrc").trim();
                for t in batch.iter_mut().filter(|t| t.id == text(item, "id")) {
                    if t.isrc.is_empty() {
                        t.isrc = isrc.into()
                    }
                }
            }
        }
        Ok((album, tracks))
    }
}
