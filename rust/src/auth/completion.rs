//! Copies-only release review. The queued job never requests a download.
//! Keep the complete target list separate from the bounded display list.
use super::{
    Auth, Result,
    catalogue::{self, Availability},
    deezer, internal, jobs,
    providers::worker,
    runtime::Backend,
    storage,
    store::timestamp,
};
use axum::{
    http::{Method, StatusCode, request::Parts},
    response::Response,
};
use cap_std::fs::Dir;
use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::{Value, json};
use sqlx::PgPool;
use std::{collections::BTreeMap, sync::Arc};
use tokio::sync::{Mutex, oneshot};
use ytmdl_server::{
    apperr::{AppError, Code},
    matcher::Recording,
    response::RequestId,
};

const ROOT: &str = "/api/v1/library/complete-releases";
pub(super) fn matches(method: &Method, path: &str) -> bool {
    std::env::var("YTMDL_RUST_COMPLETION").as_deref() == Ok("1")
        && std::env::var("YTMDL_RUST_JOB_CONTROLS").as_deref() == Ok("1")
        && matches!(
            (method, path.strip_prefix(ROOT)),
            (&Method::GET, Some(""))
                | (&Method::POST, Some("/scan" | "/apply"))
                | (&Method::DELETE, Some("/scan"))
        )
}
#[derive(Default, Serialize)]
struct Summary {
    releases_examined: usize,
    releases_incomplete: usize,
    releases_without_source: usize,
    releases_failed: usize,
    failed_by_code: BTreeMap<String, usize>,
    copies: usize,
    bytes: i64,
    held_tracks: usize,
    unknown_tracks: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    free_bytes: Option<u64>,
    releases: Vec<Entry>,
    releases_truncated: bool,
}
#[derive(Default, Serialize, Clone)]
struct Entry {
    release_id: String,
    artist: String,
    title: String,
    total: usize,
    held: usize,
    copies: usize,
    unknown: usize,
    bytes: i64,
}
struct Target {
    provider: String,
    source: String,
    entry: Entry,
}
#[derive(Default)]
struct Run {
    status: Value,
    targets: Vec<Target>,
    expires: Option<DateTime<Utc>>,
    stop: Option<oneshot::Sender<()>>,
    generation: u64,
}
#[derive(Default, Clone)]
pub(super) struct State(Arc<Mutex<Run>>);
fn invalid() -> AppError {
    AppError::new(Code::InvalidRequest, "Keine passende Prüfung vorhanden.")
}
fn conflict() -> AppError {
    AppError::new(
        Code::Conflict,
        "Prüfung läuft noch, ist abgelaufen oder bereits angewendet.",
    )
}
/// Other catalogues than Deezer stay with the Go service when one is paired.
pub(super) fn native(auth: &Auth, provider: &str) -> bool {
    match &auth.scheduler {
        Some(Backend::Local(local)) => local.metadata.iter().any(|n| n == provider),
        _ => provider == "deezer" && auth.deezer.is_some(),
    }
}
pub(super) async fn album(auth: &Auth, provider: &str, source: &str) -> Result<Value> {
    if !native(auth, provider) {
        return Err(AppError::new(
            Code::ProviderNotFound,
            "Anbieter nicht verfügbar.",
        ));
    }
    if provider == "deezer" {
        return deezer::album_tracks(auth.deezer.as_ref().ok_or_else(internal)?, source).await;
    }
    let incomplete = || {
        AppError::new(
            Code::ProviderUnavailable,
            "Der Katalogeintrag ist unvollständig.",
        )
    };
    if source.trim().is_empty() {
        return Err(incomplete());
    }
    let data = worker::album(auth, provider, source).await?;
    // The job asks for the same ID, so a substituted release never counts.
    if data["release"]["source_id"] != source {
        return Err(incomplete());
    }
    Ok(data)
}
async fn check(
    auth: &Auth,
    root: &Dir,
    provider: &str,
    source: &str,
    mut entry: Entry,
) -> Result<Entry> {
    let mut data = album(auth, provider, source).await?;
    let tracks: Option<Vec<Recording>> =
        serde_json::from_value(data["tracks"].take()).map_err(|_| internal())?;
    for track in tracks.unwrap_or_default() {
        entry.total += 1;
        match catalogue::check(&auth.db, root, &track).await? {
            Availability::Unknown => entry.unknown += 1,
            Availability::Held => entry.held += 1,
            Availability::Copy(bytes) => {
                entry.copies += 1;
                entry.bytes = entry.bytes.checked_add(bytes).ok_or_else(internal)?
            }
        }
    }
    Ok(entry)
}
async fn scan(
    auth: &Auth,
    root: &Dir,
    state: &State,
    generation: u64,
) -> Result<(Summary, Vec<Target>)> {
    let rows=sqlx::query_as::<_,(String,String,String,String,String)>("SELECT id,provider,source_id,coalesce(nullif(trim(album_artist),''),artists_json->>0,'Unknown Artist'),title FROM releases ORDER BY title,id").fetch_all(&auth.db).await?;
    let mut result = Summary::default();
    let mut targets = Vec::new();
    let total = rows
        .iter()
        .filter(|(_, p, s, _, _)| !p.is_empty() && !s.is_empty())
        .count();
    result.releases_without_source = rows.len() - total;
    for (release_id, provider, source, artist, title) in rows {
        if provider.is_empty() || source.is_empty() {
            continue;
        }
        {
            let mut run = state.0.lock().await;
            if run.generation != generation {
                return Err(invalid());
            }
            run.status["progress"] =
                json!({"done":result.releases_examined+result.releases_failed,"total":total});
        }
        let entry = Entry {
            release_id,
            artist,
            title,
            ..Default::default()
        };
        match check(auth, root, &provider, &source, entry).await {
            Err(e) => {
                result.releases_failed += 1;
                *result
                    .failed_by_code
                    .entry(e.code.as_str().into())
                    .or_default() += 1;
            }
            Ok(entry) => {
                result.releases_examined += 1;
                result.held_tracks += entry.held;
                result.unknown_tracks += entry.unknown;
                if entry.copies == 0 {
                    continue;
                }
                result.releases_incomplete += 1;
                result.copies += entry.copies;
                result.bytes = result.bytes.checked_add(entry.bytes).ok_or_else(internal)?;
                if result.releases.len() < 200 {
                    result.releases.push(entry.clone())
                } else {
                    result.releases_truncated = true
                }
                targets.push(Target {
                    provider,
                    source,
                    entry,
                })
            }
        }
    }
    result.free_bytes = storage::available(root);
    Ok((result, targets))
}
async fn enqueue(db: &PgPool, t: &Target) -> Result<bool> {
    let mut tx = db.begin().await?;
    jobs::require_listener(&mut tx).await?;
    sqlx::query("SELECT pg_advisory_xact_lock(192703,hashtext($1))")
        .bind(&t.source)
        .execute(&mut *tx)
        .await?;
    if sqlx::query_scalar::<_,bool>("SELECT EXISTS(SELECT 1 FROM jobs WHERE type='release' AND target_id=$1 AND status NOT IN('completed','cancelled','failed'))").bind(&t.source).fetch_one(&mut *tx).await?{return Ok(false)}
    let id = uuid::Uuid::new_v4().simple().to_string();
    let inserted=sqlx::query("INSERT INTO jobs(id,type,status,label,metadata_provider,target_id,options_json,priority,created_at,updated_at)
 SELECT $1,'release','queued',$2,provider,$3,$4::text::jsonb,3,now(),now() FROM releases WHERE id=$5 AND provider=$6 AND source_id=$3 FOR SHARE")
 .bind(&id).bind(format!("{} - {}",t.entry.artist,t.entry.title)).bind(&t.source).bind(json!({"copies_only":true,"origin":"manual","skip_existing":true}).to_string()).bind(&t.entry.release_id).bind(&t.provider).execute(&mut *tx).await?;
    if inserted.rows_affected() != 1 {
        return Err(conflict());
    }
    sqlx::query("SELECT pg_notify('ytmdl_job_controls',$1)")
        .bind(json!({"id":id,"created":true}).to_string())
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(true)
}
async fn apply(db: &PgPool, run: &mut Run) -> Result<Value> {
    if run.status["state"] == "scanning"
        || run.status["applied_at"].is_string()
        || run.expires.is_some_and(|v| v < Utc::now())
    {
        return Err(conflict());
    }
    if run.status["state"] != "scanned" {
        return Err(invalid());
    }
    let (mut queued, mut existing, mut failed, mut copies, mut bytes) = (0, 0, 0, 0, 0i64);
    let mut first = None;
    for target in &run.targets {
        match enqueue(db, target).await {
            Ok(true) => {
                queued += 1;
                copies += target.entry.copies;
                bytes += target.entry.bytes
            }
            Ok(false) => existing += 1,
            Err(e) => {
                failed += 1;
                first.get_or_insert(e);
            }
        }
    }
    if queued + existing == 0
        && let Some(e) = first
    {
        return Err(e);
    }
    if failed == 0 {
        run.status["applied_at"] = json!(timestamp(Utc::now()));
        run.status
            .as_object_mut()
            .ok_or_else(internal)?
            .remove("expires_at");
    }
    Ok(
        json!({"queued_jobs":queued,"already_queued":existing,"failed_jobs":failed,"copies":copies,"bytes":bytes}),
    )
}
pub(super) async fn handle(auth: &Auth, parts: &Parts, id: &RequestId) -> Result<Response> {
    let state = auth.completion.clone();
    let mut run = auth.completion.0.lock().await;
    if run.status.is_null() {
        run.status = json!({"state":"idle","progress":{"done":0,"total":0}})
    }
    let enabled=sqlx::query_scalar::<_,bool>("SELECT coalesce((SELECT value FROM settings WHERE key='library.complete_releases'),'true') IN ('true','1')").fetch_one(&auth.db).await?;
    run.status["setting_enabled"] = json!(enabled);
    if parts.method == Method::GET {
        return Ok(id.ok(&run.status));
    }
    if parts.method == Method::DELETE {
        let cancel = run.stop.take().ok_or_else(invalid)?;
        run.generation += 1;
        let _ = cancel.send(());
        run.status["state"] = json!("cancelled");
        run.status["finished_at"] = json!(timestamp(Utc::now()));
        run.status["error_code"] = json!("JOB_CANCELLED");
        run.status["error"] = json!("The scan was cancelled.");
        return Ok(id.ok(&run.status));
    }
    if parts.uri.path().ends_with("/apply") {
        return Ok(id.ok(apply(&auth.db, &mut run).await?));
    }
    if run.stop.is_some() {
        return Err(AppError::new(Code::AlreadyExists, "Prüfung läuft bereits."));
    }
    let root = auth.library_root.clone().ok_or_else(internal)?;
    if !matches!(storage::guard(&root), "verified" | "disabled") {
        return Err(AppError::new(
            Code::StorageGuardMismatch,
            "Speicherkennung stimmt nicht überein.",
        ));
    }
    let auth = auth.shared().ok_or_else(internal)?;
    let mut stop = auth.events.stopped();
    let (cancel, cancelled) = oneshot::channel();
    let generation = run.generation + 1;
    *run = Run {
        generation,
        stop: Some(cancel),
        status: json!({"state":"scanning","setting_enabled":enabled,"progress":{"done":0,"total":0},"started_at":timestamp(Utc::now())}),
        ..Default::default()
    };
    tokio::spawn(async move {
        let result = tokio::select! {
        _=cancelled=>return,
        _=stop.wait_for(|s|*s)=>return,
        result=scan(&auth,&root,&state,generation)=>result
        };
        let mut run = state.0.lock().await;
        if run.generation != generation {
            return;
        }
        run.stop = None;
        let now = Utc::now();
        run.status["finished_at"] = json!(timestamp(now));
        match result {
            Ok((summary, targets)) => {
                run.targets = targets;
                let expires = now + chrono::Duration::hours(24);
                run.expires = Some(expires);
                run.status["expires_at"] = json!(timestamp(expires));
                run.status["state"] = json!("scanned");
                let n = summary.releases_examined + summary.releases_failed;
                run.status["progress"] = json!({"done":n,"total":n});
                run.status["result"] = json!(summary)
            }
            Err(e) => {
                run.status["state"] = json!("failed");
                run.status["error_code"] = json!(e.code.as_str());
                run.status["error"] = json!(e.message)
            }
        }
    });
    Ok(id.data(StatusCode::ACCEPTED, &run.status))
}
