//! Optional native health checks. Only signed-in clients get tool diagnostics.
use super::{Auth, cookies, store, unauthorized};
use axum::{
    extract::Request,
    http::{StatusCode, header},
    response::Response,
};
use serde_json::{Value, json};
use std::{
    process::Stdio,
    time::{Duration, Instant},
};
use tokio::{process::Command, sync::Mutex, time::timeout};
use ytmdl_server::response::RequestId;

const FEATURES: &[&str] = &[
    "mixes.groups",
    "mixes.artist",
    "mixes.decade",
    "mixes.favorites",
    "mixes.daypart",
    "radio.seeds",
    "radio.station",
    "history.stats",
    "search.lyrics",
    "listening.preferences",
    "library.covers",
    "search.more",
    "library.windows",
    "library.changes",
];

pub(super) struct Health {
    started: Instant,
    last: Mutex<Option<(Instant, Value)>>,
}
impl Default for Health {
    fn default() -> Self {
        Self {
            started: Instant::now(),
            last: Mutex::new(None),
        }
    }
}
async fn available(env: &str, name: &str) -> bool {
    let mut cmd = Command::new(std::env::var_os(env).unwrap_or_else(|| name.into()));
    cmd.env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .kill_on_drop(true)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if name == "yt-dlp" {
        cmd.args(["--ignore-config", "--version"]);
    } else {
        cmd.arg("-version");
    }
    matches!(timeout(Duration::from_secs(10),cmd.status()).await,Ok(Ok(s)) if s.success())
}
impl Health {
    async fn tools(&self) -> Value {
        let mut guard = self.last.lock().await;
        if let Some((at, data)) = &*guard
            && at.elapsed() < Duration::from_secs(30)
        {
            return data.clone();
        }
        let (yt, ff, probe) = tokio::join!(
            available("MUSICDL_YTDLP", "yt-dlp"),
            available("MUSICDL_FFMPEG", "ffmpeg"),
            available("MUSICDL_FFPROBE", "ffprobe")
        );
        let data = json!({"yt-dlp":{"ok":yt},"ffmpeg":{"ok":ff},"ffprobe":{"ok":probe}});
        *guard = Some((Instant::now(), data.clone()));
        data
    }
}
impl Auth {
    pub(crate) async fn health_response(&self, req: Request) -> Response {
        let id = RequestId::generate();
        let raw = cookies::get(req.headers(), cookies::SESSION)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let essential =
            url::form_urlencoded::parse(req.uri().query().unwrap_or_default().as_bytes())
                .find(|(k, _)| k == "scope")
                .is_some_and(|(_, v)| v.trim().eq_ignore_ascii_case("essential"));
        drop(req);
        let check = async {
            if let Some(token) = raw.as_deref() {
                store::verify(&self.db, token).await.map(|s| s.is_some())
            } else {
                sqlx::query("SELECT 1")
                    .execute(&self.db)
                    .await
                    .map_err(|_| super::internal())?;
                Ok(false)
            }
        };
        let state = timeout(Duration::from_secs(5), check).await;
        let ok = matches!(state, Ok(Ok(_)));
        let signed = matches!(state, Ok(Ok(true)));
        let mut res = if ok && !signed && raw.is_some() {
            id.error(&unauthorized())
        } else {
            let mut checks = json!({"database":{"ok":ok}});
            let mut status = if ok { "ok" } else { "unavailable" };
            if ok && !essential {
                let tools = self.diagnostics.tools().await;
                if let Some(map) = tools.as_object() {
                    if map.values().any(|v| v["ok"] != true) {
                        status = "degraded"
                    }
                    if signed {
                        checks.as_object_mut().unwrap().extend(map.clone());
                    }
                }
            }
            let mut payload = json!({"status":status,"checks":checks});
            if signed {
                payload["checks"]["application"] = json!({"ok":true});
                payload["features"] = json!(FEATURES);
                payload["version"] = json!(option_env!("YTMDL_BUILD_VERSION").unwrap_or("dev"));
                payload["uptime_seconds"] = json!(self.diagnostics.started.elapsed().as_secs());
            }
            id.data(
                if ok {
                    StatusCode::OK
                } else {
                    StatusCode::SERVICE_UNAVAILABLE
                },
                payload,
            )
        };
        res.headers_mut()
            .insert(header::CACHE_CONTROL, "no-store".parse().unwrap());
        res.headers_mut()
            .insert(header::VARY, "Cookie".parse().unwrap());
        res
    }
}
