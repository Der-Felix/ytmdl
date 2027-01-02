//! Metadata provider registry and catalogue lookups without an explicit Deezer provider.
//! Settings use the same environment names as the Go server.
mod spotify;
pub(super) mod worker;
mod ytmusic;

use super::{
    Auth, Result,
    deezer::{self, Deezer},
    internal,
};
use axum::{http::Uri, response::Response};
use regex::Regex;
use reqwest::{Client, StatusCode, redirect::Policy};
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    net::IpAddr,
    process::Stdio,
    sync::LazyLock,
    time::Duration,
};
use url::Url;
use ytmdl_server::{
    apperr::{AppError, Code},
    layout::{album_artist, normalize_credits},
    matcher,
    response::{Meta, RequestId},
};

fn invalid(message: &str) -> AppError {
    AppError::new(Code::InvalidRequest, message)
}
fn unavailable() -> AppError {
    AppError::new(
        Code::ProviderUnavailable,
        "Metadaten sind derzeit nicht verfügbar.",
    )
}
fn limited() -> AppError {
    AppError::new(
        Code::ProviderRateLimited,
        "Zu viele Anfragen an den Anbieter.",
    )
}
fn absent(code: Code) -> AppError {
    AppError::new(code, "Eintrag nicht gefunden.")
}

fn setting(names: &[&str]) -> Option<String> {
    names
        .iter()
        .filter_map(|name| std::env::var(name).ok())
        .map(|v| v.trim().to_owned())
        .rfind(|v| !v.is_empty())
}
fn boolean(text: &str) -> Option<bool> {
    match text {
        "1" | "t" | "T" | "true" | "True" | "TRUE" => Some(true),
        "0" | "f" | "F" | "false" | "False" | "FALSE" => Some(false),
        _ => None,
    }
}
fn enabled(names: &[&str]) -> Result<bool> {
    setting(names).map_or(Ok(true), |v| boolean(&v).ok_or_else(internal))
}
/// Credentials and queries only leave for the official address or a loopback fixture.
fn endpoint(custom: Option<String>, official: &str) -> Result<String> {
    let text = custom.as_deref().unwrap_or(official).trim_end_matches('/');
    let url = Url::parse(text).map_err(|_| internal())?;
    let local = url.scheme() == "http"
        && url
            .host_str()
            .and_then(|host| host.parse::<IpAddr>().ok())
            .is_some_and(|ip| ip.is_loopback())
        && url.username().is_empty()
        && url.password().is_none()
        && url.query().is_none()
        && url.fragment().is_none();
    if !local && text != official {
        return Err(internal());
    }
    Ok(text.to_owned())
}

pub(super) struct Registry {
    client: Client,
    deezer: bool,
    spotify: Option<spotify::Spotify>,
    ytmusic: Option<ytmusic::YtMusic>,
    media: Vec<&'static str>,
    default_metadata: String,
    default_media: String,
}
impl Registry {
    fn load() -> Result<Self> {
        let client = Client::builder()
            .no_proxy()
            .redirect(Policy::none())
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(20))
            .build()
            .map_err(|_| internal())?;
        let ytmusic = if enabled(&["YTDM_YTMUSIC_ENABLED"])? {
            Some(ytmusic::YtMusic::load(client.clone())?)
        } else {
            None
        };
        // Registration order decides the fallback order, like in the Go registry.
        let mut media = Vec::new();
        if ytmusic.is_some() {
            media.push("ytmusic")
        }
        if enabled(&["YTDM_YOUTUBE_ENABLED"])? {
            media.push("youtube")
        }
        if enabled(&["YTDM_SOUNDCLOUD_ENABLED", "MUSICDL_SOUNDCLOUD_ENABLED"])? {
            media.push("soundcloud")
        }
        let default = |name, fallback: &str| {
            setting(&[name]).map_or_else(|| fallback.to_owned(), |v| v.to_lowercase())
        };
        Ok(Self {
            deezer: enabled(&["YTDM_DEEZER_ENABLED"])?,
            spotify: spotify::Spotify::load(client.clone())?,
            ytmusic,
            media,
            default_metadata: default("YTDM_DEFAULT_METADATA_PROVIDER", "deezer"),
            default_media: default("YTDM_DEFAULT_MEDIA_PROVIDER", "ytmusic"),
            client,
        })
    }
    fn metadata<'a>(&'a self, auth: &'a Auth) -> Vec<Catalogue<'a>> {
        let deezer = auth.deezer.as_ref().filter(|_| self.deezer);
        deezer
            .map(Catalogue::Deezer)
            .into_iter()
            .chain(self.spotify.as_ref().map(Catalogue::Spotify))
            .chain(self.ytmusic.as_ref().map(Catalogue::YtMusic))
            .collect()
    }
    /// The preferred provider first, all others in registration order. An
    /// unknown name leaves that order unchanged.
    fn chain<'a>(&'a self, auth: &'a Auth, name: &str) -> Vec<Catalogue<'a>> {
        let mut all = self.metadata(auth);
        let wanted = if name.is_empty() {
            &self.default_metadata
        } else {
            name
        };
        if let Some(at) = all.iter().position(|p| p.name() == wanted) {
            all[..=at].rotate_right(1);
        }
        all
    }
    fn one<'a>(&'a self, auth: &'a Auth, name: &str) -> Result<Catalogue<'a>> {
        self.chain(auth, name)
            .into_iter()
            .next()
            .filter(|p| name.is_empty() || p.name() == name)
            .ok_or_else(|| AppError::new(Code::ProviderNotFound, "Unbekannter Metadatenanbieter."))
    }
    async fn list(&self, auth: &Auth) -> Vec<Value> {
        let all = self.metadata(auth);
        let has = |name: &str| all.iter().any(|p| p.name() == name);
        let (deezer, spotify, ytmusic, tool) = tokio::join!(
            async {
                if has("deezer") {
                    self.deezer_reachable().await
                } else {
                    Ok(())
                }
            },
            async {
                match &self.spotify {
                    Some(p) => p.available().await,
                    None => Ok(()),
                }
            },
            async {
                match &self.ytmusic {
                    Some(p) => p.available().await,
                    None => Ok(()),
                }
            },
            async {
                if self.media.is_empty() {
                    Ok(())
                } else {
                    downloader().await
                }
            },
        );
        let describe = |name: &str, kind: &str, default: bool, state: &Result<()>| {
            let mut info =
                json!({"name":name,"kind":kind,"default":default,"available":state.is_ok()});
            if let Err(error) = state {
                info["detail"] = json!(error.message)
            }
            info
        };
        let pick = |wanted: &str, names: &[&str]| {
            names
                .iter()
                .find(|n| **n == wanted)
                .or(names.first())
                .map(|n| n.to_string())
        };
        let mut media = self.media.clone();
        let default = pick(&self.default_media, &media);
        media.sort_unstable();
        let mut out: Vec<_> = media
            .iter()
            .map(|n| describe(n, "media", Some(*n) == default.as_deref(), &tool))
            .collect();
        // Registration order is also the alphabetical order of the metadata providers.
        let names: Vec<_> = all.iter().map(Catalogue::name).collect();
        let default = pick(&self.default_metadata, &names);
        out.extend(all.iter().map(|p| {
            let state = match p {
                Catalogue::Deezer(_) => &deezer,
                Catalogue::Spotify(_) => &spotify,
                Catalogue::YtMusic(_) => &ytmusic,
            };
            describe(
                p.name(),
                "metadata",
                Some(p.name()) == default.as_deref(),
                state,
            )
        }));
        out
    }
    /// One unpaced request without retries, so the list does not wait for a catalogue walk.
    async fn deezer_reachable(&self) -> Result<()> {
        // Deezer::load has already validated this address.
        let url = std::env::var("YTMDL_RUST_DEEZER")
            .ok()
            .and_then(|v| Url::parse(&v).ok()?.join("genre").ok())
            .ok_or_else(internal)?;
        let data = body(
            self.client.get(url).send().await,
            16 << 20,
            Code::ProviderNotFound,
        )
        .await?;
        match data["error"]["code"].as_i64() {
            _ if data["error"].is_null() => Ok(()),
            Some(4) => Err(limited()),
            _ => Err(unavailable()),
        }
    }
}

static REGISTRY: LazyLock<Option<Registry>> = LazyLock::new(|| Registry::load().ok());
/// Call once at startup to reject an invalid provider configuration early.
pub(super) fn registry() -> Result<&'static Registry> {
    REGISTRY.as_ref().ok_or_else(|| {
        AppError::new(
            Code::Internal,
            "Die Anbieterkonfiguration des Servers ist ungültig.",
        )
    })
}

enum Catalogue<'a> {
    Deezer(&'a Deezer),
    Spotify(&'a spotify::Spotify),
    YtMusic(&'a ytmusic::YtMusic),
}
impl Catalogue<'_> {
    fn name(&self) -> &'static str {
        match self {
            Self::Deezer(_) => "deezer",
            Self::Spotify(_) => spotify::NAME,
            Self::YtMusic(_) => ytmusic::NAME,
        }
    }
    async fn search(&self, q: &str) -> Result<Vec<Value>> {
        match self {
            Self::Deezer(p) => deezer::search(p, q).await,
            Self::Spotify(p) => p.search(q).await,
            Self::YtMusic(p) => p.search(q).await,
        }
    }
}

/// All media providers share yt-dlp, which only has to start.
async fn downloader() -> Result<()> {
    let mut cmd = tokio::process::Command::new(
        setting(&["YTDM_YTDLP_PATH", "MUSICDL_YTDLP"]).unwrap_or_else(|| "yt-dlp".into()),
    );
    cmd.args(["--ignore-config", "--version"])
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .kill_on_drop(true)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    match tokio::time::timeout(Duration::from_secs(20), cmd.status()).await {
        Ok(Ok(status)) if status.success() => Ok(()),
        _ => Err(AppError::new(
            Code::ToolUnavailable,
            "yt-dlp ist nicht verfügbar.",
        )),
    }
}

/// Decodes a bounded JSON reply. Provider text never reaches an error message.
async fn body(
    response: reqwest::Result<reqwest::Response>,
    limit: usize,
    missing: Code,
) -> Result<Value> {
    let mut response = response.map_err(|_| unavailable())?;
    match response.status() {
        StatusCode::OK => {}
        StatusCode::NOT_FOUND => return Err(absent(missing)),
        StatusCode::TOO_MANY_REQUESTS => {
            let wait = response
                .headers()
                .get("retry-after")
                .and_then(|v| v.to_str().ok()?.trim().parse().ok())
                .unwrap_or_default();
            return Err(limited().with_retry_after(Duration::from_secs(wait)));
        }
        _ => return Err(unavailable()),
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| unavailable())? {
        if bytes.len() + chunk.len() > limit {
            return Err(unavailable());
        }
        bytes.extend_from_slice(&chunk)
    }
    serde_json::from_slice(&bytes).map_err(|_| unavailable())
}

#[derive(Serialize)]
struct Release {
    id: String,
    title: String,
    artists: Option<Vec<String>>,
    album_artist: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    artist_ids: Vec<String>,
    release_type: &'static str,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    compilation: bool,
    year: i64,
    track_count: i64,
    #[serde(skip_serializing_if = "String::is_empty")]
    cover_url: String,
    provider: &'static str,
    source_id: String,
    source_url: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    release_date: String,
}
/// Providers fill in the recording. `complete` adds everything owned by the release.
#[derive(Default, Serialize)]
struct Track {
    id: String,
    title: String,
    artists: Option<Vec<String>>,
    album: String,
    album_artist: String,
    track_number: i64,
    track_total: i64,
    disc_number: i64,
    disc_total: i64,
    duration_ms: i64,
    year: i64,
    #[serde(skip_serializing_if = "String::is_empty")]
    isrc: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    compilation: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    cover_url: String,
    source_provider: &'static str,
    source_id: String,
    source_url: String,
    release_id: String,
    release_type: &'static str,
}

fn title_kind(title: &str) -> Option<&'static str> {
    static LIVE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)([(\[]\s*live\b|\blive (at|in|from|on|aus|im|album)\b|\bunplugged\b|\bin concert\b|\s[-–—]\s*live\b|\blive (19|20)\d{2}\b|^\s*live\s*$)").unwrap()
    });
    static REMIX: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\bremix(es|ed)?\b").unwrap());
    if LIVE.is_match(title) {
        Some("live")
    } else {
        REMIX.is_match(title).then_some("remix")
    }
}
pub(super) fn various(name: &str) -> bool {
    matches!(
        name.trim().to_lowercase().as_str(),
        "various artists"
            | "various"
            | "va"
            | "verschiedene interpreten"
            | "verschiedene künstler"
            | "diverse interpreten"
            | "artistes divers"
            | "multi-interprètes"
            | "varios artistas"
            | "vari artisti"
            | "diverse artiesten"
            | "vários intérpretes"
            | "olika artister"
            | "różni wykonawcy"
            | "çeşitli sanatçılar"
            | "soundtrack"
            | "original soundtrack"
    )
}
fn credits(names: Option<&Vec<String>>) -> Option<Vec<String>> {
    names
        .map(|n| normalize_credits(n))
        .filter(|n| !n.is_empty())
}
/// Applies the release context that the library layout and the tags rely on.
fn complete(mut release: Release, mut tracks: Vec<Track>) -> Value {
    let live = tracks
        .iter()
        .filter(|t| matcher::analyze(&t.title, false).versions & 1 != 0)
        .count();
    if release.release_type == "album" && live >= 3 && live * 4 >= tracks.len() * 3 {
        release.release_type = "live"
    }
    release.artists = credits(release.artists.as_ref());
    let names = release.artists.as_deref().unwrap_or_default();
    release.album_artist = album_artist(&release.album_artist, names);
    let leads: HashSet<_> = tracks
        .iter()
        .filter_map(|t| Some(credits(t.artists.as_ref())?[0].to_lowercase()))
        .collect();
    if various(&release.album_artist)
        || names.iter().any(|n| various(n))
        || (release.release_type == "compilation" && leads.len() >= 2)
    {
        release.album_artist = "Various Artists".into();
        release.compilation = true;
    }
    let mut discs = HashMap::<i64, (i64, i64)>::new();
    for t in &mut tracks {
        t.disc_number = t.disc_number.max(1);
        let (count, last) = discs.entry(t.disc_number).or_default();
        *count += 1;
        *last = t.track_number.max(*last);
    }
    let disc_total = discs.keys().max().copied().unwrap_or(1);
    for t in &mut tracks {
        t.artists = credits(t.artists.as_ref()).or_else(|| release.artists.clone());
        t.album = if release.title.trim().is_empty() {
            "Unknown Album".into()
        } else {
            release.title.clone()
        };
        t.album_artist = release.album_artist.clone();
        if t.track_total == 0 {
            let (count, last) = discs[&t.disc_number];
            t.track_total = count.max(last)
        }
        t.disc_total = disc_total;
        t.year = release.year;
        t.compilation = release.compilation;
        t.cover_url = release.cover_url.clone();
        t.source_provider = release.provider;
        t.source_id = t.id.clone();
        t.release_id = release.id.clone();
        t.release_type = release.release_type;
    }
    json!({"release":release,"tracks":tracks})
}

fn query(uri: &Uri, name: &str) -> String {
    url::form_urlencoded::parse(uri.query().unwrap_or_default().as_bytes())
        .find(|(k, _)| k == name)
        .map(|(_, v)| v.trim().to_owned())
        .unwrap_or_default()
}
/// The release types to keep, or nothing when every type is wanted.
fn filters(uri: &Uri) -> Result<HashSet<&'static str>> {
    let mut active = HashSet::new();
    let mut supplied = false;
    for (field, kind) in [
        ("albums", "album"),
        ("singles", "single"),
        ("eps", "ep"),
        ("live", "live"),
        ("compilations", "compilation"),
        ("remixes", "remix"),
    ] {
        let value = query(uri, field);
        if value.is_empty() {
            continue;
        }
        supplied = true;
        if boolean(&value).ok_or_else(|| invalid("Ungültiger Veröffentlichungsfilter."))? {
            active.insert(kind);
        }
    }
    if !supplied {
        active.extend(["album", "single", "ep"])
    }
    Ok(active)
}

enum Target<'a> {
    Providers,
    Search,
    Artist(&'a str),
    Discography(&'a str),
    Release(&'a str),
}
fn target(uri: &Uri) -> Option<Target<'_>> {
    let path = uri.path().strip_prefix("/api/v1/")?;
    Some(match path.split('/').collect::<Vec<_>>().as_slice() {
        ["providers"] => Target::Providers,
        ["search", "artists"] => Target::Search,
        ["artists", id] if !id.is_empty() => Target::Artist(id),
        ["artists", id, "discography"] if !id.is_empty() => Target::Discography(id),
        ["releases", id] if !id.is_empty() => Target::Release(id),
        _ => return None,
    })
}
/// Requests that name Deezer stay with the existing Deezer routes.
pub(super) fn matches(uri: &Uri) -> bool {
    match target(uri) {
        Some(Target::Providers) => true,
        Some(_) => query(uri, "provider") != "deezer",
        None => false,
    }
}

pub(super) async fn handle(auth: &Auth, uri: &Uri, id: &RequestId) -> Result<Response> {
    let registry = registry()?;
    let list = |values: Vec<Value>| {
        let count = values.len();
        id.list(
            values,
            Meta {
                count,
                total: 0,
                limit: 0,
                offset: 0,
            },
        )
    };
    let name = query(uri, "provider");
    match target(uri).ok_or_else(internal)? {
        Target::Providers => Ok(list(registry.list(auth).await)),
        Target::Search => {
            let q = query(uri, "q");
            if q.is_empty() {
                return Err(invalid("Der Suchbegriff fehlt."));
            }
            let mut last = AppError::new(
                Code::ProviderNotFound,
                "Kein Metadatenanbieter ist eingerichtet.",
            );
            // Only an outage moves on. An empty or rejected search is an answer.
            for provider in registry.chain(auth, &name) {
                match provider.search(&q).await {
                    Err(e)
                        if matches!(
                            e.code,
                            Code::ProviderUnavailable | Code::ProviderRateLimited
                        ) =>
                    {
                        last = e
                    }
                    result => return result.map(list),
                }
            }
            Err(last)
        }
        Target::Artist(key) => match registry.one(auth, &name)? {
            Catalogue::Deezer(p) => deezer::handle(p, uri, id).await,
            Catalogue::Spotify(p) => p.artist(key).await.map(|v| id.ok(v)),
            Catalogue::YtMusic(p) => p.artist(key).await.map(|v| id.ok(v)),
        },
        Target::Discography(key) => {
            let wanted = filters(uri)?;
            let releases = match registry.one(auth, &name)? {
                Catalogue::Deezer(p) => return deezer::handle(p, uri, id).await,
                Catalogue::Spotify(p) => p.discography(key).await?,
                Catalogue::YtMusic(p) => p.discography(key).await?,
            };
            Ok(list(
                releases
                    .iter()
                    .filter(|r| wanted.is_empty() || wanted.contains(r.release_type))
                    .map(|r| json!(r))
                    .collect(),
            ))
        }
        Target::Release(key) => {
            let (release, tracks) = match registry.one(auth, &name)? {
                Catalogue::Deezer(p) => return deezer::handle(p, uri, id).await,
                Catalogue::Spotify(p) => p.release(key).await?,
                Catalogue::YtMusic(p) => p.release(key).await?,
            };
            Ok(id.ok(complete(release, tracks)))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn explicit_deezer_and_foreign_paths_are_left_alone() {
        for (path, expected) in [
            ("/api/v1/providers", true),
            ("/api/v1/providers?provider=deezer", true),
            ("/api/v1/search/artists?q=a", true),
            ("/api/v1/artists/a?provider=spotify", true),
            ("/api/v1/artists/a/discography", true),
            ("/api/v1/releases/a?provider=unknown", true),
            ("/api/v1/releases/a?provider=deezer", false),
            ("/api/v1/search/artists?q=a&provider=+deezer+", false),
            ("/api/v1/artists/", false),
            ("/api/v1/artists/a/other", false),
            ("/api/v1/library/artists", false),
        ] {
            assert_eq!(matches(&path.parse().unwrap()), expected, "{path}");
        }
    }
    #[test]
    fn credentials_stay_with_the_official_or_a_local_address() {
        let official = "https://accounts.spotify.com/api/token";
        let check = |text: &str| endpoint(Some(text.into()), official).ok();
        assert_eq!(endpoint(None, official).unwrap(), official);
        assert_eq!(
            check("http://127.0.0.1:9/a/").unwrap(),
            "http://127.0.0.1:9/a"
        );
        for text in [
            "https://accounts.spotify.com.invalid/api/token",
            "http://accounts.spotify.com/api/token",
            "http://localhost/",
            "http://10.0.0.1/",
            "http://user@127.0.0.1/",
            "http://127.0.0.1/?a",
        ] {
            assert!(check(text).is_none(), "{text}");
        }
    }
    #[test]
    fn soundtrack_credits() {
        assert!(various(" Original Soundtrack "));
        assert!(!various("Some Soundtrack Band"));
    }
    #[test]
    fn title_markers() {
        for (title, kind) in [
            ("Long Live", None),
            ("Live Forever", None),
            ("Song - Live", Some("live")),
            ("Live Remixes [Live at Home]", Some("live")),
            ("Remixer", None),
            ("Song (The Remixes)", Some("remix")),
        ] {
            assert_eq!(title_kind(title), kind, "{title}");
        }
    }
}
