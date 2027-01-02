//! One admission guard per shared subscription and a bounded provider queue.
//! Jobs are enqueued by release so a sync never submits individual songs.
use super::{Filter, Result, Snapshot, encode, internal, rank, timestamp};
use crate::auth::{
    Auth, catalogue,
    deezer::{self, Deezer},
    events::Hub,
    jobs,
    providers::worker,
    runtime::Backend,
};
use chrono::Utc;
use serde_json::{Value, json};
use sqlx::{PgPool, Row};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    sync::{Arc, OnceLock, Weak},
    time::Duration,
};
use tokio::sync::{Mutex, Semaphore};
use ytmdl_server::{
    apperr::{AppError, Code},
    discography::{Ownership, Release, deduplicate, distinct_releases, sort_groups},
    matcher::Recording,
};

pub(in crate::auth) fn enabled() -> bool {
    let on = |k: &str| std::env::var(k).as_deref() == Ok("1");
    [
        "YTMDL_RUST_SUBSCRIPTION_SYNC",
        "YTMDL_RUST_JOB_CONTROLS",
        "YTMDL_RUST_SUBSCRIPTION_SCHEDULER",
    ]
    .into_iter()
    .all(on)
        && (std::env::var_os("YTMDL_RUST_DEEZER").is_some()
            || (on("YTMDL_RUST_STANDALONE") && on("YTMDL_RUST_PROVIDERS")))
}
pub(in crate::auth) fn key(path: &str) -> Option<&str> {
    path.strip_prefix("/api/v1/subscriptions/")?
        .strip_suffix("/sync")
        .filter(|s| !s.is_empty() && !s.contains('/'))
}
#[derive(Default)]
struct Reports {
    active: HashSet<String>,
    last: HashMap<String, Value>,
}
#[derive(Clone)]
pub(in crate::auth) struct Runtime {
    reports: Arc<Mutex<Reports>>,
    limit: Arc<Semaphore>,
    /// The worker's catalogues borrow Auth, a detached sync has to own it.
    auth: Arc<OnceLock<Weak<Auth>>>,
    interval: i64,
    retry: i64,
    timeout: Duration,
}
fn duration(key: &str, default: i64) -> Result<i64> {
    let Ok(value) = std::env::var(key) else {
        return Ok(default);
    };
    let mut n = 0i64;
    let mut digits = String::new();
    for c in value.chars() {
        if c.is_ascii_digit() {
            digits.push(c);
            continue;
        }
        let factor = match c {
            's' => 1,
            'm' => 60,
            'h' => 3600,
            _ => return Err(internal()),
        };
        n = digits
            .parse::<i64>()
            .ok()
            .and_then(|v| v.checked_mul(factor))
            .and_then(|v| v.checked_add(n))
            .ok_or_else(internal)?;
        digits.clear();
    }
    if !digits.is_empty() || !(1..=31536000).contains(&n) {
        return Err(internal());
    }
    Ok(n)
}
impl Runtime {
    pub(in crate::auth) fn load() -> Result<Self> {
        let get = |key, default| {
            if enabled() {
                duration(key, default)
            } else {
                Ok(default)
            }
        };
        Ok(Self {
            reports: Default::default(),
            limit: Arc::new(Semaphore::new(1)),
            auth: Default::default(),
            interval: get("MUSICDL_SUBSCRIPTION_SYNC_INTERVAL", 86400)?,
            retry: get("MUSICDL_SUBSCRIPTION_RETRY_INTERVAL", 3600)?,
            timeout: Duration::from_secs(get("MUSICDL_SUBSCRIPTION_SYNC_TIMEOUT", 1800)? as u64),
        })
    }
    pub(super) async fn merge(&self, state: &mut Snapshot, key: Option<&str>) {
        let reports = self.reports.lock().await;
        state.active.extend(reports.active.iter().cloned());
        if let Some(report) = key.and_then(|k| reports.last.get(k)) {
            state.last_result = Some(report.clone());
        }
    }
    pub(super) async fn forget(&self, key: &str) {
        self.reports.lock().await.last.remove(key);
    }
}
impl Auth {
    pub(crate) fn native_sync(&self) -> bool {
        enabled() && self.deezer.is_some()
    }
    /// Call once at startup. Until then only Deezer syncs run in Rust.
    pub(crate) fn share_catalogues(self: &Arc<Self>) {
        let _ = self.syncs.auth.set(Arc::downgrade(self));
    }
    pub(in crate::auth) fn shared(&self) -> Option<Arc<Auth>> {
        self.syncs.auth.get()?.upgrade()
    }
    /// Other catalogues stay with the Go scheduler when one is paired.
    fn source(&self, provider: &str) -> Option<Source> {
        if !enabled() {
            return None;
        }
        if provider == "deezer" {
            return self.deezer.clone().map(Source::Deezer);
        }
        match &self.scheduler {
            Some(Backend::Local(local)) if local.metadata.iter().any(|n| n == provider) => {
                self.syncs.auth.get()?.upgrade().map(Source::Worker)
            }
            _ => None,
        }
    }
    /// Whether the scheduler may start this provider's syncs here.
    pub(crate) fn syncs_provider(&self, provider: &str) -> bool {
        self.source(provider).is_some()
    }
    pub(crate) async fn start_sync(&self, id: &str, due: bool) -> Result<Option<Value>> {
        let row=sqlx::query("SELECT *,release_filter::text AS filter_text FROM artist_subscriptions WHERE id=$1 AND (NOT $2 OR (enabled AND next_sync_at<=now()))").bind(id).bind(due).fetch_optional(&self.db).await?.ok_or_else(||AppError::new(Code::SubscriptionNotFound,"Subscription does not exist."))?;
        let Some(source) = self.source(row.try_get("provider")?) else {
            return Ok(None);
        };
        let defaults = Snapshot {
            active: HashSet::from([id.to_owned()]),
            last_result: None,
            metadata_names: None,
            defaults: None,
            include_appearances: super::appearances(&self.db).await?,
        };
        let sub = encode(row, &defaults)?;
        let runtime = self.syncs.clone();
        let mut reports = runtime.reports.lock().await;
        if reports.active.len() >= 200 || !reports.active.insert(id.into()) {
            return Err(AppError::new(
                Code::AlreadyExists,
                "Synchronisierung läuft bereits.",
            ));
        }
        drop(reports);
        let work = Work {
            runtime,
            db: self.db.clone(),
            events: self.events.clone(),
            source,
            sub: sub.clone(),
            id: id.to_owned(),
        };
        tokio::spawn(work.run());
        Ok(Some(sub))
    }
}
enum Source {
    Deezer(Deezer),
    Worker(Arc<Auth>),
}
impl Source {
    async fn discography(&self, provider: &str, id: &str) -> Result<(String, Vec<Value>)> {
        match self {
            Self::Deezer(client) => deezer::discography(client, id).await,
            Self::Worker(auth) => worker::discography(auth, provider, id).await,
        }
    }
    async fn album(&self, provider: &str, id: &str) -> Result<Value> {
        let auth = match self {
            Self::Deezer(client) => return deezer::album_tracks(client, id).await,
            Self::Worker(auth) => auth,
        };
        let data = worker::album(auth, provider, id).await?;
        // The job asks for the same ID, so a substituted release never counts.
        if text(&data["release"], "source_id") != id {
            return Err(AppError::new(
                Code::ProviderUnavailable,
                "Der Katalogeintrag ist unvollständig.",
            ));
        }
        Ok(data)
    }
}
struct Work {
    runtime: Runtime,
    db: PgPool,
    events: Arc<Hub>,
    source: Source,
    sub: Value,
    id: String,
}
fn text<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or_default()
}
pub(in crate::auth) fn allowed(filter: &Filter, kind: &str) -> bool {
    match kind {
        "album" => filter.albums,
        "single" => filter.singles,
        "ep" => filter.eps,
        "live" => filter.live,
        "remix" => filter.remixes,
        "compilation" => filter.compilations,
        _ => false,
    }
}
#[derive(Default, serde::Serialize)]
struct Report {
    artist: String,
    releases_seen: usize,
    new_releases: usize,
    tracks_seen: usize,
    new_tracks: usize,
    queued_tracks: usize,
    skipped_tracks: usize,
    #[serde(skip_serializing_if = "zero")]
    appearances_skipped: usize,
    #[serde(skip_serializing_if = "zero")]
    unmatched_tracks: usize,
    #[serde(skip_serializing_if = "zero")]
    copies_queued: usize,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    warnings: Vec<String>,
    #[serde(skip)]
    transient: bool,
}
fn zero(n: &usize) -> bool {
    *n == 0
}
impl Work {
    async fn run(self) {
        let mut stop = self.events.stopped();
        let key = &self.id;
        let task = async {
            let Ok(_permit) = self.runtime.limit.acquire().await else {
                return;
            };
            let started = Utc::now();
            let mut report = Report {
                artist: text(&self.sub, "artist_name").into(),
                ..Default::default()
            };
            self.events
                .subscription(key, "started", &report.artist, 0, 0);
            let outcome = tokio::time::timeout(self.runtime.timeout, self.process(&mut report))
                .await
                .unwrap_or_else(|_| {
                    Err(AppError::new(
                        Code::ProviderUnavailable,
                        "Synchronisierung hat das Zeitlimit erreicht.",
                    ))
                });
            let (status, error, next) = match outcome {
                Err(e) => ("failed", e.message, self.runtime.retry),
                Ok(()) if !report.warnings.is_empty() => (
                    "partial",
                    String::new(),
                    if report.transient {
                        self.runtime.retry.min(self.runtime.interval)
                    } else {
                        self.runtime.interval
                    },
                ),
                Ok(()) => ("success", String::new(), self.runtime.interval),
            };
            let finished = Utc::now();
            let saved=sqlx::query("UPDATE artist_subscriptions SET last_sync_at=$1,next_sync_at=$1::timestamptz+($2::bigint*interval '1 second'),last_sync_status=$3,last_error=$4,updated_at=$1 WHERE id=$5 AND provider=$7 AND artist_source_id=$6")
 .bind(finished).bind(next).bind(status).bind(&error).bind(key).bind(text(&self.sub,"artist_source_id")).bind(text(&self.sub,"provider")).execute(&self.db).await;
            if saved.is_ok_and(|r| r.rows_affected() == 1) {
                let mut value = json!(report);
                value["started_at"] = json!(timestamp(started));
                value["finished_at"] = json!(timestamp(finished));
                value["status"] = json!(status);
                value["subscription_id"] = json!(key);
                self.runtime
                    .reports
                    .lock()
                    .await
                    .last
                    .insert(key.into(), value);
                self.events.subscription(
                    key,
                    if status == "failed" {
                        "failed"
                    } else {
                        "completed"
                    },
                    &report.artist,
                    report.tracks_seen,
                    report.tracks_seen,
                );
            }
        };
        tokio::select! {_=stop.wait_for(|x|*x)=>(),_=task=>()}
        self.runtime.reports.lock().await.active.remove(key);
    }
    async fn process(&self, report: &mut Report) -> Result<()> {
        let artist = text(&self.sub, "artist_source_id");
        let provider = text(&self.sub, "provider");
        let (name, releases) = self.source.discography(provider, artist).await?;
        if !name.is_empty() {
            report.artist = name
        }
        let mut filter: Filter =
            serde_json::from_value(self.sub["release_filter"].clone()).map_err(|_| internal())?;
        if filter == Filter::default() {
            filter = Filter::primary()
        }
        let mut albums = Vec::new();
        let total = releases.len();
        for (i, item) in releases.into_iter().enumerate() {
            self.events
                .subscription(&self.id, "progress", &report.artist, i + 1, total);
            if !allowed(&filter, text(&item, "release_type")) {
                continue;
            }
            let source = text(&item, "source_id");
            let data = match self.source.album(provider, source).await {
                Ok(v) => v,
                Err(e) if e.code == Code::ProviderRateLimited => return Err(e),
                Err(e) => {
                    report.transient |= e.code.retryable();
                    report.warnings.push(e.message);
                    continue;
                }
            };
            let release: Release =
                serde_json::from_value(data["release"].clone()).map_err(|_| internal())?;
            if !allowed(&filter, &release.release_type) {
                continue;
            }
            if self.sub["effective_include_appearances"] != true
                && release.ownership(artist, &report.artist) == Ownership::Appearance
            {
                report.appearances_skipped += 1;
                continue;
            }
            let tracks = serde_json::from_value::<Option<Vec<Recording>>>(data["tracks"].clone())
                .map_err(|_| internal())?
                .unwrap_or_default();
            albums.push((release, tracks))
        }
        let unique = distinct_releases(albums);
        report.releases_seen = unique.len();
        let tracks: Vec<_> = unique.into_iter().flat_map(|(_, tracks)| tracks).collect();
        let mut groups = deduplicate(&tracks, 4000);
        sort_groups(&mut groups);
        report.tracks_seen = groups.len();
        let copies=sqlx::query_scalar::<_,bool>("SELECT coalesce((SELECT value FROM settings WHERE key='library.complete_releases'),'true') IN ('true','1')").fetch_one(&self.db).await?;
        let sources: Vec<_> = tracks.iter().map(|t| t.release_id.clone()).collect();
        let retained: HashSet<String> = sqlx::query_scalar(
            "SELECT source_id FROM releases WHERE provider=$2 AND source_id=ANY($1)",
        )
        .bind(sources)
        .bind(provider)
        .fetch_all(&self.db)
        .await?
        .into_iter()
        .collect();
        let mut waiting = HashMap::<String, HashSet<String>>::new();
        let mut targets = BTreeMap::<String, (usize, usize)>::new();
        let mut new = HashSet::new();
        for group in groups {
            let t = group.track;
            let existing = catalogue::find(&self.db, t).await?;
            if let Some(key) = existing.as_ref()
                && sqlx::query_scalar::<_, bool>(
                    "SELECT EXISTS(SELECT 1 FROM files WHERE track_id=$1)",
                )
                .bind(key)
                .fetch_one(&self.db)
                .await?
            {
                report.skipped_tracks += 1;
                if copies {
                    for track in std::iter::once(t).chain(group.duplicates) {
                        if !track.release_id.is_empty() && !retained.contains(&track.release_id) {
                            targets.entry(track.release_id.clone()).or_default().1 += 1;
                        }
                    }
                }
                continue;
            }
            if !waiting.contains_key(&t.release_id) {
                let ids = sqlx::query_scalar(include_str!("sync/unmatched.sql"))
                    .bind(&t.release_id)
                    .bind(provider)
                    .fetch_all(&self.db)
                    .await?;
                waiting.insert(t.release_id.clone(), ids.into_iter().collect());
            }
            if waiting[&t.release_id].contains(&t.source_id) {
                report.unmatched_tracks += 1;
                continue;
            }
            if existing.is_none() {
                report.new_tracks += 1;
                if !retained.contains(&t.release_id) {
                    new.insert(&t.release_id);
                }
            }
            if !t.release_id.is_empty() {
                targets.entry(t.release_id.clone()).or_default().0 += 1;
            }
        }
        report.new_releases = new.len();
        if self.sub["auto_download"] == true {
            for (source, (count, copies)) in targets {
                match self.enqueue(&source).await {
                    Ok(false) => continue,
                    Ok(true) => {
                        report.queued_tracks += count;
                        report.copies_queued += copies
                    }
                    Err(e) => {
                        report.transient = true;
                        report.warnings.push(e.message);
                    }
                }
            }
        }
        Ok(())
    }
    async fn enqueue(&self, source: &str) -> Result<bool> {
        let provider = text(&self.sub, "provider");
        let mut tx = self.db.begin().await?;
        jobs::require_listener(&mut tx).await?;
        sqlx::query("SELECT pg_advisory_xact_lock(192703,hashtext($1))")
            .bind(source)
            .execute(&mut *tx)
            .await?;
        if sqlx::query_scalar::<_,bool>("SELECT EXISTS(SELECT 1 FROM jobs WHERE type='release' AND target_id=$1 AND metadata_provider=$2 AND status NOT IN('completed','cancelled','failed'))").bind(source).bind(provider).fetch_one(&mut *tx).await?{return Ok(false)}
        let key = uuid::Uuid::new_v4().simple().to_string();
        let inserted=sqlx::query("INSERT INTO jobs(id,type,status,label,metadata_provider,target_id,options_json,priority,created_at,updated_at)
 SELECT $1,'release','queued',artist_name,provider,$2,$3::text::jsonb,$4,now(),now() FROM artist_subscriptions WHERE id=$5 AND auto_download AND provider=$7 AND artist_source_id=$6 FOR SHARE")
 .bind(&key).bind(source).bind(json!({"origin":"subscription","skip_existing":true}).to_string()).bind(rank(text(&self.sub,"download_priority")).unwrap_or(1)).bind(&self.id).bind(text(&self.sub,"artist_source_id")).bind(provider).execute(&mut *tx).await?;
        if inserted.rows_affected() != 1 {
            return Err(internal());
        }
        sqlx::query("SELECT pg_notify('ytmdl_job_controls',$1)")
            .bind(json!({"id":key,"created":true}).to_string())
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(true)
    }
}
