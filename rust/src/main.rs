mod proxy;

use axum::{
    Router,
    extract::{ConnectInfo, Request, State},
    http::{Method, StatusCode, header},
    response::{IntoResponse, Response},
};
use proxy::Proxy;
use sqlx::postgres::{PgConnectOptions, PgPool, PgPoolOptions};
use std::{env, net::SocketAddr, time::Duration};
use tokio::net::TcpListener;

#[derive(Clone)]
struct Server {
    proxy: Proxy,
    db: PgPool,
    upstream: SocketAddr,
}

fn public_probe(req: &Request) -> bool {
    req.method() == Method::GET
        && req.uri().path() == "/api/v1/health"
        && req.uri().query() == Some("scope=essential")
        && !req.headers().contains_key(header::COOKIE)
        && !req.headers().contains_key(header::AUTHORIZATION)
        && !req
            .headers()
            .get_all(header::USER_AGENT)
            .iter()
            .any(|v| v.as_bytes().starts_with(b"ytmdlctl/"))
}

async fn dispatch(
    State(server): State<Server>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    req: Request,
) -> Response {
    if !public_probe(&req) {
        return server.proxy.forward(peer, req).await;
    }
    // A working database alone cannot serve the routes still owned by Go.
    let (database, upstream) = tokio::join!(
        tokio::time::timeout(
            Duration::from_secs(5),
            sqlx::query("SELECT 1").execute(&server.db)
        ),
        tokio::time::timeout(
            Duration::from_secs(2),
            tokio::net::TcpStream::connect(server.upstream)
        )
    );
    let db_ok = matches!(database, Ok(Ok(_)));
    let ready = db_ok && matches!(upstream, Ok(Ok(_)));
    let (code, status) = if ready {
        (StatusCode::OK, "ok")
    } else {
        (StatusCode::SERVICE_UNAVAILABLE, "unavailable")
    };
    let id = uuid::Uuid::new_v4().simple().to_string();
    let body = format!(
        "{{\"data\":{{\"checks\":{{\"database\":{{\"ok\":{db_ok}}}}},\"status\":\"{status}\"}}}}\n"
    );
    (
        code,
        [
            ("cache-control", "no-store"),
            ("vary", "Cookie"),
            ("x-content-type-options", "nosniff"),
            ("content-type", "application/json; charset=utf-8"),
            ("x-request-id", &id[..16]),
        ],
        body,
    )
        .into_response()
}

fn address(key: &str, default: &str) -> Result<SocketAddr, &'static str> {
    let addr: SocketAddr = env::var(key)
        .unwrap_or_else(|_| default.into())
        .parse()
        .map_err(|_| "invalid socket address")?;
    if !addr.ip().is_loopback() || addr.port() == 0 {
        return Err("only loopback addresses with explicit ports are supported");
    }
    Ok(addr)
}

async fn shutdown() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let mut term = signal(SignalKind::terminate()).expect("install SIGTERM handler");
        tokio::select! { _=term.recv()=>{},_=tokio::signal::ctrl_c()=>{} }
    }
    #[cfg(not(unix))]
    let _ = tokio::signal::ctrl_c().await;
}

#[tokio::main]
async fn main() -> Result<(), &'static str> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    if args.len() == 1
        && ["version", "-version", "--version"]
            .iter()
            .any(|arg| args[0] == *arg)
    {
        println!("{}", option_env!("YTMDL_BUILD_VERSION").unwrap_or("dev"));
        return Ok(());
    }
    if !args.is_empty() {
        return Err("expected no arguments or --version");
    }
    let listen = address("YTMDL_RUST_LISTEN", "127.0.0.1:8081")?;
    let upstream = address("YTMDL_GO_UPSTREAM", "127.0.0.1:8080")?;
    if upstream == listen {
        return Err("upstream cannot be the Rust listener");
    }
    let options = env::var("YTMDL_PROBE_DATABASE_URL")
        .map_err(|_| "missing probe database URL")?
        .parse::<PgConnectOptions>()
        .map_err(|_| "invalid probe database URL")?
        .options([
            ("default_transaction_read_only", "on"),
            ("statement_timeout", "4000"),
        ]);
    let db = PgPoolOptions::new()
        .max_connections(3)
        .acquire_timeout(Duration::from_secs(3))
        .connect_lazy_with(options);
    let server = Server {
        proxy: Proxy::new(upstream),
        db,
        upstream,
    };
    let app = Router::new().fallback(dispatch).with_state(server);
    let listener = TcpListener::bind(listen)
        .await
        .map_err(|_| "cannot bind Rust listener")?;
    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(shutdown())
    .await
    .map_err(|_| "HTTP server failed")
}
