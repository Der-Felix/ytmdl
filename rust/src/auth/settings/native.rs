//! Effective settings without Go: the startup configuration overlaid with the
//! settings table. Nothing is cached, so a committed update applies to the next read.

use super::{
    super::subscriptions::Filter, Change, invalid, rank, rate, save, schedule, time, zone,
};
use crate::{
    auth::Result,
    config::{Config, boolean},
};
use axum::{body::Body, http::HeaderMap, response::Response};
use serde::Serialize;
use serde_json::json;
use sqlx::{PgConnection, PgPool};
use std::{collections::HashMap, ops::RangeInclusive};
use ytmdl_server::response::RequestId;

/// The JSON contract of GET and PUT /settings.
#[derive(Clone, Serialize)]
pub(crate) struct Settings {
    pub skip_existing: bool,
    pub embed_cover: bool,
    pub write_cover_file: bool,
    pub lyrics_enabled: bool,
    pub lyrics_write_sidecar: bool,
    pub lyrics_genius_enabled: bool,
    pub genius_token_configured: bool,
    pub match_min_score: f64,
    pub concurrent_downloads: i64,
    pub max_workers: i64,
    pub auto_workers: bool,
    pub effective_workers: i64,
    pub max_waiting_jobs_per_user: i64,
    pub rate_limit: String,
    pub schedule_enabled: bool,
    pub schedule_start: String,
    pub schedule_end: String,
    pub schedule_timezone: String,
    pub server_timezone: String,
    pub subscription_default_auto_download: bool,
    pub subscription_default_priority: String,
    pub subscription_default_release_filter: Filter,
    pub subscription_include_appearances: bool,
    pub complete_releases: bool,
    pub library_path: String,
    pub allow_transcode: bool,
    pub match_duration_tolerance_ms: i64,
    pub default_metadata_provider: String,
    pub default_media_provider: String,
    pub combined_audio_fallback: bool,
}

pub(crate) struct Native {
    defaults: Settings,
    leases: i64,
    cookie_file: String,
}

/// A damaged row falls back to the configured value instead of failing the read.
fn apply(settings: &mut Settings, stored: &HashMap<String, String>) {
    let get = |key: &str| stored.get(key).map(|v| v.trim());
    let flag = |key: &str, target: &mut bool| {
        if let Some(value) = get(key).and_then(boolean) {
            *target = value;
        }
    };
    let count = |key: &str, range: RangeInclusive<i64>, target: &mut i64| {
        if let Some(value) = get(key)
            .and_then(|v| v.parse().ok())
            .filter(|v| range.contains(v))
        {
            *target = value;
        }
    };
    let text = |key: &str, valid: fn(&str) -> bool, target: &mut String| {
        if let Some(value) = get(key).filter(|v| valid(v)) {
            *target = value.into();
        }
    };
    let s = settings;
    flag("downloads.skip_existing", &mut s.skip_existing);
    flag("downloads.auto_workers", &mut s.auto_workers);
    flag("downloads.schedule_enabled", &mut s.schedule_enabled);
    flag("library.embed_cover", &mut s.embed_cover);
    flag("library.write_cover_file", &mut s.write_cover_file);
    flag("library.lyrics_enabled", &mut s.lyrics_enabled);
    flag("library.lyrics_write_sidecar", &mut s.lyrics_write_sidecar);
    flag(
        "library.lyrics_genius_enabled",
        &mut s.lyrics_genius_enabled,
    );
    flag("library.complete_releases", &mut s.complete_releases);
    flag(
        "subscriptions.default_auto_download",
        &mut s.subscription_default_auto_download,
    );
    flag(
        "subscriptions.include_appearances",
        &mut s.subscription_include_appearances,
    );
    count("downloads.max_workers", 1..=16, &mut s.max_workers);
    count(
        "downloads.max_waiting_jobs_per_user",
        0..=1000,
        &mut s.max_waiting_jobs_per_user,
    );
    text("downloads.rate_limit", rate, &mut s.rate_limit);
    text("downloads.schedule_start", time, &mut s.schedule_start);
    text("downloads.schedule_end", time, &mut s.schedule_end);
    text(
        "downloads.schedule_timezone",
        |_| true,
        &mut s.schedule_timezone,
    );
    text(
        "subscriptions.default_priority",
        |v| rank(v).is_some(),
        &mut s.subscription_default_priority,
    );
    if let Some(score) = get("matching.min_score")
        .and_then(|v| v.parse::<f64>().ok())
        .filter(|v| *v > 0.0 && *v <= 100.0)
    {
        s.match_min_score = score;
    }
    if let Some(filter) =
        get("subscriptions.default_release_filter").and_then(|v| serde_json::from_str(v).ok())
    {
        s.subscription_default_release_filter = filter;
    }
}

/// The name Go's time.Local reports.
async fn server_zone(db: &PgPool) -> Result<String> {
    let Some(raw) = std::env::var_os("TZ") else {
        let known = std::path::Path::new("/etc/localtime").exists();
        return Ok(if known { "Local" } else { "UTC" }.into());
    };
    let raw = raw.to_string_lossy();
    let name = raw.strip_prefix(':').unwrap_or(&raw);
    if name == "/etc/localtime" {
        return Ok("Local".into());
    }
    let known = if name.starts_with('/') {
        std::path::Path::new(name).is_file()
    } else {
        zone(&mut *db.acquire().await?, name).await?
    };
    Ok(if known && !name.is_empty() {
        name
    } else {
        "UTC"
    }
    .into())
}

impl Native {
    /// Call once at startup, after the migrations.
    pub(crate) async fn load(db: &PgPool, config: &Config) -> Result<Self> {
        let min_score = config.matching.min_score;
        let mut defaults = Settings {
            skip_existing: config.downloads.skip_existing,
            embed_cover: config.library.embed_cover,
            write_cover_file: config.library.write_cover_file,
            lyrics_enabled: config.library.lyrics_enabled,
            lyrics_write_sidecar: config.library.lyrics_write_sidecar,
            lyrics_genius_enabled: config.providers.genius.enabled,
            genius_token_configured: !config.providers.genius.access_token.0.is_empty(),
            match_min_score: if min_score > 0.0 { min_score } else { 70.0 },
            concurrent_downloads: config.downloads.concurrent,
            max_workers: config.downloads.concurrent,
            auto_workers: true,
            effective_workers: config.downloads.concurrent,
            max_waiting_jobs_per_user: config.downloads.max_waiting_jobs_per_user,
            rate_limit: String::new(),
            schedule_enabled: false,
            schedule_start: "22:00".into(),
            schedule_end: "06:00".into(),
            schedule_timezone: String::new(),
            server_timezone: server_zone(db).await?,
            subscription_default_auto_download: false,
            subscription_default_priority: "low".into(),
            subscription_default_release_filter: Filter::primary(),
            subscription_include_appearances: true,
            complete_releases: true,
            library_path: config.library.path.clone(),
            allow_transcode: config.downloads.allow_transcode,
            match_duration_tolerance_ms: config.matching.duration_tolerance_ms,
            default_metadata_provider: config.providers.default_metadata.clone(),
            default_media_provider: config.providers.default_media.clone(),
            combined_audio_fallback: config.downloads.combined_audio_fallback,
        };
        // Servers that never saved a worker mode follow the accounts, unless
        // someone chose fewer than the former maximum of four workers. Go
        // decides this only at startup, so a later update keeps the mode.
        let workers = sqlx::query_scalar::<_, String>(
            "SELECT value FROM settings WHERE key='downloads.max_workers'",
        )
        .fetch_optional(db)
        .await?
        .and_then(|v| v.trim().parse::<i64>().ok());
        defaults.auto_workers = !matches!(workers, Some(1..=3));
        Ok(Self {
            defaults,
            leases: config.media_sessions.max_leases_per_session,
            cookie_file: config.tools.cookie_file.clone(),
        })
    }

    /// The effective settings as this connection sees them, so a caller inside
    /// a transaction reads its own uncommitted changes.
    pub(crate) async fn current(&self, conn: &mut PgConnection) -> Result<Settings> {
        let stored = sqlx::query_as::<_, (String, String)>("SELECT key,value FROM settings")
            .fetch_all(&mut *conn)
            .await?
            .into_iter()
            .collect();
        let mut settings = self.defaults.clone();
        apply(&mut settings, &stored);
        settings.effective_workers = settings.max_workers;
        if settings.auto_workers {
            if let Some(capacity) = crate::auth::media::capacity() {
                if let Some(count) = capacity {
                    settings.effective_workers = count.clamp(2, 16) as i64;
                }
                return Ok(settings);
            }
            let (mut accounts, mut capacity) = sqlx::query_as::<_, (i64, i64)>(
                "SELECT count(*), coalesce(sum(CASE
                    WHEN health_status='healthy' THEN $1
                    WHEN health_status='unknown' THEN 1
                    WHEN health_status IN ('cooldown','rate_limited','bot_challenge') AND cooldown_until<=now() THEN 1
                    ELSE 0 END),0)::bigint
                 FROM media_sessions WHERE provider_family='youtube' AND enabled AND trim(cookie_ref)<>''",
            )
            .bind(self.leases)
            .fetch_one(conn)
            .await?;
            if !self.cookie_file.is_empty()
                && tokio::fs::metadata(&self.cookie_file)
                    .await
                    .is_ok_and(|m| m.is_file() && m.len() > 0)
            {
                accounts += 1;
                capacity += 1;
            }
            if accounts > 0 {
                settings.effective_workers = capacity.clamp(2, 16);
            }
        }
        Ok(settings)
    }

    pub(crate) async fn read(&self, db: &PgPool, id: &RequestId) -> Result<Response> {
        Ok(id.ok(self.current(&mut *db.acquire().await?).await?))
    }

    pub(crate) async fn update(
        &self,
        db: &PgPool,
        headers: &HeaderMap,
        body: Body,
        id: &RequestId,
    ) -> Result<Response> {
        let change = Change::read(headers, body).await?;
        let mut tx = db.begin().await?;
        change.lock(&mut tx).await?;
        if change.schedules() {
            let current = json!(self.current(&mut tx).await?);
            if schedule(&change.fields, &HashMap::new(), &current) {
                return Err(invalid());
            }
        }
        save(&mut tx, change.values).await?;
        let settings = self.current(&mut tx).await?;
        tx.commit().await?;
        Ok(id.ok(settings))
    }
}
