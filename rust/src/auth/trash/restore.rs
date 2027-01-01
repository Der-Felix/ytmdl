use super::{
    AppError, Arc, Auth, Code, Dir, Entry, RequestId, Response, Result, child, conflict, internal,
    storage, unavailable, verify,
};
use serde_json::Value;
use sqlx::{PgConnection, PgPool};
use std::path::{Component, Path};
use ytmdl_server::layout::{Scheme, TrackPath};
#[path = "metadata.rs"]
mod metadata;

pub(in crate::auth) fn key(path: &str) -> Option<&str> {
    path.strip_prefix("/api/v1/library/trash/")?
        .strip_suffix("/restore")
        .filter(|s| !s.is_empty() && !s.contains('/'))
}
async fn retarget(
    conn: &mut PgConnection,
    root: &Dir,
    doc: &mut Value,
    entries: &mut [Entry],
) -> Result<()> {
    let t = &doc["track"];
    let Some(release) = t["release_id"].as_str() else {
        return Ok(());
    };
    let (artist,album,year,kind,current)=sqlx::query_as::<_,(String,String,i32,String,bool)>("SELECT COALESCE(NULLIF(trim(album_artist),''),artists_json->>0,''),title,year,release_type,coalesce((SELECT value FROM settings WHERE key='library.naming_scheme'),'')='2' FROM releases WHERE id=$1")
 .bind(release).fetch_optional(&mut *conn).await?.ok_or_else(conflict)?;
    let name = t["title"].as_str().unwrap_or_default().to_owned();
    let int = |k: &str| t[k].as_i64().unwrap_or_default() as i32;
    let path = TrackPath {
        artist: &artist,
        album: &album,
        year,
        kind: &kind,
        title: &name,
        disc: int("disc_number"),
        discs: int("disc_total"),
        number: int("track_number"),
    };
    for f in doc["files"].as_array_mut().ok_or_else(conflict)? {
        let old = f["path"].as_str().ok_or_else(conflict)?;
        let file = Path::new(old);
        if !current && file.parent().is_some_and(|p| root.is_dir(p)) {
            continue;
        }
        let ext = file
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or_default();
        let legacy = Scheme::Legacy.relative(&path, ext);
        let mut target = Scheme::Fullwidth.relative(&path, ext);
        if old != legacy {
            let Some(stem) = file.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            let Some((_, suffix)) = stem.rsplit_once(" [source-") else {
                continue;
            };
            let Some(hash) = suffix.strip_suffix(']') else {
                continue;
            };
            if hash.len() != 16 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
                continue;
            }
            let append = |s: &str| {
                let at = s.rfind('.').unwrap_or(s.len());
                format!("{} [source-{hash}]{}", &s[..at], &s[at..])
            };
            if old != append(&legacy) {
                continue;
            }
            target = append(&target);
        }
        if target == old {
            continue;
        }
        for e in entries.iter_mut() {
            if e.original == old {
                e.original = target.clone();
                continue;
            }
            for sidecar in ["txt", "lrc"] {
                if Path::new(&e.original) == file.with_extension(sidecar) {
                    e.original = Path::new(&target)
                        .with_extension(sidecar)
                        .to_str()
                        .ok_or_else(unavailable)?
                        .to_owned()
                }
            }
        }
        f["path"] = Value::String(target);
    }
    Ok(())
}

#[cfg(unix)]
pub(in crate::auth) fn same(a: &Dir, src: &str, b: &Dir, dst: &str) -> bool {
    use cap_std::fs::MetadataExt;
    matches!((a.symlink_metadata(src),b.symlink_metadata(dst)),(Ok(x),Ok(y)) if x.is_file()&&y.is_file()&&x.dev()==y.dev()&&x.ino()==y.ino())
}
#[cfg(not(unix))]
pub(in crate::auth) fn same(_: &Dir, _: &str, _: &Dir, _: &str) -> bool {
    false
}

pub(in crate::auth) fn destination(root: &Dir, path: &str) -> Result<(Dir, String)> {
    let mut parts = Path::new(path).components();
    let Some(Component::Normal(file)) = parts.next_back() else {
        return Err(unavailable());
    };
    let mut dir = root.try_clone().map_err(|_| unavailable())?;
    for part in parts {
        let Component::Normal(name) = part else {
            return Err(unavailable());
        };
        let name = name
            .to_str()
            .filter(|v| !v.starts_with(".ytmdl-"))
            .ok_or_else(unavailable)?;
        if child(&dir, name)?.is_none() {
            dir.create_dir(name).map_err(|_| unavailable())?
        }
        dir = child(&dir, name)?.ok_or_else(unavailable)?;
    }
    Ok((
        dir,
        file.to_str()
            .filter(|n| !n.starts_with(".ytmdl-"))
            .ok_or_else(unavailable)?
            .to_owned(),
    ))
}
// Keep the stored link until the SQL transaction commits. Interrupted work
// leaves a usable entry and a retry recognizes the matching inode.
fn link(root: &Dir, entries: &[Entry]) -> Result<()> {
    let mut added = Vec::new();
    for e in entries {
        let result = (|| {
            let (src, name) = verify(root, e)?.ok_or_else(unavailable)?;
            let (dir, file) = destination(root, &e.original)?;
            if same(&src, &name, &dir, &file) {
                return Ok(());
            }
            src.hard_link(&name, &dir, &file).map_err(|_| conflict())?;
            if !same(&src, &name, &dir, &file) {
                return Err(unavailable());
            }
            added.push((src, name, dir, file));
            Ok(())
        })();
        if let Err(err) = result {
            for (src, name, dir, file) in added {
                if same(&src, &name, &dir, &file) {
                    let _ = dir.remove_file(file);
                }
            }
            return Err(err);
        }
    }
    Ok(())
}
fn validate(doc: &Value, track: &str, entries: &[Entry]) -> Result<()> {
    if doc["track"]["id"] != track {
        return Err(conflict());
    }
    let mut files: Vec<_> = doc["files"]
        .as_array()
        .ok_or_else(conflict)?
        .iter()
        .collect();
    if let Some(placements) = doc["placements"].as_array() {
        files.extend(placements.iter());
    }
    if files.iter().any(|f| f["track_id"] != track)
        || entries.iter().any(|e| {
            !files.iter().filter_map(|f| f["path"].as_str()).any(|p| {
                p == e.original
                    || ["lrc", "txt"]
                        .iter()
                        .any(|ext| Path::new(p).with_extension(ext) == Path::new(&e.original))
            })
        })
    {
        return Err(conflict());
    }
    Ok(())
}
async fn restore(pool: PgPool, root: Arc<Dir>, id: String) -> Result<()> {
    storage::check(root.clone()).await?;
    let mut tx = pool.begin().await?;
    let (track, state, payload, raw) = sqlx::query_as::<_, (String, String, String, String)>(
        "SELECT track_id,state,payload::text,moves::text FROM library_trash WHERE id=$1 FOR UPDATE",
    )
    .bind(&id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| AppError::new(Code::TrackNotFound, "Eintrag nicht gefunden."))?;
    if state != "ready" {
        return Err(conflict());
    }
    let mut doc: Value = serde_json::from_str(&payload).map_err(|_| conflict())?;
    if doc["track"]["id"] != track {
        return Err(conflict());
    }
    let mut entries: Vec<Entry> = serde_json::from_str(&raw).map_err(|_| unavailable())?;
    retarget(&mut tx, &root, &mut doc, &mut entries).await?;
    validate(&doc, &track, &entries)?;
    let data = doc.to_string();
    metadata::check(&mut tx, &data, &track).await?;
    metadata::insert(&mut tx, &data, &track).await?;
    // Retain the cleanup journal until all stored links have been removed.
    // Once committed, the restored originals own the data. A crash here can
    // be resumed by the purge path without restoring the same rows twice.
    sqlx::query("UPDATE library_trash SET state='purging' WHERE id=$1")
        .bind(&id)
        .execute(&mut *tx)
        .await?;
    let entries = Arc::new(entries);
    let copy = entries.clone();
    let dir = root.clone();
    tokio::task::spawn_blocking(move || link(&dir, &copy))
        .await
        .map_err(|_| internal())??;
    tx.commit().await?;
    let cleaned = tokio::task::spawn_blocking(move || {
        for e in entries.iter() {
            match verify(&root, e) {
                Ok(None) => continue,
                Ok(Some((src, name))) => {
                    let Ok((dir, file)) = destination(&root, &e.original) else {
                        return false;
                    };
                    if !same(&src, &name, &dir, &file) || src.remove_file(name).is_err() {
                        return false;
                    }
                }
                Err(_) => return false,
            }
        }
        true
    })
    .await
    .unwrap_or(false);
    if !cleaned
        || sqlx::query("DELETE FROM library_trash WHERE id=$1 AND state='purging'")
            .bind(&id)
            .execute(&pool)
            .await
            .is_err()
    {
        eprintln!("restored track has pending trash cleanup");
    }
    Ok(())
}
pub(in crate::auth) async fn handle(auth: &Auth, path: &str, id: &RequestId) -> Result<Response> {
    let key = key(path).ok_or_else(internal)?.to_owned();
    let root = auth.library_root.clone().ok_or_else(internal)?;
    tokio::spawn(restore(auth.db.clone(), root, key))
        .await
        .map_err(|_| internal())??;
    Ok(id.no_content())
}

// Older Go journals may have stopped between hard linking and unlinking.
// Never infer completion from an unrelated file at the destination.
fn recover_files(root: &Dir, moves: &[Entry], preparing: bool) -> Result<()> {
    for entry in moves {
        let (original, name) = destination(root, &entry.original)?;
        let (stored, slot) = super::stored_location(root, entry)?.ok_or_else(unavailable)?;
        let (src, from, dst, to) = if preparing {
            (&stored, &slot, &original, &name)
        } else {
            (&original, &name, &stored, &slot)
        };
        let source = super::matches_file(src, from, entry)?;
        let dest = super::matches_file(dst, to, entry)?;
        if !source {
            if !dest {
                return Err(unavailable());
            }
            continue;
        }
        if !dest {
            src.hard_link(from, dst, to).map_err(|_| unavailable())?
        }
        if !same(src, from, dst, to) {
            return Err(conflict());
        }
        src.remove_file(from).map_err(|_| unavailable())?;
    }
    Ok(())
}

pub(super) async fn recover_batch(db: PgPool, root: Arc<Dir>) -> Result<()> {
    storage::check(root.clone()).await?;
    let keys=sqlx::query_scalar::<_,String>("SELECT id FROM library_trash WHERE state IN ('preparing','restoring') ORDER BY created_at DESC,id DESC LIMIT 100").fetch_all(&db).await?;
    for key in keys {
        let mut tx = db.begin().await?;
        let Some((track,state,payload,raw))=sqlx::query_as::<_,(String,String,String,String)>("SELECT track_id,state,payload::text,moves::text FROM library_trash WHERE id=$1 AND state IN ('preparing','restoring') FOR UPDATE")
 .bind(&key).fetch_optional(&mut *tx).await? else{continue};
        let doc: Value = serde_json::from_str(&payload).map_err(|_| conflict())?;
        let entries: Vec<Entry> = serde_json::from_str(&raw).map_err(|_| unavailable())?;
        validate(&doc, &track, &entries)?;
        let preparing = state == "preparing";
        if preparing {
            let retained=sqlx::query_scalar::<_,bool>("SELECT EXISTS(SELECT 1 FROM tracks WHERE id=$1 FOR SHARE) AND NOT EXISTS(SELECT 1 FROM jsonb_array_elements($2::text::jsonb->'files') f WHERE NOT EXISTS(SELECT 1 FROM files WHERE track_id=$1 AND id=f->>'id' AND path=f->>'path'))").bind(&track).bind(&payload).fetch_one(&mut *tx).await?;
            if !retained {
                return Err(conflict());
            }
        } else {
            metadata::check(&mut tx, &payload, &track).await?
        }
        let dir = root.clone();
        tokio::task::spawn_blocking(move || recover_files(&dir, &entries, preparing))
            .await
            .map_err(|_| internal())??;
        let statement = if preparing {
            "DELETE FROM library_trash WHERE id=$1 AND state='preparing'"
        } else {
            "UPDATE library_trash SET state='ready' WHERE id=$1 AND state='restoring'"
        };
        sqlx::query(statement).bind(key).execute(&mut *tx).await?;
        tx.commit().await?;
    }
    Ok(())
}
pub(in crate::auth) async fn recover(auth: &Auth, id: &RequestId) -> Result<Response> {
    let root = auth.library_root.clone().ok_or_else(internal)?;
    tokio::spawn(recover_batch(auth.db.clone(), root))
        .await
        .map_err(|_| internal())??;
    Ok(id.no_content())
}
