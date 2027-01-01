use super::{Auth, Result, fingerprint::open_audio, internal};
use axum::response::Response;
use serde_json::{Value, json};
use std::{
    path::PathBuf,
    process::Stdio,
    time::{Duration, UNIX_EPOCH},
};
use tokio::{io::AsyncReadExt, process::Command};
use ytmdl_server::{
    apperr::{AppError, Code},
    response::RequestId,
};

fn tool() -> Option<PathBuf> {
    let path = PathBuf::from(std::env::var_os("YTMDL_RUST_LOUDNESS")?);
    (cfg!(unix) && path.is_absolute()).then_some(path)
}
pub(super) fn key(path: &str) -> Option<&str> {
    let key = path
        .strip_prefix("/api/v1/library/tracks/")?
        .strip_suffix("/loudness")?;
    (!key.is_empty() && !key.contains('/') && tool().is_some()).then_some(key)
}
fn invalid() -> AppError {
    AppError::new(
        Code::InvalidRequest,
        "Keine gültige Lautstärkemessung erhalten.",
    )
}
fn parse(data: &[u8]) -> Option<(f64, f64, f64)> {
    let start = data.iter().rposition(|b| *b == b'{')?;
    let end = data.iter().rposition(|b| *b == b'}')?;
    let v: Value = serde_json::from_slice(data.get(start..=end)?).ok()?;
    let read = |field: &str| v[field].as_str()?.trim().parse::<f64>().ok();
    let (i, tp) = (read("input_i")?, read("input_tp")?);
    if i == f64::NEG_INFINITY && tp == f64::NEG_INFINITY {
        return Some((0., -99., -99.));
    }
    if !i.is_finite() || !tp.is_finite() {
        return None;
    }
    Some(((-16. - i).min(-1.5 - tp).clamp(-24., 6.), i, tp))
}
async fn measure(file: std::fs::File) -> Option<(f64, f64, f64)> {
    let mut child = Command::new(tool()?)
        .env_clear()
        .args([
            "-nostdin",
            "-hide_banner",
            "-nostats",
            "-threads",
            "1",
            "-protocol_whitelist",
            "file,pipe",
            "-format_whitelist",
            "mp3,flac,ogg,wav,mov,matroska,webm,aac",
            "-i",
            "/dev/fd/0",
            "-map",
            "0:a:0",
            "-vn",
            "-af",
            "loudnorm=I=-16:TP=-1.5:LRA=11:print_format=json",
            "-f",
            "null",
            "-",
        ])
        .stdin(file)
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .ok()?;
    let mut stderr = child.stderr.take()?;
    let mut buf = [0; 8192];
    let mut tail = Vec::new();
    loop {
        let n = stderr.read(&mut buf).await.ok()?;
        if n == 0 {
            break;
        }
        tail.extend_from_slice(&buf[..n]);
        if tail.len() > 65536 {
            tail.drain(..tail.len() - 65536);
        }
    }
    if !child.wait().await.ok()?.success() {
        return None;
    }
    parse(&tail)
}
pub(super) async fn handle(auth: &Auth, path: &str, id: &RequestId) -> Result<Response> {
    let key = key(path).ok_or_else(internal)?;
    let mut tx = auth.db.begin().await?;
    if !sqlx::query_scalar::<_, bool>("SELECT pg_try_advisory_xact_lock(192701,5)")
        .fetch_one(&mut *tx)
        .await?
    {
        return Err(AppError::new(
            Code::InvalidRequest,
            "Eine Lautstärkeanalyse läuft bereits. Bitte gleich erneut versuchen.",
        ));
    }
    let (duration,file_id,path)=sqlx::query_as::<_,(i64,Option<String>,Option<String>)>("SELECT t.duration_ms::bigint,f.id,f.path FROM tracks t LEFT JOIN files f ON f.track_id=t.id WHERE t.id=$1 ORDER BY CASE WHEN t.duration_ms<=0 THEN 0 WHEN f.duration_ms<=0 THEN 1 WHEN abs(f.duration_ms::bigint-t.duration_ms::bigint)<=15000 THEN 0 ELSE 2 END,f.path LIMIT 1").bind(key).fetch_optional(&mut *tx).await?.ok_or_else(||AppError::new(Code::TrackNotFound,"Titel nicht gefunden."))?;
    let (Some(fid), Some(path)) = (file_id, path) else {
        return Err(AppError::new(Code::FileNotFound, "Audiodatei fehlt."));
    };
    if duration > 3600000 {
        return Err(invalid());
    }
    let (file, stat) = open_audio(
        auth.library_root.clone().ok_or_else(internal)?,
        path.clone(),
    )
    .await?;
    let stamp = stat.modified().map_err(|_| invalid())?;
    let nanos = i64::try_from(
        stamp
            .duration_since(UNIX_EPOCH)
            .map_err(|_| invalid())?
            .as_nanos(),
    )
    .map_err(|_| invalid())?;
    let size = stat.len() as i64;
    let cached=sqlx::query_as::<_,(f64,f64,f64)>("SELECT gain_db,integrated_lufs,true_peak_db FROM track_loudness WHERE track_id=$1 AND file_id=$2 AND size_bytes=$3 AND mtime_ns=$4").bind(key).bind(&fid).bind(size).bind(nanos).fetch_optional(&mut *tx).await?;
    let (gain, i, tp) = if let Some(row) = cached {
        row
    } else {
        let measurement = tokio::time::timeout(
            Duration::from_secs(120),
            measure(file.try_clone().map_err(|_| invalid())?),
        )
        .await
        .ok()
        .flatten()
        .ok_or_else(invalid)?;
        let after = file.metadata().map_err(|_| invalid())?;
        if stat.len() != after.len() || after.modified().ok() != Some(stamp) {
            return Err(invalid());
        }
        let result=sqlx::query("INSERT INTO track_loudness(track_id,file_id,size_bytes,mtime_ns,gain_db,integrated_lufs,true_peak_db)
 SELECT track_id,id,$3,$4,$5,$6,$7 FROM files WHERE track_id=$1 AND id=$2 AND path=$8
 ON CONFLICT(track_id) DO UPDATE SET file_id=EXCLUDED.file_id,size_bytes=EXCLUDED.size_bytes,mtime_ns=EXCLUDED.mtime_ns,gain_db=EXCLUDED.gain_db,integrated_lufs=EXCLUDED.integrated_lufs,true_peak_db=EXCLUDED.true_peak_db,analyzed_at=now()")
 .bind(key).bind(fid).bind(size).bind(nanos).bind(measurement.0).bind(measurement.1).bind(measurement.2).bind(path).execute(&mut *tx).await?;
        if result.rows_affected() != 1 {
            return Err(invalid());
        }
        measurement
    };
    tx.commit().await?;
    Ok(id.ok(json!({"gain_db":gain,"integrated_lufs":i,"true_peak_db":tp})))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn gain_is_limited_by_peak_and_bounds() {
        for (i, tp, gain) in [
            ("-24", "-2", 0.5),
            ("-40", "-18", 6.),
            ("12", "1", -24.),
            ("-14", "-4", -2.),
        ] {
            let data = format!("info {}", json!({"input_i":i,"input_tp":tp}));
            assert_eq!(parse(data.as_bytes()).unwrap().0, gain)
        }
        for i in ["NaN", "-inf", "inf", ""] {
            assert!(parse(json!({"input_i":i,"input_tp":"-1"}).to_string().as_bytes()).is_none())
        }
    }
}
