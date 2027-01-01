pub(super) mod apply;
use super::{Auth, Result, decode, internal, library::audits::suggested};
use axum::{body::Body, http::request::Parts, response::Response};
use cap_std::fs::Dir;
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sqlx::{PgPool, Row};
use std::{
    io::{self, ErrorKind},
    path::{Component, Path},
    sync::Arc,
};
use ytmdl_server::{
    apperr::{AppError, Code},
    layout::{Scheme, TrackPath},
    response::RequestId,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Input {
    finding_ids: Vec<String>,
}
pub(super) fn evidence(root: &Dir, path: &Path) -> io::Result<Option<String>> {
    if path.as_os_str().is_empty() || !path.components().all(|c| matches!(c, Component::Normal(_)))
    {
        return Err(ErrorKind::InvalidInput.into());
    }
    let meta = match root.symlink_metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    if !meta.is_file() {
        return Err(ErrorKind::InvalidInput.into());
    }
    let mut opts = cap_std::fs::OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use cap_std::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW);
    }
    let mut file = root.open_with(path, &opts)?;
    let before = file.metadata()?;
    if !before.is_file() {
        return Err(ErrorKind::InvalidInput.into());
    }
    let mut digest = Sha256::new();
    let n = io::copy(&mut file, &mut digest)?;
    let after = file.metadata()?;
    if before.len() != n || after.len() != n || before.modified()? != after.modified()? {
        return Err(ErrorKind::InvalidData.into());
    }
    Ok(Some(hex::encode(digest.finalize())))
}
async fn one(db: &PgPool, root: &Arc<Dir>, key: &str) -> Result<Value> {
    let mut out = json!({"finding_id":key,"finding_code":"","source_path":"","action":"","allowed":false,"db_changes":null,"file_changes":null});
    let Some(row)=sqlx::query("SELECT finding_code,relative_path,coalesce(track_id,'') AS track,evidence::text AS proof FROM library_audit_findings WHERE id=$1").bind(key).fetch_optional(db).await? else{
 out["message"]=json!("Finding not found or already resolved.");return Ok(out)
 };
    let code: &str = row.try_get("finding_code")?;
    let track: &str = row.try_get("track")?;
    let source: &str = row.try_get("relative_path")?;
    let proof: Value = serde_json::from_str(row.try_get("proof")?).map_err(|_| internal())?;
    out["finding_code"] = json!(code);
    out["source_path"] = json!(source);
    let Some(action) =
        suggested(code, &proof).or_else(|| (code == "FILE_UNTRACKED").then_some("QUARANTINE_FILE"))
    else {
        out["message"] = json!("No automatic repair is available for this finding.");
        return Ok(out);
    };
    out["action"] = json!(action);
    let dir = root.clone();
    let path = Path::new(source).to_owned();
    let Ok(hash) = tokio::task::spawn_blocking(move || evidence(&dir, &path))
        .await
        .map_err(|_| internal())?
    else {
        out["message"] = json!("Source path is not a regular file inside the library.");
        return Ok(out);
    };
    if let Some(hash) = &hash {
        let written=sqlx::query("UPDATE library_audit_findings SET evidence=jsonb_set(evidence,'{sha256}',to_jsonb($2::text)) WHERE id=$1 AND relative_path=$3 AND evidence=$4::text::jsonb")
 .bind(key).bind(hash).bind(source).bind(row.try_get::<&str,_>("proof")?).execute(db).await?;
        if written.rows_affected() != 1 {
            return Err(AppError::new(
                Code::Conflict,
                "Prüfergebnis wurde geändert.",
            ));
        }
    }
    match action{
 "RESTORE_TAGS"|"MOVE_CANONICAL" if track.is_empty()=>out["message"]=json!("No track ID associated with finding."),
 "RESTORE_TAGS" if hash.is_none()=>out["message"]=json!("Physical file does not exist on disk."),
 "RESTORE_TAGS"=>{
 out["allowed"]=json!(true);
 out["file_changes"]=json!([format!("Rewrite Vorbis comment tags from catalog on file {source} (no audio re-encoding)")]);
 out["db_changes"]=json!(["Update file size and duration records if changed after retagging"]);
 }
 "QUARANTINE_FILE" if hash.is_none()=>out["message"]=json!("File does not exist on storage."),
 "QUARANTINE_FILE"=>{
 if sqlx::query_scalar::<_,bool>("SELECT EXISTS(SELECT 1 FROM files WHERE path=$1) OR EXISTS(SELECT 1 FROM track_placements WHERE path=$1)").bind(source).fetch_one(db).await?{
 out["message"]=json!("File is registered in the catalog and cannot be quarantined.");
 }else if !key.contains('/')&&!matches!(key,"."|".."){
 let file=Path::new(source).file_name().and_then(|v|v.to_str()).ok_or_else(internal)?;
 let target=format!(".ytmdl-trash/{key}/{file}");
 out["destination_path"]=json!(target);
 out["allowed"]=json!(true);
 out["file_changes"]=json!([format!("Move duplicate/untracked file into quarantine: {source} -> {target}")]);
 out["db_changes"]=json!(["No catalog metadata altered"]);
 out["warnings"]=json!([".ytmdl-trash is a reserved internal YTMDL directory. YTMDL itself excludes it from integrity scans. Media-server administrators should exclude this directory from media scanning."]);
 }
 }
 "ADOPT_FILE"=>{
 out["file_changes"]=json!([format!("Register untracked file {source:?} in database")]);
 out["db_changes"]=json!([format!("Insert files row for track {track}")]);
 if hash.is_none(){out["message"]=json!("Physical file missing on disk.");return Ok(out)}
 let count=sqlx::query_scalar::<_,i64>("SELECT count(*) FROM files WHERE track_id=$1").bind(track).fetch_one(db).await?;
 if count>0{out["message"]=json!(format!("Track already has {count} registered file(s) in catalog."));return Ok(out)}
 out["allowed"]=json!(true);
 out["file_changes"]=json!(["File remains in place (no move)"]);
 out["db_changes"]=json!([format!("Create new files record pointing to {source:?} for track ID {track}")]);
 }
 "MOVE_CANONICAL"=>{
 let Some(t)=sqlx::query("SELECT t.title,t.track_number,t.disc_number,t.disc_total,r.id,r.title AS album,r.release_type,r.year,coalesce(nullif(trim(r.album_artist),''),r.artists_json->>0,'') AS artist FROM tracks t LEFT JOIN releases r ON r.id=t.release_id WHERE t.id=$1").bind(track).fetch_optional(db).await?else{out["message"]=json!("Track not found in catalog.");return Ok(out)};
 if t.try_get::<Option<String>,_>("id")?.is_none(){out["message"]=json!("Release not found in catalog.");return Ok(out)}
 let dest=canonical(&t,source)?;
 out["destination_path"]=json!(dest);
 if root.exists(&dest){out["message"]=json!(format!("A file already exists at canonical target {dest:?}."));return Ok(out)}
 out["allowed"]=json!(true);
 out["file_changes"]=json!([format!("Move audio file: {source} -> {dest}"),"Move sidecars (.lrc, .txt) if present next to audio file"]);
 out["db_changes"]=json!([format!("Update files path to {dest:?}")]);
 }
 _=>return Err(internal())
 }
    Ok(out)
}
pub(super) async fn preview(
    auth: &Auth,
    parts: &Parts,
    body: Body,
    id: &RequestId,
) -> Result<Response> {
    let input: Input = decode(&parts.headers, body).await?;
    if input.finding_ids.is_empty() {
        return Err(AppError::new(
            Code::InvalidRequest,
            "Mindestens ein Prüfergebnis erforderlich.",
        ));
    }
    let root = auth.library_root.as_ref().ok_or_else(internal)?;
    let mut out = Vec::new();
    for key in input.finding_ids {
        out.push(one(&auth.db, root, &key).await?)
    }
    Ok(id.ok(out))
}

fn canonical(t: &sqlx::postgres::PgRow, source: &str) -> Result<String> {
    Ok(Scheme::Fullwidth.relative(
        &TrackPath {
            artist: t.try_get("artist")?,
            album: t.try_get("album")?,
            year: t.try_get("year")?,
            title: t.try_get("title")?,
            kind: t.try_get("release_type")?,
            number: t.try_get("track_number")?,
            disc: t.try_get("disc_number")?,
            discs: t.try_get("disc_total")?,
        },
        Path::new(source)
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or_default(),
    ))
}
