//! Finds the source that carries a wanted recording and transfers its stream
//! into a private attempt directory as `source.<ext>`.
//!
//! The caller owns jobs, media sessions, cooldowns, FFmpeg, tags and placement.
//! It takes part through [`Gate`] and acts on a [`Failure`]. Dropping a future
//! cancels it and ends the yt-dlp process group.
mod classify;
mod formats;
mod search;
#[cfg(all(test, unix))]
mod tests;
mod ytdlp;

use formats::{Choice, Info};
use search::Candidate;
use serde::Serialize;
use std::{
    collections::HashSet,
    fmt,
    future::Future,
    path::{Path, PathBuf},
    pin::Pin,
    str::FromStr,
    sync::{Mutex, MutexGuard, PoisonError},
    time::Duration,
};
use ytdlp::{Caller, Client, Transfer};
use ytmdl_server::{
    apperr::{AppError, Code, Scope},
    matcher::{self, Recording},
};

/// Matches tried per provider.
const MAX_CANDIDATES: usize = 5;
/// Extra lookups for search results without a runtime.
const MAX_LOOKUPS: usize = 3;
/// How far a runtime may differ for the same recording.
const SAME_RECORDING_MS: u64 = 15_000;
const SHORTEST_WAIT: Duration = Duration::from_secs(5);
const DEFAULT_WAIT: Duration = Duration::from_secs(15 * 60);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Provider {
    YtMusic,
    YouTube,
    SoundCloud,
}
/// Providers on one platform share sessions, limits and pauses.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Family {
    YouTube,
    SoundCloud,
}
impl Provider {
    pub fn name(self) -> &'static str {
        match self {
            Self::YtMusic => "ytmusic",
            Self::YouTube => "youtube",
            Self::SoundCloud => "soundcloud",
        }
    }
    pub fn family(self) -> Family {
        match self {
            Self::SoundCloud => Family::SoundCloud,
            _ => Family::YouTube,
        }
    }
}
impl Family {
    pub fn name(self) -> &'static str {
        match self {
            Self::YouTube => "youtube",
            Self::SoundCloud => "soundcloud",
        }
    }
}
impl FromStr for Provider {
    type Err = Failure;
    fn from_str(name: &str) -> Result<Self, Failure> {
        [Self::YtMusic, Self::YouTube, Self::SoundCloud]
            .into_iter()
            .find(|p| p.name().eq_ignore_ascii_case(name.trim()))
            .ok_or_else(|| Failure::new(Code::ProviderNotFound, "Unknown media provider."))
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Endpoint {
    pub provider: Provider,
    /// Zero turns pacing off.
    pub requests_per_second: f64,
    pub burst: u32,
}
/// Limits for a stream whose video is thrown away.
#[derive(Clone, Copy, Debug)]
pub struct Budget {
    pub max_bytes: u64,
    /// Starts when the session is free.
    pub timeout: Duration,
}
impl Default for Budget {
    fn default() -> Self {
        Self {
            max_bytes: 128 << 20,
            timeout: Duration::from_secs(600),
        }
    }
}
#[derive(Clone, Debug)]
pub struct Config {
    /// A path or a name found through `PATH`.
    pub ytdlp: PathBuf,
    /// Passed on only when absolute.
    pub ffmpeg: Option<PathBuf>,
    pub player_clients: String,
    /// Limit for one metadata query.
    pub query_timeout: Duration,
    /// Enabled providers in fallback order.
    pub providers: Vec<Endpoint>,
    pub default_provider: Provider,
    /// Search results per provider.
    pub search_limit: usize,
    pub duration_tolerance_ms: i64,
    /// Retries inside yt-dlp. Zero selects three.
    pub retries: u32,
    /// Allows the audio of a combined stream if an item has no other.
    pub combined: Option<Budget>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pause {
    /// The family rests after a refusal.
    Until(Duration),
    /// Sessions are configured but none can be used.
    NoSession,
}
pub type Permit = Box<dyn Send>;
pub type Work<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// The caller's view of sessions and cooldowns.
pub trait Gate: Send + Sync {
    /// Answered from memory before every search and every candidate.
    fn paused(&self, _family: Family) -> Option<Pause> {
        None
    }
    /// Awaited before every process start. The permit is held until the process
    /// has ended, after a cancellation for a moment longer than the future. `SESSION_UNAVAILABLE` defers the attempt.
    fn enter(&self, _family: Family) -> Work<'_, Result<Permit, AppError>> {
        Box::pin(async { Ok(Box::new(()) as Permit) })
    }
}
/// No sessions and no cooldowns.
impl Gate for () {}

#[derive(Clone, Copy)]
pub struct Request<'a> {
    pub target: &'a Recording,
    /// Tried first. The other providers follow.
    pub provider: Option<Provider>,
    /// Background work never replaces a paused YouTube with another platform.
    pub manual: bool,
    /// Absolute path of a Netscape cookie file, used for YouTube only. yt-dlp
    /// writes it back, so only one process may use it at a time.
    pub cookies: Option<&'a Path>,
    pub min_score: f64,
    /// For example `2M`. Empty for no limit.
    pub rate_limit: &'a str,
    pub gate: &'a dyn Gate,
    pub progress: Option<&'a (dyn Fn(Progress) + Send + Sync)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Progress {
    pub downloaded_bytes: u64,
    pub total_bytes: u64,
    pub percent: f64,
    pub speed_bytes_per_s: f64,
    pub eta_seconds: u64,
}

/// The stream that was chosen, as the provider describes it. Empty and zero
/// mean unknown.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Selected {
    pub id: String,
    pub codec: String,
    pub container: String,
    pub bitrate_kbps: f64,
    pub sample_rate: i64,
    pub channels: i64,
    pub filesize: u64,
    /// The file carries video too. The caller has to extract the audio.
    pub combined: bool,
    pub video_codec: String,
}
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Source {
    pub provider: Provider,
    pub id: String,
    /// Public page of the item, never a stream address.
    pub url: String,
    pub title: String,
    pub uploader: String,
    pub duration_ms: i64,
    pub score: f64,
    pub attempts: usize,
    pub format: Selected,
}
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Media {
    pub path: PathBuf,
    pub size_bytes: u64,
    pub source: Source,
}

/// Retry rules follow from `code`. The message carries no tool output.
#[derive(Clone, Debug)]
pub struct Failure {
    pub code: Code,
    pub message: String,
    pub retry_after: Option<Duration>,
    /// The platform that gave the answer. `None` sums up several or none.
    pub family: Option<Family>,
    /// Attach the dispatcher's `NoUsableFormat` as the cause if this is set.
    pub no_usable_format: bool,
}
impl Failure {
    fn new(code: Code, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            retry_after: None,
            family: None,
            no_usable_format: false,
        }
    }
    fn wait(message: &str, delay: Duration) -> Self {
        Self {
            retry_after: Some(delay),
            ..Self::new(Code::SessionUnavailable, message)
        }
    }
    fn of(mut self, provider: Provider) -> Self {
        self.family = Some(provider.family());
        self
    }
    /// Whether the YouTube session itself was refused. Waiting, item problems
    /// and other platforms say nothing about it.
    pub fn charges_session(&self) -> bool {
        self.family == Some(Family::YouTube)
            && self.code.stops_candidate_fanout()
            && !self.code.is_session_wait()
    }
    /// Every further candidate would meet the same failure.
    fn ends_attempt(&self) -> bool {
        self.code.scope() != Scope::Candidate
    }
}
impl From<classify::Verdict> for Failure {
    fn from(verdict: classify::Verdict) -> Self {
        Self {
            no_usable_format: verdict.no_format,
            ..Self::new(verdict.code, verdict.message)
        }
    }
}
impl From<AppError> for Failure {
    fn from(err: AppError) -> Self {
        Self {
            retry_after: err.retry_after(),
            ..Self::new(err.code, err.message)
        }
    }
}
impl From<Failure> for AppError {
    fn from(failure: Failure) -> Self {
        Self::new(failure.code, failure.message)
            .with_retry_after(failure.retry_after.unwrap_or_default())
    }
}
impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code.as_str(), self.message)
    }
}
impl std::error::Error for Failure {}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Sums up the candidates of one attempt. A specific cause is reported only if
/// all of them agree.
#[derive(Default)]
struct Failures {
    all: Vec<Failure>,
    attempted: usize,
}
impl Failures {
    fn summary(self) -> Option<Failure> {
        let last = self.all.last()?;
        let count = self.attempted;
        let same = self.all.iter().all(|f| f.code == last.code);
        let (code, message) = if self
            .all
            .iter()
            .any(|f| f.code == Code::UnsupportedMediaFormat)
        {
            (
                Code::UnsupportedMediaFormat,
                format!("Keine der {count} passenden Quellen bot ein unterstütztes Audioformat."),
            )
        } else if self.all.iter().all(|f| f.no_usable_format) {
            // The requeue filter finds both texts below.
            (
                Code::TrackNotFound,
                format!("Keine der {count} passenden Quellen bot eine nutzbare Tonspur."),
            )
        } else {
            (
                match last.code {
                    Code::MediaAgeRestricted
                    | Code::MediaPremiumRequired
                    | Code::MediaUnavailable
                        if same =>
                    {
                        last.code
                    }
                    _ => Code::TrackNotFound,
                },
                format!("Keine der {count} passenden Quellen konnte aufgelöst werden."),
            )
        };
        Some(Failure {
            no_usable_format: code == Code::TrackNotFound && last.no_usable_format,
            ..Failure::new(code, message)
        })
    }
}

/// Shared by all workers, so they share pacing and reused answers.
pub struct Transport {
    config: Config,
    client: Client,
}

impl Transport {
    pub fn new(mut config: Config) -> Result<Self, AppError> {
        let invalid = |message| Err(AppError::new(Code::InvalidRequest, message));
        if !config
            .player_clients
            .trim()
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b',' | b'+' | b'-'))
        {
            return invalid("The yt-dlp player clients contain invalid characters.");
        }
        if config.ytdlp.as_os_str().is_empty() || config.query_timeout.is_zero() {
            return invalid("The yt-dlp path and the query timeout must be set.");
        }
        // Transfers run in the attempt directory.
        if config.ytdlp.components().count() > 1 {
            config.ytdlp = std::path::absolute(&config.ytdlp).map_err(|err| {
                AppError::new(Code::InvalidRequest, "The yt-dlp path is invalid.").with_cause(err)
            })?;
        }
        config.ffmpeg = config.ffmpeg.filter(|path| path.is_absolute());
        if config.search_limit == 0 {
            config.search_limit = 10;
        }
        Ok(Self {
            client: Client::new(&config),
            config,
        })
    }

    /// Find a source and transfer it into `dir`.
    #[cfg(test)]
    pub async fn acquire(&self, request: &Request<'_>, dir: &Path) -> Result<Media, Failure> {
        let source = self.resolve(request).await?;
        self.fetch(request, &source, dir).await
    }

    /// Transfer a source into `dir`, an existing directory without `source.*`.
    /// Partial files stay there after a failure. Remove the directory then.
    pub async fn fetch(
        &self,
        request: &Request<'_>,
        source: &Source,
        dir: &Path,
    ) -> Result<Media, Failure> {
        check_cookies(request).await?;
        if !search::owns(source.provider, &source.url) {
            return Err(unsupported_source());
        }
        ytdlp::prepare(dir).await?;
        let budget = source
            .format
            .combined
            .then(|| self.config.combined.unwrap_or_default());
        if budget.is_some_and(|b| source.format.filesize > b.max_bytes) {
            return Err(Failure::new(
                Code::TransferBudgetExceeded,
                "The combined stream is larger than the transfer budget and was not downloaded.",
            )
            .of(source.provider));
        }
        let (path, size_bytes) = self
            .client
            .download(
                &caller(request, source.provider),
                Transfer {
                    url: &source.url,
                    dir,
                    selector: &source.format.selector(source.provider),
                    rate_limit: request.rate_limit,
                    ffmpeg: self.config.ffmpeg.as_deref(),
                    budget,
                    progress: request.progress,
                },
            )
            .await?;
        Ok(Media {
            path,
            size_bytes,
            source: source.clone(),
        })
    }

    /// Check the video the metadata names, without a search. `None` if it names
    /// none or the video is another recording.
    ///
    /// Accounts can differ in what they may play. With several sessions, call
    /// this for each after `MEDIA_AGE_RESTRICTED` or `MEDIA_PREMIUM_REQUIRED`,
    /// then `resolve` with one of them. That reuses the answer.
    pub async fn direct(&self, request: &Request<'_>) -> Result<Option<Source>, Failure> {
        check_cookies(request).await?;
        let provider = request.provider.unwrap_or(self.config.default_provider);
        let (Some(url), Family::YouTube) = (search::direct(request.target), provider.family())
        else {
            return Ok(None);
        };
        let enabled = |p| self.config.providers.iter().any(|e| e.provider == p);
        let provider = match provider {
            p if enabled(p) => p,
            _ if enabled(Provider::YouTube) => Provider::YouTube,
            _ => return Ok(None),
        };
        let infos = self.extract(&caller(request, provider), &url).await?;
        let Some(mut candidate) = infos.first().and_then(|i| search::candidate(provider, i)) else {
            return Ok(None);
        };
        let (want, have) = (request.target.duration_ms, candidate.recording.duration_ms);
        if candidate.recording.id != request.target.source_id.trim()
            || want > 0 && have > 0 && want.abs_diff(have) > SAME_RECORDING_MS
        {
            return Ok(None);
        }
        // The same address reuses the answer.
        candidate.url = url;
        let mut source = self.source(&caller(request, provider), &candidate).await?;
        source.score = 100.0;
        source.attempts = 1;
        Ok(Some(source))
    }

    /// Find the best source that matches the recording, without transferring it.
    pub async fn resolve(&self, request: &Request<'_>) -> Result<Source, Failure> {
        check_cookies(request).await?;
        let preferred = request.provider.unwrap_or(self.config.default_provider);
        let mut chain: Vec<Provider> = self.config.providers.iter().map(|e| e.provider).collect();
        chain.sort_by_key(|p| *p != preferred);
        if chain.is_empty() {
            return Err(Failure::new(
                Code::ProviderNotFound,
                "No media providers available.",
            ));
        }
        let gate = request.gate;
        let youtube = gate.paused(Family::YouTube);
        let prefers_youtube = preferred.family() == Family::YouTube;
        if prefers_youtube && let Some(pause) = youtube {
            may_substitute(pause, gate.paused(Family::SoundCloud), request.manual)?;
        }

        let mut failures = Failures::default();
        let mut tried = HashSet::new();
        let mut direct = None;
        if youtube.is_none() {
            match self.direct(request).await {
                Ok(Some(source)) => return Ok(source),
                Ok(None) => {}
                Err(err) if err.ends_attempt() => return Err(err),
                Err(err) => {
                    tried.insert((Family::YouTube, request.target.source_id.trim().to_owned()));
                    direct = Some(err.clone());
                    failures.all.push(err);
                }
            }
        }

        let minimum = if request.min_score > 0.0 && request.min_score <= 100.0 {
            request.min_score
        } else {
            70.0
        };
        let mut best = f64::NEG_INFINITY;
        let mut deferred: Option<Duration> = None;
        let mut defer = |wait: Duration| {
            deferred = Some(deferred.map_or(wait, |d| d.min(wait)));
        };
        'providers: for provider in chain {
            let family = provider.family();
            if family == Family::YouTube
                && let Some(pause) = youtube
            {
                if let Pause::Until(wait) = pause {
                    defer(if wait.is_zero() {
                        DEFAULT_WAIT
                    } else {
                        wait.max(SHORTEST_WAIT)
                    });
                }
                continue;
            }
            if let Some(wait) = cooling(gate, family) {
                if family == Family::YouTube {
                    return Err(youtube_paused(wait));
                }
                defer(wait);
                continue;
            }
            let caller = caller(request, provider);
            let candidates = match self.search(&caller, request.target).await {
                Ok(found) => found,
                Err(err) if err.ends_attempt() => return Err(err),
                Err(err) => {
                    failures.all.push(err);
                    continue;
                }
            };
            let rows: Vec<Recording> = candidates.iter().map(|c| c.recording.clone()).collect();
            let tolerance = self.config.duration_tolerance_ms;
            let ranked = matcher::rank(request.target, &rows, tolerance, minimum, MAX_CANDIDATES);
            if ranked.is_empty() {
                best = rows
                    .iter()
                    .map(|r| matcher::score(request.target, r, tolerance).value)
                    .fold(best, f64::max);
            }
            for (row, score) in ranked {
                let Some(candidate) = rows
                    .iter()
                    .position(|r| std::ptr::eq(r, row))
                    .and_then(|i| candidates.get(i))
                else {
                    continue;
                };
                // Both YouTube searches regularly return the same video.
                if !tried.insert((family, row.id.clone())) {
                    continue;
                }
                if let Some(wait) = cooling(gate, family) {
                    if family == Family::YouTube {
                        return Err(youtube_paused(wait));
                    }
                    defer(wait);
                    continue 'providers;
                }
                failures.attempted += 1;
                match self.source(&caller, candidate).await {
                    Ok(mut source) => {
                        source.score = score.value;
                        source.attempts = failures.attempted;
                        return Ok(source);
                    }
                    Err(err) if err.ends_attempt() => return Err(err),
                    Err(err) => failures.all.push(err),
                }
            }
        }

        // A poor substitute is no reason to give up on a paused YouTube.
        if prefers_youtube && let Some(pause) = youtube {
            return Err(match pause {
                Pause::NoSession => no_session(),
                Pause::Until(wait) => Failure::wait(
                    "No acceptable match found on independent providers; waiting for YouTube session recovery.",
                    or_default(wait),
                ),
            });
        }
        if let Some(wait) = deferred {
            return Err(Failure::wait(
                "Configured media providers are temporarily unavailable; deferred until provider recovery.",
                wait,
            ));
        }
        // Unrelated search hits must not hide why the named video failed.
        if let Some(err) = direct
            && failures.attempted == 0
        {
            return Err(err);
        }
        if let Some(err) = failures.summary() {
            return Err(err);
        }
        let label = format!(
            "{} - {}",
            search::primary_artist(&request.target.artists).unwrap_or("Unknown Artist"),
            match request.target.title.trim() {
                "" => "Unknown Title",
                title => title,
            }
        );
        Err(if best.is_finite() {
            Failure::new(
                Code::MatchFailed,
                format!(
                    "No sufficiently accurate media match found for {label:?} (best score {best:.1}, required {minimum:.1})."
                ),
            )
        } else {
            Failure::new(
                Code::TrackNotFound,
                format!("No media candidates were found for {label:?}."),
            )
        })
    }

    async fn extract(
        &self,
        caller: &Caller<'_>,
        url: &str,
    ) -> Result<std::sync::Arc<Vec<Info>>, Failure> {
        self.client
            .query(caller, &["--no-playlist".to_owned()], url)
            .await
    }

    async fn search(
        &self,
        caller: &Caller<'_>,
        track: &Recording,
    ) -> Result<Vec<Candidate>, Failure> {
        let query = search::query(track);
        if query.is_empty() {
            return Err(Failure::new(
                Code::InvalidRequest,
                "The track has neither an artist nor a title to search for.",
            ));
        }
        let limit = self.config.search_limit;
        let (arguments, target) = search::arguments(caller.provider, &query, limit);
        let found = self.client.query(caller, &arguments, &target).await?;
        let mut candidates: Vec<Candidate> = found
            .iter()
            .filter_map(|info| search::candidate(caller.provider, info))
            .take(limit)
            .collect();
        if caller.provider.family() == Family::YouTube {
            self.complete(caller, &track.title, &mut candidates).await?;
        }
        Ok(candidates)
    }

    /// Flat results can lack runtime and artist, and such a candidate is never
    /// accepted. Look up a few, those that name the title first.
    async fn complete(
        &self,
        caller: &Caller<'_>,
        title: &str,
        candidates: &mut [Candidate],
    ) -> Result<(), Failure> {
        let title = title.trim().to_lowercase();
        let mut open: Vec<&mut Candidate> = candidates
            .iter_mut()
            .filter(|c| c.recording.duration_ms == 0 && search::watchable(&c.url))
            .collect();
        open.sort_by_key(|c| {
            title.is_empty() || !c.recording.title.to_lowercase().contains(&title)
        });
        for candidate in open.into_iter().take(MAX_LOOKUPS) {
            let found = match self.extract(caller, &candidate.url).await {
                Ok(found) => found,
                // A refusal is no missing runtime. Ignoring it would end in
                // MATCH_FAILED for good.
                Err(err) if err.ends_attempt() && err.code != Code::ProviderUnavailable => {
                    return Err(err);
                }
                Err(_) => continue,
            };
            let row = &mut candidate.recording;
            let Some(info) = found.first().filter(|info| info.id == row.id) else {
                continue;
            };
            row.duration_ms = info.duration_ms;
            if row.album.is_empty() {
                row.album.clone_from(&info.album);
            }
            if row.artists.is_empty() {
                row.artists = search::artists(&info.artist);
            }
        }
        Ok(())
    }

    /// Read the formats of a candidate and choose one.
    async fn source(&self, caller: &Caller<'_>, candidate: &Candidate) -> Result<Source, Failure> {
        let provider = caller.provider;
        if !search::owns(provider, &candidate.url) {
            return Err(unsupported_source());
        }
        let found = self.extract(caller, &candidate.url).await?;
        let refuse = |code, message: String| Err(Failure::new(code, message).of(provider));
        let Some(info) = found.first() else {
            return refuse(
                Code::TrackNotFound,
                "The media item could not be resolved.".into(),
            );
        };
        let format = match formats::choose(info, provider, self.config.combined.is_some()) {
            Choice::Stream(format) => format,
            Choice::None => {
                return refuse(
                    Code::TrackNotFound,
                    "SoundCloud offers no full-length audio format for this candidate (preview-only or unavailable).".into(),
                );
            }
            Choice::Combined(examined) => {
                return refuse(
                    if examined {
                        Code::UnsupportedMediaFormat
                    } else {
                        Code::DownloadFailed
                    },
                    format!(
                        "The media item offers no audio only stream ({} formats).",
                        info.formats.len()
                    ),
                );
            }
        };
        Ok(Source {
            provider,
            id: info.id.clone(),
            url: search::page(provider, info).unwrap_or_else(|| candidate.url.clone()),
            title: info.display_title().to_owned(),
            uploader: info.uploader(provider).to_owned(),
            duration_ms: info.duration_ms,
            score: 0.0,
            attempts: 0,
            format,
        })
    }
}

fn caller<'a>(request: &Request<'a>, provider: Provider) -> Caller<'a> {
    Caller {
        provider,
        cookies: request.cookies,
        gate: request.gate,
    }
}
fn unsupported_source() -> Failure {
    Failure::new(
        Code::InvalidRequest,
        "The address is not a supported media source.",
    )
}
/// yt-dlp would go on without an account if the file were missing.
async fn check_cookies(request: &Request<'_>) -> Result<(), Failure> {
    let Some(path) = request.cookies else {
        return Ok(());
    };
    match tokio::fs::symlink_metadata(path).await {
        Ok(meta) if path.is_absolute() && meta.is_file() => Ok(()),
        _ => Err(Failure::new(
            Code::SessionNotFound,
            "The cookie file of the media session is not available.",
        )),
    }
}

fn cooling(gate: &dyn Gate, family: Family) -> Option<Duration> {
    match gate.paused(family)? {
        Pause::Until(wait) => Some(wait.max(SHORTEST_WAIT)),
        // The attempt already holds its session.
        Pause::NoSession => None,
    }
}
fn or_default(wait: Duration) -> Duration {
    if wait < SHORTEST_WAIT {
        DEFAULT_WAIT
    } else {
        wait
    }
}
fn no_session() -> Failure {
    Failure::new(
        Code::SessionNotFound,
        "No eligible media sessions available in pool.",
    )
}
fn youtube_paused(wait: Duration) -> Failure {
    Failure::wait(
        "YouTube acquisition is temporarily paused after a provider protection response.",
        wait,
    )
}
/// Whether another platform may step in for a paused YouTube.
fn may_substitute(youtube: Pause, other: Option<Pause>, manual: bool) -> Result<(), Failure> {
    let other = match other {
        None if manual => return Ok(()),
        Some(Pause::Until(wait)) if !wait.is_zero() => Some(wait),
        _ => None,
    };
    let unavailable = "Configured media providers are temporarily unavailable.";
    Err(match (youtube, other) {
        (Pause::NoSession, Some(wait)) if manual => {
            Failure::wait(unavailable, wait.max(SHORTEST_WAIT))
        }
        (Pause::NoSession, _) => no_session(),
        (Pause::Until(wait), _) if !manual => youtube_paused(or_default(wait)),
        (Pause::Until(wait), other) => Failure::wait(
            unavailable,
            or_default(match other {
                Some(other) if wait.is_zero() => other,
                Some(other) => wait.min(other),
                None => wait,
            }),
        ),
    })
}
