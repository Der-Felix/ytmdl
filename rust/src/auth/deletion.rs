//! Permanent catalogue deletion. Retain private links through the database
//! commit so a failed multi-file operation can recover every previous path.
use super::{
    Auth, Result, internal, storage, stream,
    trash::{child, remove::associated, restore::same},
};
use axum::response::Response;
use cap_std::fs::Dir;
use sqlx::PgPool;
use std::{collections::BTreeSet, io::ErrorKind, path::Path, sync::Arc};
use ytmdl_server::{
    apperr::{AppError, Code},
    response::RequestId,
};

pub(super) fn target(path: &str) -> Option<(bool, &str)> {
    let (kind, id) = path.strip_prefix("/api/v1/library/")?.split_once('/')?;
    (matches!(kind, "tracks" | "releases") && !id.is_empty() && !id.contains('/'))
        .then_some((kind == "releases", id))
}
fn unsafe_path() -> AppError {
    AppError::new(
        Code::StorageUnavailable,
        "Datei kann nicht sicher entfernt werden.",
    )
}
fn busy() -> AppError {
    AppError::new(Code::AlreadyExists, "Für diese Auswahl läuft ein Auftrag.")
}
struct Saved {
    dir: Dir,
    file: String,
    backup: String,
    removed: bool,
}
#[derive(Default)]
struct Batch {
    links: Vec<Saved>,
    committed: bool,
}
impl Batch {
    fn add(&mut self, root: &Dir, path: String) -> Result<()> {
        let mut parts = path.split('/');
        let file = parts.next_back().ok_or_else(unsafe_path)?;
        let mut dir = root.try_clone().map_err(|_| unsafe_path())?;
        for part in parts {
            if matches!(part, "" | "." | "..") || part.starts_with(".ytmdl-") {
                return Err(unsafe_path());
            }
            let Some(next) = child(&dir, part)? else {
                return Ok(());
            };
            dir = next;
        }
        if file.is_empty() || file.starts_with(".ytmdl-") {
            return Err(unsafe_path());
        }
        match dir.symlink_metadata(file) {
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
            Ok(m) if m.is_file() => (),
            _ => return Err(unsafe_path()),
        }
        let backup = format!(".ytmdl-{}.delete", uuid::Uuid::new_v4());
        dir.hard_link(file, &dir, &backup)
            .map_err(|_| unsafe_path())?;
        self.links.push(Saved {
            dir,
            file: file.into(),
            backup,
            removed: false,
        });
        Ok(())
    }
    fn stage(root: &Dir, paths: BTreeSet<String>) -> Result<Self> {
        let mut batch = Self::default();
        for path in paths {
            batch.add(root, path)?
        }
        for link in &mut batch.links {
            if !same(&link.dir, &link.file, &link.dir, &link.backup) {
                return Err(unsafe_path());
            }
            link.dir
                .remove_file(&link.file)
                .map_err(|_| unsafe_path())?;
            link.removed = true;
        }
        Ok(batch)
    }
}
impl Drop for Batch {
    fn drop(&mut self) {
        for l in self.links.iter().rev() {
            if !self.committed && l.removed && l.dir.hard_link(&l.backup, &l.dir, &l.file).is_err()
            {
                continue;
            }
            if self.committed || same(&l.dir, &l.file, &l.dir, &l.backup) {
                let _ = l.dir.remove_file(&l.backup);
            }
        }
    }
}

fn plan(inventory: Vec<(String, bool, bool)>) -> Result<BTreeSet<String>> {
    let mut retained = BTreeSet::new();
    let mut occupied = BTreeSet::new();
    let mut albums = BTreeSet::new();
    let mut remove = BTreeSet::new();
    for (path, selected, cover) in inventory {
        let p = Path::new(&path);
        let dir = p.parent().ok_or_else(unsafe_path)?;
        if !selected {
            retained.extend(associated(&path)?);
            occupied.insert(dir.to_owned());
            continue;
        }
        if stream::mime(p).is_none()
            || path
                .split('/')
                .any(|v| matches!(v, "" | "." | "..") || v.starts_with(".ytmdl-"))
        {
            return Err(unsafe_path());
        }
        remove.extend(associated(&path)?);
        if cover && !dir.as_os_str().is_empty() {
            albums.insert(dir.to_owned());
        }
    }
    for dir in albums.difference(&occupied) {
        for cover in ["cover.jpg", "cover.png"] {
            remove.insert(dir.join(cover).to_str().ok_or_else(unsafe_path)?.into());
        }
    }
    remove.retain(|p| !retained.contains(p));
    Ok(remove)
}
async fn remove(db: PgPool, root: Arc<Dir>, album: bool, key: String) -> Result<()> {
    let mut tx = db.begin().await?;
    storage::check(root.clone()).await?;
    if album {
        let source = sqlx::query_scalar::<_, String>(
            "SELECT source_id FROM releases WHERE id=$1 FOR UPDATE",
        )
        .bind(&key)
        .fetch_optional(&mut *tx)
        .await?;
        let Some(source) = source else { return Ok(()) };
        if sqlx::query_scalar::<_,bool>("SELECT EXISTS(SELECT 1 FROM jobs WHERE type='release' AND status NOT IN ('completed','failed','cancelled') AND (target_id=$1 OR ($2::text<>'' AND target_id=$2)))").bind(&key).bind(source).fetch_one(&mut *tx).await?{return Err(busy())}
    }
    let ids=sqlx::query_scalar::<_,String>("SELECT id FROM tracks WHERE CASE WHEN $1 THEN release_id=$2 ELSE id=$2 END ORDER BY id FOR UPDATE").bind(album).bind(&key).fetch_all(&mut *tx).await?;
    if !album && ids.is_empty() {
        return Ok(());
    }
    if sqlx::query_scalar::<_,bool>("SELECT EXISTS(SELECT 1 FROM jobs WHERE type='track' AND status NOT IN ('completed','failed','cancelled') AND (target_id=ANY($1) OR target_id IN (SELECT source_id FROM track_sources WHERE track_id=ANY($1) AND source_id<>'')))").bind(&ids).fetch_one(&mut *tx).await?{return Err(busy())}
    sqlx::query("SELECT id FROM files WHERE track_id=ANY($1) ORDER BY id FOR UPDATE")
        .bind(&ids)
        .execute(&mut *tx)
        .await?;
    sqlx::query("SELECT id FROM track_placements WHERE track_id=ANY($1) OR ($2 AND release_id=$3) ORDER BY id FOR UPDATE").bind(&ids).bind(album).bind(&key).execute(&mut *tx).await?;
    // Include neighbours from the same directory to protect shared text and covers.
    let rows=sqlx::query_as::<_,(String,bool,bool)>(
 r"WITH inventory AS (
 SELECT path,coalesce(track_id=ANY($1),false) AS selected,$2::boolean AS cover FROM files
 UNION ALL SELECT path,track_id=ANY($1) OR ($2 AND release_id=$3),($2 AND release_id=$3) FROM track_placements
 ), dirs AS (SELECT DISTINCT regexp_replace(path,'[^/]+$','') AS dir FROM inventory WHERE selected)
 SELECT path,selected,cover FROM inventory WHERE selected OR regexp_replace(path,'[^/]+$','') IN (SELECT dir FROM dirs)"
 ).bind(&ids).bind(album).bind(&key).fetch_all(&mut *tx).await?;
    let paths = plan(rows)?;
    sqlx::query("DELETE FROM files WHERE track_id=ANY($1)")
        .bind(&ids)
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM tracks WHERE id=ANY($1)")
        .bind(&ids)
        .execute(&mut *tx)
        .await?;
    if album {
        sqlx::query("DELETE FROM releases WHERE id=$1")
            .bind(&key)
            .execute(&mut *tx)
            .await?;
    }
    let mut batch = tokio::task::spawn_blocking(move || Batch::stage(&root, paths))
        .await
        .map_err(|_| internal())??;
    tx.commit().await?;
    batch.committed = true;
    tokio::task::spawn_blocking(move || drop(batch))
        .await
        .map_err(|_| internal())?;
    Ok(())
}
pub(super) async fn handle(auth: &Auth, path: &str, id: &RequestId) -> Result<Response> {
    let (album, key) = target(path).ok_or_else(internal)?;
    tokio::spawn(remove(
        auth.db.clone(),
        auth.library_root.clone().ok_or_else(internal)?,
        album,
        key.into(),
    ))
    .await
    .map_err(|_| internal())??;
    Ok(id.ok(serde_json::json!({"ok":true})))
}
