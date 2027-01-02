use axum::{
    body::Body,
    extract::Request,
    http::{HeaderMap, HeaderName, Method, StatusCode, Uri, header},
    response::{IntoResponse, Response},
};
use hyper_util::{
    client::legacy::{Client, connect::HttpConnector},
    rt::TokioExecutor,
};
use std::{net::SocketAddr, time::Duration};

#[derive(Clone)]
pub struct Proxy {
    upstream: SocketAddr,
    client: Client<HttpConnector, Body>,
}

fn strip_hop_headers(headers: &mut HeaderMap) {
    let extra: Vec<_> = headers
        .get_all(header::CONNECTION)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .filter_map(|name| HeaderName::from_bytes(name.trim().as_bytes()).ok())
        .collect();
    for name in extra {
        headers.remove(name);
    }
    for name in [
        "connection",
        "keep-alive",
        "proxy-authenticate",
        "proxy-authorization",
        "proxy-connection",
        "te",
        "trailer",
        "transfer-encoding",
        "upgrade",
    ] {
        headers.remove(name);
    }
}

impl Proxy {
    pub fn new(upstream: SocketAddr) -> Self {
        let mut connector = HttpConnector::new();
        connector.set_connect_timeout(Some(Duration::from_secs(3)));
        Self {
            upstream,
            client: Client::builder(TokioExecutor::new())
                .retry_canceled_requests(false)
                .pool_max_idle_per_host(16)
                .build(connector),
        }
    }

    pub async fn forward(&self, peer: SocketAddr, mut req: Request) -> Response {
        if req.method() == Method::CONNECT || req.headers().contains_key(header::UPGRADE) {
            return StatusCode::NOT_IMPLEMENTED.into_response();
        }
        let Some(path) = req
            .uri()
            .path_and_query()
            .filter(|p| p.path().starts_with('/'))
        else {
            return StatusCode::BAD_REQUEST.into_response();
        };
        let Ok(uri) = Uri::builder()
            .scheme("http")
            .authority(self.upstream.to_string())
            .path_and_query(path.clone())
            .build()
        else {
            return StatusCode::BAD_REQUEST.into_response();
        };
        *req.uri_mut() = uri;
        let headers = req.headers_mut();
        strip_hop_headers(headers);
        for name in [
            "forwarded",
            "x-real-ip",
            "x-forwarded-host",
            "x-forwarded-port",
        ] {
            headers.remove(name);
        }
        headers.insert("x-forwarded-for", peer.ip().to_string().parse().unwrap());
        headers.insert("x-forwarded-proto", "http".parse().unwrap());
        // Only bound the wait for headers. SSE and audio can outlive this deadline.
        match tokio::time::timeout(Duration::from_secs(90), self.client.request(req)).await {
            Err(_) => StatusCode::GATEWAY_TIMEOUT.into_response(),
            Ok(Err(_)) => StatusCode::BAD_GATEWAY.into_response(),
            Ok(Ok(mut response)) => {
                strip_hop_headers(response.headers_mut());
                response.map(Body::new)
            }
        }
    }
}
