//! Server configuration for running without the Go backend: defaults, then an
//! optional YAML file, then environment variables. Names and precedence follow
//! backend/internal/config. Errors name the setting but never its value.

// Sections are consumed as their subsystems move to Rust.
#![allow(dead_code)]

mod env;
#[cfg(test)]
mod tests;
mod validate;

use serde_yaml_ng::{Number, Value};
use std::{path::Path, time::Duration};

pub(crate) use env::boolean;

/// A credential that is only accepted from the environment.
#[derive(Clone, Default)]
#[cfg_attr(test, derive(serde::Serialize))]
pub(crate) struct Secret(pub String);

trait Node {
    fn yaml(&mut self, value: &Value, path: &str, errors: &mut Vec<String>);
}

macro_rules! sections {
    ($($name:ident { $($field:ident: $kind:ty = $default:expr),* $(,)? })*) => {$(
        #[derive(Clone)]
        #[cfg_attr(test, derive(serde::Serialize))]
        pub(crate) struct $name { $(pub $field: $kind),* }
        impl Default for $name {
            fn default() -> Self { Self { $($field: $default),* } }
        }
        impl Node for $name {
            fn yaml(&mut self, value: &Value, path: &str, errors: &mut Vec<String>) {
                match value {
                    Value::Null => {}
                    Value::Mapping(map) => {$(
                        if let Some(value) = map.get(stringify!($field)) {
                            let path = format!("{path}.{}", stringify!($field));
                            self.$field.yaml(value, path.trim_start_matches('.'), errors);
                        }
                    )*}
                    _ => errors.push(format!("{path}: expected a mapping")),
                }
            }
        }
    )*};
}

const SECOND: Duration = Duration::from_secs(1);
const MINUTE: Duration = Duration::from_secs(60);
const HOUR: Duration = Duration::from_secs(3600);

sections! {
    Config {
        server: Server = Default::default(),
        database: Database = Default::default(),
        library: Library = Default::default(),
        tools: Tools = Default::default(),
        downloads: Downloads = Default::default(),
        matching: Matching = Default::default(),
        providers: Providers = Default::default(),
        subscriptions: Subscriptions = Default::default(),
        media_sessions: MediaSessions = Default::default(),
        logging: Logging = Default::default(),
        update: Update = Default::default(),
    }
    Server {
        address: String = "0.0.0.0:8080".into(),
        read_timeout: Duration = 30 * SECOND,
        write_timeout: Duration = Duration::ZERO,
        idle_timeout: Duration = 120 * SECOND,
        shutdown_timeout: Duration = 30 * SECOND,
        max_request_bytes: i64 = 1 << 20,
        cookie_secure: bool = false,
        trusted_proxies: Vec<String> = vec!["127.0.0.1/32".into(), "::1/128".into()],
        hsts_max_age: i64 = 0,
        web_dir: String = String::new(),
    }
    Database {
        url: String = String::new(),
        max_conns: i64 = 24,
        min_conns: i64 = 2,
        max_conn_lifetime: Duration = 30 * MINUTE,
        max_conn_idle_time: Duration = 5 * MINUTE,
        connect_timeout: Duration = 10 * SECOND,
        startup_timeout: Duration = 90 * SECOND,
        startup_backoff: Duration = SECOND,
    }
    Library {
        path: String = "./var/music".into(),
        storage_guard_id: String = String::new(),
        min_free_bytes: i64 = 0,
        cover_cache_dir: String = String::new(),
        write_cover_file: bool = true,
        embed_cover: bool = true,
        lyrics_enabled: bool = true,
        lyrics_write_sidecar: bool = true,
        auto_rename: bool = true,
        identity_migration: bool = true,
    }
    Tools {
        ytdlp_path: String = "yt-dlp".into(),
        ffmpeg_path: String = "ffmpeg".into(),
        ffprobe_path: String = "ffprobe".into(),
        cookie_file: String = String::new(),
        player_clients: String = String::new(),
        timeout: Duration = 5 * MINUTE,
    }
    Downloads {
        concurrent: i64 = 2,
        track_timeout: Duration = 30 * MINUTE,
        max_retries: i64 = 2,
        max_attempts: i64 = 5,
        retry_backoff: Duration = 15 * SECOND,
        allow_transcode: bool = false,
        temp_dir: String = String::new(),
        staging_dir: String = String::new(),
        staging_min_free_bytes: i64 = 0,
        staging_max_bytes: i64 = 0,
        allow_offline_staging: bool = false,
        skip_existing: bool = true,
        max_waiting_jobs_per_user: i64 = 50,
        combined_audio_fallback: bool = false,
        combined_fallback_max_bytes: i64 = 0,
        combined_fallback_timeout: Duration = Duration::ZERO,
    }
    Matching {
        min_score: f64 = 70.0,
        candidate_limit: i64 = 10,
        duration_tolerance_ms: i64 = 4000,
    }
    Providers {
        default_metadata: String = "deezer".into(),
        default_media: String = "ytmusic".into(),
        deezer: Deezer = Default::default(),
        spotify: Spotify = Default::default(),
        ytmusic: YtMusic = Default::default(),
        youtube: YouTube = Default::default(),
        soundcloud: SoundCloud = Default::default(),
        genius: Genius = Default::default(),
        http_timeout: Duration = 20 * SECOND,
    }
    Deezer {
        enabled: bool = true,
        api_base_url: String = "https://api.deezer.com".into(),
        requests_per_second: f64 = 8.0,
        burst: i64 = 5,
        max_retries: i64 = 3,
        retry_backoff: Duration = Duration::from_millis(500),
        max_retry_backoff: Duration = 8 * SECOND,
    }
    Spotify {
        enabled: bool = true,
        market: String = "DE".into(),
        api_base_url: String = "https://api.spotify.com/v1".into(),
        auth_url: String = "https://accounts.spotify.com/api/token".into(),
        client_id: Secret = Default::default(),
        client_secret: Secret = Default::default(),
    }
    YtMusic {
        enabled: bool = true,
        base_url: String = "https://music.youtube.com".into(),
        requests_per_second: f64 = 1.0,
        burst: i64 = 1,
    }
    YouTube { enabled: bool = true, requests_per_second: f64 = 0.0, burst: i64 = 0 }
    SoundCloud { enabled: bool = true, requests_per_second: f64 = 1.0, burst: i64 = 3 }
    Genius { enabled: bool = false, access_token: Secret = Default::default() }
    Subscriptions {
        enabled: bool = true,
        sync_interval: Duration = 24 * HOUR,
        check_interval: Duration = 15 * MINUTE,
        retry_interval: Duration = HOUR,
        sync_timeout: Duration = 30 * MINUTE,
        batch_size: i64 = 25,
    }
    MediaSessions {
        cookie_dir: String = "./data/cookies".into(),
        max_leases_per_session: i64 = 1,
        session_requests_per_second: f64 = 0.5,
        session_burst: i64 = 1,
        global_requests_per_second: f64 = 2.0,
        global_burst: i64 = 4,
    }
    Logging { level: String = "info".into(), format: String = "json".into() }
    Update {
        enabled: bool = true,
        repository: String = "Der-Felix/ytmdl".into(),
        check_interval: Duration = HOUR,
    }
}

// A null leaves scalars at their previous value, like yaml.v3.
macro_rules! scalars {
    ($($kind:ty, $expected:literal, $read:expr;)*) => {$(
        impl Node for $kind {
            fn yaml(&mut self, value: &Value, path: &str, errors: &mut Vec<String>) {
                let read: fn(&Value) -> Option<$kind> = $read;
                match read(value) {
                    Some(value) => *self = value,
                    None if value.is_null() => {}
                    None => errors.push(format!("{path}: expected {}", $expected)),
                }
            }
        }
    )*};
}
scalars! {
    String, "a string", text;
    bool, "a boolean", |v| match v {
        Value::Bool(v) => Some(*v),
        Value::String(v) => match v.as_str() {
            "y" | "Y" | "yes" | "Yes" | "YES" | "on" | "On" | "ON" => Some(true),
            "n" | "N" | "no" | "No" | "NO" | "off" | "Off" | "OFF" => Some(false),
            _ => None,
        },
        _ => None,
    };
    i64, "an integer", |v| {
        let n = number(v)?;
        // yaml.v3 truncates a fractional number for an integer field.
        n.as_i64().or_else(|| n.as_f64().filter(|f| f.abs() < i64::MAX as f64).map(|f| f as i64))
    };
    f64, "a finite number", |v| number(v)?.as_f64().filter(|f| f.is_finite());
    Duration, "a duration such as 30s", |v| env::duration(v.as_str()?);
}

impl Node for Vec<String> {
    fn yaml(&mut self, value: &Value, path: &str, errors: &mut Vec<String>) {
        let items = match value {
            Value::Null => Some(vec![]),
            Value::Sequence(items) => items.iter().map(text).collect(),
            _ => None,
        };
        match items {
            Some(items) => *self = items,
            None => errors.push(format!("{path}: expected a list of strings")),
        }
    }
}

impl Node for Secret {
    fn yaml(&mut self, _: &Value, _: &str, _: &mut Vec<String>) {}
}

fn text(value: &Value) -> Option<String> {
    match value {
        Value::String(v) => Some(v.clone()),
        Value::Number(v) => Some(v.to_string()),
        Value::Bool(v) => Some(v.to_string()),
        _ => None,
    }
}

/// yaml.v3 also reads the YAML 1.1 spellings 1_000 and 0755, which the Rust
/// parser reports as strings. Quoted numbers are accepted along with them.
fn number(value: &Value) -> Option<Number> {
    let Value::String(raw) = value else {
        return match value {
            Value::Number(v) => Some(v.clone()),
            _ => None,
        };
    };
    let plain = raw.replace('_', "");
    let (sign, digits) = match plain.strip_prefix('-') {
        Some(rest) => ("-", rest),
        None => ("", plain.strip_prefix('+').unwrap_or(&plain)),
    };
    let radix = match digits.get(..2) {
        Some("0x" | "0X") => Some((2, 16)),
        Some("0o" | "0O") => Some((2, 8)),
        Some("0b" | "0B") => Some((2, 2)),
        Some(_) if digits.starts_with('0') => Some((1, 8)),
        _ => None,
    };
    radix
        .and_then(|(skip, radix)| {
            i64::from_str_radix(&format!("{sign}{}", &digits[skip..]), radix).ok()
        })
        .or_else(|| plain.parse().ok())
        .map(Number::from)
        .or_else(|| plain.parse::<f64>().ok().map(Number::from))
}

impl Config {
    /// Without a path only an existing ./config.yaml is read. A missing file at
    /// an explicit path is an error.
    pub(crate) fn load(path: Option<&Path>) -> Result<Self, String> {
        let file = path.unwrap_or(Path::new("config.yaml"));
        let yaml = match std::fs::read_to_string(file) {
            Ok(text) => Some(text),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound && path.is_none() => None,
            Err(e) => return Err(format!("configuration file: {}", e.kind())),
        };
        Self::resolve(yaml.as_deref(), &|key| std::env::var_os(key))
    }

    fn resolve(
        yaml: Option<&str>,
        get: &dyn Fn(&str) -> Option<std::ffi::OsString>,
    ) -> Result<Self, String> {
        let mut config = Self::default();
        let mut errors = Vec::new();
        if let Some(yaml) = yaml {
            // The parser message can quote file content, so report only the position.
            let broken = |e: serde_yaml_ng::Error| match e.location() {
                Some(at) => format!("configuration file: invalid YAML near line {}", at.line()),
                None => "configuration file: invalid YAML".into(),
            };
            let mut root: Value = serde_yaml_ng::from_str(yaml).map_err(broken)?;
            root.apply_merge().map_err(broken)?;
            config.yaml(&root, "", &mut errors);
        }
        config.environment(get, &mut errors);
        if config.database.url.is_empty()
            && let Some(url) = get("YTMDL_AUTH_DATABASE_URL")
        {
            config.database.url = url
                .into_string()
                .map_err(|_| "invalid authentication database URL")?;
        }
        if errors.is_empty() {
            config.normalise()?;
            config.validate(&mut errors);
        }
        if errors.is_empty() {
            Ok(config)
        } else {
            Err(errors.join("; "))
        }
    }
}
