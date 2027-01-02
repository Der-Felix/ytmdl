//! Repair provider artwork without replacing existing custom sidecars.
use super::{
    Auth, Result, completion, deezer, internal, retag, runtime::Backend, storage, trash,
    worker::extras,
};
use axum::{
    body::{Body, Bytes, to_bytes},
    http::{Request, request::Parts},
    response::Response,
};
use cap_std::fs::{Dir, OpenOptions};
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::Row;
use std::{
    io::{Read, Write},
    net::IpAddr,
    sync::Arc,
};
use ytmdl_server::{
    apperr::{AppError, Code},
    layout::{Scheme, TrackPath},
    response::RequestId,
};

fn parse(path: &str) -> Option<(&str, bool)> {
    let parts = path
        .strip_prefix("/api/v1/library/")?
        .split('/')
        .collect::<Vec<_>>();
    let (key, action) = match parts.as_slice() {
        ["releases", k, "artwork", a] if !k.is_empty() => (*k, *a),
        ["artwork", a] => ("", *a),
        _ => return None,
    };
    match action {
        "preview" => Some((key, false)),
        "refresh" => Some((key, true)),
        _ => None,
    }
}
pub(super) fn matches(path: &str) -> bool {
    parse(path).is_some()
}
fn invalid() -> AppError {
    AppError::new(
        Code::InvalidRequest,
        "Specify an artist or up to 500 releases.",
    )
}
#[derive(Default, Deserialize)]
#[serde(default)]
struct Batch {
    artist_id: String,
    release_ids: Vec<String>,
}

fn publish(root: &Dir, path: &str, data: &[u8]) -> Result<()> {
    let (dir, name) = trash::restore::destination(root, path)?;
    let tmp = format!(".ytmdl-{}.tmp", uuid::Uuid::new_v4());
    let mut file = dir
        .open_with(&tmp, OpenOptions::new().create_new(true).write(true))
        .map_err(|_| internal())?;
    let result = (|| {
        file.write_all(data)
            .and_then(|_| file.sync_all())
            .map_err(|_| internal())?;
        if let Err(e) = dir.hard_link(&tmp, &dir, &name) {
            if e.kind() != std::io::ErrorKind::AlreadyExists {
                return Err(internal());
            }
            let meta = dir.symlink_metadata(&name).map_err(|_| internal())?;
            if !meta.is_file() || meta.len() != data.len() as u64 {
                return Err(internal());
            }
            let mut old = Vec::new();
            retag::open(&dir, &name)?
                .take(meta.len() + 1)
                .read_to_end(&mut old)
                .map_err(|_| internal())?;
            if old != data {
                return Err(internal());
            }
        }
        Ok(())
    })();
    let _ = dir.remove_file(tmp);
    result
}
struct Plan {
    preview: Value,
    tracks: Vec<String>,
    revision: String,
}
async fn lookup(auth: &Auth, provider: &str, source: &str) -> Result<String> {
    if provider == "deezer" && completion::native(auth, provider) {
        return deezer::cover(auth.deezer.as_ref().ok_or_else(internal)?, source).await;
    }
    // shortcut: also reads the track list, add a release-only lookup if large batches get slow.
    completion::album(auth, provider, source).await?["release"]["cover_url"]
        .as_str()
        .filter(|url| !url.trim().is_empty())
        .map(str::to_owned)
        .ok_or_else(|| AppError::new(Code::ProviderUnavailable, "Cover metadata unavailable."))
}
async fn preview(auth: &Auth, root: &Dir, key: &str) -> Result<Plan> {
    let row=sqlx::query("SELECT provider,source_id,cover_url,year,release_type,updated_at::text AS revision,
 coalesce(nullif(trim(title),''),'Unknown Album') AS title,coalesce(nullif(trim(album_artist),''),nullif(trim(artists_json->>0),''),'Unknown Artist') AS artist
 FROM releases WHERE id=$1").bind(key).fetch_optional(&auth.db).await?.ok_or_else(||AppError::new(Code::ReleaseNotFound,"Release not found."))?;
    let provider: &str = row.try_get("provider")?;
    let source: &str = row.try_get("source_id")?;
    let current: &str = row.try_get("cover_url")?;
    let title: &str = row.try_get("title")?;
    let artist: &str = row.try_get("artist")?;
    let path = Scheme::Fullwidth.relative(
        &TrackPath {
            artist,
            album: title,
            year: row.try_get("year")?,
            kind: row.try_get("release_type")?,
            title: "cover",
            ..Default::default()
        },
        ".jpg",
    );
    let exists = root.symlink_metadata(&path).is_ok_and(|m| m.is_file());
    let rows=sqlx::query_as::<_,(String,Option<String>)>("SELECT t.id,f.path FROM tracks t LEFT JOIN files f ON f.track_id=t.id WHERE t.release_id=$1 ORDER BY t.disc_number,t.track_number,t.id,f.id").bind(key).fetch_all(&auth.db).await?;
    let mut tracks = Vec::new();
    let mut files = Vec::new();
    for (track, file) in rows {
        if tracks.last() != Some(&track) {
            tracks.push(track)
        }
        if let Some(name) = file
            && root.symlink_metadata(&name).is_ok_and(|m| m.is_file())
        {
            files.push(name)
        }
    }
    let mut value = json!({"release_id":key,"release_title":title,"artist_name":artist,"provider":provider,"source_id":source,"current_cover_url":current,"cover_path":path,"cover_exists":exists,"tracks_affected":tracks.len(),"audio_files":files,"status":"NEEDS_REFRESH"});
    match lookup(auth, provider, source).await {
        Ok(url) => {
            if exists && url == current {
                value["status"] = json!("ALREADY_CORRECT");
                value["message"] = json!("Artwork and cover.jpg are already up-to-date.")
            }
            value["new_cover_url"] = json!(url);
        }
        Err(_) => {
            value["status"] = json!("PROVIDER_FAILED");
            value["message"] = json!("Cover metadata unavailable.")
        }
    }
    Ok(Plan {
        preview: value,
        tracks,
        revision: row.try_get("revision")?,
    })
}
async fn apply(auth: &Auth, root: Arc<Dir>, plan: Plan) -> Result<Value> {
    let p = plan.preview;
    let key = p["release_id"].as_str().ok_or_else(internal)?;
    let url = p["new_cover_url"].as_str().unwrap_or_default();
    let path = p["cover_path"].as_str().ok_or_else(internal)?;
    let mut out = json!({"release_id":key,"release_title":p["release_title"],"new_cover_url":url,"cover_path":path,"cover_written":false,"tracks_repaired":0,"tracks_failed":0,"status":p["status"]});
    if p["status"] != "NEEDS_REFRESH" {
        out["message"] = p["message"].clone();
        return Ok(out);
    }
    let image = if p["provider"] == "deezer" {
        auth.deezer.as_ref().ok_or_else(internal)?.image(url).await
    } else {
        extras::jpeg(auth, url).await
    };
    let Ok(data) = image else {
        out["status"] = json!("IMAGE_INVALID");
        return Ok(out);
    };
    storage::check(root.clone()).await?;
    let mut tx = auth.db.begin().await?;
    let locked = sqlx::query_scalar::<_, String>(
        "SELECT updated_at::text FROM releases WHERE id=$1 FOR UPDATE",
    )
    .bind(key)
    .fetch_optional(&mut *tx)
    .await?;
    if locked.as_ref() != Some(&plan.revision) {
        out["status"] = json!("FAILED");
        return Ok(out);
    }
    let dir = root.clone();
    let name = path.to_owned();
    let bytes = data.clone();
    if tokio::task::spawn_blocking(move || publish(&dir, &name, &bytes))
        .await
        .map_err(|_| internal())?
        .is_err()
    {
        out["status"] = json!("FAILED");
        out["message"] = json!("Unable to install cover without overwriting existing artwork.");
        return Ok(out);
    }
    tx.commit().await?;
    out["cover_written"] = json!(true);
    let mut failed = 0;
    for track in &plan.tracks {
        let tx = auth.db.begin().await?;
        if tokio::spawn(retag::rewrite(
            tx,
            root.clone(),
            track.clone(),
            None,
            Some((key.into(), data.clone())),
        ))
        .await
        .map_err(|_| internal())?
        .is_err()
        {
            failed += 1
        }
    }
    out["tracks_repaired"] = json!(plan.tracks.len() - failed);
    out["tracks_failed"] = json!(failed);
    out["status"] = json!("PARTIALLY_FAILED");
    if failed == 0 {
        let mut tx = auth.db.begin().await?;
        let updated = sqlx::query(
            "UPDATE releases SET cover_url=$2,updated_at=now() WHERE id=$1 AND updated_at::text=$3",
        )
        .bind(key)
        .bind(url)
        .bind(plan.revision)
        .execute(&mut *tx)
        .await?;
        if updated.rows_affected() != 1 {
            return Ok(out);
        }
        let mut expected = plan.tracks;
        expected.sort();
        let actual = sqlx::query_scalar::<_, String>(
            "SELECT id FROM tracks WHERE release_id=$1 ORDER BY id COLLATE \"C\" FOR UPDATE",
        )
        .bind(key)
        .fetch_all(&mut *tx)
        .await?;
        if actual != expected {
            return Ok(out);
        }
        sqlx::query("UPDATE tracks SET cover_url=$2,updated_at=now() WHERE release_id=$1")
            .bind(key)
            .bind(url)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        out["status"] = json!("APPLIED");
    }
    Ok(out)
}

pub(super) async fn handle(
    auth: &Auth,
    ip: IpAddr,
    parts: &Parts,
    body: Body,
    id: &RequestId,
) -> Result<Response> {
    let (key, refresh) = parse(parts.uri.path()).ok_or_else(invalid)?;
    let root = auth.library_root.clone().ok_or_else(internal)?;
    let raw: Bytes = to_bytes(body, 1 << 20).await.map_err(|_| invalid())?;
    let keys = if key.is_empty() {
        let batch: Batch = super::decode(&parts.headers, Body::from(raw.clone())).await?;
        if batch.release_ids.len() > 500 {
            return Err(invalid());
        }
        if !batch.release_ids.is_empty() {
            batch.release_ids
        } else if !batch.artist_id.trim().is_empty() {
            sqlx::query_scalar::<_, String>(
                "SELECT id FROM releases WHERE artist_id=$1 ORDER BY year DESC,title,id LIMIT 500",
            )
            .bind(batch.artist_id)
            .fetch_all(&auth.db)
            .await?
        } else {
            return Err(invalid());
        }
    } else {
        vec![key.to_owned()]
    };
    let providers =
        sqlx::query_as::<_, (String, String)>("SELECT id,provider FROM releases WHERE id=ANY($1)")
            .bind(&keys)
            .fetch_all(&auth.db)
            .await?;
    // Without Go, a release of an unavailable provider reports that itself.
    if !matches!(auth.scheduler, Some(Backend::Local(_)))
        && providers.iter().any(|(_, p)| !completion::native(auth, p))
    {
        return Ok(auth
            .scheduler
            .as_ref()
            .ok_or_else(internal)?
            .forward(
                (ip, 0).into(),
                Request::from_parts(parts.clone(), Body::from(raw)),
            )
            .await);
    }
    if refresh {
        storage::check(root.clone()).await?
    }
    let mut results = Vec::new();
    for target in keys {
        if key.is_empty() && !providers.iter().any(|(id, _)| id == &target) {
            continue;
        }
        let plan = preview(auth, &root, &target).await?;
        let value = if refresh {
            apply(auth, root.clone(), plan).await?
        } else {
            plan.preview
        };
        if !key.is_empty() {
            return Ok(id.ok(value));
        }
        results.push(value);
    }
    Ok(id.ok(results))
}
