//! Apply only the action supported by the locked finding. Never regenerate
//! preview evidence here, even when the file has disappeared.
use super::{
    AppError, Arc, Auth, Body, Code, Deserialize, Dir, Parts, Path, PgPool, RequestId, Response,
    Result, Row, Value, canonical, decode, evidence, internal, json, suggested,
};
use crate::auth::{
    retag, storage,
    trash::{
        child,
        restore::{destination, same},
    },
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Batch {
    confirm: bool,
    actions: Vec<Action>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Action {
    finding_id: String,
    action: String,
}
fn conflict() -> AppError {
    AppError::new(
        Code::Conflict,
        "STALE_REPAIR: Datei, Zuordnung oder Prüfergebnis hat sich geändert.",
    )
}
fn valid(path: &str) -> bool {
    path.split('/')
        .all(|c| !matches!(c, "" | "." | "..") && !c.starts_with(".ytmdl-"))
}
struct Link {
    src: Dir,
    name: String,
    dst: Dir,
    target: String,
}
impl Link {
    fn add(src: &Dir, name: &str, dst: &Dir, target: &str) -> Result<Self> {
        let link = Self {
            src: src.try_clone().map_err(|_| internal())?,
            name: name.into(),
            dst: dst.try_clone().map_err(|_| internal())?,
            target: target.into(),
        };
        if !src.symlink_metadata(name).is_ok_and(|m| m.is_file()) {
            return Err(conflict());
        }
        src.hard_link(name, dst, target).map_err(|_| conflict())?;
        if !same(src, name, dst, target) {
            return Err(conflict());
        }
        Ok(link)
    }
    fn cleanup(&self, committed: bool) {
        if same(&self.src, &self.name, &self.dst, &self.target) {
            if committed {
                let _ = self.src.remove_file(&self.name);
            } else {
                let _ = self.dst.remove_file(&self.target);
            }
        }
    }
}
#[derive(Default)]
struct Links {
    files: Vec<Link>,
    committed: bool,
}
impl Drop for Links {
    fn drop(&mut self) {
        for link in self.files.iter().rev() {
            link.cleanup(self.committed)
        }
    }
}
fn source_dir(root: &Dir, path: &str) -> Result<(Dir, String)> {
    let mut parts = path.split('/');
    let name = parts.next_back().ok_or_else(conflict)?;
    let mut dir = root.try_clone().map_err(|_| internal())?;
    for part in parts {
        dir = child(&dir, part)?.ok_or_else(conflict)?
    }
    Ok((dir, name.into()))
}
fn quarantine(root: &Dir, id: &str) -> Result<Dir> {
    if !valid(id) || id.contains('/') || id == "songs" {
        return Err(conflict());
    }
    let mut dir = root.try_clone().map_err(|_| internal())?;
    for part in [".ytmdl-trash", id] {
        if child(&dir, part)?.is_none() {
            dir.create_dir(part).map_err(|_| conflict())?
        }
        dir = child(&dir, part)?.ok_or_else(conflict)?;
    }
    Ok(dir)
}
async fn verify(root: Arc<Dir>, path: String, hash: String) -> Result<()> {
    tokio::task::spawn_blocking(move || {
        let (dir, file) = source_dir(&root, &path)?;
        if evidence(&dir, Path::new(&file)).ok().flatten() != Some(hash) {
            return Err(conflict());
        }
        Ok(())
    })
    .await
    .map_err(|_| internal())?
}
async fn execute(db: &PgPool, root: &Arc<Dir>, item: &Action) -> Result<()> {
    let mut tx = db.begin().await?;
    let row = sqlx::query(
        "SELECT finding_code,relative_path,coalesce(track_id,'') AS track,evidence::text AS proof
 FROM library_audit_findings WHERE id=$1 FOR UPDATE",
    )
    .bind(&item.finding_id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| {
        AppError::new(
            Code::InvalidRequest,
            format!("Finding {} not found or already resolved.", item.finding_id),
        )
    })?;
    let proof: Value = serde_json::from_str(row.try_get("proof")?).map_err(|_| internal())?;
    let code: &str = row.try_get("finding_code")?;
    let track: &str = row.try_get("track")?;
    let path: &str = row.try_get("relative_path")?;
    let action = item.action.as_str();
    let allowed =
        suggested(code, &proof).or_else(|| (code == "FILE_UNTRACKED").then_some("QUARANTINE_FILE"));
    if allowed != Some(action) || !valid(path) {
        return Err(conflict());
    }
    let hash = proof["sha256"]
        .as_str()
        .filter(|h| h.len() == 64)
        .ok_or_else(conflict)?;
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
        .bind(path)
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM library_audit_findings WHERE id=$1")
        .bind(&item.finding_id)
        .execute(&mut *tx)
        .await?;
    if action == "RESTORE_TAGS" {
        return retag::apply(
            tx,
            root.clone(),
            track.into(),
            Some((path.into(), hash.into())),
        )
        .await;
    }
    if action != "QUARANTINE_FILE" {
        sqlx::query("SELECT 1 FROM tracks WHERE id=$1 FOR UPDATE")
            .bind(track)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or_else(conflict)?;
        if sqlx::query_scalar::<_,bool>("SELECT EXISTS(SELECT 1 FROM jobs WHERE type='track' AND status NOT IN ('completed','failed','cancelled') AND (target_id=$1 OR target_id IN (SELECT source_id FROM track_sources WHERE track_id=$1)))").bind(track).fetch_one(&mut *tx).await?{return Err(conflict())}
    }
    verify(root.clone(), path.into(), hash.into()).await?;
    let (src, name) = source_dir(root, path)?;
    let mut links = Links::default();
    if action == "MOVE_CANONICAL" {
        let t=sqlx::query("SELECT t.title,t.track_number,t.disc_number,t.disc_total,r.id,r.title AS album,r.release_type,r.year,coalesce(nullif(trim(r.album_artist),''),r.artists_json->>0,'') AS artist FROM tracks t JOIN releases r ON r.id=t.release_id WHERE t.id=$1 FOR SHARE OF r").bind(track).fetch_optional(&mut *tx).await?.ok_or_else(conflict)?;
        let dest = canonical(&t, path)?;
        if !valid(&dest)
            || sqlx::query_scalar::<_, bool>(
                "SELECT EXISTS(SELECT 1 FROM track_placements WHERE path IN ($1,$2))",
            )
            .bind(path)
            .bind(&dest)
            .fetch_one(&mut *tx)
            .await?
        {
            return Err(conflict());
        }
        let updated =
            sqlx::query("UPDATE files SET path=$1,updated_at=now() WHERE track_id=$2 AND path=$3")
                .bind(&dest)
                .bind(track)
                .bind(path)
                .execute(&mut *tx)
                .await?;
        if updated.rows_affected() != 1 {
            return Err(conflict());
        }
        let (dst, target) = destination(root, &dest)?;
        links.files.push(Link::add(&src, &name, &dst, &target)?);
        for ext in ["txt", "lrc"] {
            let old = Path::new(&name).with_extension(ext);
            match src.symlink_metadata(&old) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Ok(m) if m.is_file() => (),
                _ => return Err(conflict()),
            }
            let shared=sqlx::query_scalar::<_,bool>("SELECT EXISTS(SELECT 1 FROM (SELECT path FROM files UNION ALL SELECT path FROM track_placements) p WHERE path<>$2 AND regexp_replace(path,'[.][^./]*$','') IN (regexp_replace($1::text,'[.][^./]*$',''),regexp_replace($2::text,'[.][^./]*$','')))").bind(path).bind(&dest).fetch_one(&mut *tx).await?;
            if shared {
                return Err(conflict());
            }
            links.files.push(Link::add(
                &src,
                old.to_str().ok_or_else(conflict)?,
                &dst,
                Path::new(&target)
                    .with_extension(ext)
                    .to_str()
                    .ok_or_else(conflict)?,
            )?);
        }
    } else {
        let registered=sqlx::query_scalar::<_,bool>("SELECT EXISTS(SELECT 1 FROM files WHERE path=$1) OR EXISTS(SELECT 1 FROM track_placements WHERE path=$1)").bind(path).fetch_one(&mut *tx).await?;
        if registered {
            return Err(conflict());
        }
        match action {
            "QUARANTINE_FILE" => {
                let dst = quarantine(root, &item.finding_id)?;
                links.files.push(Link::add(&src, &name, &dst, &name)?);
            }
            "ADOPT_FILE" => {
                let size = src.symlink_metadata(&name).map_err(|_| conflict())?.len() as i64;
                let inserted=sqlx::query("INSERT INTO files(id,track_id,path,size_bytes,duration_ms,source_provider,source_id,created_at,updated_at)
 SELECT $1,t.id,$2,$3,t.duration_ms,coalesce(s.provider,''),coalesce(s.source_id,''),now(),now() FROM tracks t LEFT JOIN LATERAL
 (SELECT provider,source_id FROM track_sources WHERE track_id=t.id AND kind='metadata' ORDER BY created_at,id LIMIT 1) s ON true
 WHERE t.id=$4 AND NOT EXISTS(SELECT 1 FROM files WHERE track_id=t.id)").bind(uuid::Uuid::new_v4().to_string()).bind(path).bind(size).bind(track).execute(&mut *tx).await?;
                if inserted.rows_affected() != 1 {
                    return Err(conflict());
                }
            }
            _ => return Err(conflict()),
        }
    }
    verify(root.clone(), path.into(), hash.into()).await?;
    tx.commit().await?;
    links.committed = true;
    Ok(())
}
async fn run(db: PgPool, root: Arc<Dir>, batch: Batch) -> Result<Value> {
    storage::check(root.clone()).await?;
    let mut applied = 0;
    let mut quarantined = 0;
    let mut warnings = Vec::new();
    for action in &batch.actions {
        match execute(&db, &root, action).await {
            Ok(()) => {
                applied += 1;
                if action.action == "QUARANTINE_FILE" {
                    quarantined += 1;
                }
            }
            Err(e) => warnings.push(e.message),
        }
    }
    let mut out = json!({"requested":batch.actions.len(),"applied":applied,"failed":warnings.len(),"quarantined":quarantined});
    if !warnings.is_empty() {
        out["warnings"] = json!(warnings)
    }
    Ok(out)
}
pub(in crate::auth) async fn handle(
    auth: &Auth,
    parts: &Parts,
    body: Body,
    id: &RequestId,
) -> Result<Response> {
    let batch: Batch = decode(&parts.headers, body).await?;
    if !batch.confirm || batch.actions.is_empty() {
        return Err(AppError::new(
            Code::InvalidRequest,
            "Reparaturen müssen ausgewählt und bestätigt werden.",
        ));
    }
    let data = tokio::spawn(run(
        auth.db.clone(),
        auth.library_root.clone().ok_or_else(internal)?,
        batch,
    ))
    .await
    .map_err(|_| internal())??;
    Ok(id.ok(data))
}
