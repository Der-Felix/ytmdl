use super::{Result, invalid};
use reqwest::{Client, StatusCode, redirect::Policy};
use serde_json::Value;
use std::{collections::HashSet, net::IpAddr, time::Duration};
use tokio::{sync::Mutex, time::Instant};
use url::Url;
use ytmdl_server::apperr::{AppError, Code};

pub(super) fn unavailable() -> AppError {
    AppError::new(
        Code::ProviderUnavailable,
        "Metadaten sind derzeit nicht verfügbar.",
    )
}
#[derive(Clone)]
pub(crate) struct Deezer {
    base: Url,
    client: Client,
    next: std::sync::Arc<Mutex<Instant>>,
}
impl Deezer {
    pub(super) fn is_local(&self) -> bool {
        self.base.scheme() == "http"
    }
    pub(in crate::auth) fn load() -> Result<Option<Self>> {
        let Ok(value) = std::env::var("YTMDL_RUST_DEEZER") else {
            return Ok(None);
        };
        let base = Url::parse(&value).map_err(|_| invalid())?;
        let local = base.scheme() == "http"
            && base
                .host_str()
                .and_then(|host| host.parse::<IpAddr>().ok())
                .is_some_and(|ip| ip.is_loopback());
        if (!local && base.as_str() != "https://api.deezer.com/")
            || !base.username().is_empty()
            || base.password().is_some()
            || base.query().is_some()
            || base.fragment().is_some()
            || base.path() != "/"
        {
            return Err(invalid());
        }
        let client = Client::builder()
            .no_proxy()
            .redirect(Policy::none())
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(15))
            .build()
            .map_err(|_| unavailable())?;
        Ok(Some(Self {
            base,
            client,
            next: std::sync::Arc::new(Mutex::new(Instant::now())),
        }))
    }
    pub(in crate::auth) async fn image(&self, raw: &str) -> Result<axum::body::Bytes> {
        let url = Url::parse(raw).map_err(|_| invalid())?;
        let allowed = if self.is_local() {
            url.origin() == self.base.origin()
        } else {
            url.scheme() == "https"
                && url.port().is_none()
                && matches!(
                    url.host_str(),
                    Some(
                        "cdn-images.dzcdn.net"
                            | "e-cdns-images.dzcdn.net"
                            | "cdn-images.deezer.com"
                    )
                )
                && url.path().starts_with("/images/cover/")
        };
        if !allowed || !url.username().is_empty() || url.password().is_some() {
            return Err(invalid());
        }
        let mut response = self
            .client
            .get(url)
            .send()
            .await
            .map_err(|_| unavailable())?;
        if !response.status().is_success() {
            return Err(unavailable());
        }
        let mut data = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|_| unavailable())? {
            if data.len() + chunk.len() > 12 << 20 {
                return Err(invalid());
            }
            data.extend_from_slice(&chunk);
        }
        crate::auth::artwork::convert(data.into(), 4096, true).await
    }
    async fn attempt(&self, url: &Url, missing: Code) -> Result<Value> {
        {
            let mut next = self.next.lock().await;
            tokio::time::sleep_until(*next).await;
            *next = Instant::now() + Duration::from_millis(125);
        }
        let mut response = self
            .client
            .get(url.clone())
            .header("Accept-Language", "de")
            .send()
            .await
            .map_err(|_| unavailable())?;
        let absent = || AppError::new(missing, "Eintrag nicht gefunden.");
        let limited = || {
            AppError::new(
                Code::ProviderRateLimited,
                "Zu viele Anfragen an den Anbieter.",
            )
        };
        match response.status() {
            StatusCode::NOT_FOUND => return Err(absent()),
            StatusCode::TOO_MANY_REQUESTS => return Err(limited()),
            status if !status.is_success() => return Err(unavailable()),
            _ => {}
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|_| unavailable())? {
            if bytes.len() + chunk.len() > 16 << 20 {
                return Err(unavailable());
            }
            bytes.extend_from_slice(&chunk)
        }
        let data: Value = serde_json::from_slice(&bytes).map_err(|_| unavailable())?;
        if !data["error"].is_null() {
            return Err(match data["error"]["code"].as_i64() {
                Some(800) => absent(),
                Some(4) => limited(),
                _ => unavailable(),
            });
        }
        Ok(data)
    }
    async fn get(&self, url: Url, missing: Code) -> Result<Value> {
        for n in 0..=3 {
            match self.attempt(&url, missing).await {
                Err(e)
                    if n < 3
                        && matches!(
                            e.code,
                            Code::ProviderRateLimited | Code::ProviderUnavailable
                        ) =>
                {
                    tokio::time::sleep(Duration::from_millis(500 << n)).await;
                }
                result => return result,
            }
        }
        Err(unavailable())
    }
    pub(super) async fn one(&self, path: &str, missing: Code) -> Result<Value> {
        self.get(self.base.join(path).map_err(|_| invalid())?, missing)
            .await
    }
    pub(super) async fn pages(&self, path: &str, missing: Code) -> Result<Vec<Value>> {
        self.bounded_pages(path, missing, None).await
    }
    pub(super) async fn bounded_pages(
        &self,
        path: &str,
        missing: Code,
        limit: Option<usize>,
    ) -> Result<Vec<Value>> {
        let mut url = self.base.join(path).map_err(|_| invalid())?;
        let mut visited = HashSet::new();
        let mut rows = Vec::new();
        loop {
            if !visited.insert(url.clone()) {
                break;
            }
            if visited.len() > 200 {
                return Err(unavailable());
            }
            let mut page = self.get(url.clone(), missing).await?;
            let items = page["data"].as_array_mut().ok_or_else(unavailable)?;
            if items.is_empty() {
                break;
            }
            rows.append(items);
            if rows.len() > 10000 {
                return Err(unavailable());
            }
            if limit == Some(visited.len()) {
                break;
            }
            let Some(next) = page["next"].as_str().filter(|s| !s.is_empty()) else {
                break;
            };
            let next = url.join(next).map_err(|_| unavailable())?;
            if next.origin() != self.base.origin()
                || next.path() != url.path()
                || !next.username().is_empty()
                || next.password().is_some()
                || next.fragment().is_some()
            {
                return Err(unavailable());
            }
            url = next;
        }
        Ok(rows)
    }
}
