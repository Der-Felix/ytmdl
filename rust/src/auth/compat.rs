use super::{Auth, Result, decode, internal};
use axum::{body::Body, http::HeaderMap, response::Response};
use cap_std::fs::Dir;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::{PgPool, Row};
use std::{
    collections::HashSet,
    io::ErrorKind,
    path::{Component, Path, PathBuf},
    sync::Arc,
};
use tokio::sync::Mutex;
use ytmdl_server::{
    apperr::{AppError, Code},
    layout::{Scheme, TrackPath, album_artist},
    response::RequestId,
};

#[derive(Serialize, Clone)]
struct Issue {
    id: String,
    kind: &'static str,
    track_id: String,
    title: String,
    from: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    to: String,
    #[serde(skip_serializing_if = "str::is_empty")]
    detail: &'static str,
    #[serde(skip)]
    file: String,
    #[serde(skip)]
    updated: DateTime<Utc>,
    #[serde(skip)]
    track_updated: DateTime<Utc>,
}
#[derive(Default)]
pub(super) struct Reports(Mutex<Option<Arc<Vec<Issue>>>>);
fn invalid() -> AppError {
    AppError::new(
        Code::InvalidRequest,
        "Kompatibilitätsprüfung und bestätigte Auswahl erforderlich.",
    )
}
pub(super) async fn report(auth: &Auth, id: &RequestId) -> Result<Response> {
    let root = auth.library_root.clone().ok_or_else(internal)?;
    let mut latest = auth.reports.0.lock().await;
    let rows=sqlx::query("SELECT t.id,t.title,t.artists_json::text AS credits,t.album,t.album_artist,t.track_number,t.track_total,
        t.disc_number,t.disc_total,t.year,t.lyrics_state,t.updated_at AS track_updated,coalesce(r.release_type,'') AS kind,
        f.id AS file,f.path,f.updated_at FROM tracks t JOIN files f ON f.track_id=t.id LEFT JOIN releases r ON t.release_id=r.id
        ORDER BY t.title,t.id,CASE WHEN t.duration_ms<=0 THEN 0 WHEN f.duration_ms<=0 THEN 1
        WHEN abs(f.duration_ms::bigint-t.duration_ms::bigint)<=15000 THEN 0 ELSE 2 END,f.path").fetch_all(&auth.db).await?;
    let count = rows.len();
    let issues = tokio::task::spawn_blocking(move || -> Result<Vec<Issue>> {
        let mut issues = Vec::new();
        for row in rows {
            let credits: Vec<String> =
                serde_json::from_str(row.try_get("credits")?).unwrap_or_default();
            let artist = album_artist(row.try_get("album_artist")?, &credits);
            let primary = credits
                .iter()
                .map(|s| s.trim())
                .find(|s| !s.is_empty())
                .unwrap_or("Unknown Artist");
            let title = row.try_get::<&str, _>("title")?.trim();
            let title = if title.is_empty() {
                "Unknown Title"
            } else {
                title
            };
            let album = row.try_get::<&str, _>("album")?.trim();
            let layout = TrackPath {
                artist: &artist,
                album: if album.is_empty() { title } else { album },
                title,
                kind: row.try_get("kind")?,
                year: row.try_get("year")?,
                disc: row.try_get("disc_number")?,
                discs: row.try_get("disc_total")?,
                number: row.try_get("track_number")?,
            };
            let from = Path::new(row.try_get::<&str, _>("path")?);
            let dest = Scheme::Fullwidth.relative(
                &layout,
                from.extension()
                    .and_then(|v| v.to_str())
                    .unwrap_or_default(),
            );
            let mut add = |kind, to, detail| -> Result<()> {
                issues.push(Issue {
                    id: uuid::Uuid::new_v4().simple().to_string(),
                    kind,
                    track_id: row.try_get("id")?,
                    title: format!("{primary} - {title}"),
                    from: row.try_get("path")?,
                    to,
                    detail,
                    file: row.try_get("file")?,
                    updated: row.try_get("updated_at")?,
                    track_updated: row.try_get("track_updated")?,
                });
                Ok(())
            };
            if Path::new(&dest) != from {
                let kind = if from.parent() == Path::new(&dest).parent() {
                    "multidisc_name"
                } else {
                    "artist_folder"
                };
                add(kind, dest, "")?;
            }
            if layout.discs <= 0 || row.try_get::<i32, _>("track_total")? <= 0 {
                add(
                    "missing_totals",
                    String::new(),
                    "TRACKTOTAL or DISCTOTAL is missing. Retagging the track fixes it.",
                )?;
            }
            if !matches!(
                row.try_get::<&str, _>("lyrics_state")?,
                "available_plain" | "available_synced" | "instrumental" | "not_found"
            ) && root.metadata(from).is_ok_and(|m| m.is_file())
                && ["lrc", "txt"].iter().all(|ext| {
                    root.symlink_metadata(from.with_extension(ext))
                        .is_err_and(|e| e.kind() == ErrorKind::NotFound)
                })
            {
                add(
                    "missing_lyrics",
                    String::new(),
                    "No lyrics have been looked for yet.",
                )?;
            }
        }
        Ok(issues)
    })
    .await
    .map_err(|_| internal())??;
    let data = json!({"files_scanned":count,"issues":(!issues.is_empty()).then_some(&issues)});
    *latest = Some(Arc::new(issues));
    Ok(id.ok(data))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Selection {
    confirm: bool,
    issue_ids: Vec<String>,
}

pub(super) async fn apply(
    auth: &Auth,
    headers: &HeaderMap,
    body: Body,
    id: &RequestId,
) -> Result<Response> {
    let request: Selection = decode(headers, body).await?;
    let requested = request.issue_ids.len();
    if !request.confirm || requested == 0 {
        return Err(invalid());
    }
    let wanted: HashSet<_> = request.issue_ids.into_iter().collect();
    let report = auth.reports.0.lock().await.clone().ok_or_else(invalid)?;
    let root = auth.library_root.clone().ok_or_else(internal)?;
    let (mut moved, mut skipped) = (0, 0);
    let mut warnings = Vec::new();
    for issue in report.iter().filter(|v| wanted.contains(&v.id)) {
        if issue.to.is_empty() {
            skipped += 1;
            continue;
        }
        // Finish a started filesystem transaction even if the HTTP client disconnects.
        let result = tokio::spawn(relocate(auth.db.clone(), root.clone(), issue.clone()))
            .await
            .map_err(|_| internal())?;
        match result {
            Ok(clean) => {
                moved += 1;
                if !clean {
                    warnings.push(format!("{}: Alte Dateiverknüpfung prüfen.", issue.title))
                }
            }
            Err(_) => {
                skipped += 1;
                warnings.push(format!(
                    "{}: Verschieben fehlgeschlagen. Katalog und Pfade prüfen.",
                    issue.title
                ))
            }
        }
    }
    let mut result = json!({"requested":requested,"moved":moved,"skipped":skipped});
    if !warnings.is_empty() {
        result["warnings"] = json!(warnings)
    }
    Ok(id.ok(result))
}

async fn relocate(db: PgPool, root: Arc<Dir>, issue: Issue) -> Result<bool> {
    let mut tx = db.begin().await?;
    let valid=sqlx::query_scalar::<_,String>("SELECT f.id FROM files f JOIN tracks t ON f.track_id=t.id
        WHERE f.id=$1 AND f.path=$2 AND f.updated_at=$3 AND t.id=$4 AND t.updated_at=$5 AND NOT EXISTS(
        SELECT 1 FROM jobs WHERE type='track' AND target_id=t.id AND status NOT IN ('completed','failed','cancelled'))
        FOR UPDATE OF f,t").bind(&issue.file).bind(&issue.from).bind(issue.updated).bind(&issue.track_id).bind(issue.track_updated)
        .fetch_optional(&mut *tx).await?;
    if valid.is_none() {
        return Err(invalid());
    }
    sqlx::query("UPDATE files SET path=$1,updated_at=now() WHERE id=$2")
        .bind(&issue.to)
        .bind(&issue.file)
        .execute(&mut *tx)
        .await?;
    let dir = root.clone();
    let links = tokio::task::spawn_blocking(move || {
        stage(&dir, Path::new(&issue.from), Path::new(&issue.to))
    })
    .await
    .map_err(|_| internal())??;
    // Keep originals through COMMIT. Even an ambiguous connection failure
    // leaves a readable copy at either possible catalogue location.
    tx.commit().await?;
    tokio::task::spawn_blocking(move || {
        let mut clean = true;
        for (src, dst) in links {
            if !same(&root, &src, &dst) || root.remove_file(&src).is_err() {
                clean = false
            }
        }
        clean
    })
    .await
    .map_err(|_| internal())
}

#[cfg(unix)]
fn same(root: &Dir, a: &Path, b: &Path) -> bool {
    use cap_std::fs::MetadataExt;
    match (root.symlink_metadata(a), root.symlink_metadata(b)) {
        (Ok(a), Ok(b)) => a.is_file() && b.is_file() && a.dev() == b.dev() && a.ino() == b.ino(),
        _ => false,
    }
}
#[cfg(not(unix))]
fn same(_: &Dir, _: &Path, _: &Path) -> bool {
    false
}

fn stage(root: &Dir, from: &Path, to: &Path) -> Result<Vec<(PathBuf, PathBuf)>> {
    if !from
        .components()
        .chain(to.components())
        .all(|v| matches!(v, Component::Normal(_)))
        || !root.symlink_metadata(from).is_ok_and(|m| m.is_file())
    {
        return Err(invalid());
    }
    let mut planned = vec![(from.to_owned(), to.to_owned())];
    for ext in ["lrc", "txt"] {
        let source = from.with_extension(ext);
        match root.symlink_metadata(&source) {
            Ok(m) if m.is_file() => planned.push((source, to.with_extension(ext))),
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            _ => return Err(invalid()),
        }
    }
    root.create_dir_all(to.parent().ok_or_else(invalid)?)
        .map_err(|_| invalid())?;
    for (i, (src, dst)) in planned.iter().enumerate() {
        if root.hard_link(src, root, dst).is_err() || !same(root, src, dst) {
            for (a, b) in planned[..i].iter().rev() {
                if same(root, a, b) {
                    let _ = root.remove_file(b);
                }
            }
            return Err(invalid());
        }
    }
    Ok(planned)
}
