mod auth;
mod change_log;
mod config;
mod conversion;
mod database;
mod dispatch;
mod grouping;
mod library_copy;
mod listener;
mod logging;
mod throughput;
static METRICS: std::sync::LazyLock<std::sync::Arc<throughput::Recorder>> =
    std::sync::LazyLock::new(|| std::sync::Arc::new(throughput::Recorder::new()));
mod placement;
mod proxy;
mod scheduler;
mod standalone;
mod transport;
mod webapp;

use axum::{
    Router,
    extract::{ConnectInfo, Request, State},
    http::{Method, StatusCode, header},
    response::Response,
};
use proxy::Proxy;
use serde_json::json;
use sqlx::postgres::{PgConnectOptions, PgPool, PgPoolOptions};
use std::{env, net::SocketAddr, time::Duration};
use tokio::net::TcpListener;
use ytmdl_server::{apperr::Code, response::RequestId};

#[derive(Clone)]
struct Server {
    web: Option<std::sync::Arc<webapp::WebApp>>,
    proxy: Option<Proxy>,
    auth: Option<std::sync::Arc<auth::Auth>>,
    db: PgPool,
    upstream: SocketAddr,
}

fn anonymous_get(req: &Request) -> bool {
    req.method() == Method::GET
        && !req.headers().contains_key(header::COOKIE)
        && !req.headers().contains_key(header::AUTHORIZATION)
}

fn public_probe(req: &Request) -> bool {
    anonymous_get(req)
        && req.uri().path() == "/api/v1/health"
        && req.uri().query() == Some("scope=essential")
        && !req
            .headers()
            .get_all(header::USER_AGENT)
            .iter()
            .any(|v| v.as_bytes().starts_with(b"ytmdlctl/"))
}

async fn dispatch(
    State(server): State<Server>,
    ConnectInfo(listener::Peer(peer)): ConnectInfo<listener::Peer>,
    req: Request,
) -> Response {
    let api = webapp::is_api(req.uri().path());
    let secure = server.web.is_some() || server.proxy.is_none();
    if !api && let Some(web) = server.web.as_ref() {
        return web.serve(req).await;
    }
    let mut res = route(server, peer, req).await;
    if api && secure {
        webapp::secure(&mut res, true);
    }
    res
}
async fn route(server: Server, peer: SocketAddr, req: Request) -> Response {
    if let Some(service) = &server.auth
        && req.method() == Method::GET
        && req.uri().path() == "/api/v1/health"
        && (server.proxy.is_none() || env::var("YTMDL_RUST_HEALTH").as_deref() == Ok("1"))
    {
        return service.health_response(req).await;
    }
    if let Some(service) = &server.auth
        && let Some(route) = auth::Route::from_request(&req)
        && (!matches!(
            route,
            auth::Route::Scan
                | auth::Route::Compat
                | auth::Route::Reorganize
                | auth::Route::Retag
                | auth::Route::Loudness
                | auth::Route::Storage
                | auth::Route::Recover
                | auth::Route::Restore
                | auth::Route::RemoveDuplicates
                | auth::Route::Purge
                | auth::Route::Cover
                | auth::Route::Completion
                | auth::Route::BackfillLyrics
                | auth::Route::RefreshLyrics
                | auth::Route::DeleteLibrary
                | auth::Route::Audit
                | auth::Route::ApplyRepairs
                | auth::Route::PreviewRepairs
                | auth::Route::Fingerprint
                | auth::Route::Stream
                | auth::Route::RemoveLyrics
                | auth::Route::Lyrics
                | auth::Route::Artwork
        ) || service.library_root.is_some())
        && (!matches!(
            route,
            auth::Route::RefreshLyrics | auth::Route::BackfillLyrics
        ) || service.lrclib.is_some())
        && (!matches!(route, auth::Route::Deezer) || service.deezer.is_some())
        && (!matches!(route, auth::Route::Cover | auth::Route::Completion)
            || server.proxy.is_none()
            || service.deezer.is_some())
        && (!matches!(route, auth::Route::Duplicates)
            || server.proxy.is_none()
            || env::var_os("YTMDL_CATALOG_TIME_ZONE").is_some())
        && (!matches!(
            route,
            auth::Route::Subscriptions
                | auth::Route::Cover
                | auth::Route::Storage
                | auth::Route::MatchNames
                | auth::Route::LibraryStats
                | auth::Route::Queue
                | auth::Route::QueueControl(_)
                | auth::Route::Settings
                | auth::Route::Events
                | auth::Route::Admission
        ) || service.scheduler.is_some())
        && (!matches!(route, auth::Route::Setup) || service.setup.is_some())
    {
        return service.handle(route, peer.ip(), req).await;
    }
    // Subscription reads with credentials still belong to the Go scheduler.
    if anonymous_get(&req)
        && matches!(
            req.uri().path(),
            "/api/v1/subscriptions" | "/api/v1/subscriptions/"
        )
    {
        return RequestId::generate()
            .fail(Code::Unauthenticated, "Authentifizierung erforderlich.");
    }
    if !public_probe(&req) {
        return match server.proxy {
            Some(proxy) => proxy.forward(peer, req).await,
            None => {
                let mut res = RequestId::generate().not_found();
                *res.status_mut() = StatusCode::NOT_FOUND;
                res
            }
        };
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
    let mut res = RequestId::generate().data(
        code,
        json!({"checks":{"database":{"ok":db_ok}},"status":status}),
    );
    res.headers_mut()
        .insert(header::CACHE_CONTROL, "no-store".parse().unwrap());
    res.headers_mut()
        .insert(header::VARY, "Cookie".parse().unwrap());
    res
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

// Large listening queries can spend more time compiling a plan than using it.
// Match the Go pool default and keep explicit SQLx or legacy URL overrides.
fn application_options(url: &str) -> Result<PgConnectOptions, &'static str> {
    let options = url
        .parse::<PgConnectOptions>()
        .map_err(|_| "invalid auth database URL")?
        .options([("statement_timeout", "5000")]);
    if options.get_options().is_some_and(|s| s.contains("jit=")) {
        return Ok(options);
    }
    let parsed = url::Url::parse(url).map_err(|_| "invalid auth database URL")?;
    let jit = parsed.query_pairs().find(|(k, _)| k == "jit");
    let value = match jit.as_ref().map(|(_, v)| v.as_ref()) {
        Some("on" | "1" | "true" | "yes") => "on",
        Some("off" | "0" | "false" | "no") | None => "off",
        _ => return Err("invalid jit setting"),
    };
    Ok(options.options([("jit", value)]))
}

#[test]
fn application_pool_preserves_explicit_jit() {
    for (query, expected) in [
        ("", "off"),
        ("jit=on", "on"),
        ("options%5Bjit%5D=on", "on"),
        ("options=-c%20jit%3Don", "on"),
    ] {
        let options = application_options(&format!("postgres://localhost/test?{query}")).unwrap();
        let settings = options.get_options().unwrap();
        assert!(settings.contains("statement_timeout=5000"));
        assert_eq!(settings.matches("jit=").count(), 1);
        assert!(settings.contains(&format!("jit={expected}")));
    }
}

#[tokio::main]
async fn main() -> Result<(), &'static str> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    if args.first().is_some_and(|v| v == "serve") {
        return standalone::serve(&args[1..]);
    }
    if args.first().is_some_and(|v| v == "convert-staged") {
        return conversion::run(&args[1..]);
    }
    if args.len() == 1 && args[0] == "group-recordings" {
        return grouping::run();
    }
    if args.len() == 1
        && ["version", "-version", "--version"]
            .iter()
            .any(|arg| args[0] == *arg)
    {
        println!("{}", option_env!("YTMDL_BUILD_VERSION").unwrap_or("dev"));
        return Ok(());
    }
    if args.len() == 1
        && (args[0] == "migrate-local"
            || args[0] == "prepare-sync-local"
            || args[0] == "upgrade-identities-local"
            || args[0] == "import-local"
            || args[0] == "copy-library-local")
    {
        return database::run(&args[0]).await;
    }
    if !args.is_empty() {
        return Err(
            "expected no arguments, serve, --version, migrate-local, prepare-sync-local, upgrade-identities-local, import-local or copy-library-local",
        );
    }
    let standalone = match env::var("YTMDL_RUST_STANDALONE").as_deref() {
        Ok("1") => true,
        Ok("0") | Err(env::VarError::NotPresent) => false,
        _ => return Err("invalid standalone mode"),
    };
    if standalone && env::var_os("YTMDL_SCHEDULER_UPSTREAM").is_some() {
        return Err("standalone mode does not accept a Go scheduler");
    }
    let listen = match env::var("YTMDL_CONTAINER_LISTEN").as_deref() {
        Ok("1") if standalone && env::var("YTMDL_RUST_LISTEN").as_deref() == Ok("0.0.0.0:8080") => {
            SocketAddr::from(([0, 0, 0, 0], 8080))
        }
        Ok("0") | Err(env::VarError::NotPresent) => address("YTMDL_RUST_LISTEN", "127.0.0.1:8081")?,
        _ => return Err("invalid standalone container listener"),
    };
    let upstream = address("YTMDL_GO_UPSTREAM", "127.0.0.1:8080")?;
    if !standalone && upstream == listen {
        return Err("upstream cannot be the Rust listener");
    }
    let mut auth_url = env::var("YTMDL_AUTH_DATABASE_URL");
    let config = if standalone {
        let path = env::var_os("YTMDL_RUST_CONFIG").map(std::path::PathBuf::from);
        let mut cfg = config::Config::load(path.as_deref()).map_err(|error| {
            eprintln!("{error}");
            "invalid server configuration"
        })?;
        if !cfg.database.url.is_empty() {
            if auth_url.as_ref().is_ok_and(|s| s != &cfg.database.url) {
                return Err("conflicting standalone database settings");
            }
            auth_url = Ok(std::mem::take(&mut cfg.database.url));
        }
        if let Ok(root) = env::var("YTMDL_LIBRARY_ROOT") {
            cfg.library.path = root
        }
        Some(cfg)
    } else {
        None
    };
    let options = if standalone {
        auth_url.clone()
    } else {
        env::var("YTMDL_PROBE_DATABASE_URL")
    }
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
    let migrate = match env::var("YTMDL_RUST_MIGRATE").as_deref() {
        Ok("1") if standalone => true,
        Ok("0") | Err(env::VarError::NotPresent) => false,
        _ => return Err("schema migration requires standalone mode and an explicit flag"),
    };
    let scheduled = scheduler::Scheduler::load()?;
    let mut application_db = None;
    let maintenance = match env::var("YTMDL_RUST_SYNC_MAINTENANCE").as_deref() {
        Ok("1") => true,
        Err(env::VarError::NotPresent) | Ok("0") => false,
        _ => return Err("invalid sync maintenance mode"),
    };
    let auth = match auth_url {
        Ok(url) => {
            let options = application_options(&url)?;
            if migrate {
                database::migrate(options.clone()).await?;
            }
            let pool = PgPoolOptions::new()
                .max_connections(config.as_ref().map_or(8, |c| c.database.max_conns as u32))
                .acquire_timeout(Duration::from_secs(3))
                .connect_lazy_with(options);
            application_db = Some(pool.clone());
            let secure = match env::var("MUSICDL_COOKIE_SECURE").as_deref() {
                Ok("true" | "1") => true,
                Ok("false" | "0") => false,
                Err(env::VarError::NotPresent) => {
                    config.as_ref().is_some_and(|c| c.server.cookie_secure)
                }
                _ => return Err("invalid cookie mode"),
            };
            let scheduler = if env::var_os("YTMDL_SCHEDULER_UPSTREAM").is_some() {
                let addr = address("YTMDL_SCHEDULER_UPSTREAM", "")?;
                if addr == listen {
                    return Err("scheduler cannot be the Rust listener");
                }
                Some(Proxy::new(addr))
            } else {
                None
            };
            Some(std::sync::Arc::new(
                auth::Auth::new(pool, secure, scheduler, config.as_ref())
                    .await
                    .map_err(|_| "authentication initialization failed")?,
            ))
        }
        Err(env::VarError::NotPresent) => None,
        Err(_) => return Err("invalid auth database URL"),
    };
    if let Some(auth) = &auth {
        auth.share_catalogues();
    }
    let draining = auth.clone();
    let server = Server {
        web: webapp::load()?,
        auth,
        proxy: (!standalone).then(|| Proxy::new(upstream)),
        db,
        upstream,
    };
    let app = Router::new().fallback(dispatch).with_state(server);
    let listener = TcpListener::bind(listen)
        .await
        .map_err(|_| "cannot bind Rust listener")?;
    let (stop, stopped) = tokio::sync::oneshot::channel();
    let task = if maintenance {
        let db = application_db
            .clone()
            .ok_or("sync maintenance requires an application pool")?;
        change_log::start(&db)
            .await
            .map_err(|_| "catalogue sync initialization failed")?;
        Some(tokio::spawn(change_log::maintain(db, stopped)))
    } else {
        None
    };
    let (genre_stop, genre_stopped) = tokio::sync::oneshot::channel();
    let genre_task = match env::var("YTMDL_RUST_GENRES").as_deref() {
        Ok("1") => {
            let auth = draining
                .clone()
                .filter(|a| a.deezer.is_some())
                .ok_or("genre backfill requires an application pool and Deezer")?;
            Some(tokio::spawn(auth::deezer::genres::run(auth, genre_stopped)))
        }
        Ok("0") | Err(env::VarError::NotPresent) => None,
        _ => return Err("invalid genre backfill mode"),
    };
    let worker = match env::var("YTMDL_RUST_WORKER").as_deref() {
        Ok("1") if standalone && env::var("YTMDL_RUST_JOB_CONTROLS").as_deref() == Ok("1") => Some(
            auth::worker::start(
                draining.clone().ok_or("worker requires auth")?,
                config
                    .as_ref()
                    .ok_or("worker requires standalone configuration")?,
            )
            .await
            .map_err(|_| "worker initialization failed")?,
        ),
        Err(env::VarError::NotPresent) | Ok("0") => None,
        _ => return Err("worker requires standalone mode and native job controls"),
    };
    let (schedule_stop, schedule_stopped) = tokio::sync::oneshot::channel();
    let schedule_task = if let Some(scheduled) = scheduled {
        let pool = application_db.ok_or("subscription scheduling requires an application pool")?;
        Some(tokio::spawn(
            scheduled.run(
                pool,
                draining
                    .clone()
                    .ok_or("subscription scheduling requires auth")?,
                schedule_stopped,
            ),
        ))
    } else {
        None
    };
    let trash_task = auth::trash::start(draining.clone())?;
    let index_task = auth::lyrics_index::start(draining.clone())?;
    let identity_task = auth::identities::start(draining.clone()).await?;
    let naming_task = auth::naming::start(draining.clone()).await?;
    let mix_task = auth::mixes::cache::start(draining.clone());
    let metrics_stop = tokio_util::sync::CancellationToken::new();
    let report = worker.as_ref().zip(config.as_ref()).map(|(worker, cfg)| {
        let logger =
            logging::Logger::new(std::io::stdout(), &cfg.logging.level, &cfg.logging.format);
        logger.info("worker started", &[]);
        let worker = worker.clone();
        let settings = worker.settings();
        tokio::spawn(throughput::report(
            METRICS.clone(),
            logger,
            Duration::from_secs(3600),
            move || {
                let settings = settings.borrow().clone();
                throughput::Workers {
                    max: settings.max_workers,
                    auto: settings.auto_workers,
                    effective: worker.effective_workers(),
                }
            },
            metrics_stop.clone(),
        ))
    });
    let shutdown_worker = worker.clone();
    let result = axum::serve(
        listener::Limited::new(listener),
        app.into_make_service_with_connect_info::<listener::Peer>(),
    )
    .with_graceful_shutdown(async move {
        shutdown().await;
        if let Some(worker) = shutdown_worker {
            worker.begin_shutdown();
        }
        let _ = schedule_stop.send(());
        let _ = genre_stop.send(());
        if let Some(auth) = draining {
            auth.events.close();
        }
    })
    .await
    .map_err(|_| "HTTP server failed");
    if let Some(worker) = worker {
        worker.stop().await;
    }
    metrics_stop.cancel();
    if let Some(task) = report {
        task.await.map_err(|_| "worker report failed")?;
    }
    auth::worker::close_sessions()
        .await
        .map_err(|_| "session flush failed")?;
    let _ = stop.send(());
    if let Some(task) = index_task {
        task.await.map_err(|_| "lyrics index task failed")?;
    }
    if let Some(task) = identity_task {
        task.await.map_err(|_| "identity task failed")?;
    }
    if let Some(task) = naming_task {
        task.await.map_err(|_| "naming task failed")?;
    }
    if let Some(task) = mix_task {
        task.await.map_err(|_| "mix refresh task failed")?;
    }
    if let Some(task) = trash_task {
        task.await.map_err(|_| "trash maintenance failed")?;
    }
    if let Some(task) = genre_task {
        task.await.map_err(|_| "genre task failed")?;
    }
    if let Some(task) = schedule_task {
        task.await
            .map_err(|_| "subscription scheduler task failed")?;
    }
    if let Some(task) = task {
        task.await.map_err(|_| "sync maintenance task failed")?;
    }
    result
}
