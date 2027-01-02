use super::{Result, internal};
use axum::{
    body::Body,
    http::{Method, StatusCode, header, request::Parts},
    response::Response,
};
use cap_std::fs::Dir;
use sqlx::PgPool;
use std::{path::Path, sync::Arc, time::SystemTime};
use tokio::io::{AsyncReadExt, AsyncSeekExt, SeekFrom};
use tokio_util::io::ReaderStream;
use ytmdl_server::apperr::{AppError, Code};

pub fn load() -> Result<Option<Arc<Dir>>> {
    std::env::var_os("YTMDL_LIBRARY_ROOT")
        .map(|path| {
            if !Path::new(&path).is_absolute() {
                return Err(internal());
            }
            Dir::open_ambient_dir(path, cap_std::ambient_authority())
                .map(Arc::new)
                .map_err(|_| internal())
        })
        .transpose()
}

pub fn parse(path: &str) -> Option<(bool, &str)> {
    let (kind, key) = path
        .strip_prefix("/api/v1/library/")?
        .strip_suffix("/stream")?
        .split_once('/')?;
    if key.is_empty() || key.contains('/') || !matches!(kind, "tracks" | "files") {
        return None;
    }
    Some((kind == "tracks", key))
}
pub(super) fn mime(path: &Path) -> Option<&'static str> {
    match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
        "opus" | "ogg" => Some("audio/ogg"),
        "mp3" => Some("audio/mpeg"),
        "m4a" => Some("audio/mp4"),
        "flac" => Some("audio/flac"),
        "mp4" | "oga" => Some("application/octet-stream"),
        _ => None,
    }
}
fn missing() -> AppError {
    AppError::new(
        Code::FileNotFound,
        "Audio file is inaccessible or missing from storage.",
    )
}
pub(super) async fn open(
    db: &PgPool,
    root: Arc<Dir>,
    track: bool,
    key: &str,
    fallback: bool,
) -> Result<(tokio::fs::File, u64, SystemTime, &'static str, String)> {
    let paths = if track {
        sqlx::query_scalar::<_, String>(
            "SELECT f.path FROM files f LEFT JOIN tracks t ON t.id=f.track_id
            WHERE f.track_id=$1 OR ($2 AND f.id=$1) ORDER BY CASE WHEN f.track_id=$1 THEN 0 ELSE 1 END,
            CASE WHEN t.duration_ms<=0 THEN 0 WHEN f.duration_ms<=0 THEN 1
            WHEN abs(f.duration_ms::bigint-t.duration_ms::bigint)<=15000 THEN 0 ELSE 2 END,f.path",
        ).bind(key).bind(fallback)
    } else {
        sqlx::query_scalar::<_, String>("SELECT path FROM files WHERE id=$1").bind(key)
    }
    .fetch_all(db)
    .await?;
    tokio::task::spawn_blocking(move || {
        for value in paths {
            let path = Path::new(&value);
            let Some(content_type) = mime(path) else {
                if !track {
                    return Err(AppError::new(
                        Code::UnsupportedMediaType,
                        "Unsupported audio media format.",
                    ));
                }
                continue;
            };
            // Both the metadata check and the actual open are confined to the directory handle.
            if !root.metadata(path).is_ok_and(|m| m.is_file()) {
                continue;
            }
            let Ok(file) = root.open(path) else { continue };
            let file = file.into_std();
            let Ok(meta) = file.metadata() else { continue };
            if !meta.is_file() {
                continue;
            }
            return Ok((
                tokio::fs::File::from_std(file),
                meta.len(),
                meta.modified().map_err(|_| internal())?,
                content_type,
                value,
            ));
        }
        Err(missing())
    })
    .await
    .map_err(|_| internal())?
}

// Half-open bounds keep the final byte and suffix cases overflow safe.
fn range(raw: &str, len: u64) -> Option<(u64, u64)> {
    let (first, last) = raw.strip_prefix("bytes=")?.trim().split_once('-')?;
    if len == 0 {
        return None;
    }
    if first.is_empty() {
        let n = last.parse::<u64>().ok()?;
        return (n > 0).then(|| (len.saturating_sub(n), len));
    }
    let start = first.parse::<u64>().ok()?;
    let end = if last.is_empty() {
        len
    } else {
        last.parse::<u64>().ok()?.saturating_add(1).min(len)
    };
    (start < end).then_some((start, end))
}

pub async fn handle(db: &PgPool, root: &Arc<Dir>, parts: &Parts) -> Result<Response> {
    let (track, key) = parse(parts.uri.path()).ok_or_else(internal)?;
    let (mut file, len, modified, mime, _) = open(db, root.clone(), track, key, true).await?;
    let date = httpdate::fmt_http_date(modified.max(SystemTime::UNIX_EPOCH));
    let stamp = httpdate::parse_http_date(&date).map_err(|_| internal())?;
    let headers = &parts.headers;
    let parsed = |key| {
        headers
            .get(key)
            .and_then(|v| httpdate::parse_http_date(v.to_str().ok()?).ok())
    };
    let mut res = Response::builder().header(header::LAST_MODIFIED, date);
    if headers.get(header::IF_MATCH).is_some_and(|v| v != "*")
        || (!headers.contains_key(header::IF_MATCH)
            && parsed(header::IF_UNMODIFIED_SINCE).is_some_and(|t| stamp > t))
    {
        return res
            .status(StatusCode::PRECONDITION_FAILED)
            .body(Body::empty())
            .map_err(|_| internal());
    }
    if headers.get(header::IF_NONE_MATCH).is_some_and(|v| v == "*")
        || (!headers.contains_key(header::IF_NONE_MATCH)
            && parsed(header::IF_MODIFIED_SINCE).is_some_and(|t| stamp <= t))
    {
        return res
            .status(StatusCode::NOT_MODIFIED)
            .body(Body::empty())
            .map_err(|_| internal());
    }
    let mut size = len;
    if let Some(raw) = headers.get(header::RANGE)
        && (!headers.contains_key(header::IF_RANGE) || parsed(header::IF_RANGE) == Some(stamp))
    {
        let text = raw.to_str().unwrap_or_default();
        let ranges = text
            .strip_prefix("bytes=")
            .into_iter()
            .flat_map(|s| s.split(','))
            .take(17)
            .filter_map(|s| range(&format!("bytes={}", s.trim()), len))
            .collect::<Vec<_>>();
        let Some(&(start, end)) = ranges.first() else {
            return res
                .status(StatusCode::RANGE_NOT_SATISFIABLE)
                .header(header::CONTENT_RANGE, format!("bytes */{len}"))
                .body(Body::empty())
                .map_err(|_| internal());
        };
        if text.matches(',').count() >= 16
            || ranges.iter().map(|(a, b)| u128::from(b - a)).sum::<u128>() > u128::from(len)
        {
            // Ignore excessively fragmented or overlapping ranges, serving the original representation once.
        } else if ranges.len() > 1 {
            let boundary = uuid::Uuid::new_v4().simple().to_string();
            let mut chunks = Vec::new();
            let footer = format!("--{boundary}--\r\n");
            let mut total = footer.len() as u64;
            for (start, end) in ranges {
                let part = format!(
                    "--{boundary}\r\nContent-Range: bytes {start}-{}/{len}\r\nContent-Type: {mime}\r\n\r\n",
                    end - 1
                );
                total += part.len() as u64 + (end - start) + 2;
                chunks.push((part, start, end - start));
            }
            let body = if parts.method == Method::HEAD {
                Body::empty()
            } else {
                Body::from_stream(async_stream::stream! {
                    use axum::body::Bytes;
                    let mut buf=vec![0;64*1024];
                    for (part,start,mut remaining) in chunks{
                        if let Err(e)=file.seek(SeekFrom::Start(start)).await {yield Err(e);return}
                        yield Ok(Bytes::from(part));
                        while remaining>0{
                            let n=remaining.min(buf.len() as u64) as usize;
                            if let Err(e)=file.read_exact(&mut buf[..n]).await {yield Err(e);return}
                            yield Ok(Bytes::copy_from_slice(&buf[..n]));
                            remaining-=n as u64;
                        }
                        yield Ok(Bytes::from_static(b"\r\n"));
                    }
                    yield Ok(Bytes::from(footer));
                })
            };
            return res
                .status(StatusCode::PARTIAL_CONTENT)
                .header(header::ACCEPT_RANGES, "bytes")
                .header(
                    header::CONTENT_TYPE,
                    format!("multipart/byteranges; boundary={boundary}"),
                )
                .header(header::CONTENT_LENGTH, total)
                .body(body)
                .map_err(|_| internal());
        } else {
            size = end - start;
            res = res.status(StatusCode::PARTIAL_CONTENT).header(
                header::CONTENT_RANGE,
                format!("bytes {start}-{}/{len}", end - 1),
            );
            file.seek(SeekFrom::Start(start))
                .await
                .map_err(|_| internal())?;
        }
    }
    let body = if parts.method == Method::HEAD {
        Body::empty()
    } else {
        Body::from_stream(ReaderStream::with_capacity(file.take(size), 64 * 1024))
    };
    res.header(header::CONTENT_TYPE, mime)
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::CONTENT_LENGTH, size)
        .body(body)
        .map_err(|_| internal())
}

pub fn lyrics_key(path: &str) -> Option<&str> {
    path.strip_prefix("/api/v1/library/tracks/")?
        .strip_suffix("/lyrics")
        .filter(|s| !s.is_empty() && !s.contains('/'))
}

pub(super) async fn remove_lyrics(db: PgPool, root: Arc<Dir>, key: String) -> Result<()> {
    let mut tx = db.begin().await?;
    if sqlx::query("UPDATE tracks SET lyrics_state='unknown',lyrics_provider='',lyrics_checked_at=NULL,updated_at=now() WHERE id=$1")
        .bind(&key).execute(&mut *tx).await?.rows_affected()==0{
        return Err(AppError::new(Code::TrackNotFound,"Track nicht gefunden."))
    }
    let paths=sqlx::query_scalar::<_,String>("SELECT f.path FROM files f JOIN tracks t ON t.id=f.track_id WHERE t.id=$1
        ORDER BY CASE WHEN t.duration_ms<=0 THEN 0 WHEN f.duration_ms<=0 THEN 1
        WHEN abs(f.duration_ms::bigint-t.duration_ms::bigint)<=15000 THEN 0 ELSE 2 END,f.path FOR UPDATE OF f")
        .bind(&key).fetch_all(&mut *tx).await?;
    sqlx::query("DELETE FROM track_lyrics_search WHERE track_id=$1")
        .bind(&key)
        .execute(&mut *tx)
        .await?;
    let dir = root.clone();
    let staged = tokio::task::spawn_blocking(move || {
        let audio = paths
            .iter()
            .map(Path::new)
            .find(|p| mime(p).is_some() && dir.symlink_metadata(p).is_ok_and(|m| m.is_file()))
            .ok_or_else(missing)?;
        let mut files = Vec::new();
        for ext in ["lrc", "txt"] {
            let path = audio.with_extension(ext);
            match dir.symlink_metadata(&path) {
                Ok(meta) if meta.is_file() => files.push((
                    path,
                    audio.with_file_name(format!(".ytmdl-{}.tmp", uuid::Uuid::new_v4())),
                )),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                _ => return Err(internal()),
            }
        }
        // Keep a backup link until the database commits. Restore without
        // replacing anything if a later sidecar cannot be removed.
        for (i, (path, tmp)) in files.iter().enumerate() {
            if dir.hard_link(path, &dir, tmp).is_err() {
                restore_sidecars(&dir, &files[..i]);
                return Err(internal());
            }
            if dir.remove_file(path).is_err() {
                let _ = dir.remove_file(tmp);
                restore_sidecars(&dir, &files[..i]);
                return Err(internal());
            }
        }
        Ok(files)
    })
    .await
    .map_err(|_| internal())??;
    let committed = tx.commit().await;
    tokio::task::spawn_blocking(move || {
        if committed.is_err() {
            restore_sidecars(&root, &staged);
            return Err(internal());
        }
        for (_, tmp) in staged {
            root.remove_file(tmp).map_err(|_| internal())?
        }
        Ok(())
    })
    .await
    .map_err(|_| internal())?
}

fn restore_sidecars(root: &Dir, files: &[(std::path::PathBuf, std::path::PathBuf)]) {
    for (path, tmp) in files {
        if root.hard_link(tmp, root, path).is_ok() {
            let _ = root.remove_file(tmp);
        }
    }
}

pub async fn lyrics(
    db: &PgPool,
    root: &Arc<Dir>,
    key: &str,
    id: &ytmdl_server::response::RequestId,
) -> Result<Response> {
    use serde_json::json;
    use sqlx::Row;
    let row = sqlx::query(
        "SELECT lyrics_state,lyrics_provider,lyrics_checked_at FROM tracks WHERE id=$1",
    )
    .bind(key)
    .fetch_optional(db)
    .await?
    .ok_or_else(|| AppError::new(Code::TrackNotFound, "Track nicht gefunden."))?;
    let sidecar = read_lyrics(db, root, key).await?;
    let state: &str = row.try_get(0)?;
    let mut result = json!({"track_id":key,"synced":false,"state":state});
    if let Some((path, content, synced)) = sidecar {
        let actual = if synced {
            "available_synced"
        } else {
            "available_plain"
        };
        result["path"] = json!(path);
        result["synced"] = json!(synced);
        if !content.is_empty() {
            result["content"] = json!(content)
        }
        if actual != state {
            result["drifted"] = json!(true);
            result["state"] = json!(actual);
        }
    } else if matches!(state, "available_synced" | "available_plain") {
        result["drifted"] = json!(true);
        result["state"] = json!("unknown");
        return Ok(id.ok(result));
    }
    let provider: &str = row.try_get(1)?;
    if !provider.is_empty() {
        result["provider"] = json!(provider)
    }
    if let Some(t) = row.try_get::<Option<chrono::DateTime<chrono::Utc>>, _>(2)? {
        result["checked_at"] = json!(super::store::timestamp(t))
    }
    Ok(id.ok(result))
}

pub(super) async fn read_lyrics(
    db: &PgPool,
    root: &Arc<Dir>,
    key: &str,
) -> Result<Option<(std::path::PathBuf, String, bool)>> {
    let (_, _, _, _, audio) = open(db, root.clone(), true, key, false).await?;
    let root = root.clone();
    tokio::task::spawn_blocking(move || -> Result<_> {
        use std::io::Read;
        for ext in ["lrc", "txt"] {
            let path = Path::new(&audio).with_extension(ext);
            let meta = match root.metadata(&path) {
                Ok(meta) => meta,
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => continue,
                Err(_) => return Err(internal()),
            };
            const MAX: u64 = 4 * 1024 * 1024;
            if !meta.is_file() || meta.len() > MAX {
                return Err(internal());
            }
            let mut data = Vec::new();
            root.open(&path)
                .map_err(|_| internal())?
                .take(MAX + 1)
                .read_to_end(&mut data)
                .map_err(|_| internal())?;
            if data.len() as u64 > MAX {
                return Err(internal());
            }
            return Ok(Some((
                path,
                String::from_utf8_lossy(&data).into_owned(),
                ext == "lrc",
            )));
        }
        Ok(None)
    })
    .await
    .map_err(|_| internal())?
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_ranges() {
        assert_eq!(range("bytes=4-4", 5), Some((4, 5)));
        assert_eq!(range("bytes=5-", 5), None);
        assert_eq!(range("bytes=0-18446744073709551615", 5), Some((0, 5)));
        assert_eq!(range("bytes=-99", 5), Some((0, 5)));
        assert_eq!(range("bytes=-0", 5), None);
        assert_eq!(range("bytes=0-", 0), None);
    }
}
