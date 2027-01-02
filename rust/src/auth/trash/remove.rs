//! Move reviewed duplicate recordings to trash. All selected rows are committed
//! together. A failed operation never removes the preferred file.
use super::{
    AppError, Arc, Auth, Body, Code, Dir, Entry, Parts, RequestId, Response, Result, UNIX_EPOCH,
    child, conflict, decode, internal,
    restore::{destination, same},
    storage, unavailable, verify,
};
use serde::Deserialize;
use serde_json::json;
use sqlx::{PgConnection, PgPool};
use std::{
    collections::{HashMap, HashSet},
    io::ErrorKind,
    path::Path,
};
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Input {
    group_key: String,
    fingerprint: String,
    preferred_track_id: String,
    remove_track_ids: Vec<String>,
    confirmed: bool,
    #[serde(default)]
    outcome: String,
}
fn invalid() -> AppError {
    AppError::new(
        Code::InvalidRequest,
        "Ungültige Auswahl für den Papierkorb.",
    )
}
impl Input {
    async fn validate(&self, conn: &mut PgConnection, user: &str) -> Result<()> {
        let hash = |s: &str| s.len() == 64 && s.bytes().all(|c| c.is_ascii_hexdigit());
        if !self.confirmed
            || !hash(&self.group_key)
            || !hash(&self.fingerprint)
            || self.preferred_track_id.is_empty()
            || !(1..=99).contains(&self.remove_track_ids.len())
            || !matches!(self.outcome.as_str(), "" | "preferred")
        {
            return Err(invalid());
        }
        let mut selected = self.remove_track_ids.clone();
        selected.push(self.preferred_track_id.clone());
        selected.sort();
        selected.dedup();
        if selected.len() != self.remove_track_ids.len() + 1 || selected[0].is_empty() {
            return Err(invalid());
        }
        sqlx::query("SELECT set_config('TimeZone',$1,true)")
            .bind(crate::auth::duplicates::catalog_zone(&mut *conn).await?)
            .execute(&mut *conn)
            .await?;
        let locked = sqlx::query_scalar::<_, String>(
            "SELECT id FROM tracks WHERE id=ANY($1) ORDER BY id FOR UPDATE",
        )
        .bind(&selected)
        .fetch_all(&mut *conn)
        .await?;
        if locked.len() != selected.len() {
            return Err(conflict());
        }
        sqlx::query("SELECT id FROM files WHERE track_id=ANY($1) ORDER BY id FOR UPDATE")
            .bind(&selected)
            .execute(&mut *conn)
            .await?;
        let (fingerprint, ids) = sqlx::query_as::<_, (String, Vec<String>)>(concat!(
            include_str!("../../../../backend/internal/database/repository/duplicate_groups.sql"),
            "SELECT fingerprint,ids FROM grouped WHERE key=$1"
        ))
        .bind(&self.group_key)
        .fetch_optional(&mut *conn)
        .await?
        .ok_or_else(conflict)?;
        if fingerprint != self.fingerprint {
            return Err(conflict());
        }
        let preferred=sqlx::query_scalar::<_,String>("SELECT preferred_track_id FROM duplicate_reviews WHERE user_id=$1 AND group_key=$2 AND fingerprint=$3 AND outcome='preferred' FOR SHARE").bind(user).bind(&self.group_key).bind(&self.fingerprint).fetch_optional(&mut *conn).await?;
        if preferred.as_ref() != Some(&self.preferred_track_id)
            || selected.iter().any(|id| !ids.contains(id))
        {
            return Err(invalid());
        }
        let busy=sqlx::query_scalar::<_,bool>("SELECT EXISTS(SELECT 1 FROM jobs WHERE status NOT IN ('completed','cancelled','failed') AND
 ((type='track' AND (target_id=ANY($1) OR target_id IN (SELECT source_id FROM track_sources WHERE track_id=ANY($1) AND kind='metadata'))) OR
 (type='release' AND target_id IN (SELECT unnest(ARRAY[r.id,r.source_id]) FROM tracks t JOIN releases r ON t.release_id=r.id WHERE t.id=ANY($1)))))").bind(&selected).fetch_one(&mut *conn).await?;
        if busy {
            return Err(AppError::new(
                Code::AlreadyExists,
                "Für eine Version läuft ein Auftrag.",
            ));
        }
        Ok(())
    }
}
pub(in crate::auth) fn associated(path: &str) -> Result<Vec<String>> {
    let p = Path::new(path);
    if !p
        .components()
        .all(|c| matches!(c, std::path::Component::Normal(_)))
        || path.contains("//")
        || path.contains("/./")
        || path.ends_with('/')
    {
        return Err(invalid());
    }
    let mut out = vec![path.to_owned()];
    for ext in ["txt", "lrc"] {
        out.push(
            p.with_extension(ext)
                .to_str()
                .ok_or_else(invalid)?
                .to_owned(),
        )
    }
    Ok(out)
}
fn prepare(root: &Dir, req: &Input, paths: Vec<(String, String, bool)>) -> Result<Vec<Vec<Entry>>> {
    let selected: HashSet<_> = req.remove_track_ids.iter().collect();
    let mut protected = HashSet::new();
    let mut grouped: HashMap<String, Vec<String>> = HashMap::new();
    let mut winner = false;
    for (track, path, placement) in paths {
        if selected.contains(&track) {
            grouped.entry(track).or_default().push(path);
            continue;
        }
        if track == req.preferred_track_id && !placement {
            let (dir, file) = destination(root, &path)?;
            if !dir.symlink_metadata(file).is_ok_and(|m| m.is_file()) {
                return Err(AppError::new(
                    Code::FileNotFound,
                    "Die bevorzugte Audiodatei fehlt.",
                ));
            }
            winner = true
        }
        protected.extend(associated(&path)?);
    }
    if !winner {
        return Err(invalid());
    }
    let mut seen = HashSet::new();
    let mut plans = Vec::new();
    for id in &req.remove_track_ids {
        let mut moves = Vec::new();
        let folder = uuid::Uuid::new_v4().simple().to_string();
        for path in grouped.get(id).ok_or_else(conflict)? {
            if protected.contains(path) {
                return Err(invalid());
            }
            for original in associated(path)? {
                if protected.contains(&original) || !seen.insert(original.clone()) {
                    continue;
                }
                let (dir, file) = destination(root, &original)?;
                let stat = match dir.symlink_metadata(file) {
                    Ok(v) if v.is_file() => v,
                    Err(e) if e.kind() == ErrorKind::NotFound => continue,
                    _ => return Err(unavailable()),
                };
                let mtime_ns = stat
                    .modified()
                    .map_err(|_| unavailable())?
                    .into_std()
                    .duration_since(UNIX_EPOCH)
                    .map_err(|_| unavailable())?
                    .as_nanos()
                    .try_into()
                    .map_err(|_| unavailable())?;
                let ext = Path::new(&original)
                    .extension()
                    .and_then(|e| e.to_str())
                    .unwrap_or_default();
                let stored = format!(".ytmdl-trash/songs/{folder}/{:03}.{ext}", moves.len());
                moves.push(Entry {
                    original,
                    stored,
                    size: stat.len(),
                    mtime_ns,
                });
            }
        }
        plans.push(moves)
    }
    Ok(plans)
}
fn stage(root: &Dir, plans: &[Vec<Entry>]) -> Result<()> {
    let mut added = Vec::new();
    for e in plans.iter().flatten() {
        let result = (|| {
            let (dir, file) = destination(root, &e.original)?;
            if !super::matches_file(&dir, &file, e)? {
                return Err(unavailable());
            }
            let mut target = root.try_clone().map_err(|_| unavailable())?;
            let mut parts = e.stored.split('/');
            let slot = parts.next_back().ok_or_else(unavailable)?;
            for part in parts {
                if child(&target, part)?.is_none() {
                    #[cfg(unix)]
                    {
                        use cap_std::fs::{DirBuilder, DirBuilderExt};
                        target
                            .create_dir_with(part, DirBuilder::new().mode(0o700))
                            .map_err(|_| unavailable())?;
                    }
                    #[cfg(not(unix))]
                    return Err(unavailable());
                }
                target = child(&target, part)?.ok_or_else(unavailable)?;
            }
            dir.hard_link(&file, &target, slot)
                .map_err(|_| unavailable())?;
            added.push((dir, file, target, slot));
            if verify(root, e)?.is_none() {
                return Err(unavailable());
            }
            Ok(())
        })();
        if let Err(err) = result {
            for (dir, file, target, slot) in added {
                if same(&dir, &file, &target, slot) {
                    let _ = target.remove_file(slot);
                }
            }
            return Err(err);
        }
    }
    Ok(())
}

async fn remove(db: PgPool, user: String, root: Arc<Dir>, req: Input) -> Result<Vec<String>> {
    let mut tx = db.begin().await?;
    req.validate(&mut tx, &user).await?;
    storage::check(root.clone()).await?;
    // Fetch only possible collisions. A retained version with a different
    // audio extension may still own the same .txt or .lrc.
    let mut ids = req.remove_track_ids.clone();
    ids.push(req.preferred_track_id.clone());
    let paths = sqlx::query_as::<_, (String, String, bool)>(
        r"WITH inventory AS (
    SELECT coalesce(track_id,'') AS id,path,false AS placement FROM files UNION ALL
    SELECT track_id,path,true FROM track_placements
    ), relevant AS (
    SELECT DISTINCT regexp_replace(path,'[.][^./]*$','') AS stem FROM inventory WHERE id=ANY($1)
    )
    SELECT id,path,placement FROM inventory
    WHERE regexp_replace(path,'[.][^./]*$','') IN (SELECT stem FROM relevant)
    OR path LIKE '/%' OR path LIKE '%/../%' OR path LIKE '%//%' OR path LIKE '%/./%'
    ORDER BY 1,2",
    )
    .bind(&ids)
    .fetch_all(&mut *tx)
    .await?;
    let dir = root.clone();
    let (req, plans) =
        tokio::task::spawn_blocking(move || prepare(&dir, &req, paths).map(|p| (req, p)))
            .await
            .map_err(|_| internal())??;
    sqlx::query("SELECT id FROM playlists WHERE id IN (SELECT playlist_id FROM playlist_tracks WHERE track_id=ANY($1)) ORDER BY id FOR UPDATE").bind(&req.remove_track_ids).execute(&mut *tx).await?;
    for (track, moves) in req.remove_track_ids.iter().zip(&plans) {
        sqlx::query(concat!("INSERT INTO library_trash(id,track_id,title,deleted_by,state,payload,moves)
 SELECT $2,$1,title,$3,'ready',doc||jsonb_build_object('placements',COALESCE((SELECT jsonb_agg(to_jsonb(p)) FROM track_placements p WHERE track_id=$1),'[]'::jsonb)),$4::text::jsonb FROM (",include_str!("../../../../backend/internal/database/repository/trash_payload.sql"),") AS snapshot(title,doc)"))
 .bind(track).bind(uuid::Uuid::new_v4().simple().to_string()).bind(&user).bind(json!(moves).to_string()).execute(&mut *tx).await?;
    }
    sqlx::query("DELETE FROM files WHERE track_id=ANY($1)")
        .bind(&req.remove_track_ids)
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM tracks WHERE id=ANY($1)")
        .bind(&req.remove_track_ids)
        .execute(&mut *tx)
        .await?;
    let dir = root.clone();
    let plans = tokio::task::spawn_blocking(move || stage(&dir, &plans).map(|()| plans))
        .await
        .map_err(|_| internal())??;
    tx.commit().await?;
    tokio::task::spawn_blocking(move || {
        for e in plans.iter().flatten() {
            if let Ok(Some((stored, slot))) = verify(&root, e)
                && let Ok((dir, name)) = destination(&root, &e.original)
                && same(&dir, &name, &stored, &slot)
            {
                let _ = dir.remove_file(name);
            }
        }
    })
    .await
    .map_err(|_| internal())?;
    Ok(req.remove_track_ids)
}
pub(in crate::auth) async fn handle(
    auth: &Auth,
    user: &str,
    parts: &Parts,
    body: Body,
    id: &RequestId,
) -> Result<Response> {
    let input: Input = decode(&parts.headers, body).await?;
    let result = tokio::spawn(remove(
        auth.db.clone(),
        user.to_owned(),
        auth.library_root.clone().ok_or_else(internal)?,
        input,
    ))
    .await
    .map_err(|_| internal())??;
    Ok(id.ok(json!({"deleted_track_ids":result})))
}
