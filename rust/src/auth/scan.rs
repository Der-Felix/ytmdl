pub(super) mod probe;
use super::{Auth, Result, internal, store::timestamp};
use axum::{
    http::{Method, request::Parts},
    response::Response,
};
use cap_std::fs::Dir;
use chrono::Utc;
use serde_json::{Value, json};
use sqlx::PgPool;
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Instant,
};
use ytmdl_server::{
    apperr::{AppError, Code},
    response::RequestId,
};

#[derive(Default)]
pub(super) struct Scans {
    running: Mutex<Option<Value>>,
    latest: Mutex<Option<Arc<Report>>>,
}
struct Report {
    head: Value,
    issues: Vec<Value>,
    orphans: HashMap<String, Stamp>,
}
#[derive(PartialEq, Eq, Clone, Copy)]
pub(super) struct Stamp(u64, u64, pub(super) u64, i64, i64);
#[cfg(unix)]
fn stamp(root: &Dir, path: &str) -> Option<Stamp> {
    use cap_std::fs::MetadataExt;
    let m = root.symlink_metadata(path).ok()?;
    m.is_file()
        .then_some(Stamp(m.dev(), m.ino(), m.len(), m.mtime(), m.mtime_nsec()))
}
#[cfg(not(unix))]
fn stamp(_: &Dir, _: &str) -> Option<Stamp> {
    None
}
fn invalid() -> AppError {
    AppError::new(Code::InvalidRequest, "Ungültige Scan-Anfrage.")
}
fn missing() -> AppError {
    AppError::new(Code::FileNotFound, "Scan-Eintrag nicht gefunden.")
}
fn key() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}
const BASE: &str = "/api/v1/library/scan";
pub(super) fn matches(method: &Method, path: &str) -> bool {
    cfg!(unix)
        && probe::program().is_some()
        && ((matches!(*method, Method::GET | Method::POST) && path == BASE)
            || (method == Method::DELETE
                && path
                    .strip_prefix("/api/v1/library/scan/issues/")
                    .is_some_and(|s| !s.is_empty() && !s.contains('/'))))
}
pub(super) fn walk(root: &Dir) -> io::Result<BTreeMap<String, Stamp>> {
    let mut pending = vec![PathBuf::new()];
    let mut paths = BTreeMap::new();
    while let Some(parent) = pending.pop() {
        let folder = if parent.as_os_str().is_empty() {
            Path::new(".")
        } else {
            &parent
        };
        for entry in root.read_dir(folder)? {
            let entry = entry?;
            let ty = entry.file_type()?;
            let raw = entry.file_name();
            let Some(name) = raw.to_str() else { continue };
            let path = parent.join(name);
            if ty.is_dir() {
                if !matches!(
                    name.trim().to_ascii_lowercase().as_str(),
                    ".ytmdl-trash"
                        | ".ytmdl-finalize"
                        | ".git"
                        | ".stversions"
                        | ".trash"
                        | ".trashes"
                        | ".fseventsd"
                        | ".spotlight-v100"
                        | "$recycle.bin"
                        | "system volume information"
                        | "@eadir"
                        | ".temporaryitems"
                ) {
                    pending.push(path)
                }
            } else if ty.is_file()
                && !name.trim().starts_with('.')
                && super::stream::mime(&path).is_some()
                && let Some(s) = path.to_str()
                && let Some(identity) = stamp(root, s)
            {
                paths.insert(s.to_owned(), identity);
            }
        }
    }
    Ok(paths)
}
fn empty() -> Value {
    json!({"id":"empty","status":"completed","started_at":"0001-01-01T00:00:00Z","duration_ms":0,"files_scanned":0,"issues":[],"warnings":null,
        "summary":{"total_files_scanned":0,"healthy":0,"missing_files":0,"orphan_files":0,"invalid_files":0,"metadata_mismatches":0,"duplicate_files":0}})
}
impl Scans {
    pub(super) fn health(&self) -> Option<(i64, i64)> {
        let guard = self.latest.lock().ok()?;
        let report = guard.as_ref()?;
        Some((
            report.head["summary"]["healthy"].as_i64()?,
            report.issues.len() as i64,
        ))
    }
    fn get(&self, parts: &Parts) -> Result<Value> {
        let params = url::form_urlencoded::parse(parts.uri.query().unwrap_or("").as_bytes())
            .collect::<HashMap<_, _>>();
        let number = |key: &str, default: usize| {
            params
                .get(key)
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
                .map_or(Ok(default), |s| s.parse::<usize>().map_err(|_| invalid()))
        };
        let limit = number("limit", 100)?.min(500);
        if limit == 0 {
            return Err(invalid());
        }
        let offset = number("offset", 0)?;
        let filter = params.get("status").map_or("", |s| s.trim());
        if let Some(head) = self.running.lock().map_err(|_| internal())?.clone() {
            return Ok(head);
        }
        let Some(report) = self.latest.lock().map_err(|_| internal())?.clone() else {
            return Ok(empty());
        };
        let mut head = report.head.clone();
        head["issues"] = Value::Array(
            report
                .issues
                .iter()
                .filter(|v| filter.is_empty() || v["status"] == filter)
                .skip(offset)
                .take(limit)
                .cloned()
                .collect(),
        );
        Ok(head)
    }
}
struct Running<'a>(&'a Scans);
impl Drop for Running<'_> {
    fn drop(&mut self) {
        if let Ok(mut slot) = self.0.running.lock() {
            *slot = None;
        }
    }
}
pub(super) async fn handle(auth: &Auth, parts: &Parts, id: &RequestId) -> Result<Response> {
    let scans = &auth.scans;
    if parts.method == Method::GET {
        return Ok(id.ok(scans.get(parts)?));
    }
    let root = auth.library_root.clone().ok_or_else(internal)?;
    if parts.method == Method::DELETE {
        let issue = parts.uri.path().rsplit('/').next().ok_or_else(missing)?;
        let report = scans
            .latest
            .lock()
            .map_err(|_| internal())?
            .clone()
            .ok_or_else(missing)?;
        let expected = report.orphans.get(issue).ok_or_else(missing)?;
        let path = report
            .issues
            .iter()
            .find(|v| v["id"] == issue)
            .and_then(|v| v["path"].as_str())
            .ok_or_else(missing)?;
        let mut tx = auth.db.begin().await?;
        sqlx::query("LOCK TABLE files, track_placements IN SHARE MODE")
            .execute(&mut *tx)
            .await?;
        if sqlx::query_scalar::<_,bool>("SELECT EXISTS(SELECT 1 FROM files WHERE path=$1 UNION ALL SELECT 1 FROM track_placements WHERE path=$1)").bind(path).fetch_one(&mut *tx).await?{return Err(invalid())}
        let path = path.to_owned();
        let expected = *expected;
        // Hold the catalogue lock through the unlink even on disconnect.
        tokio::task::spawn_blocking(move || {
            if stamp(&root, &path).ok_or_else(missing)? != expected {
                return Err(AppError::new(
                    Code::Conflict,
                    "Datei seit dem Scan verändert.",
                ));
            }
            root.remove_file(path).map_err(|_| internal())?;
            Ok(tx)
        })
        .await
        .map_err(|_| internal())??
        .commit()
        .await?;
        return Ok(id.ok(json!({"ok":true})));
    }
    let mut head = empty();
    let started = Instant::now();
    let scan_id = key();
    head["id"] = json!(scan_id);
    head["started_at"] = json!(timestamp(Utc::now()));
    head["status"] = json!("running");
    head["warnings"] = json!([]);
    {
        let mut slot = scans.running.lock().map_err(|_| internal())?;
        if let Some(existing) = slot.as_ref() {
            return Ok(id.ok(existing.clone()));
        }
        *slot = Some(head.clone());
    }
    let _guard = Running(scans);
    auth.events.scan(&scan_id, true);
    let result = run(&auth.db, root, &mut head).await;
    head["duration_ms"] = json!(started.elapsed().as_millis());
    head["finished_at"] = json!(timestamp(Utc::now()));
    let (issues, orphans) = match result {
        Ok(data) => {
            head["status"] = json!("completed");
            data
        }
        Err(err) => {
            head["status"] = json!("failed");
            head["warnings"] = json!(["Scan fehlgeschlagen."]);
            *scans.latest.lock().map_err(|_| internal())? = Some(Arc::new(Report {
                head,
                issues: vec![],
                orphans: HashMap::new(),
            }));
            return Err(err);
        }
    };
    *scans.latest.lock().map_err(|_| internal())? = Some(Arc::new(Report {
        head: head.clone(),
        issues: issues.clone(),
        orphans,
    }));
    head["issues"] = if issues.is_empty() {
        Value::Null
    } else {
        Value::Array(issues)
    };
    auth.events.scan(&scan_id, false);
    Ok(id.ok(head))
}

async fn run(
    db: &PgPool,
    root: Arc<Dir>,
    head: &mut Value,
) -> Result<(Vec<Value>, HashMap<String, Stamp>)> {
    let program = probe::program()
        .filter(|v| v.is_file())
        .ok_or_else(internal)?;
    let dir = root.clone();
    let mut disk = tokio::task::spawn_blocking(move || walk(&dir))
        .await
        .map_err(|_| internal())?
        .map_err(|_| internal())?;
    let mut tx = db.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
        .execute(&mut *tx)
        .await?;
    let placed: HashSet<String> = sqlx::query_scalar("SELECT path FROM track_placements")
        .fetch_all(&mut *tx)
        .await?
        .into_iter()
        .collect();
    disk.retain(|p, _| !placed.contains(p));
    let rows=sqlx::query_as::<_,(String,String)>("SELECT f.path,jsonb_build_object('track_id',t.id,'title',t.title,'artists',t.artists_json,
        'album',t.album,'track_number',t.track_number,'disc_number',t.disc_number,'year',t.year,'isrc',t.isrc,'release_id',t.release_id,
        'duplicate',t.id IS NOT NULL AND count(*) OVER(PARTITION BY t.id)>1)::text FROM files f LEFT JOIN tracks t ON f.track_id=t.id").fetch_all(&mut *tx).await?;
    tx.commit().await?;
    let mut files = BTreeMap::new();
    for (path, raw) in rows {
        files.insert(
            path,
            serde_json::from_str::<Value>(&raw).map_err(|_| internal())?,
        );
    }
    let mut issues = Vec::new();
    let mut orphans = HashMap::new();
    head["files_scanned"] = json!(disk.len());
    let summary = &mut head["summary"];
    summary["total_files_scanned"] = json!(disk.len());
    let mut jobs = tokio::task::JoinSet::new();
    let mut iter = disk.into_iter();
    loop {
        while jobs.len() < 4 {
            let Some((path, identity)) = iter.next() else {
                break;
            };
            let entry = files.remove(&path);
            let dir = root.clone();
            let exe = program.clone();
            jobs.spawn(async move {
                let tags = probe::probe(dir, path.clone(), &exe).await;
                (path, identity, entry, tags)
            });
        }
        let Some(next) = jobs.join_next().await else {
            break;
        };
        let (path, identity, entry, tags) = next.map_err(|_| internal())?;
        let tagged = path.to_ascii_lowercase();
        let tagged = tagged.ends_with(".opus") || tagged.ends_with(".ogg");
        let (status, counter, details) = if entry.is_none() {
            let mut detail =
                "File exists on disk but is not registered in the database catalog.".to_owned();
            if tagged && let Some(isrc) = tags.as_ref().and_then(|v| v.get("isrc")) {
                detail.push_str(&format!(" (embedded ISRC: {isrc})"))
            }
            ("orphan_file", "orphan_files", detail)
        } else if tags.is_none() {
            (
                "invalid_file",
                "invalid_files",
                "Audio file cannot be parsed or carries no playable audio stream.".into(),
            )
        } else if entry.as_ref().is_some_and(|t| t["duplicate"] == true) {
            (
                "duplicate_file",
                "duplicate_files",
                "Multiple database records reference this physical file or track.".into(),
            )
        } else {
            let changes = match (&entry, &tags) {
                (Some(t), Some(tags)) if tagged && t["track_id"].is_string() => {
                    probe::mismatches(t, tags)
                }
                _ => vec![],
            };
            if changes.is_empty() {
                increment(summary, "healthy");
                continue;
            }
            (
                "metadata_mismatch",
                "metadata_mismatches",
                format!("Metadata mismatch in fields: {}", changes.join(", ")),
            )
        };
        increment(summary, counter);
        let issue = issue(status, &path, &details, entry.as_ref());
        if entry.is_none() {
            orphans.insert(
                issue["id"].as_str().ok_or_else(internal)?.to_owned(),
                identity,
            );
        }
        issues.push(issue);
    }
    for (path, entry) in files {
        increment(summary, "missing_files");
        issues.push(issue(
            "missing_file",
            &path,
            "Database record exists, but file is missing from library storage.",
            Some(&entry),
        ));
    }
    issues.sort_by(|a, b| a["path"].as_str().cmp(&b["path"].as_str()));
    Ok((issues, orphans))
}
fn increment(summary: &mut Value, name: &str) {
    summary[name] = json!(summary[name].as_u64().unwrap_or_default() + 1);
}
fn issue(status: &str, path: &str, details: &str, entry: Option<&Value>) -> Value {
    let mut result = json!({"id":key(),"status":status,"path":path,"details":details});
    if let Some(t) = entry
        && t["track_id"].is_string()
    {
        result["track_id"] = t["track_id"].clone();
        let title = t["title"].as_str().unwrap_or_default();
        if !title.is_empty() {
            result["track_title"] = json!(title)
        }
        let artist = t["artists"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::trim)
            .find(|v| !v.is_empty())
            .unwrap_or("Unknown Artist");
        result["artist_name"] = json!(artist);
        if status == "missing_file" && t["release_id"].as_str().is_some_and(|s| !s.is_empty()) {
            result["release_id"] = t["release_id"].clone()
        }
        if status == "metadata_mismatch" {
            result["expected"] = json!(format!("{artist} - {}", title.trim()))
        }
    }
    result
}
