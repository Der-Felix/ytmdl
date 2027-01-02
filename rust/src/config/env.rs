use super::{Config, Secret};
use std::{ffi::OsString, time::Duration};

trait Setting: Sized {
    fn parse(raw: &str) -> Option<Self>;
}
impl Setting for String {
    fn parse(raw: &str) -> Option<Self> {
        Some(raw.into())
    }
}
impl Setting for Secret {
    fn parse(raw: &str) -> Option<Self> {
        Some(Self(raw.into()))
    }
}
impl Setting for i64 {
    fn parse(raw: &str) -> Option<Self> {
        raw.parse().ok()
    }
}
impl Setting for f64 {
    fn parse(raw: &str) -> Option<Self> {
        raw.parse().ok().filter(|v: &f64| v.is_finite())
    }
}
impl Setting for bool {
    fn parse(raw: &str) -> Option<Self> {
        boolean(raw)
    }
}
impl Setting for Duration {
    fn parse(raw: &str) -> Option<Self> {
        duration(raw)
    }
}

/// The spellings strconv.ParseBool accepts.
pub(crate) fn boolean(raw: &str) -> Option<bool> {
    match raw {
        "1" | "t" | "T" | "TRUE" | "true" | "True" => Some(true),
        "0" | "f" | "F" | "FALSE" | "false" | "False" => Some(false),
        _ => None,
    }
}

/// The time.ParseDuration syntax. Negative durations are rejected: no setting
/// gives them a meaning.
pub(super) fn duration(raw: &str) -> Option<Duration> {
    let (negative, mut rest) = match raw.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, raw.strip_prefix('+').unwrap_or(raw)),
    };
    if rest == "0" {
        return Some(Duration::ZERO);
    }
    if rest.is_empty() {
        return None;
    }
    let mut total = 0u128;
    while !rest.is_empty() {
        let end = rest.find(|c: char| !c.is_ascii_digit() && c != '.')?;
        let (amount, tail) = rest.split_at(end);
        let end = tail
            .find(|c: char| c.is_ascii_digit() || c == '.')
            .unwrap_or(tail.len());
        let (unit, tail) = tail.split_at(end);
        rest = tail;
        let scale: u128 = match unit {
            "ns" => 1,
            "us" | "µs" | "μs" => 1_000,
            "ms" => 1_000_000,
            "s" => 1_000_000_000,
            "m" => 60_000_000_000,
            "h" => 3_600_000_000_000,
            _ => return None,
        };
        let (whole, fraction) = amount.split_once('.').unwrap_or((amount, ""));
        if fraction.contains('.') || (whole.is_empty() && fraction.is_empty()) {
            return None;
        }
        if !whole.is_empty() {
            total += u128::from(whole.parse::<u64>().ok()?) * scale;
        }
        // Nanosecond precision needs at most 13 digits of an hour.
        let fraction = &fraction[..fraction.len().min(18)];
        if !fraction.is_empty() {
            total += u128::from(fraction.parse::<u64>().ok()?) * scale
                / 10u128.pow(fraction.len() as u32);
        }
        if total > i64::MAX as u128 {
            return None;
        }
    }
    (!negative || total == 0).then(|| Duration::from_nanos(total as u64))
}

struct Env<'a> {
    get: &'a dyn Fn(&str) -> Option<OsString>,
    errors: &'a mut Vec<String>,
}
impl Env<'_> {
    /// Empty variables count as unset.
    fn value(&mut self, key: &str) -> Option<String> {
        let Ok(value) = (self.get)(key)?.into_string() else {
            self.errors.push(format!("{key}: invalid text encoding"));
            return None;
        };
        let value = value.trim();
        (!value.is_empty()).then(|| value.to_owned())
    }
    /// The last key that is set wins.
    fn set<T: Setting>(&mut self, target: &mut T, keys: &[&str]) {
        for key in keys {
            if let Some(raw) = self.value(key) {
                match T::parse(&raw) {
                    Some(value) => *target = value,
                    None => self.errors.push(format!("{key}: invalid value")),
                }
            }
        }
    }
    /// Skip a stale legacy value, even an invalid one, when the canonical name is set.
    fn canonical<T: Setting>(&mut self, target: &mut T, key: &str, legacy: &str) {
        let key = if self.value(key).is_some() {
            key
        } else {
            legacy
        };
        self.set(target, &[key]);
    }
    fn list(&mut self, target: &mut Vec<String>, keys: &[&str]) {
        for key in keys {
            let raw = self.value(key).unwrap_or_default();
            let list: Vec<_> = raw
                .split(',')
                .map(str::trim)
                .filter(|v| !v.is_empty())
                .map(str::to_owned)
                .collect();
            if !list.is_empty() {
                *target = list;
            }
        }
    }
}

impl Config {
    /// The key order is the Go precedence. It differs between settings: some
    /// YTDM_* names deliberately still override their MUSICDL_* counterpart.
    #[rustfmt::skip]
    pub(super) fn environment(
        &mut self,
        get: &dyn Fn(&str) -> Option<OsString>,
        errors: &mut Vec<String>,
    ) {
        let mut e = Env { get, errors };

        let c = &mut self.server;
        e.canonical(&mut c.address, "MUSICDL_LISTEN_ADDR", "YTDM_SERVER_ADDRESS");
        e.set(&mut c.read_timeout, &["YTDM_SERVER_READ_TIMEOUT"]);
        e.set(&mut c.write_timeout, &["YTDM_SERVER_WRITE_TIMEOUT"]);
        e.set(&mut c.idle_timeout, &["YTDM_SERVER_IDLE_TIMEOUT"]);
        e.set(&mut c.shutdown_timeout, &["YTDM_SERVER_SHUTDOWN_TIMEOUT"]);
        e.set(&mut c.max_request_bytes, &["YTDM_SERVER_MAX_REQUEST_BYTES"]);
        e.set(&mut c.cookie_secure, &["MUSICDL_COOKIE_SECURE", "YTDM_COOKIE_SECURE"]);
        e.list(&mut c.trusted_proxies, &["YTDM_TRUSTED_PROXIES", "MUSICDL_TRUSTED_PROXIES"]);
        e.canonical(&mut c.hsts_max_age, "MUSICDL_HSTS_MAX_AGE", "YTDM_HSTS_MAX_AGE");
        e.set(&mut c.web_dir, &["MUSICDL_WEB_DIR"]);

        let c = &mut self.database;
        e.set(&mut c.url, &["MUSICDL_DATABASE_URL"]);
        e.set(&mut c.max_conns, &["MUSICDL_DB_MAX_CONNS"]);
        e.set(&mut c.min_conns, &["MUSICDL_DB_MIN_CONNS"]);
        e.set(&mut c.max_conn_lifetime, &["MUSICDL_DB_MAX_CONN_LIFETIME"]);
        e.set(&mut c.max_conn_idle_time, &["MUSICDL_DB_MAX_CONN_IDLE_TIME"]);
        e.set(&mut c.connect_timeout, &["MUSICDL_DB_CONNECT_TIMEOUT"]);
        e.set(&mut c.startup_timeout, &["MUSICDL_DB_STARTUP_TIMEOUT"]);
        e.set(&mut c.startup_backoff, &["MUSICDL_DB_STARTUP_BACKOFF"]);
        for key in ["MUSICDL_DATABASE", "YTDM_DATABASE_PATH"] {
            if e.value(key).is_some() {
                e.errors.push(format!(
                    "{key} is no longer supported; set MUSICDL_DATABASE_URL to a PostgreSQL URL"
                ));
            }
        }

        let c = &mut self.library;
        e.canonical(&mut c.path, "MUSICDL_LIBRARY", "YTDM_LIBRARY_PATH");
        e.set(&mut c.storage_guard_id, &["YTDM_STORAGE_GUARD_ID", "MUSICDL_STORAGE_GUARD_ID"]);
        e.set(&mut c.min_free_bytes, &["YTDM_LIBRARY_MIN_FREE_BYTES", "MUSICDL_LIBRARY_MIN_FREE_BYTES"]);
        e.set(&mut c.cover_cache_dir, &["MUSICDL_COVER_CACHE_DIR"]);
        e.set(&mut c.write_cover_file, &["MUSICDL_LIBRARY_WRITE_COVER_FILE", "YTDM_LIBRARY_WRITE_COVER_FILE"]);
        e.set(&mut c.embed_cover, &["MUSICDL_LIBRARY_EMBED_COVER", "YTDM_LIBRARY_EMBED_COVER"]);
        e.set(&mut c.lyrics_enabled, &["MUSICDL_LIBRARY_LYRICS_ENABLED", "YTDM_LIBRARY_LYRICS_ENABLED"]);
        e.set(&mut c.lyrics_write_sidecar, &["MUSICDL_LIBRARY_LYRICS_WRITE_SIDECAR", "YTDM_LIBRARY_LYRICS_WRITE_SIDECAR"]);
        e.set(&mut c.auto_rename, &["MUSICDL_LIBRARY_AUTO_RENAME"]);
        e.set(&mut c.identity_migration, &["MUSICDL_LIBRARY_IDENTITY_MIGRATION"]);

        let c = &mut self.tools;
        e.canonical(&mut c.ytdlp_path, "MUSICDL_YTDLP", "YTDM_YTDLP_PATH");
        e.canonical(&mut c.ffmpeg_path, "MUSICDL_FFMPEG", "YTDM_FFMPEG_PATH");
        e.canonical(&mut c.ffprobe_path, "MUSICDL_FFPROBE", "YTDM_FFPROBE_PATH");
        e.set(&mut c.cookie_file, &["YTDM_COOKIEFILE", "MUSICDL_COOKIE_FILE"]);
        e.set(&mut c.player_clients, &["MUSICDL_YTDLP_PLAYER_CLIENTS", "YTDM_YTDLP_PLAYER_CLIENTS"]);
        e.set(&mut c.timeout, &["YTDM_TOOL_TIMEOUT"]);

        let c = &mut self.downloads;
        e.canonical(&mut c.concurrent, "MUSICDL_CONCURRENT_DOWNLOADS", "YTDM_MAX_CONCURRENT_DOWNLOADS");
        e.set(&mut c.track_timeout, &["YTDM_TRACK_TIMEOUT"]);
        e.set(&mut c.max_retries, &["YTDM_MAX_RETRIES"]);
        e.set(&mut c.max_attempts, &["YTDM_MAX_ATTEMPTS", "MUSICDL_MAX_ATTEMPTS"]);
        e.set(&mut c.retry_backoff, &["YTDM_RETRY_BACKOFF"]);
        e.set(&mut c.allow_transcode, &["YTDM_ALLOW_TRANSCODE"]);
        e.set(&mut c.combined_audio_fallback, &["YTDM_COMBINED_AUDIO_FALLBACK"]);
        e.set(&mut c.combined_fallback_max_bytes, &["YTDM_COMBINED_FALLBACK_MAX_BYTES"]);
        e.set(&mut c.combined_fallback_timeout, &["YTDM_COMBINED_FALLBACK_TIMEOUT"]);
        e.set(&mut c.temp_dir, &["YTDM_TEMP_DIR"]);
        e.set(&mut c.staging_dir, &["YTDM_STAGING_DIR", "MUSICDL_STAGING_DIR"]);
        e.set(&mut c.staging_min_free_bytes, &["YTDM_STAGING_MIN_FREE_BYTES", "MUSICDL_STAGING_MIN_FREE_BYTES"]);
        e.set(&mut c.staging_max_bytes, &["YTDM_STAGING_MAX_BYTES", "MUSICDL_STAGING_MAX_BYTES"]);
        e.set(&mut c.allow_offline_staging, &["YTDM_ALLOW_OFFLINE_STAGING", "MUSICDL_ALLOW_OFFLINE_STAGING"]);
        e.set(&mut c.skip_existing, &["YTDM_SKIP_EXISTING"]);
        e.set(&mut c.max_waiting_jobs_per_user, &["MUSICDL_MAX_WAITING_JOBS_PER_USER"]);

        let c = &mut self.matching;
        e.set(&mut c.min_score, &["YTDM_MATCH_MIN_SCORE"]);
        e.set(&mut c.candidate_limit, &["YTDM_MATCH_CANDIDATE_LIMIT"]);
        e.set(&mut c.duration_tolerance_ms, &["YTDM_MATCH_DURATION_TOLERANCE_MS"]);

        let c = &mut self.providers;
        e.set(&mut c.default_metadata, &["YTDM_DEFAULT_METADATA_PROVIDER"]);
        e.set(&mut c.default_media, &["YTDM_DEFAULT_MEDIA_PROVIDER"]);
        e.set(&mut c.http_timeout, &["YTDM_PROVIDER_HTTP_TIMEOUT"]);
        e.set(&mut c.deezer.enabled, &["YTDM_DEEZER_ENABLED"]);
        e.set(&mut c.deezer.api_base_url, &["YTDM_DEEZER_API_BASE_URL"]);
        e.set(&mut c.deezer.requests_per_second, &["MUSICDL_DEEZER_REQUESTS_PER_SECOND"]);
        e.set(&mut c.deezer.burst, &["MUSICDL_DEEZER_BURST"]);
        e.set(&mut c.deezer.max_retries, &["MUSICDL_DEEZER_MAX_RETRIES"]);
        e.set(&mut c.deezer.retry_backoff, &["MUSICDL_DEEZER_RETRY_BACKOFF"]);
        e.set(&mut c.deezer.max_retry_backoff, &["MUSICDL_DEEZER_MAX_RETRY_BACKOFF"]);
        e.set(&mut c.spotify.enabled, &["YTDM_SPOTIFY_ENABLED"]);
        e.set(&mut c.spotify.market, &["YTDM_SPOTIFY_MARKET"]);
        e.set(&mut c.spotify.api_base_url, &["YTDM_SPOTIFY_API_BASE_URL"]);
        e.set(&mut c.spotify.auth_url, &["YTDM_SPOTIFY_AUTH_URL"]);
        e.set(&mut c.spotify.client_id, &["YTDM_SPOTIFY_CLIENT_ID"]);
        e.set(&mut c.spotify.client_secret, &["YTDM_SPOTIFY_CLIENT_SECRET"]);
        e.set(&mut c.ytmusic.enabled, &["YTDM_YTMUSIC_ENABLED"]);
        e.set(&mut c.ytmusic.base_url, &["YTDM_YTMUSIC_BASE_URL"]);
        e.set(&mut c.ytmusic.requests_per_second, &["MUSICDL_YTMUSIC_REQUESTS_PER_SECOND", "YTDM_YTMUSIC_REQUESTS_PER_SECOND"]);
        e.set(&mut c.ytmusic.burst, &["MUSICDL_YTMUSIC_BURST", "YTDM_YTMUSIC_BURST"]);
        e.set(&mut c.youtube.enabled, &["YTDM_YOUTUBE_ENABLED"]);
        e.set(&mut c.youtube.requests_per_second, &["MUSICDL_YOUTUBE_REQUESTS_PER_SECOND", "YTDM_YOUTUBE_REQUESTS_PER_SECOND"]);
        e.set(&mut c.youtube.burst, &["MUSICDL_YOUTUBE_BURST", "YTDM_YOUTUBE_BURST"]);
        e.set(&mut c.soundcloud.enabled, &["YTDM_SOUNDCLOUD_ENABLED", "MUSICDL_SOUNDCLOUD_ENABLED"]);
        e.set(&mut c.soundcloud.requests_per_second, &["MUSICDL_SOUNDCLOUD_REQUESTS_PER_SECOND", "YTDM_SOUNDCLOUD_REQUESTS_PER_SECOND"]);
        e.set(&mut c.soundcloud.burst, &["MUSICDL_SOUNDCLOUD_BURST", "YTDM_SOUNDCLOUD_BURST"]);
        e.set(&mut c.genius.enabled, &["MUSICDL_GENIUS_ENABLED", "YTDM_GENIUS_ENABLED"]);
        e.set(&mut c.genius.access_token, &["GENIUS_ACCESS_TOKEN", "MUSICDL_GENIUS_ACCESS_TOKEN", "YTDM_GENIUS_ACCESS_TOKEN"]);

        let c = &mut self.subscriptions;
        e.set(&mut c.enabled, &["MUSICDL_SUBSCRIPTIONS_ENABLED"]);
        e.set(&mut c.sync_interval, &["MUSICDL_SUBSCRIPTION_SYNC_INTERVAL"]);
        e.set(&mut c.check_interval, &["MUSICDL_SUBSCRIPTION_CHECK_INTERVAL"]);
        e.set(&mut c.retry_interval, &["MUSICDL_SUBSCRIPTION_RETRY_INTERVAL"]);
        e.set(&mut c.sync_timeout, &["MUSICDL_SUBSCRIPTION_SYNC_TIMEOUT"]);
        e.set(&mut c.batch_size, &["MUSICDL_SUBSCRIPTION_BATCH_SIZE"]);

        let c = &mut self.media_sessions;
        e.set(&mut c.cookie_dir, &["YTDM_COOKIE_DIR", "MUSICDL_COOKIE_DIR"]);
        e.set(&mut c.max_leases_per_session, &["YTDM_SESSION_MAX_LEASES", "MUSICDL_SESSION_MAX_LEASES"]);
        e.set(&mut c.session_requests_per_second, &["YTDM_SESSION_REQUESTS_PER_SECOND", "MUSICDL_SESSION_REQUESTS_PER_SECOND"]);
        e.set(&mut c.session_burst, &["YTDM_SESSION_BURST", "MUSICDL_SESSION_BURST"]);
        e.set(&mut c.global_requests_per_second, &["YTDM_GLOBAL_REQUESTS_PER_SECOND", "MUSICDL_GLOBAL_REQUESTS_PER_SECOND"]);
        e.set(&mut c.global_burst, &["YTDM_GLOBAL_BURST", "MUSICDL_GLOBAL_BURST"]);

        e.set(&mut self.logging.level, &["YTDM_LOG_LEVEL"]);
        e.set(&mut self.logging.format, &["YTDM_LOG_FORMAT"]);

        let c = &mut self.update;
        e.set(&mut c.enabled, &["MUSICDL_UPDATE_CHECKS_ENABLED"]);
        e.set(&mut c.repository, &["MUSICDL_UPDATE_REPOSITORY"]);
        e.set(&mut c.check_interval, &["MUSICDL_UPDATE_CHECK_INTERVAL"]);
    }
}
