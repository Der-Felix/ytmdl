//! Serves the built web application like backend/internal/webapp.
use axum::{
    body::Body,
    extract::Request,
    http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode, header, request::Parts},
    response::{IntoResponse, Response},
};
use cap_std::fs::Dir;
use percent_encoding::percent_decode_str;
use std::{
    path::Path,
    sync::Arc,
    time::{Duration, SystemTime},
};
use tokio::io::{AsyncReadExt, AsyncSeekExt, SeekFrom};
use tokio_util::io::ReaderStream;
use ytmdl_server::response::RequestId;

const INDEX: &str = "index.html";

// Keep this in sync with nginx and the Go bridge. Only WebAssembly compilation is enabled.
const DOCUMENT_POLICY: &str = "default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; \
style-src 'self' 'sha256-E7zJXfkufcgTIQG1Th6iYnoGis+rTfZd044bgiM1kr4=' \
'sha256-P3zrZWkaCzrI/B9T0+WLFRTTY8rvTIfnbvP5TBI9Vgo=' 'sha256-YYLJe/bgx7gKdFc8dp3EM3/S8hpKeZs7JyhfBoZYPuk='; \
img-src 'self' blob: https:; media-src 'self' blob:; font-src 'self'; connect-src 'self'; \
worker-src 'self'; manifest-src 'self'; object-src 'none'; base-uri 'self'; form-action 'self'; \
frame-ancestors 'self'";
const API_POLICY: &str =
    "default-src 'none'; img-src 'self'; media-src 'self'; frame-ancestors 'self'";

/// Sets the security headers, replacing any the response already carries.
pub fn secure(res: &mut Response, api: bool) {
    let policy = if api { API_POLICY } else { DOCUMENT_POLICY };
    for (name, value) in [
        (header::CONTENT_SECURITY_POLICY, policy),
        (header::X_FRAME_OPTIONS, "SAMEORIGIN"),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
    ] {
        res.headers_mut()
            .insert(name, HeaderValue::from_static(value));
    }
}

/// Reports whether a raw request path belongs to the API, also when it is
/// percent-encoded or only reaches /api through dot segments.
pub fn is_api(path: &str) -> bool {
    let path = percent_decode_str(path).decode_utf8_lossy();
    let below = |p: &str| p == "api" || p.starts_with("api/");
    path.strip_prefix('/').is_some_and(below) || below(&clean(&path))
}

/// Resolves dot segments and repeated slashes into a name relative to the root.
fn clean(path: &str) -> String {
    let mut parts = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            _ => parts.push(part),
        }
    }
    parts.join("/")
}

// Precompressed siblings are an encoding of a file, not a file of their own.
fn public(name: &str) -> bool {
    !name.contains(['\\', '\0'])
        && !name.ends_with(".gz")
        && !name.split('/').any(|part| part.starts_with('.'))
}

/// The media type and whether a gzip sibling may replace the file.
fn mime(name: &str) -> (&'static str, bool) {
    let ext = Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    match ext.as_str() {
        "html" => ("text/html; charset=utf-8", true),
        "js" | "mjs" => ("text/javascript; charset=utf-8", true),
        "css" => ("text/css; charset=utf-8", true),
        "json" | "map" => ("application/json", true),
        "svg" => ("image/svg+xml", true),
        "txt" => ("text/plain; charset=utf-8", true),
        "xml" => ("text/xml; charset=utf-8", true),
        "webmanifest" => ("application/manifest+json", false),
        "png" => ("image/png", false),
        "jpg" | "jpeg" => ("image/jpeg", false),
        "gif" => ("image/gif", false),
        "webp" => ("image/webp", false),
        "avif" => ("image/avif", false),
        "ico" => ("image/x-icon", false),
        "woff" => ("font/woff", false),
        "woff2" => ("font/woff2", false),
        "ttf" => ("font/ttf", false),
        "otf" => ("font/otf", false),
        "wasm" => ("application/wasm", true),
        _ => ("application/octet-stream", false),
    }
}

fn accepts_gzip(headers: &HeaderMap) -> bool {
    let (mut gzip, mut wildcard) = (None::<f64>, None::<f64>);
    for part in headers
        .get_all(header::ACCEPT_ENCODING)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(','))
    {
        let mut params = part.split(';');
        let token = params.next().unwrap_or_default().trim();
        let mut q = 1.0;
        for (key, value) in params.filter_map(|p| p.split_once('=')) {
            if key.trim().eq_ignore_ascii_case("q") {
                q = value.trim().parse().unwrap_or(0.0);
            }
        }
        let slot = if token.eq_ignore_ascii_case("gzip") || token.eq_ignore_ascii_case("x-gzip") {
            &mut gzip
        } else if token == "*" {
            &mut wildcard
        } else {
            continue;
        };
        *slot = Some(slot.map_or(q, |old| old.max(q)));
    }
    gzip.or(wildcard).is_some_and(|q| q > 0.0)
}

/// Whether an entity tag list names `tag`. None without the header.
fn names_tag(headers: &HeaderMap, key: HeaderName, tag: &str, weak: bool) -> Option<bool> {
    headers.contains_key(&key).then(|| {
        headers
            .get_all(&key)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .flat_map(|v| v.split(','))
            .map(str::trim)
            .any(|t| t == "*" || t == tag || (weak && t.strip_prefix("W/") == Some(tag)))
    })
}

/// Half-open bounds, None for the whole file, Err when not satisfiable.
fn range(raw: &str, len: u64) -> Result<Option<(u64, u64)>, ()> {
    // shortcut: several ranges get the whole file, add multipart if a client needs it.
    if len == 0 || raw.contains(',') {
        return Ok(None);
    }
    let (first, last) = raw
        .strip_prefix("bytes=")
        .and_then(|s| s.split_once('-'))
        .ok_or(())?;
    let (first, last) = (first.trim(), last.trim());
    let number = |s: &str| {
        if s.bytes().all(|b| b.is_ascii_digit()) {
            s.parse::<u64>().map_err(|_| ())
        } else {
            Err(())
        }
    };
    let (start, end) = if first.is_empty() {
        (len.saturating_sub(number(last)?), len)
    } else if last.is_empty() {
        (number(first)?, len)
    } else {
        (number(first)?, number(last)?.saturating_add(1).min(len))
    };
    if start < end {
        Ok(Some((start, end)))
    } else {
        Err(())
    }
}

fn plain(status: StatusCode, text: &'static str) -> Response {
    (
        status,
        [(header::CONTENT_TYPE, "text/plain; charset=utf-8")],
        text,
    )
        .into_response()
}

fn missing() -> Response {
    plain(StatusCode::NOT_FOUND, "404 page not found\n")
}

/// Opens a regular file inside the root. Everything else counts as missing.
fn open(root: &Dir, name: &str) -> Option<(std::fs::File, std::fs::Metadata)> {
    // Checked before opening because opening a FIFO would block.
    if !root.metadata(name).is_ok_and(|m| m.is_file()) {
        return None;
    }
    let file = root.open(name).ok()?.into_std();
    let meta = file.metadata().ok().filter(|m| m.is_file())?;
    Some((file, meta))
}

struct Found {
    file: std::fs::File,
    size: u64,
    /// Seconds since 1970, 0 when unknown.
    modified: u64,
    mime: &'static str,
    /// Whether a gzip sibling exists and whether it was chosen.
    vary: bool,
    gzip: bool,
}

fn find(root: &Dir, name: &str, gzip: bool) -> Option<Found> {
    let (file, meta) = open(root, name)?;
    let (mime, compressible) = mime(name);
    let sibling = compressible
        .then(|| open(root, &format!("{name}.gz")))
        .flatten();
    let vary = sibling.is_some();
    let modified = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs());
    let chosen = sibling.filter(|_| gzip);
    let gzip = chosen.is_some();
    let (file, meta) = chosen.unwrap_or((file, meta));
    Some(Found {
        file,
        size: meta.len(),
        modified,
        mime,
        vary,
        gzip,
    })
}

/// A directory holding the built web application.
pub struct WebApp(Arc<Dir>);

/// Opens YTMDL_RUST_WEB_ROOT, None when it is not set.
pub fn load() -> Result<Option<Arc<WebApp>>, &'static str> {
    std::env::var_os("YTMDL_RUST_WEB_ROOT")
        .map(|path| WebApp::open(Path::new(&path)).map(Arc::new))
        .transpose()
}

impl WebApp {
    fn open(path: &Path) -> Result<Self, &'static str> {
        if !path.is_absolute() {
            return Err("web root must be an absolute path");
        }
        let root = Dir::open_ambient_dir(path, cap_std::ambient_authority())
            .map_err(|_| "cannot open web root")?;
        if open(&root, INDEX).is_none_or(|(_, meta)| meta.len() == 0) {
            return Err("web root has no usable index.html");
        }
        if !root.metadata("assets").is_ok_and(|m| m.is_dir()) {
            return Err("web root has no assets directory");
        }
        Ok(Self(Arc::new(root)))
    }

    /// Answers every path outside the API. The caller routes is_api paths elsewhere.
    pub async fn serve(&self, req: Request) -> Response {
        let (parts, _) = req.into_parts();
        let mut res = self.respond(&parts).await;
        secure(&mut res, false);
        res.headers_mut().insert(
            "x-request-id",
            HeaderValue::from_str(RequestId::generate().as_str()).unwrap(),
        );
        res
    }

    async fn respond(&self, parts: &Parts) -> Response {
        if !matches!(parts.method, Method::GET | Method::HEAD) {
            let mut res = plain(StatusCode::METHOD_NOT_ALLOWED, "Method Not Allowed\n");
            res.headers_mut()
                .insert(header::ALLOW, HeaderValue::from_static("GET, HEAD"));
            return res;
        }
        let path = parts.uri.path();
        let name = clean(&percent_decode_str(path).decode_utf8_lossy());
        if is_api(path) || !public(&name) {
            return missing();
        }
        let asset = name == "assets" || name.starts_with("assets/");
        let gzip = accepts_gzip(&parts.headers);
        let root = self.0.clone();
        let found = tokio::task::spawn_blocking(move || {
            // A missing bundle must never look like the application shell.
            find(&root, &name, gzip).or_else(|| {
                if asset {
                    None
                } else {
                    find(&root, INDEX, gzip)
                }
            })
        })
        .await;
        match found {
            Ok(Some(found)) => send(parts, found, asset)
                .await
                .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response()),
            Ok(None) => missing(),
            Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
        }
    }
}

async fn send(
    parts: &Parts,
    found: Found,
    asset: bool,
) -> Result<Response, Box<dyn std::error::Error + Send + Sync>> {
    let headers = &parts.headers;
    let date = |key| {
        headers
            .get(key)
            .and_then(|v| httpdate::parse_http_date(v.to_str().ok()?).ok())
    };
    // A zero time, as in reproducible images, says nothing about the content.
    let stamp =
        (found.modified > 0).then(|| SystemTime::UNIX_EPOCH + Duration::from_secs(found.modified));
    let tag = format!(
        "\"{:x}-{:x}{}\"",
        found.modified,
        found.size,
        if found.gzip { "-gzip" } else { "" }
    );

    let mut res = Response::builder().header(header::ETAG, &tag).header(
        header::CACHE_CONTROL,
        if asset {
            "public, max-age=31536000, immutable"
        } else {
            "no-cache, must-revalidate"
        },
    );
    if found.vary {
        res = res.header(header::VARY, "Accept-Encoding");
    }
    let current = names_tag(headers, header::IF_MATCH, &tag, false).unwrap_or_else(|| {
        !date(header::IF_UNMODIFIED_SINCE).is_some_and(|t| stamp.is_some_and(|s| s > t))
    });
    if !current {
        return Ok(res
            .status(StatusCode::PRECONDITION_FAILED)
            .body(Body::empty())?);
    }
    let cached = names_tag(headers, header::IF_NONE_MATCH, &tag, true).unwrap_or_else(|| {
        date(header::IF_MODIFIED_SINCE).is_some_and(|t| stamp.is_some_and(|s| s <= t))
    });
    if cached {
        // Explicit because hyper would announce a length of 0 for HEAD.
        return Ok(res
            .status(StatusCode::NOT_MODIFIED)
            .header(header::CONTENT_LENGTH, found.size)
            .body(Body::empty())?);
    }

    let (mut start, mut end) = (0, found.size);
    if let Some(raw) = headers.get(header::RANGE)
        && headers.get(header::IF_RANGE).is_none_or(|v| {
            v.as_bytes() == tag.as_bytes() || (stamp.is_some() && date(header::IF_RANGE) == stamp)
        })
    {
        match range(raw.to_str().unwrap_or_default(), found.size) {
            Ok(None) => {}
            Ok(Some(bounds)) => {
                (start, end) = bounds;
                res = res.status(StatusCode::PARTIAL_CONTENT).header(
                    header::CONTENT_RANGE,
                    format!("bytes {start}-{}/{}", end - 1, found.size),
                );
            }
            Err(()) => {
                let mut res = plain(StatusCode::RANGE_NOT_SATISFIABLE, "invalid range\n");
                res.headers_mut().insert(
                    header::CONTENT_RANGE,
                    format!("bytes */{}", found.size).parse()?,
                );
                return Ok(res);
            }
        }
    }
    if let Some(stamp) = stamp {
        res = res.header(header::LAST_MODIFIED, httpdate::fmt_http_date(stamp));
    }
    if found.gzip {
        res = res.header(header::CONTENT_ENCODING, "gzip");
    }
    let body = if parts.method == Method::HEAD {
        Body::empty()
    } else {
        let mut file = tokio::fs::File::from_std(found.file);
        file.seek(SeekFrom::Start(start)).await?;
        Body::from_stream(ReaderStream::with_capacity(
            file.take(end - start),
            64 * 1024,
        ))
    };
    Ok(res
        .header(header::CONTENT_TYPE, found.mime)
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::CONTENT_LENGTH, end - start)
        .body(body)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn api_paths() {
        for path in [
            "/api",
            "/api/",
            "/api/v1/x",
            "/%61pi/v1/x",
            "/assets/../api/v1/x",
            "/assets/%2e%2e/api",
            "//api/v1",
            "/api/../x",
        ] {
            assert!(is_api(path), "{path}");
        }
        for path in ["/", "/apiary", "/assets/api/x", "*", ""] {
            assert!(!is_api(path), "{path}");
        }
    }

    #[test]
    fn gzip_negotiation() {
        for (value, want) in [
            ("", false),
            ("gzip", true),
            ("GZIP", true),
            ("deflate, gzip;q=0.5", true),
            ("gzip;q=0", false),
            ("gzip; q=0.0", false),
            ("*", true),
            ("*;q=0", false),
            ("gzip;q=0, *", false),
            ("br", false),
            ("identity", false),
            ("x-gzip", true),
            ("gzip;q=bogus", false),
            ("br;q=1.0, gzip;q=0.01", true),
        ] {
            let mut headers = HeaderMap::new();
            headers.insert(header::ACCEPT_ENCODING, value.parse().unwrap());
            assert_eq!(accepts_gzip(&headers), want, "{value}");
        }
    }

    #[test]
    fn bounded_ranges() {
        assert_eq!(range("bytes=0-6", 9), Ok(Some((0, 7))));
        assert_eq!(range("bytes=4-18446744073709551615", 9), Ok(Some((4, 9))));
        assert_eq!(range("bytes=-99", 9), Ok(Some((0, 9))));
        assert_eq!(range("bytes=0-1,3-4", 9), Ok(None));
        assert_eq!(range("bytes=0-", 0), Ok(None));
        for raw in [
            "bytes=9-",
            "bytes=-0",
            "bytes=-",
            "bytes=5-4",
            "bytes=+1-2",
            "lines=0-1",
        ] {
            assert_eq!(range(raw, 9), Err(()), "{raw}");
        }
    }
}
