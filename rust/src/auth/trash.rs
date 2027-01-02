//! Durable purge. Commit the intent before removing any file so recovery can
//! finish an interrupted purge without mistaking it for a restorable entry.
pub(super) mod remove;
pub(super) mod restore;
use super::{Auth, Result, decode, internal, storage};
use axum::{body::Body, http::request::Parts, response::Response};
use cap_std::fs::Dir;
use serde::Deserialize;
use std::{io::ErrorKind, sync::Arc, time::UNIX_EPOCH};
use ytmdl_server::{
    apperr::{AppError, Code},
    response::RequestId,
};

#[derive(Deserialize)]
struct Confirm {
    confirmed: bool,
}
#[derive(Deserialize, serde::Serialize, Clone)]
struct Entry {
    #[serde(default)]
    original: String,
    stored: String,
    size: u64,
    mtime_ns: i64,
}

pub(super) fn key(path: &str) -> Option<&str> {
    path.strip_prefix("/api/v1/library/trash/")?
        .strip_suffix("/purge")
        .filter(|s| !s.is_empty() && !s.contains('/'))
}
fn unavailable() -> AppError {
    AppError::new(
        Code::StorageUnavailable,
        "Papierkorb kann nicht sicher geleert werden.",
    )
}
fn conflict() -> AppError {
    AppError::new(Code::Conflict, "Eintrag wird bereits verarbeitet.")
}
#[cfg(unix)]
pub(super) fn child(dir: &Dir, name: &str) -> Result<Option<Dir>> {
    use rustix::fs::{Mode, OFlags, openat};
    match openat(
        dir,
        name,
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
    ) {
        Ok(fd) => Ok(Some(Dir::from_std_file(fd.into()))),
        Err(rustix::io::Errno::NOENT) => Ok(None),
        Err(_) => Err(unavailable()),
    }
}
#[cfg(not(unix))]
pub(super) fn child(_: &Dir, _: &str) -> Result<Option<Dir>> {
    Err(unavailable())
}
fn stored_location(root: &Dir, entry: &Entry) -> Result<Option<(Dir, String)>> {
    let mut parts = entry.stored.split('/');
    let (Some(".ytmdl-trash"), Some("songs"), Some(folder), Some(name), None) = (
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
    ) else {
        return Err(unavailable());
    };
    let stem = name.split('.').next().unwrap_or_default();
    if folder.len() != 32
        || !folder.bytes().all(|c| c.is_ascii_hexdigit())
        || stem.len() < 3
        || !stem.bytes().all(|c| c.is_ascii_digit())
    {
        return Err(unavailable());
    }
    let Some(trash) = child(root, ".ytmdl-trash")? else {
        return Ok(None);
    };
    let Some(songs) = child(&trash, "songs")? else {
        return Ok(None);
    };
    let Some(dir) = child(&songs, folder)? else {
        return Ok(None);
    };
    Ok(Some((dir, name.to_owned())))
}
fn verify(root: &Dir, entry: &Entry) -> Result<Option<(Dir, String)>> {
    let Some((dir, name)) = stored_location(root, entry)? else {
        return Ok(None);
    };
    Ok(matches_file(&dir, &name, entry)?.then_some((dir, name)))
}
fn matches_file(dir: &Dir, name: &str, entry: &Entry) -> Result<bool> {
    let stat = match dir.symlink_metadata(name) {
        Ok(stat) => stat,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(false),
        Err(_) => return Err(unavailable()),
    };
    let mtime = stat
        .modified()
        .map_err(|_| unavailable())?
        .into_std()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| unavailable())?
        .as_nanos();
    if !stat.is_file()
        || stat.len() != entry.size
        || i64::try_from(mtime).ok() != Some(entry.mtime_ns)
    {
        return Err(unavailable());
    }
    Ok(true)
}
async fn files(root: Arc<Dir>, moves: Arc<Vec<Entry>>, purge: bool) -> Result<()> {
    tokio::task::spawn_blocking(move || {
        for entry in moves.iter() {
            if let Some((dir, name)) = verify(&root, entry)?
                && purge
            {
                dir.remove_file(name).map_err(|_| unavailable())?
            }
        }
        Ok(())
    })
    .await
    .map_err(|_| internal())?
}
pub(super) async fn handle(
    auth: &Auth,
    parts: &Parts,
    body: Body,
    id: &RequestId,
) -> Result<Response> {
    let input: Confirm = decode(&parts.headers, body).await?;
    if !input.confirmed {
        return Err(AppError::new(
            Code::InvalidRequest,
            "Endgültiges Löschen bitte ausdrücklich bestätigen.",
        ));
    }
    let key = key(parts.uri.path()).ok_or_else(internal)?;
    let root = auth.library_root.clone().ok_or_else(internal)?;
    purge(&auth.db, root, key, false).await?;
    Ok(id.no_content())
}
async fn purge(db: &sqlx::PgPool, root: Arc<Dir>, key: &str, expired_only: bool) -> Result<()> {
    storage::check(root.clone()).await?;
    let mut tx = db.begin().await?;
    let (state, data, expired) = sqlx::query_as::<_, (String, String, bool)>(
        "SELECT state,moves::text,expires_at<=now() FROM library_trash WHERE id=$1 FOR UPDATE",
    )
    .bind(key)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| AppError::new(Code::TrackNotFound, "Eintrag nicht gefunden."))?;
    if !matches!(state.as_str(), "ready" | "purging") {
        return Err(conflict());
    }
    if expired_only && state == "ready" && !expired {
        return Ok(());
    }
    let moves = Arc::new(
        serde_json::from_str::<Option<Vec<Entry>>>(&data)
            .map_err(|_| unavailable())?
            .unwrap_or_default(),
    );
    files(root.clone(), moves.clone(), false).await?;
    if state == "ready" {
        sqlx::query("UPDATE library_trash SET state='purging' WHERE id=$1")
            .bind(key)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    let mut tx = db.begin().await?;
    let valid=sqlx::query_scalar::<_,bool>("SELECT state='purging' AND moves=$2::text::jsonb FROM library_trash WHERE id=$1 FOR UPDATE")
 .bind(key).bind(data).fetch_optional(&mut *tx).await?;
    if valid != Some(true) {
        return Err(conflict());
    }
    files(root, moves, true).await?;
    sqlx::query("DELETE FROM library_trash WHERE id=$1 AND state='purging'")
        .bind(key)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(())
}

async fn maintain(auth: &Auth, root: Arc<Dir>) -> Result<()> {
    let start = std::time::Instant::now();
    restore::recover_batch(auth.db.clone(), root.clone()).await?;
    let ids=sqlx::query_scalar::<_,String>(
        "SELECT id FROM library_trash WHERE state='purging' OR (state='ready' AND expires_at<=now())
         ORDER BY expires_at,created_at DESC,id DESC LIMIT 100"
    ).fetch_all(&auth.db).await?;
    for id in ids {
        if start.elapsed().as_secs() >= 30 || *auth.events.stopped().borrow() {
            break;
        }
        purge(&auth.db, root.clone(), &id, true).await?;
    }
    Ok(())
}

pub(crate) fn start(
    auth: Option<Arc<Auth>>,
) -> std::result::Result<Option<tokio::task::JoinHandle<()>>, &'static str> {
    match std::env::var("YTMDL_RUST_TRASH_MAINTENANCE").as_deref() {
        Ok("0") | Err(std::env::VarError::NotPresent) => return Ok(None),
        Ok("1") if cfg!(unix) => (),
        _ => return Err("invalid trash maintenance mode"),
    }
    let auth = auth.ok_or("trash maintenance requires an application pool")?;
    let root = auth
        .library_root
        .clone()
        .ok_or("trash maintenance requires a library root")?;
    let mut stop = auth.events.stopped();
    let mut delay = match std::env::var("YTMDL_TRASH_START_DELAY_SECONDS") {
        Err(std::env::VarError::NotPresent) => 60,
        Ok(v) => v
            .parse::<u64>()
            .ok()
            .filter(|n| (1..=3600).contains(n))
            .ok_or("invalid trash startup delay")?,
        _ => return Err("invalid trash startup delay"),
    };
    Ok(Some(tokio::spawn(async move {
        loop {
            tokio::select! {
                _=stop.wait_for(|s|*s)=>break,
                _=tokio::time::sleep(std::time::Duration::from_secs(delay))=>()
            }
            if maintain(&auth, root.clone()).await.is_err() {
                eprintln!("trash maintenance interrupted, retrying next hour")
            }
            delay = 3600;
        }
    })))
}
