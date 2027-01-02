//! Release metadata only. Never fetch assets or run an update command.
use super::{Auth, Result, decode, internal};
use axum::{
    body::Body,
    http::{Method, request::Parts},
    response::Response,
};
use reqwest::{Client, redirect::Policy};
use semver::{BuildMetadata, Version};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{env, net::IpAddr, time::Duration};
use tokio::{sync::Mutex, time::Instant};
use url::Url;
use ytmdl_server::{
    apperr::{AppError, Code},
    response::RequestId,
};

const ASSETS: [&str; 6] = [
    "release-manifest.json",
    "SHA256SUMS",
    "ytmdlctl-linux-amd64",
    "ytmdlctl-linux-arm64",
    "ytmdlctl-darwin-amd64",
    "ytmdlctl-darwin-arm64",
];
const CURRENT: &str = match option_env!("YTMDL_BUILD_VERSION") {
    Some(v) => v,
    None => "dev",
};
const BASE: &str = "/api/v1/system/update";
pub(super) fn matches(method: &Method, path: &str) -> bool {
    env::var_os("YTMDL_RUST_UPDATES").is_some()
        && matches!(
            (method, path.strip_prefix(BASE)),
            (&Method::GET, Some(""))
                | (&Method::POST, Some("/check"))
                | (&Method::PUT, Some("/channel"))
        )
}
fn version(tag: &str) -> Option<Version> {
    let raw = tag.trim();
    let mut v = Version::parse(raw.strip_prefix('v').unwrap_or(raw)).ok()?;
    v.build = BuildMetadata::EMPTY;
    Some(v)
}
fn eligible(v: &Value, dev: bool) -> Option<Version> {
    let ver = version(v["tag_name"].as_str()?)?;
    if v.get("draft").is_some_and(|x| x != false)
        || v.get("prerelease").is_some_and(|x| !x.is_boolean())
        || v["prerelease"].as_bool().unwrap_or(false) != dev
        || ver.pre.is_empty() == dev
    {
        return None;
    }
    if dev {
        let assets = v["assets"].as_array()?;
        if !ASSETS
            .iter()
            .all(|name| assets.iter().any(|a| a["name"] == *name))
        {
            return None;
        }
    }
    Some(ver)
}
fn latest(list: &[Value], dev: bool) -> Option<(Version, &Value)> {
    list.iter()
        .filter_map(|v| Some((eligible(v, dev)?, v)))
        .reduce(|a, b| if a.0 < b.0 { b } else { a })
}
fn release(out: &mut Value, body: &Value, current: Option<Version>) -> Option<&'static str> {
    let dev = out["channel"] == "development";
    let (ver, info) = if dev {
        let list = body.as_array()?;
        let pre = latest(list, true);
        if let Some((stable, _)) = latest(list, false)
            && current.as_ref().is_none_or(|v| v < &stable)
            && pre.as_ref().is_none_or(|(v, _)| v < &stable)
        {
            out["newer_stable_version"] = json!(stable.to_string());
        }
        let Some(item) = pre else {
            return Some("no_channel_release");
        };
        item
    } else {
        (eligible(body, false)?, body)
    };
    if !ver.pre.is_empty() {
        out["latest_prerelease"] = json!(true)
    }
    out["latest_version"] = json!(ver.to_string());
    for (src, dst) in [
        ("name", "release_name"),
        ("published_at", "published_at"),
        ("body", "release_notes"),
    ] {
        if let Some(value) = info[src].as_str().filter(|s| !s.is_empty()) {
            out[dst] = json!(value)
        }
    }
    if let Some(url) = info["html_url"]
        .as_str()
        .map(str::trim)
        .filter(|s| s.starts_with("https://github.com/"))
    {
        out["release_url"] = json!(url)
    }
    Some(match current {
        None => "development_version",
        Some(v) if v < ver => {
            let base = format!(
                "ytmdlctl update --channel {} --target {ver}",
                if dev { "development" } else { "stable" }
            );
            out["update_commands"] = json!([format!("{base} --dry-run"), base]);
            "update_available"
        }
        Some(v) if v > ver => "ahead_of_channel",
        _ => "up_to_date",
    })
}
struct Cache {
    value: Value,
    finished: Instant,
    until: Instant,
}
pub(super) struct Updates {
    base: Url,
    repo: String,
    enabled: bool,
    client: Client,
    cache: Mutex<Option<Cache>>,
    ttl: Duration,
}
impl Updates {
    pub(super) fn load() -> Result<Option<Self>> {
        let Ok(value) = env::var("YTMDL_RUST_UPDATES") else {
            return Ok(None);
        };
        let base = Url::parse(&value).map_err(|_| internal())?;
        let local = base.scheme() == "http"
            && base
                .host_str()
                .and_then(|s| s.parse::<IpAddr>().ok())
                .is_some_and(|ip| ip.is_loopback());
        if (!local && base.as_str() != "https://api.github.com/")
            || base.path() != "/"
            || base.query().is_some()
            || base.fragment().is_some()
            || !base.username().is_empty()
            || base.password().is_some()
        {
            return Err(internal());
        }
        let repo =
            env::var("MUSICDL_UPDATE_REPOSITORY").unwrap_or_else(|_| "Der-Felix/ytmdl".into());
        let enabled = match env::var("MUSICDL_UPDATE_CHECKS_ENABLED").as_deref() {
            Ok("false" | "0") => false,
            Ok("true" | "1") | Err(env::VarError::NotPresent) => true,
            _ => return Err(internal()),
        };
        let ttl = match env::var("MUSICDL_UPDATE_CHECK_INTERVAL") {
            Ok(s) => {
                let (value, scale) = if let Some(v) = s.strip_suffix('h') {
                    (v, 3600)
                } else if let Some(v) = s.strip_suffix('m') {
                    (v, 60)
                } else if let Some(v) = s.strip_suffix('s') {
                    (v, 1)
                } else {
                    return Err(internal());
                };
                let secs = value
                    .parse::<u64>()
                    .ok()
                    .and_then(|v| v.checked_mul(scale))
                    .ok_or_else(internal)?;
                Duration::from_secs(secs.clamp(300, 31536000))
            }
            Err(_) => Duration::from_secs(3600),
        };
        let client = Client::builder()
            .no_proxy()
            .redirect(Policy::none())
            .timeout(Duration::from_secs(10))
            .build()
            .map_err(|_| internal())?;
        Ok(Some(Self {
            base,
            repo,
            enabled,
            client,
            cache: Mutex::new(None),
            ttl,
        }))
    }
    async fn fetch(&self, dev: bool) -> std::result::Result<Value, &'static str> {
        let endpoint = if dev {
            "releases?per_page=30"
        } else {
            "releases/latest"
        };
        let url = self
            .base
            .join(&format!("/repos/{}/{endpoint}", self.repo))
            .map_err(|_| "configuration")?;
        let mut response = self
            .client
            .get(url)
            .header("Accept", "application/vnd.github+json")
            .header("X-GitHub-Api-Version", "2022-11-28")
            .header("User-Agent", format!("YTMDL/{CURRENT}"))
            .send()
            .await
            .map_err(|_| "network_error")?;
        match response.status().as_u16() {
            200 => {}
            404 => return Err("no_public_release"),
            403 | 429 => return Err("rate_limited"),
            _ => return Err("unexpected_status"),
        }
        let mut data = Vec::new();
        let limit = if dev { 4 << 20 } else { 512 << 10 };
        while let Some(chunk) = response.chunk().await.map_err(|_| "network_error")? {
            if data.len() + chunk.len() > limit {
                return Err("invalid_response");
            }
            data.extend_from_slice(&chunk)
        }
        serde_json::from_slice(&data).map_err(|_| "invalid_response")
    }
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Choice {
    channel: String,
}
pub(super) async fn handle(
    auth: &Auth,
    parts: &Parts,
    body: Body,
    id: &RequestId,
) -> Result<Response> {
    let service = auth.updates.as_ref().ok_or_else(internal)?;
    let request = Instant::now();
    let choice = if parts.method == Method::PUT {
        let input: Choice = decode(&parts.headers, body).await?;
        let name = input.channel.trim().to_ascii_lowercase();
        if !matches!(name.as_str(), "stable" | "development") {
            return Err(AppError::new(
                Code::InvalidRequest,
                "Ungültiger Update-Kanal.",
            ));
        }
        Some(name)
    } else {
        None
    };
    let mut cache = service.cache.lock().await;
    let channel = if let Some(name) = choice {
        sqlx::query("INSERT INTO settings(key,value,updated_at) VALUES('updates.channel',$1,now()) ON CONFLICT(key) DO UPDATE SET value=EXCLUDED.value,updated_at=now()").bind(&name).execute(&auth.db).await?;
        *cache = None;
        name
    } else {
        let stored = sqlx::query_scalar::<_, String>(
            "SELECT value FROM settings WHERE key='updates.channel'",
        )
        .fetch_optional(&auth.db)
        .await?
        .unwrap_or_default();
        if stored.trim().eq_ignore_ascii_case("development") {
            "development"
        } else {
            "stable"
        }
        .to_owned()
    };
    if let Some(hit) = cache.as_ref()
        && hit.value["channel"] == channel
        && Instant::now() < hit.until
        && (parts.method == Method::GET || hit.finished >= request)
    {
        let mut data = hit.value.clone();
        data["cached"] = json!(true);
        return Ok(id.ok(data));
    }
    let current = version(CURRENT);
    let mut out = json!({"checked_at":chrono::Utc::now(),"current_version":CURRENT,"cached":false,"channel":channel});
    if current.as_ref().is_some_and(|v| !v.pre.is_empty()) {
        out["current_prerelease"] = json!(true)
    }
    if !service.enabled {
        out["state"] = json!("disabled");
        return Ok(id.ok(out));
    }
    if service.repo.split('/').count() != 2
        || !service.repo.split('/').all(|s| {
            !matches!(s, "" | "." | "..")
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
        })
    {
        out["state"] = json!("unavailable");
        out["failure"] = json!("configuration");
        return Ok(id.ok(out));
    }
    let mut ttl = service.ttl;
    let result = match service.fetch(channel == "development").await {
        Ok(raw) => release(&mut out, &raw, current).ok_or("invalid_response"),
        Err("no_public_release") => Ok("no_public_release"),
        Err(e) => Err(e),
    };
    out["state"] = json!(match result {
        Ok(state) => state,
        Err(e) => {
            ttl = Duration::from_secs(900);
            out["failure"] = json!(e);
            if e == "invalid_response" {
                "invalid_release"
            } else {
                "unavailable"
            }
        }
    });
    *cache = Some(Cache {
        value: out.clone(),
        finished: Instant::now(),
        until: Instant::now() + ttl,
    });
    Ok(id.ok(out))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn development_requires_all_artifacts_and_compares_numeric_prereleases() {
        let candidate = |tag: &str| json!({"tag_name":tag,"prerelease":true,"assets":ASSETS.map(|name|json!({"name":name}))});
        let data = json!([candidate("v2.0.0-rc.2"),candidate("v2.0.0-rc.11+build"),{"tag_name":"v3.0.0-rc.1","prerelease":true},{"tag_name":"v2.0.0"}]);
        let mut out = json!({"channel":"development"});
        assert_eq!(
            release(&mut out, &data, version("2.0.0-rc.3")),
            Some("update_available")
        );
        assert_eq!(out["latest_version"], "2.0.0-rc.11");
        assert_eq!(out["newer_stable_version"], "2.0.0");
        assert_eq!(
            release(&mut out, &json!([]), None),
            Some("no_channel_release")
        );
        assert!(eligible(&json!({"tag_name":"1.0.0","draft":true}), false).is_none());
    }
}
