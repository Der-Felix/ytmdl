use super::{Result, decode, internal};
use axum::{
    body::{Body, Bytes},
    http::{Method, StatusCode, header, request::Parts},
    response::Response,
};
use cap_std::fs::Dir;
use image::{ImageFormat, ImageReader, codecs::jpeg::JpegEncoder, imageops::FilterType};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use sqlx::{PgPool, Row};
use std::{
    collections::{HashSet, VecDeque},
    io::{Cursor, Read},
    path::Path,
    sync::{Arc, LazyLock},
};
use tokio::sync::{Mutex, Semaphore};
use ytmdl_server::{
    apperr::{AppError, Code},
    response::RequestId,
};

const MAX: u64 = 8 << 20;
static READS: Semaphore = Semaphore::const_new(16);
static CPU: LazyLock<Arc<Semaphore>> = LazyLock::new(|| Arc::new(Semaphore::new(2)));
#[derive(Default)]
pub(super) struct Cache(Mutex<VecDeque<(String, Bytes)>>);
fn invalid() -> AppError {
    AppError::new(Code::InvalidRequest, "Ungültiges Bild oder Coverformat.")
}
fn missing() -> AppError {
    AppError::new(Code::FileNotFound, "Kein lokales Cover vorhanden.")
}
pub fn matches(method: &Method, path: &str) -> bool {
    let Some(rest) = path.strip_prefix("/api/v1/library/") else {
        return false;
    };
    match rest.split('/').collect::<Vec<_>>().as_slice() {
        ["artists", key, "genres"] if !key.is_empty() => method == Method::PUT,
        ["artists" | "releases", key, "artwork"] if !key.is_empty() => matches!(
            *method,
            Method::GET | Method::HEAD | Method::PUT | Method::DELETE
        ),
        ["tracks", key, "artwork"] | ["artists" | "releases", key, "cover", _]
            if !key.is_empty() =>
        {
            matches!(*method, Method::GET | Method::HEAD)
        }
        _ => false,
    }
}

async fn genres(
    db: &PgPool,
    key: &str,
    parts: &Parts,
    body: Body,
    id: &RequestId,
) -> Result<Response> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Input {
        genres: Vec<String>,
    }
    let input: Input = decode(&parts.headers, body).await?;
    if input.genres.len() > 20 {
        return Err(AppError::new(
            Code::InvalidRequest,
            "Höchstens 20 Genres pro Künstler sind erlaubt.",
        ));
    }
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for value in input.genres {
        let text = value.trim();
        if text.chars().count() > 80 || text.chars().any(char::is_control) {
            return Err(AppError::new(Code::InvalidRequest, "Ungültiges Genre."));
        }
        if !text.is_empty() && seen.insert(text.to_lowercase()) {
            out.push(text.to_string())
        }
    }
    let saved=sqlx::query("UPDATE artists SET genres_json=to_jsonb($1::text[]),genres_manual=true,updated_at=now() WHERE id=$2")
        .bind(&out).bind(key).execute(db).await?;
    if saved.rows_affected() == 0 {
        return Err(AppError::new(
            Code::ArtistNotFound,
            "Dieser Künstler ist nicht in der Bibliothek.",
        ));
    }
    Ok(id.ok(out))
}

pub(super) async fn convert(data: Bytes, size: u32, upload: bool) -> Result<Bytes> {
    let permit = CPU.clone().acquire_owned().await.map_err(|_| internal())?;
    tokio::task::spawn_blocking(move || {
        let _hold = permit;
        let format = image::guess_format(&data).map_err(|_| invalid())?;
        if !matches!(format, ImageFormat::Png | ImageFormat::Jpeg)
            && (upload || format != ImageFormat::WebP)
        {
            return Err(invalid());
        }
        let (w, h) = ImageReader::with_format(Cursor::new(&data), format)
            .into_dimensions()
            .map_err(|_| invalid())?;
        if w == 0
            || h == 0
            || u64::from(w) * u64::from(h) > 25_000_000
            || (upload && w.max(h) > 4096)
        {
            return Err(invalid());
        }
        let mut reader = ImageReader::with_format(Cursor::new(&data), format);
        let mut limits = image::Limits::default();
        limits.max_alloc = Some(180 << 20);
        reader.limits(limits);
        let mut img = reader.decode().map_err(|_| invalid())?;
        if w.max(h) > size {
            img = img.resize(size, size, FilterType::CatmullRom)
        }
        let rgba = img.into_rgba8();
        let rgb = image::RgbImage::from_fn(rgba.width(), rgba.height(), |x, y| {
            let [r, g, b, a] = rgba.get_pixel(x, y).0;
            let alpha = u32::from(a);
            image::Rgb([r, g, b].map(|v| ((u32::from(v) * alpha + 24 * (255 - alpha)) / 255) as u8))
        });
        let mut out = Vec::new();
        JpegEncoder::new_with_quality(&mut out, if upload { 88 } else { 82 })
            .encode_image(&rgb)
            .map_err(|_| invalid())?;
        Ok(Bytes::from(out))
    })
    .await
    .map_err(|_| internal())?
}

async fn upload(parts: &Parts, body: Body) -> Result<Bytes> {
    let boundary = multer::parse_boundary(
        parts
            .headers
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .ok_or_else(invalid)?,
    )
    .map_err(|_| invalid())?;
    let limits = multer::SizeLimit::new()
        .whole_stream(9 << 20)
        .per_field(MAX);
    let mut form = multer::Multipart::with_constraints(
        body.into_data_stream(),
        boundary,
        multer::Constraints::new().size_limit(limits),
    );
    let mut data = None;
    while let Some(field) = form.next_field().await.map_err(|_| invalid())? {
        if field.name() == Some("image") && field.file_name().is_some() && data.is_none() {
            data = Some(field.bytes().await.map_err(|_| invalid())?)
        }
    }
    convert(data.ok_or_else(invalid)?, 1600, true).await
}

async fn replace(db: &PgPool, kind: &str, key: &str, data: Option<Bytes>) -> Result<()> {
    let mut tx = db.begin().await?;
    let lock = if kind == "artists" {
        sqlx::query("SELECT id FROM artists WHERE id=$1 FOR UPDATE")
    } else {
        sqlx::query("SELECT id FROM releases WHERE id=$1 FOR UPDATE")
    };
    if lock.bind(key).fetch_optional(&mut *tx).await?.is_none() {
        return Err(AppError::new(
            Code::ArtistNotFound,
            "Eintrag nicht gefunden.",
        ));
    }
    if let Some(data) = data {
        sqlx::query(
            "INSERT INTO library_artwork(kind,entity_id,image) VALUES($1,$2,$3)
            ON CONFLICT(kind,entity_id) DO UPDATE SET image=excluded.image,updated_at=now()",
        )
        .bind(kind)
        .bind(key)
        .bind(data.as_ref())
        .execute(&mut *tx)
        .await?;
    } else {
        sqlx::query("DELETE FROM library_artwork WHERE kind=$1 AND entity_id=$2")
            .bind(kind)
            .bind(key)
            .execute(&mut *tx)
            .await?;
    }
    sqlx::query("DELETE FROM library_covers WHERE kind=$1 AND entity_id=$2")
        .bind(kind)
        .bind(key)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(())
}

struct Original {
    data: Bytes,
    mime: &'static str,
    source: String,
    modified: i64,
    uploaded: Option<chrono::DateTime<chrono::Utc>>,
}
async fn original(db: &PgPool, root: &Arc<Dir>, kind: &str, key: &str) -> Result<Original> {
    let row=sqlx::query("SELECT image,updated_at FROM library_artwork WHERE
        kind=CASE WHEN $1='tracks' THEN 'releases' ELSE $1 END
        AND entity_id=CASE WHEN $1='tracks' THEN (SELECT release_id FROM tracks WHERE id=$2) ELSE $2 END
        AND octet_length(image)<=$3").bind(kind).bind(key).bind(MAX as i64).fetch_optional(db).await?;
    if let Some(row) = row {
        return Ok(Original {
            data: Bytes::from(row.try_get::<Vec<u8>, _>(0)?),
            mime: "image/jpeg",
            source: String::new(),
            modified: 0,
            uploaded: Some(row.try_get(1)?),
        });
    }
    let paths=sqlx::query_scalar::<_,String>("SELECT min(f.path) FROM files f JOIN tracks t ON t.id=f.track_id
        WHERE CASE $1 WHEN 'artists' THEN t.artist_id WHEN 'releases' THEN t.release_id ELSE t.id END=$2 AND f.path<>''
        GROUP BY regexp_replace(f.path,'/[^/]+$','') ORDER BY min(f.path) LIMIT 64")
        .bind(kind).bind(key).fetch_all(db).await?;
    let root = root.clone();
    tokio::task::spawn_blocking(move || {
        for audio in paths {
            let Some(parent) = Path::new(&audio).parent() else {
                continue;
            };
            for name in ["cover.jpg", "cover.jpeg", "cover.png", "cover.webp"] {
                let path = parent.join(name);
                if !root
                    .metadata(&path)
                    .is_ok_and(|m| m.is_file() && m.len() <= MAX)
                {
                    continue;
                }
                let Ok(file) = root.open(&path) else { continue };
                let file = file.into_std();
                let Ok(meta) = file.metadata() else { continue };
                if !meta.is_file() || meta.len() > MAX {
                    continue;
                }
                let mut data = Vec::new();
                if file.take(MAX + 1).read_to_end(&mut data).is_err() || data.len() as u64 > MAX {
                    continue;
                }
                let mime = match image::guess_format(&data) {
                    Ok(ImageFormat::Jpeg) => "image/jpeg",
                    Ok(ImageFormat::Png) => "image/png",
                    Ok(ImageFormat::WebP) => "image/webp",
                    _ => continue,
                };
                let modified = meta
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map_or(0, |t| t.as_nanos() as i64);
                return Ok(Original {
                    data: data.into(),
                    source: path.to_string_lossy().into_owned(),
                    mime,
                    modified,
                    uploaded: None,
                });
            }
        }
        Err(missing())
    })
    .await
    .map_err(|_| internal())?
}

async fn record(db: &PgPool, kind: &str, key: &str, hash: &str, src: &Original) -> Result<()> {
    let mut tx = db.begin().await?;
    let lock = if kind == "artists" {
        sqlx::query("SELECT id FROM artists WHERE id=$1 FOR KEY SHARE")
    } else {
        sqlx::query("SELECT id FROM releases WHERE id=$1 FOR KEY SHARE")
    };
    if lock.bind(key).fetch_optional(&mut *tx).await?.is_none() {
        return Err(missing());
    }
    sqlx::query("INSERT INTO library_covers(kind,entity_id,hash,source,size_bytes,mtime_ns)
        SELECT $1,$2,$3,$4,$5,$6 WHERE (SELECT updated_at FROM library_artwork WHERE kind=$1 AND entity_id=$2)
        IS NOT DISTINCT FROM $7::timestamptz ON CONFLICT(kind,entity_id) DO UPDATE SET hash=excluded.hash,
        source=excluded.source,size_bytes=excluded.size_bytes,mtime_ns=excluded.mtime_ns
        WHERE (library_covers.hash,library_covers.source,library_covers.size_bytes,library_covers.mtime_ns)
        IS DISTINCT FROM (excluded.hash,excluded.source,excluded.size_bytes,excluded.mtime_ns)")
        .bind(kind).bind(key).bind(hash).bind(&src.source).bind(if src.uploaded.is_some(){0}else{src.data.len() as i64})
        .bind(src.modified).bind(src.uploaded).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(())
}

pub async fn handle(
    auth: &super::Auth,
    parts: &Parts,
    body: Body,
    id: &RequestId,
) -> Result<Response> {
    let db = &auth.db;
    let mut segments = parts
        .uri
        .path()
        .trim_start_matches("/api/v1/library/")
        .split('/');
    let kind = segments.next().ok_or_else(invalid)?;
    let key = segments.next().ok_or_else(invalid)?;
    let action = segments.next().ok_or_else(invalid)?;
    if action == "genres" {
        return genres(db, key, parts, body, id).await;
    }
    let _slot = READS.acquire().await.map_err(|_| internal())?;
    if matches!(parts.method, Method::PUT | Method::DELETE) {
        let data = if parts.method == Method::PUT {
            Some(upload(parts, body).await?)
        } else {
            None
        };
        replace(db, kind, key, data).await?;
        return Ok(id.no_content());
    }
    let size = if action == "cover" {
        let n = segments
            .next()
            .and_then(|s| s.parse::<u32>().ok())
            .ok_or_else(invalid)?;
        if !matches!(n, 128 | 384 | 800) {
            return Err(invalid());
        }
        Some(n)
    } else {
        None
    };
    let version = url::form_urlencoded::parse(parts.uri.query().unwrap_or_default().as_bytes())
        .find(|(k, _)| k == "v")
        .map(|(_, v)| v.trim().to_owned())
        .unwrap_or_default();
    if size.is_some()
        && !version.is_empty()
        && (version.len() != 32
            || !version
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()))
    {
        return Err(invalid());
    }
    let src = original(
        db,
        auth.library_root.as_ref().ok_or_else(internal)?,
        kind,
        key,
    )
    .await?;
    let digest = hex::encode(Sha256::digest(&src.data));
    let hash = &digest[..32];
    let (data, mime, etag) = if let Some(size) = size {
        let cache_key = format!("{hash}-{size}");
        let cache = &auth.covers.0;
        let cached = cache
            .lock()
            .await
            .iter()
            .find(|(k, _)| k == &cache_key)
            .map(|(_, v)| v.clone());
        let bytes = if let Some(bytes) = cached {
            bytes
        } else {
            let bytes = convert(src.data.clone(), size, false)
                .await
                .map_err(|_| missing())?;
            let mut stored = cache.lock().await;
            let mut total = stored.iter().map(|(_, v)| v.len()).sum::<usize>() + bytes.len();
            while (stored.len() >= 512 || total > 32 << 20) && !stored.is_empty() {
                if let Some((_, old)) = stored.pop_front() {
                    total -= old.len()
                }
            }
            stored.push_back((cache_key.clone(), bytes.clone()));
            bytes
        };
        record(db, kind, key, hash, &src).await?;
        (bytes, "image/jpeg", format!("\"{cache_key}\""))
    } else {
        (src.data, src.mime, format!("\"{digest}\""))
    };
    let cache = if size.is_some() && version == hash {
        "private, max-age=31536000, immutable"
    } else {
        "private, no-cache"
    };
    let builder = Response::builder()
        .header(header::CACHE_CONTROL, cache)
        .header(header::ETAG, &etag)
        .header(header::CONTENT_TYPE, mime)
        .header(header::X_CONTENT_TYPE_OPTIONS, "nosniff");
    if parts
        .headers
        .get(header::IF_NONE_MATCH)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| {
            v.split(',')
                .any(|s| s.trim() == "*" || s.trim().trim_start_matches("W/") == etag)
        })
    {
        return builder
            .status(StatusCode::NOT_MODIFIED)
            .body(Body::empty())
            .map_err(|_| internal());
    }
    builder
        .header(header::CONTENT_LENGTH, data.len())
        .body(if parts.method == Method::HEAD {
            Body::empty()
        } else {
            Body::from(data)
        })
        .map_err(|_| internal())
}
