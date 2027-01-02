mod genius;
mod html;

use super::{
    Auth, Result, internal,
    library::search::fold,
    lyrics_index::plain,
    providers, storage, stream,
    trash::{child, restore::same},
};
use crate::config::boolean;
use axum::response::Response;
use cap_std::fs::{Dir, OpenOptions};
use reqwest::{Client, StatusCode, redirect::Policy};
use serde::Deserialize;
use sqlx::PgPool;
use std::{io::Write, net::IpAddr, path::Path, sync::Arc, time::Duration};
use tokio::{sync::Mutex, time::Instant};
use url::Url;
use ytmdl_server::{
    apperr::{AppError, Code},
    response::RequestId,
};

pub(super) fn key(path: &str) -> Option<&str> {
    stream::lyrics_key(path.strip_suffix("/refresh")?)
}
fn unavailable() -> AppError {
    AppError::new(
        Code::ProviderUnavailable,
        "Liedtextanbieter nicht verfügbar.",
    )
}
fn conflict() -> AppError {
    AppError::new(Code::Conflict, "Audio- oder Textdatei hat sich geändert.")
}
/// What the providers are asked about.
pub(super) struct Lookup<'a> {
    pub title: &'a str,
    pub artists: &'a [String],
    pub album_artist: &'a str,
    pub album: &'a str,
    pub ms: i32,
    /// The YouTube video the audio came from, or empty.
    pub media_id: &'a str,
}
const PAUSE: Duration = Duration::from_secs(300);
struct Breaker {
    next: Instant,
    failures: u32,
}
impl Breaker {
    fn new() -> Self {
        Self {
            next: Instant::now(),
            failures: 0,
        }
    }
    fn wait(&self) -> Duration {
        self.next.saturating_duration_since(Instant::now())
    }
    /// A refusal pauses the provider at once, other failures after the third in a row.
    fn fail(&mut self, refused: Option<Duration>) -> AppError {
        self.failures += 1;
        if let Some(pause) = refused.or((self.failures >= 3).then_some(PAUSE)) {
            self.next = self.next.max(Instant::now() + pause);
            self.failures = 0;
        }
        unavailable()
    }
}
fn loopback(url: &Url) -> bool {
    url.scheme() == "http"
        && url
            .host_str()
            .and_then(|host| host.parse::<IpAddr>().ok())
            .is_some_and(|ip| ip.is_loopback())
}
/// Whether the address in this variable is a local mock.
fn mocked(name: &str) -> bool {
    std::env::var(name)
        .ok()
        .and_then(|v| Url::parse(v.trim()).ok())
        .is_some_and(|url| loopback(&url))
}
/// None when the body breaks off or is larger than any real answer.
async fn read(mut response: reqwest::Response) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.ok()? {
        if bytes.len() + chunk.len() > 4 << 20 {
            return None;
        }
        bytes.extend_from_slice(&chunk);
    }
    Some(bytes)
}
pub(crate) struct Provider {
    client: Client,
    /// None while other providers are mocked and this one is not.
    url: Option<Url>,
    /// Same rule. The mock of LRCLIB also answers for Genius.
    genius: Option<genius::Genius>,
    /// None when the catalogue provider must not be reached. Its own pacer stays in charge.
    ytmusic: Option<Mutex<Breaker>>,
    next: Mutex<Instant>,
    backfill: Mutex<Option<Progress>>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Reply {
    #[serde(default)]
    instrumental: bool,
    plain_lyrics: Option<String>,
    synced_lyrics: Option<String>,
}
pub(super) enum Outcome {
    Missing,
    Instrumental,
    Text(String, bool),
}
impl Reply {
    fn outcome(self) -> Outcome {
        if self.instrumental {
            return Outcome::Instrumental;
        }
        for (value, timed) in [(self.synced_lyrics, true), (self.plain_lyrics, false)] {
            if let Some(s) = value
                && !s.trim().is_empty()
            {
                return Outcome::Text(s.trim().to_owned(), timed);
            }
        }
        Outcome::Missing
    }
}
impl Provider {
    pub(super) fn load() -> Result<Option<Arc<Self>>> {
        let Ok(value) = std::env::var("YTMDL_RUST_LRCLIB") else {
            return Ok(None);
        };
        let mut url = Url::parse(&value).map_err(|_| unavailable())?;
        let local = loopback(&url);
        if (!local && url.as_str() != "https://lrclib.net/")
            || !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
            || url.path() != "/"
        {
            return Err(unavailable());
        }
        let fixture = local.then(|| url.clone());
        url.set_path("/api/get");
        let ytmusic = mocked("YTDM_YTMUSIC_BASE_URL");
        let mock = local
            || ytmusic
            || [
                "YTMDL_RUST_DEEZER",
                "YTDM_SPOTIFY_API_BASE_URL",
                "YTDM_SPOTIFY_AUTH_URL",
                "YTMDL_RUST_UPDATES",
            ]
            .into_iter()
            .any(mocked);
        // A provider that is switched off is not asked anyway, so it cannot fail either.
        let off = std::env::var("YTDM_YTMUSIC_ENABLED")
            .ok()
            .and_then(|v| boolean(v.trim()))
            == Some(false);
        // The configuration reads the same names, the last one set wins.
        let token = [
            "GENIUS_ACCESS_TOKEN",
            "MUSICDL_GENIUS_ACCESS_TOKEN",
            "YTDM_GENIUS_ACCESS_TOKEN",
        ]
        .into_iter()
        .filter_map(|name| std::env::var(name).ok())
        .map(|v| v.trim().to_owned())
        .rfind(|v| !v.is_empty());
        let client = Client::builder()
            .no_proxy()
            .redirect(Policy::none())
            .user_agent("ytmdl/2 (https://github.com/Der-Felix/ytmdl)")
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(15))
            .build()
            .map_err(|_| unavailable())?;
        Ok(Some(Arc::new(Self {
            client,
            url: (local || !mock).then_some(url),
            genius: (local || !mock).then(|| genius::Genius::new(token, fixture)),
            ytmusic: (ytmusic || off || !mock).then(|| Mutex::new(Breaker::new())),
            next: Mutex::new(Instant::now()),
            backfill: Default::default(),
        })))
    }
    /// Asks LRCLIB, YouTube Music and, when enabled, Genius in this order and names
    /// the provider of the first answer. Missing means that all of them had none.
    pub(super) async fn resolve(
        &self,
        track: &Lookup<'_>,
        genius: bool,
    ) -> Result<(&'static str, Outcome)> {
        let mut failed = false;
        match self.lrclib(track).await {
            Ok(Outcome::Missing) => {}
            Ok(found) => return Ok(("lrclib", found)),
            Err(e) if e.code == Code::ProviderRateLimited => return Err(e),
            Err(_) => failed = true,
        }
        match self.ytmusic(track.media_id.trim()).await {
            Ok(Some(text)) => return Ok(("ytmusic", Outcome::Text(text, false))),
            Ok(None) => {}
            Err(_) => failed = true,
        }
        if genius {
            let result = match &self.genius {
                Some(p) => p.lyrics(&self.client, track).await,
                None => Err(unavailable()),
            };
            match result {
                Ok(Some(text)) => return Ok(("genius", Outcome::Text(text, false))),
                Ok(None) => {}
                Err(_) => failed = true,
            }
        }
        if failed {
            return Err(unavailable());
        }
        Ok(("", Outcome::Missing))
    }
    /// Asks only about the video the audio came from. A search could find another take.
    async fn ytmusic(&self, id: &str) -> Result<Option<String>> {
        if id.is_empty() {
            return Ok(None);
        }
        let breaker = self.ytmusic.as_ref().ok_or_else(unavailable)?;
        if !breaker.lock().await.wait().is_zero() {
            return Err(unavailable());
        }
        let result = providers::worker::lyrics(id).await;
        let mut breaker = breaker.lock().await;
        match result {
            Ok(text) => {
                breaker.failures = 0;
                Ok(text)
            }
            Err(e) => Err(breaker.fail((e.code == Code::ProviderRateLimited).then(|| {
                e.retry_after()
                    .filter(|wait| !wait.is_zero())
                    .unwrap_or(PAUSE)
                    .min(Duration::from_secs(3600))
            }))),
        }
    }
    async fn lrclib(&self, track: &Lookup<'_>) -> Result<Outcome> {
        let (title, album, ms) = (track.title, track.album, track.ms);
        let artist = track
            .artists
            .iter()
            .map(|a| a.trim())
            .find(|a| !a.is_empty())
            .unwrap_or_default();
        let base = self.url.as_ref().ok_or_else(unavailable)?;
        if title.is_empty() || artist.is_empty() || artist == "Unknown Artist" {
            return Ok(Outcome::Missing);
        }
        let secs = (i64::from(ms) + 500) / 1000;
        for album in (!album.is_empty())
            .then_some(album)
            .into_iter()
            .chain(std::iter::once(""))
        {
            let mut url = base.clone();
            {
                let mut q = url.query_pairs_mut();
                q.append_pair("track_name", title)
                    .append_pair("artist_name", artist);
                if !album.is_empty() {
                    q.append_pair("album_name", album);
                }
                if (1..=3600).contains(&secs) {
                    q.append_pair("duration", &secs.to_string());
                }
            }
            {
                let mut next = self.next.lock().await;
                let wait = next.saturating_duration_since(Instant::now());
                if wait > Duration::from_secs(1) {
                    return Err(AppError::new(
                        Code::ProviderRateLimited,
                        "Liedtextanbieter begrenzt Anfragen.",
                    )
                    .with_retry_after(wait));
                }
                tokio::time::sleep_until(*next).await;
                *next = Instant::now() + Duration::from_millis(400);
            }
            let response = self
                .client
                .get(url)
                .header("Accept", "application/json")
                .send()
                .await
                .map_err(|_| unavailable())?;
            match response.status() {
                StatusCode::NOT_FOUND => continue,
                StatusCode::TOO_MANY_REQUESTS => {
                    let secs = response
                        .headers()
                        .get("retry-after")
                        .and_then(|v| v.to_str().ok()?.parse::<u64>().ok())
                        .unwrap_or(60)
                        .clamp(1, 3600);
                    let delay = Duration::from_secs(secs);
                    *self.next.lock().await = Instant::now() + delay;
                    return Err(AppError::new(
                        Code::ProviderRateLimited,
                        "Liedtextanbieter begrenzt Anfragen.",
                    )
                    .with_retry_after(delay));
                }
                StatusCode::OK => (),
                _ => return Err(unavailable()),
            }
            let bytes = read(response).await.ok_or_else(unavailable)?;
            let reply = serde_json::from_slice::<Reply>(&bytes)
                .map_err(|_| unavailable())?
                .outcome();
            if !matches!(reply, Outcome::Missing) {
                return Ok(reply);
            }
        }
        Ok(Outcome::Missing)
    }
}
struct Saved {
    dir: Dir,
    tmp: String,
    target: String,
    committed: bool,
}
impl Drop for Saved {
    fn drop(&mut self) {
        if !self.committed && same(&self.dir, &self.tmp, &self.dir, &self.target) {
            let _ = self.dir.remove_file(&self.target);
        }
        let _ = self.dir.remove_file(&self.tmp);
    }
}
fn save(root: &Dir, audio: &str, outcome: &Outcome) -> Result<Option<Saved>> {
    let mut parts = audio.split('/');
    let file = parts.next_back().ok_or_else(conflict)?;
    let mut dir = root.try_clone().map_err(|_| internal())?;
    for part in parts {
        if matches!(part, "" | "." | "..") || part.starts_with(".ytmdl-") {
            return Err(conflict());
        }
        dir = child(&dir, part)?.ok_or_else(conflict)?;
    }
    if !dir.symlink_metadata(file).is_ok_and(|m| m.is_file()) {
        return Err(conflict());
    }
    for ext in ["txt", "lrc"] {
        if !dir
            .symlink_metadata(Path::new(file).with_extension(ext))
            .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
        {
            return Err(conflict());
        }
    }
    let Outcome::Text(body, timed) = outcome else {
        return Ok(None);
    };
    let target = Path::new(file)
        .with_extension(if *timed { "lrc" } else { "txt" })
        .to_str()
        .ok_or_else(internal)?
        .to_owned();
    let tmp = format!(".ytmdl-{}.lyrics", uuid::Uuid::new_v4());
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    let mut output = dir.open_with(&tmp, &options).map_err(|_| internal())?;
    let saved = Saved {
        dir,
        tmp,
        target,
        committed: false,
    };
    output.write_all(body.as_bytes()).map_err(|_| internal())?;
    output.sync_all().map_err(|_| internal())?;
    saved
        .dir
        .hard_link(&saved.tmp, &saved.dir, &saved.target)
        .map_err(|_| conflict())?;
    Ok(Some(saved))
}
async fn refresh(
    db: PgPool,
    root: Arc<Dir>,
    provider: Arc<Provider>,
    key: String,
    genius: Option<bool>,
) -> Result<&'static str> {
    let (title, artists, album_artist, album, ms, media, updated) = sqlx::query_as::<_, (String, Vec<String>, String, String, i32, String, chrono::DateTime<chrono::Utc>)>(
        "SELECT title,ARRAY(SELECT jsonb_array_elements_text(artists_json)),album_artist,album,duration_ms,
            coalesce((SELECT source_id FROM track_sources WHERE track_id=t.id AND kind='media'
                AND provider IN ('youtube','ytmusic') ORDER BY provider LIMIT 1),''),updated_at
         FROM tracks t WHERE id=$1",
    )
    .bind(&key)
    .fetch_optional(&db)
    .await?
    .ok_or_else(|| AppError::new(Code::TrackNotFound, "Track nicht gefunden."))?;
    if let Some((_, _, timed)) = stream::read_lyrics(&db, &root, &key).await? {
        return Ok(if timed {
            "available_synced"
        } else {
            "available_plain"
        });
    }
    let (_, _, _, _, audio) = stream::open(&db, root.clone(), true, &key, false).await?;
    storage::check(root.clone()).await?;
    let track = Lookup {
        title: title.trim(),
        artists: &artists,
        album_artist: album_artist.trim(),
        album: album.trim(),
        ms,
        media_id: &media,
    };
    let lookup = async {
        let Some(default) = genius else {
            // Next to Go only LRCLIB takes part.
            return Ok(("lrclib", provider.lrclib(&track).await?));
        };
        // Read per track, so switching Genius off also applies to a running backfill.
        let stored = sqlx::query_scalar::<_, String>(
            "SELECT value FROM settings WHERE key='library.lyrics_genius_enabled'",
        )
        .fetch_optional(&db)
        .await?;
        let genius = stored.and_then(|v| boolean(v.trim())).unwrap_or(default);
        provider.resolve(&track, genius).await
    };
    let (name, outcome) = tokio::time::timeout(Duration::from_secs(15), lookup)
        .await
        .map_err(|_| unavailable())??;
    let (state, name) = match &outcome {
        Outcome::Missing => ("not_found", ""),
        Outcome::Instrumental => ("instrumental", name),
        Outcome::Text(_, true) => ("available_synced", name),
        Outcome::Text(_, false) => ("available_plain", name),
    };
    storage::check(root.clone()).await?;
    let mut tx = db.begin().await?;
    let changed=sqlx::query("UPDATE tracks SET lyrics_state=$2,lyrics_provider=$3,lyrics_checked_at=now(),updated_at=now() WHERE id=$1 AND updated_at=$4")
 .bind(&key).bind(state).bind(name).bind(updated).execute(&mut *tx).await?;
    if changed.rows_affected() != 1
        || sqlx::query("SELECT id FROM files WHERE track_id=$1 AND path=$2 FOR UPDATE")
            .bind(&key)
            .bind(&audio)
            .fetch_optional(&mut *tx)
            .await?
            .is_none()
    {
        return Err(conflict());
    }
    if let Outcome::Text(body, timed) = &outcome {
        let text = plain(body, *timed);
        sqlx::query("INSERT INTO track_lyrics_search(track_id,body,document,source_checked_at,indexed_at) VALUES($1,$2,to_tsvector('simple',$3),now(),now()) ON CONFLICT(track_id) DO UPDATE SET body=EXCLUDED.body,document=EXCLUDED.document,source_checked_at=now(),indexed_at=now()").bind(&key).bind(&text).bind(fold(&text).0).execute(&mut *tx).await?;
    } else {
        sqlx::query("DELETE FROM track_lyrics_search WHERE track_id=$1")
            .bind(&key)
            .execute(&mut *tx)
            .await?;
    }
    let mut staged = tokio::task::spawn_blocking(move || save(&root, &audio, &outcome))
        .await
        .map_err(|_| internal())??;
    tx.commit().await?;
    if let Some(saved) = &mut staged {
        saved.committed = true;
    }
    Ok(state)
}
/// Whether Genius is enabled, or None when Go owns the settings.
async fn standalone(auth: &Auth) -> Result<Option<bool>> {
    let Some(native) = &auth.native_settings else {
        return Ok(None);
    };
    let settings = native.current(&mut *auth.db.acquire().await?).await?;
    Ok(Some(settings.lyrics_genius_enabled))
}
pub(super) async fn handle(auth: &Auth, path: &str, id: &RequestId) -> Result<Response> {
    let key = key(path).ok_or_else(internal)?;
    let root = auth.library_root.as_ref().ok_or_else(internal)?;
    tokio::spawn(refresh(
        auth.db.clone(),
        root.clone(),
        auth.lrclib.clone().ok_or_else(internal)?,
        key.into(),
        standalone(auth).await?,
    ))
    .await
    .map_err(|_| internal())??;
    stream::lyrics(&auth.db, root, key, id).await
}

#[derive(Clone, serde::Serialize, Default)]
struct Progress {
    status: &'static str,
    started_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    finished_at: Option<String>,
    candidates: usize,
    processed: usize,
    written: usize,
    synced: usize,
    plain: usize,
    instrumental: usize,
    missing: usize,
    remaining: i32,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    warnings: Vec<String>,
}
pub(super) async fn backfill(auth: &Auth, start: bool, id: &RequestId) -> Result<Response> {
    let provider = auth.lrclib.clone().ok_or_else(internal)?;
    let mut latest = provider.backfill.lock().await;
    if !start {
        return Ok(match latest.as_ref() {
            Some(data) => id.ok(data),
            None => id.ok(serde_json::json!({"status":"idle"})),
        });
    }
    if latest.as_ref().is_some_and(|p| p.status == "running") {
        return Err(AppError::new(
            Code::AlreadyExists,
            "A lyrics backfill is already running.",
        ));
    }
    let root = auth.library_root.clone().ok_or_else(internal)?;
    storage::check(root.clone()).await?;
    let genius = standalone(auth).await?;
    let db = auth.db.clone();
    let candidates=sqlx::query_as::<_,(String,String)>("SELECT id,title FROM tracks WHERE lyrics_state<>'available_synced' AND (lyrics_checked_at IS NULL OR lyrics_checked_at<now()-interval '336 hours') ORDER BY lyrics_checked_at NULLS FIRST,created_at,id LIMIT 500").fetch_all(&db).await?;
    let progress = Progress {
        status: "running",
        started_at: super::store::timestamp(chrono::Utc::now()),
        candidates: candidates.len(),
        ..Default::default()
    };
    *latest = Some(progress.clone());
    let latest_snapshot = progress.clone();
    drop(latest);
    let stop = auth.events.stopped();
    tokio::spawn(async move {
        let mut state = progress;
        for (key, title) in candidates {
            if *stop.borrow() {
                state.status = "failed";
                state.warnings.push("The backfill was cancelled.".into());
                break;
            }
            let outcome = refresh(db.clone(), root.clone(), provider.clone(), key, genius).await;
            state.processed += 1;
            match outcome {
                Ok("available_synced") => {
                    state.written += 1;
                    state.synced += 1
                }
                Ok("available_plain") => {
                    state.written += 1;
                    state.plain += 1
                }
                Ok("instrumental") => state.instrumental += 1,
                Ok(_) => state.missing += 1,
                Err(e) if e.code == Code::ProviderRateLimited || e.code.is_storage_wait() => {
                    state.status = "failed";
                    state.warnings.push(e.message);
                    break;
                }
                Err(e) => state.warnings.push(format!("{title}: {}", e.message)),
            }
            *provider.backfill.lock().await = Some(state.clone());
        }
        if state.status == "failed" {
            state.remaining = (state.candidates - state.processed) as i32;
        } else {
            state.status = "completed";
            if state.candidates == 500 {
                state.remaining = -1;
            }
        }
        state.finished_at = Some(super::store::timestamp(chrono::Utc::now()));
        *provider.backfill.lock().await = Some(state);
    });
    Ok(id.data(StatusCode::ACCEPTED, latest_snapshot))
}

#[cfg(test)]
mod tests;
