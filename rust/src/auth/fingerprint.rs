mod compare;
mod measure;
use super::{Auth, Result, internal};
use axum::{
    http::{Method, request::Parts},
    response::Response,
};
use chrono::{DateTime, Utc};
use serde_json::json;
use sqlx::{PgConnection, Row};
use std::path::PathBuf;
use ytmdl_server::{
    apperr::{AppError, Code},
    response::RequestId,
};

const BASE: &str = "/api/v1/library/audio-analysis";
fn tools() -> Option<(PathBuf, PathBuf)> {
    let decoder = PathBuf::from(std::env::var_os("YTMDL_RUST_FFMPEG")?);
    let calculator = PathBuf::from(std::env::var_os("YTMDL_RUST_FPCALC")?);
    (decoder.is_absolute() && calculator.is_absolute()).then_some((decoder, calculator))
}
pub(super) fn matches(method: &Method, path: &str) -> bool {
    tools().is_some()
        && ((method == Method::DELETE && path == BASE)
            || (method == Method::POST
                && path
                    .strip_prefix(BASE)
                    .and_then(|tail| tail.strip_prefix('/'))
                    .is_some_and(|key| !key.is_empty() && !key.contains('/'))))
}
fn missing() -> AppError {
    AppError::new(Code::FileNotFound, "Audiodatei nicht erreichbar.")
}
fn changed() -> AppError {
    AppError::new(
        Code::Conflict,
        "Die Datei wurde während der Analyse geändert.",
    )
}

pub(super) async fn handle(auth: &Auth, parts: &Parts, id: &RequestId) -> Result<Response> {
    let mut tx = auth.db.begin().await?;
    if !sqlx::query_scalar::<_, bool>("SELECT pg_try_advisory_xact_lock(192701,2)")
        .fetch_one(&mut *tx)
        .await?
    {
        return Err(AppError::new(
            Code::Conflict,
            "Eine Audioanalyse läuft bereits.",
        ));
    }
    if parts.method == Method::DELETE {
        sqlx::query("DELETE FROM audio_duplicate_pairs")
            .execute(&mut *tx)
            .await?;
        sqlx::query("DELETE FROM audio_fingerprints")
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        return Ok(id.no_content());
    }
    let (decoder, calculator) = tools().ok_or_else(internal)?;
    if !calculator.is_file() || !decoder.is_file() {
        return Err(AppError::new(
            Code::InvalidRequest,
            "Audioerkennung ist auf diesem Server nicht verfügbar.",
        ));
    }
    let key = parts.uri.path().rsplit('/').next().ok_or_else(missing)?;
    let row =
        sqlx::query("SELECT id,path,updated_at FROM files WHERE track_id=$1 ORDER BY id LIMIT 1")
            .bind(key)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or_else(missing)?;
    let file_id: String = row.try_get("id")?;
    let updated: DateTime<Utc> = row.try_get("updated_at")?;
    let path: String = row.try_get("path")?;
    let root = auth.library_root.clone().ok_or_else(internal)?;
    let (file, stat) = open_audio(root, path).await?;
    let modified = stat.modified().map_err(|_| missing())?;
    let measurement = measure::measure(
        file.try_clone().map_err(|_| missing())?,
        &decoder,
        &calculator,
    )
    .await;
    let after = file.metadata().map_err(|_| changed())?;
    if stat.len() != after.len() || after.modified().map_err(|_| changed())? != modified {
        return Err(changed());
    }
    let state = match &measurement {
        None => "failed",
        Some(w) if compare::usable(w) => "ready",
        _ => "inconclusive",
    };
    let words = measurement.unwrap_or_default();
    let duration:i64=sqlx::query_scalar("SELECT t.duration_ms::bigint FROM tracks t JOIN files f ON f.track_id=t.id WHERE t.id=$1 AND f.id=$2 AND f.updated_at=$3 FOR SHARE OF t,f").bind(key).bind(&file_id).bind(updated).fetch_optional(&mut *tx).await?.ok_or_else(changed)?;
    let generation = uuid::Uuid::new_v4().simple().to_string();
    let buckets = compare::buckets(&words);
    sqlx::query("DELETE FROM audio_duplicate_pairs WHERE first_id=$1 OR second_id=$1")
        .bind(key)
        .execute(&mut *tx)
        .await?;
    sqlx::query("INSERT INTO audio_fingerprints(track_id,file_id,file_updated_at,generation,size_bytes,mtime_ns,state,words,buckets)
        VALUES($1,$2,$3,$4,$5,$6,$7,$8::text::jsonb,$9) ON CONFLICT(track_id) DO UPDATE SET
        file_id=EXCLUDED.file_id,file_updated_at=EXCLUDED.file_updated_at,generation=EXCLUDED.generation,
        size_bytes=EXCLUDED.size_bytes,mtime_ns=EXCLUDED.mtime_ns,state=EXCLUDED.state,words=EXCLUDED.words,buckets=EXCLUDED.buckets,analyzed_at=now()")
        .bind(key).bind(file_id).bind(updated).bind(&generation).bind(stat.len() as i64)
        .bind(DateTime::<Utc>::from(modified).timestamp_nanos_opt().ok_or_else(internal)?).bind(state)
        .bind(json!(words).to_string()).bind(&buckets).execute(&mut *tx).await?;
    if state == "ready" {
        pairs(&mut tx, key, &generation, duration, buckets, words).await?
    }
    tx.commit().await?;
    Ok(id.ok(json!({"state":state})))
}

async fn pairs(
    conn: &mut PgConnection,
    key: &str,
    generation: &str,
    duration: i64,
    buckets: Vec<i32>,
    words: Vec<u32>,
) -> Result<()> {
    let rows=sqlx::query("SELECT a.track_id,a.generation,a.words::text FROM audio_fingerprints a
        JOIN files f ON f.id=a.file_id AND f.updated_at=a.file_updated_at JOIN tracks t ON t.id=a.track_id
        WHERE a.track_id<>$1 AND a.state='ready' AND a.buckets&&$2::integer[] AND abs(t.duration_ms-$3::bigint)<=greatest(2000,$3*0.03)
        ORDER BY a.track_id LIMIT 300").bind(key).bind(buckets).bind(duration).fetch_all(&mut *conn).await?;
    let matches = tokio::task::spawn_blocking(move || -> Result<Vec<_>> {
        let mut hits = Vec::new();
        for row in rows {
            let Ok(other) = serde_json::from_str::<Vec<u32>>(row.try_get(2)?) else {
                continue;
            };
            let score = compare::similarity(&words, &other);
            if score >= 0.92 {
                hits.push((
                    row.try_get::<String, _>(0)?,
                    row.try_get::<String, _>(1)?,
                    score,
                ))
            }
        }
        Ok(hits)
    })
    .await
    .map_err(|_| internal())??;
    for (other, version, score) in matches {
        let (a, b, ag, bg) = if key < other.as_str() {
            (key, other.as_str(), generation, version.as_str())
        } else {
            (other.as_str(), key, version.as_str(), generation)
        };
        sqlx::query("INSERT INTO audio_duplicate_pairs(first_id,second_id,first_generation,second_generation,similarity)
            VALUES($1,$2,$3,$4,$5) ON CONFLICT(first_id,second_id) DO UPDATE SET first_generation=EXCLUDED.first_generation,
            second_generation=EXCLUDED.second_generation,similarity=EXCLUDED.similarity").bind(a).bind(b).bind(ag).bind(bg).bind(score).execute(&mut *conn).await?;
    }
    Ok(())
}

pub(super) async fn open_audio(
    root: std::sync::Arc<cap_std::fs::Dir>,
    path: String,
) -> Result<(std::fs::File, std::fs::Metadata)> {
    let file = tokio::task::spawn_blocking(move || {
        if !root.metadata(&path).is_ok_and(|m| m.is_file()) {
            return Err(missing());
        }
        let mut options = cap_std::fs::OpenOptions::new();
        options.read(true);
        #[cfg(unix)]
        {
            use cap_std::fs::OpenOptionsExt;
            options.custom_flags(libc::O_NONBLOCK);
        }
        root.open_with(&path, &options)
            .map(|f| f.into_std())
            .map_err(|_| missing())
    })
    .await
    .map_err(|_| internal())??;
    let stat = file.metadata().map_err(|_| missing())?;
    if !stat.is_file() || stat.len() > 512 << 20 {
        return Err(AppError::new(
            Code::InvalidRequest,
            "Analyse unterstützt reguläre Audiodateien bis 512 MiB.",
        ));
    }
    Ok((file, stat))
}
