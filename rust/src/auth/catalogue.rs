//! Resolve only unambiguous recordings, with separate rules for old live
//! albums, remixes, catalogue duration and the actual file's duration.
use super::{Result, internal};
use cap_std::fs::Dir;
use sqlx::{PgPool, Row};
use std::path::Path;
use ytmdl_server::{
    discography::identity,
    layout::{Scheme, TrackPath},
    matcher::{Recording, isrc},
};

pub(super) async fn find(db: &PgPool, t: &Recording) -> Result<Option<String>> {
    if let Some(code) = isrc(&t.isrc)
        && let Some(id) = sqlx::query_scalar("SELECT id FROM tracks WHERE isrc=$1")
            .bind(code)
            .fetch_optional(db)
            .await?
    {
        return Ok(Some(id));
    }
    let key = identity(t);
    let tolerance = std::env::var("YTDM_MATCH_DURATION_TOLERANCE_MS")
        .ok()
        .and_then(|v| v.parse::<i32>().ok())
        .filter(|n| *n > 0)
        .unwrap_or(4000);
    let ids = sqlx::query_scalar::<_, String>(include_str!("catalogue.sql"))
        .bind(key.keys)
        .bind(key.legacy_live_keys)
        .bind(key.older_scheme_keys)
        .bind(key.older_scheme_live_keys)
        .bind(key.live)
        .bind(key.release_provider)
        .bind(key.release_source_id)
        .bind(t.duration_ms)
        .bind(tolerance)
        .fetch_all(db)
        .await?;
    Ok((ids.len() == 1).then(|| ids[0].clone()))
}
pub(super) enum Availability {
    Unknown,
    Held,
    Copy(i64),
}
fn directory(artist: &str, album: &str, kind: &str, year: i32) -> Result<String> {
    let path = Scheme::Fullwidth.relative(
        &TrackPath {
            artist,
            album,
            kind,
            year,
            ..Default::default()
        },
        "flac",
    );
    Ok(path.rsplit_once('/').ok_or_else(internal)?.0.to_owned())
}
pub(super) async fn check(db: &PgPool, root: &Dir, t: &Recording) -> Result<Availability> {
    use Availability::*;
    let Some(id) = find(db, t).await? else {
        return Ok(Unknown);
    };
    let folder = directory(&t.album_artist, &t.album, &t.release_type, t.year)?;
    let here = |path: &str| Path::new(path).parent() == Some(Path::new(&folder));
    let files=sqlx::query_as::<_,(String,i64,i32)>("SELECT f.path,f.size_bytes,f.duration_ms FROM files f JOIN tracks t ON t.id=f.track_id WHERE f.track_id=$1
 ORDER BY CASE WHEN t.duration_ms<=0 THEN 0 WHEN f.duration_ms<=0 THEN 1 WHEN abs(f.duration_ms::bigint-t.duration_ms::bigint)<=15000 THEN 0 ELSE 2 END,f.path")
 .bind(&id).fetch_all(db).await?;
    let mut size = None;
    let mut present = false;
    for (path, bytes, ms) in files {
        if !root.symlink_metadata(&path).is_ok_and(|m| m.is_file()) {
            continue;
        }
        present |= here(&path);
        if size.is_none()
            && (t.duration_ms <= 0 || (ms > 0 && t.duration_ms.abs_diff(i64::from(ms)) <= 15000))
        {
            size = Some(bytes.max(0))
        }
    }
    let Some(bytes) = size else {
        return Ok(Unknown);
    };
    if present || t.release_id.is_empty() {
        return Ok(Held);
    }
    let Some(home)=sqlx::query("SELECT r.provider,r.source_id,r.title,r.release_type,r.year,coalesce(nullif(trim(r.album_artist),''),r.artists_json->>0,'') AS credit FROM releases r JOIN tracks t ON t.release_id=r.id WHERE t.id=$1").bind(&id).fetch_optional(db).await? else{return Ok(Held)};
    let same =
        |provider: &str, source: &str| provider == t.source_provider && source == t.release_id;
    if same(home.try_get("provider")?, home.try_get("source_id")?)
        || folder
            == directory(
                home.try_get("credit")?,
                home.try_get("title")?,
                home.try_get("release_type")?,
                home.try_get("year")?,
            )?
    {
        return Ok(Held);
    }
    for (path,provider,source) in sqlx::query_as::<_,(String,String,String)>("SELECT p.path,r.provider,r.source_id FROM track_placements p JOIN releases r ON r.id=p.release_id WHERE p.track_id=$1").bind(id).fetch_all(db).await?{
 if (same(&provider,&source)||here(&path))&&root.symlink_metadata(&path).is_ok_and(|m|m.is_file()){return Ok(Held)}
 }
    Ok(Copy(bytes))
}
