//! Media session administration and the session pool of the download worker.
//!
//! The Go worker keeps its own pool and in-use state in memory. Enable these routes only
//! on a database no Go worker downloads from, until that worker uses this pool.
//!
//! YTMDL_RUST_MEDIA_COOKIES      absolute private directory, never the one Go uses
//! YTMDL_RUST_MEDIA_YTDLP        absolute yt-dlp path, probes are refused without it
//! YTMDL_RUST_MEDIA_COOKIE_FILE  optional externally managed cookie file
mod cookies;
mod limiter;
mod pool;
mod probe;
mod service;
mod session;
mod storage;
pub(super) mod worker;

use super::{Auth, Result, decode, internal, store};
use axum::{
    body::{Body, Bytes, to_bytes},
    http::{Method, header, request::Parts},
    response::Response,
};
use cookies::{MAX_FILE, invalid};
use percent_encoding::percent_decode_str;
use serde::Serializer;
use service::Service;
use std::{env, path::PathBuf, sync::Arc};
use tokio::sync::OnceCell;
use ytmdl_server::{
    apperr::{AppError, Code},
    response::RequestId,
};

fn stamp<S: Serializer>(at: &session::Time, out: S) -> std::result::Result<S::Ok, S::Error> {
    out.serialize_str(&store::timestamp(*at))
}
fn stamp_some<S: Serializer>(
    at: &Option<session::Time>,
    out: S,
) -> std::result::Result<S::Ok, S::Error> {
    out.collect_str(&at.map(store::timestamp).unwrap_or_default())
}

pub(super) fn capacity() -> Option<Option<usize>> {
    SERVICE.get().map(|s| s.pool.worker_capacity())
}

static SERVICE: OnceCell<Arc<Service>> = OnceCell::const_new();
async fn service(auth: &Auth) -> Result<&'static Arc<Service>> {
    // One process serves one application database.

    SERVICE
        .get_or_try_init(|| async {
            let path = |key| {
                env::var_os(key)
                    .filter(|v| !v.is_empty())
                    .map(PathBuf::from)
            };
            let dir = path("YTMDL_RUST_MEDIA_COOKIES").ok_or_else(|| {
                AppError::new(
                    Code::StorageUnavailable,
                    "Cookie storage is not configured.",
                )
            })?;
            let foreign: Vec<_> = [
                "MUSICDL_COOKIE_DIR",
                "YTDM_COOKIE_DIR",
                "MUSICDL_COOKIE_FILE",
                "YTDM_COOKIEFILE",
            ]
            .into_iter()
            .filter_map(path)
            .collect();
            let legacy = path("YTMDL_RUST_MEDIA_COOKIE_FILE");
            let storage = Arc::new(storage::Storage::open(&dir, legacy, &foreign)?);
            let clients = env::var("MUSICDL_YTDLP_PLAYER_CLIENTS")
                .or_else(|_| env::var("YTDM_YTDLP_PLAYER_CLIENTS"))
                .ok()
                .map(|v| v.trim().to_owned())
                .filter(|v| {
                    !v.is_empty()
                        && v.bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b"_,+-".contains(&b))
                });
            let c = &auth.media_config;
            let limits = pool::Config {
                leases: c.max_leases_per_session as usize,
                session_rate: c.session_requests_per_second,
                session_burst: c.session_burst as u32,
                family_rate: c.global_requests_per_second,
                family_burst: c.global_burst as u32,
                ..Default::default()
            };
            let service = Service {
                db: auth.db.clone(),
                pool: pool::Pool::new(limits, storage.clone(), Some(auth.db.clone())),
                storage,
                prober: probe::Prober {
                    program: path("YTMDL_RUST_MEDIA_YTDLP").filter(|p| p.is_absolute()),
                    clients,
                },
                probes: Default::default(),
            };
            service.load().await?;
            Ok(Arc::new(service))
        })
        .await
}

/// Splits a route into session id and action. Both are empty for the collection.
fn target(path: &str) -> Option<(String, &str)> {
    let rest = path
        .strip_prefix("/api/v1/admin/media-sessions")
        .or_else(|| path.strip_prefix("/api/v1/media-sessions"))?;
    if matches!(rest, "" | "/") {
        return Some((String::new(), ""));
    }
    let rest = rest.strip_prefix('/')?;
    let (id, action) = match rest.split_once('/') {
        Some((id, action @ ("cookies" | "probe"))) => (id, action),
        Some(_) => return None,
        None => (rest, ""),
    };
    let id = percent_decode_str(id).decode_utf8().ok()?.into_owned();
    (!id.is_empty()).then_some((id, action))
}

pub(super) fn matches(method: &Method, path: &str) -> bool {
    match target(path) {
        Some((id, "")) if id.is_empty() => matches!(*method, Method::GET | Method::POST),
        Some((_, "")) => matches!(*method, Method::GET | Method::PATCH | Method::DELETE),
        Some(_) => method == Method::POST,
        None => false,
    }
}

async fn upload(parts: &Parts, body: Body) -> Result<(Bytes, Option<String>)> {
    let large = || invalid("Cookie file exceeds 25 MiB limit.");
    let kind = parts
        .headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    if !kind.starts_with("multipart/form-data") {
        let data = to_bytes(body, MAX_FILE).await.map_err(|_| large())?;
        return Ok((data, None));
    }
    let malformed =
        || invalid("Failed to parse multipart cookie upload: request too large or malformed.");
    let boundary = multer::parse_boundary(kind).map_err(|_| malformed())?;
    let limits = multer::SizeLimit::new().whole_stream((MAX_FILE + (1 << 20)) as u64);
    let mut form = multer::Multipart::with_constraints(
        body.into_data_stream(),
        boundary,
        multer::Constraints::new().size_limit(limits),
    );
    let mut account = None;
    let mut file: Option<(usize, Bytes)> = None;
    while let Some(field) = form.next_field().await.map_err(|_| malformed())? {
        let name = field.name().unwrap_or_default().to_owned();
        let is_file = field.file_name().is_some();
        let data = field.bytes().await.map_err(|_| malformed())?;
        if is_file {
            // The known field names win in this order, then the first other file.
            let known = ["file", "cookies", "cookie_file"];
            let rank = known.iter().position(|k| *k == name).unwrap_or(known.len());
            if file.as_ref().is_none_or(|(best, _)| rank < *best) {
                file = Some((rank, data));
            }
        } else if name == "account" && account.is_none() {
            let text = String::from_utf8(data.into())
                .map_err(|_| invalid("Session account must be valid UTF-8 text."))?;
            account = Some(text);
        }
    }
    match file {
        Some((_, data)) if data.len() > MAX_FILE => Err(large()),
        Some((_, data)) if !data.is_empty() => Ok((data, account)),
        _ => Err(invalid("No cookie file uploaded in multipart form.")),
    }
}

/// Finishes a change even when the client disconnects, so that files, rows and
/// the pool stay consistent.
async fn finish<T: Send + 'static>(
    work: impl Future<Output = Result<T>> + Send + 'static,
) -> Result<T> {
    tokio::spawn(work).await.map_err(|_| internal())?
}

/// The caller has already checked administrator rights and the CSRF token.
pub(super) async fn handle(
    auth: &Auth,
    parts: &Parts,
    body: Body,
    id: &RequestId,
) -> Result<Response> {
    let (key, action) = target(parts.uri.path()).ok_or_else(internal)?;
    let service = service(auth).await?;
    Ok(match (&parts.method, action) {
        (&Method::GET, _) if key.is_empty() => id.ok(service.list().await?),
        (&Method::GET, _) => id.ok(service.get(&key).await?),
        (&Method::POST, "cookies") => {
            let (data, account) = upload(parts, body).await?;
            id.ok(finish(async move { service.upload(&key, data, account).await }).await?)
        }
        (&Method::POST, "probe") => id.ok(finish(async move { service.probe(&key).await }).await?),
        (&Method::POST, _) => {
            let input = decode(&parts.headers, body).await?;
            id.created(finish(async move { service.create(input).await }).await?)
        }
        (&Method::PATCH, _) => {
            let input = decode(&parts.headers, body).await?;
            id.ok(finish(async move { service.update(&key, input).await }).await?)
        }
        (&Method::DELETE, _) => {
            finish(async move { service.delete(&key).await }).await?;
            id.no_content()
        }
        _ => return Err(internal()),
    })
}

#[test]
fn routes() {
    let base = "/api/v1/admin/media-sessions";
    for (method, path, expected) in [
        (Method::GET, base.to_owned(), true),
        (Method::POST, format!("{base}/"), true),
        (Method::PATCH, base.to_owned(), false),
        (Method::GET, "/api/v1/media-sessions/a".into(), true),
        (Method::DELETE, format!("{base}/a"), true),
        (Method::POST, format!("{base}/a"), false),
        (Method::POST, format!("{base}/a/cookies"), true),
        (Method::GET, format!("{base}/a/probe"), false),
        (Method::POST, format!("{base}//probe"), false),
        (Method::POST, format!("{base}/a/cookies/x"), false),
        (Method::GET, format!("{base}s"), false),
    ] {
        assert_eq!(matches(&method, &path), expected, "{method} {path}");
    }
    let legacy = target("/api/v1/media-sessions/legacy%3Adefault_cookiefile/probe").unwrap();
    assert_eq!(legacy, (session::LEGACY.to_owned(), "probe"));
}
