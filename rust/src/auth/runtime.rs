use super::{Result, cookies, internal, unauthorized};
mod local;
pub(super) use local::Local;
pub(crate) enum Backend {
    Go(crate::proxy::Proxy),
    Local(Local),
}
impl Backend {
    pub(super) async fn forward(
        &self,
        peer: std::net::SocketAddr,
        req: axum::extract::Request,
    ) -> axum::response::Response {
        match self {
            Self::Go(proxy) => proxy.forward(peer, req).await,
            Self::Local(_) => ytmdl_server::response::RequestId::generate().fail(
                ytmdl_server::apperr::Code::ProviderNotFound,
                "Provider unavailable in standalone mode.",
            ),
        }
    }
}
use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode, header},
};
use serde::{Deserialize, de::DeserializeOwned};
use std::{net::IpAddr, time::Duration};
#[derive(Deserialize)]
struct Envelope<T> {
    data: T,
}

pub(super) async fn snapshot<T: DeserializeOwned>(
    proxy: &Backend,
    ip: IpAddr,
    raw: &str,
    endpoint: &'static str,
    key: Option<&str>,
) -> Result<T> {
    if let Backend::Local(local) = proxy {
        return serde_json::from_value(local.snapshot(endpoint).await?).map_err(|_| internal());
    }
    // Forward only the already verified session to the fixed, authenticated endpoint.
    let mut uri = endpoint.to_owned();
    if let Some(key) = key {
        uri.push('?');
        uri.push_str(
            &url::form_urlencoded::Serializer::new(String::new())
                .append_pair("id", key)
                .finish(),
        );
    }
    fetch(proxy, ip, raw, uri, 3).await
}

pub(super) async fn artists(
    proxy: &Backend,
    ip: IpAddr,
    raw: &str,
    provider: &str,
    name: &str,
) -> Result<Vec<serde_json::Value>> {
    let query = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("provider", provider)
        .append_pair("q", name)
        .finish();
    fetch(
        proxy,
        ip,
        raw,
        format!("/api/v1/search/artists?{query}"),
        25,
    )
    .await
}

async fn fetch<T: DeserializeOwned>(
    proxy: &Backend,
    ip: IpAddr,
    raw: &str,
    uri: String,
    seconds: u64,
) -> Result<T> {
    let req = Request::builder()
        .uri(uri)
        .header(header::COOKIE, format!("{}={raw}", cookies::SESSION))
        .body(Body::empty())
        .map_err(|_| internal())?;
    tokio::time::timeout(Duration::from_secs(seconds), async {
        let response = proxy.forward((ip, 0).into(), req).await;
        match response.status() {
            StatusCode::OK => {}
            StatusCode::UNAUTHORIZED => return Err(unauthorized()),
            _ => return Err(internal()),
        }
        let bytes = to_bytes(response.into_body(), 256 * 1024)
            .await
            .map_err(|_| internal())?;
        Ok(serde_json::from_slice::<Envelope<T>>(&bytes)
            .map_err(|_| internal())?
            .data)
    })
    .await
    .map_err(|_| internal())?
}
