mod admin;
mod artwork;
mod audit;
mod catalogue;
mod collections;
mod compat;
mod completion;
mod cookies;
mod cover;
pub(crate) mod deezer;
mod deletion;
mod device;
mod duplicates;
mod events;
mod fingerprint;
mod health;
pub(crate) mod identities;
mod jobs;
mod library;
mod limit;
mod listening;
mod loudness;
mod lyrics;
pub(crate) mod lyrics_index;
mod media;
mod metadata;
pub(crate) mod mixes;
pub(crate) mod naming;
mod password;
mod providers;
mod queue;
mod radio;
mod repairs;
mod resolve;
mod retag;
mod runtime;
mod scan;
mod settings;
mod setup;
mod storage;
mod store;
mod stream;
mod subscriptions;
pub(crate) mod trash;
mod update;
pub(crate) mod worker;

use axum::{
    body::{Body, to_bytes},
    extract::Request,
    http::{HeaderMap, Method, header},
    response::Response,
};
use serde::{Deserialize, de::DeserializeOwned};
#[derive(serde::Serialize)]
struct Status<'a> {
    setup_required: bool,
    authenticated: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    user: Option<&'a store::User>,
}
use sqlx::{PgPool, Row};
use std::net::IpAddr;
use ytmdl_server::{
    apperr::{AppError, Code},
    response::RequestId,
};

type Result<T> = std::result::Result<T, AppError>;
fn internal() -> AppError {
    AppError::new(Code::Internal, "An unexpected internal error occurred.")
}
fn unauthorized() -> AppError {
    AppError::new(Code::Unauthenticated, "Authentifizierung erforderlich.")
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Login {
    username: String,
    password: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Rename {
    display_name: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Password {
    current_password: String,
    new_password: String,
}

async fn decode<T: DeserializeOwned>(headers: &HeaderMap, body: Body) -> Result<T> {
    decode_with_limit(headers, body, 1 << 20).await
}

async fn decode_with_limit<T: DeserializeOwned>(
    headers: &HeaderMap,
    body: Body,
    limit: usize,
) -> Result<T> {
    if let Some(value) = headers.get(header::CONTENT_TYPE) {
        let media = value
            .to_str()
            .unwrap_or("")
            .split(';')
            .next()
            .unwrap_or("")
            .trim();
        if !media.eq_ignore_ascii_case("application/json") {
            return Err(AppError::new(
                Code::UnsupportedMediaType,
                "Use application/json.",
            ));
        }
    }
    let bytes = to_bytes(body, limit)
        .await
        .map_err(|_| AppError::new(Code::InvalidRequest, "The request body is too large."))?;
    serde_json::from_slice(&bytes)
        .map_err(|_| AppError::new(Code::InvalidRequest, "The request body could not be read."))
}

pub struct Auth {
    media_config: crate::config::MediaSessions,
    db: PgPool,
    health: storage::Health,
    diagnostics: health::Health,
    updates: Option<update::Updates>,
    limiter: limit::Limiter,
    dummy: String,
    devices: tokio::sync::Mutex<device::Devices>,
    covers: artwork::Cache,
    reports: compat::Reports,
    pub deezer: Option<deezer::Deezer>,
    pub lrclib: Option<std::sync::Arc<lyrics::Provider>>,
    scans: scan::Scans,
    stations: radio::Stations,
    mixes: mixes::cache::Feeds,
    syncs: subscriptions::sync::Runtime,
    naming: naming::Progress,
    completion: completion::State,
    identity: identities::Progress,
    pub events: std::sync::Arc<events::Hub>,
    pub library_root: Option<std::sync::Arc<cap_std::fs::Dir>>,
    pub scheduler: Option<runtime::Backend>,
    pub setup: Option<setup::Setup>,
    native_settings: Option<settings::native::Native>,
    secure: bool,
}

#[derive(Clone, Copy)]
pub enum Route {
    Status,
    Setup,
    Login,
    Logout,
    Me,
    Profile,
    Password,
    Sessions,
    RevokeOthers,
    Revoke,
    Admin,
    Media,
    Providers,
    Deezer,
    Scan,
    Compat,
    Reorganize,
    Fingerprint,
    PreviewRepairs,
    ApplyRepairs,
    Audit,
    DeleteLibrary,
    Purge,
    RemoveDuplicates,
    Restore,
    Recover,
    Storage,
    Updates,
    Loudness,
    Retag,
    Collections,
    Library,
    Radio,
    LibraryStats,
    Mixes,
    Stream,
    Artwork,
    Cover,
    Jobs,
    Events,
    Queue,
    JobHistory,
    JobControl,
    Admission,
    RetryBlocked,
    ProbeProvider,
    QueueControl(bool),
    ReadSettings,
    Settings,
    Duplicates,
    Metadata,
    Lyrics,
    RemoveLyrics,
    RefreshLyrics,
    BackfillLyrics,
    IdentityStatus,
    Completion,
    NamingStatus,
    Listening,
    Subscriptions,
    ExportSubscriptions,
    MatchNames,
    Resolve,
    Device(device::Action),
}
impl Route {
    pub fn from_request(req: &Request) -> Option<Self> {
        let path = req.uri().path();
        if std::env::var("YTMDL_RUST_MEDIA").as_deref() == Ok("1")
            && std::env::var_os("YTMDL_RUST_MEDIA_COOKIES").is_some()
            && media::matches(req.method(), path)
        {
            return Some(Self::Media);
        }
        if req.method() == Method::GET && path == "/api/v1/resolve" {
            return if std::env::var("YTMDL_RUST_STANDALONE").as_deref() != Ok("1")
                && matches!(resolve::parse(req.uri()), Ok(None))
            {
                None
            } else {
                Some(Self::Resolve)
            };
        }
        if req.method() == Method::PATCH && path == "/api/v1/library/tracks/metadata" {
            return Some(Self::Metadata);
        }
        if cfg!(unix) && std::env::var("YTMDL_RUST_REORGANIZE").as_deref() == Ok("1") {
            match (req.method(), path) {
                (&Method::GET, "/api/v1/library/compatibility") => return Some(Self::Compat),
                (&Method::POST, "/api/v1/library/reorganize") => return Some(Self::Reorganize),
                _ => {}
            }
        }
        if std::env::var("YTMDL_RUST_STANDALONE").as_deref() == Ok("1")
            && path == "/api/v1/settings"
        {
            return match *req.method() {
                Method::GET => Some(Self::ReadSettings),
                Method::PUT => Some(Self::Settings),
                _ => None,
            };
        }
        if req.method() == Method::GET
            && std::env::var("YTMDL_RUST_PROVIDERS").as_deref() == Ok("1")
            && providers::matches(req.uri())
        {
            return Some(Self::Providers);
        }
        if req.method() == Method::GET && deezer::matches(req.uri()) {
            return Some(Self::Deezer);
        }
        if scan::matches(req.method(), path) {
            return Some(Self::Scan);
        }
        if req.method() == Method::POST
            && retag::key(path).is_some()
            && std::env::var("YTMDL_RUST_RETAG").as_deref() == Ok("1")
            && cfg!(unix)
        {
            return Some(Self::Retag);
        }
        if req.method() == Method::POST && loudness::key(path).is_some() {
            return Some(Self::Loudness);
        }
        if update::matches(req.method(), path) {
            return Some(Self::Updates);
        }
        if cfg!(any(target_os = "macos", target_os = "linux"))
            && std::env::var("YTMDL_RUST_STORAGE").as_deref() == Ok("1")
            && matches!(
                (req.method(), path),
                (&Method::GET, "/api/v1/storage/status") | (&Method::POST, "/api/v1/storage/probe")
            )
        {
            return Some(Self::Storage);
        }
        if cfg!(unix)
            && std::env::var("YTMDL_RUST_TRASH_PURGE").as_deref() == Ok("1")
            && req.method() == Method::POST
            && trash::key(path).is_some()
        {
            return Some(Self::Purge);
        }
        if cfg!(unix)
            && std::env::var("YTMDL_RUST_TRASH_RESTORE").as_deref() == Ok("1")
            && req.method() == Method::POST
        {
            if path == "/api/v1/library/trash/recover" {
                return Some(Self::Recover);
            }
            if trash::restore::key(path).is_some() {
                return Some(Self::Restore);
            }
        }
        if cfg!(unix)
            && std::env::var("YTMDL_RUST_TRASH_RESTORE").as_deref() == Ok("1")
            && std::env::var("YTMDL_RUST_TRASH_DUPLICATES").as_deref() == Ok("1")
            && (std::env::var_os("YTMDL_CATALOG_TIME_ZONE").is_some()
                || std::env::var("YTMDL_RUST_STANDALONE").as_deref() == Ok("1"))
            && req.method() == Method::POST
            && path == "/api/v1/library/duplicates/remove"
        {
            return Some(Self::RemoveDuplicates);
        }
        if std::env::var("YTMDL_RUST_REPAIR_PREVIEW").as_deref() == Ok("1")
            && req.method() == Method::POST
            && path == "/api/v1/library/repairs/preview"
        {
            return Some(Self::PreviewRepairs);
        }
        if cfg!(unix)
            && std::env::var("YTMDL_RUST_REPAIR_APPLY").as_deref() == Ok("1")
            && std::env::var("YTMDL_RUST_REPAIR_PREVIEW").as_deref() == Ok("1")
            && req.method() == Method::POST
            && path == "/api/v1/library/repairs/apply"
        {
            return Some(Self::ApplyRepairs);
        }
        if req.method() == Method::POST && audit::matches(path) {
            return Some(Self::Audit);
        }
        if cfg!(unix)
            && req.method() == Method::DELETE
            && deletion::target(path).is_some()
            && std::env::var("YTMDL_RUST_LIBRARY_DELETE").as_deref() == Ok("1")
        {
            return Some(Self::DeleteLibrary);
        }
        if cfg!(unix) && req.method() == Method::POST && lyrics::key(path).is_some() {
            return Some(Self::RefreshLyrics);
        }
        if cfg!(unix)
            && matches!(*req.method(), Method::GET | Method::POST)
            && path == "/api/v1/library/lyrics/backfill"
        {
            return Some(Self::BackfillLyrics);
        }
        if req.method() == Method::GET
            && path == "/api/v1/library/identity-migration"
            && std::env::var("YTMDL_RUST_IDENTITIES").as_deref() == Ok("1")
        {
            return Some(Self::IdentityStatus);
        }
        if req.method() == Method::GET
            && path == "/api/v1/library/naming-migration"
            && std::env::var("YTMDL_RUST_NAMING").as_deref() == Ok("1")
        {
            return Some(Self::NamingStatus);
        }
        if req.method() == Method::POST
            && cover::matches(path)
            && std::env::var("YTMDL_RUST_COVER").as_deref() == Ok("1")
        {
            return Some(Self::Cover);
        }
        if completion::matches(req.method(), path) {
            return Some(Self::Completion);
        }
        if fingerprint::matches(req.method(), path) {
            return Some(Self::Fingerprint);
        }
        if duplicates::matches(req.method(), path) {
            return Some(Self::Duplicates);
        }
        if std::env::var("YTMDL_RUST_JOB_CONTROLS").as_deref() == Ok("1") {
            if req.method() == Method::PUT && path == "/api/v1/settings" {
                return Some(Self::Settings);
            }
            if jobs::control_key(req.method(), path).is_some() {
                return Some(Self::JobControl);
            }
            if req.method() == Method::POST {
                match path {
                    "/api/v1/storage/queue/pause" => return Some(Self::QueueControl(true)),
                    "/api/v1/storage/queue/resume" => return Some(Self::QueueControl(false)),
                    "/api/v1/jobs/provider-pause/probe"
                        if std::env::var("YTMDL_RUST_WORKER").as_deref() == Ok("1") =>
                    {
                        return Some(Self::ProbeProvider);
                    }
                    "/api/v1/jobs/retry-blocked" => return Some(Self::RetryBlocked),
                    path if jobs::admission::redownload_key(path).is_some() => {
                        return Some(Self::Admission);
                    }
                    "/api/v1/downloads/artist"
                    | "/api/v1/downloads/release"
                    | "/api/v1/downloads/track" => return Some(Self::Admission),
                    _ => {}
                }
            }
        }
        if req.method() == Method::DELETE && path == "/api/v1/jobs/history" {
            return Some(Self::JobHistory);
        }
        if req.method() == Method::GET && path == "/api/v1/jobs/summary" {
            return Some(Self::Queue);
        }
        if req.method() == Method::GET && jobs::matches(path) {
            return Some(Self::Jobs);
        }
        if artwork::matches(req.method(), path) {
            return Some(Self::Artwork);
        }
        if req.method() == Method::POST
            && let Some(action) = device::Action::parse(path)
        {
            return Some(Self::Device(action));
        }
        if req.method() == Method::DELETE
            && stream::lyrics_key(path).is_some()
            && std::env::var("YTMDL_RUST_REMOVE_LYRICS").as_deref() == Ok("1")
        {
            return Some(Self::RemoveLyrics);
        }
        if req.method() == Method::GET && stream::lyrics_key(path).is_some() {
            return Some(Self::Lyrics);
        }
        if matches!(*req.method(), Method::GET | Method::HEAD) && stream::parse(path).is_some() {
            return Some(Self::Stream);
        }
        if req.method() == Method::GET
            && matches!(
                path,
                "/api/v1/library/radio" | "/api/v1/library/radio/station"
            )
        {
            return Some(Self::Radio);
        }
        if req.method() == Method::GET
            && (path == "/api/v1/library/mixes"
                || path
                    .strip_prefix("/api/v1/library/mixes/")
                    .is_some_and(|s| !s.is_empty() && !s.contains('/')))
        {
            return Some(Self::Mixes);
        }
        if req.method() == Method::GET && path == "/api/v1/library/stats" {
            return Some(Self::LibraryStats);
        }
        if req.method() == Method::GET && library::matches(path) {
            return Some(Self::Library);
        }
        if listening::matches(req.method(), path) {
            return Some(Self::Listening);
        }
        if collections::matches(req.method(), path) {
            return Some(Self::Collections);
        }
        if admin::matches(req.method(), path) {
            return Some(Self::Admin);
        }
        if req.method() == Method::POST
            && matches!(
                path,
                "/api/v1/subscriptions"
                    | "/api/v1/subscriptions/"
                    | "/api/v1/subscriptions/import/preview"
                    | "/api/v1/subscriptions/import/apply"
            )
        {
            return Some(Self::Subscriptions);
        }
        if req.method() == Method::POST
            && subscriptions::sync::enabled()
            && subscriptions::sync::key(path).is_some()
        {
            return Some(Self::Subscriptions);
        }
        if req.method() == Method::POST && path == "/api/v1/subscriptions/match" {
            return Some(Self::MatchNames);
        }
        if req.method() == Method::GET && path == "/api/v1/subscriptions/export" {
            return Some(Self::ExportSubscriptions);
        }
        if (matches!(*req.method(), Method::GET | Method::PATCH)
            || (req.method() == Method::DELETE
                && std::env::var("YTMDL_RUST_JOB_CONTROLS").as_deref() == Ok("1")))
            && path
                .strip_prefix("/api/v1/subscriptions/")
                .is_some_and(|p| !p.is_empty() && !p.contains('/'))
        {
            return Some(Self::Subscriptions);
        }
        match (req.method(), path) {
            (&Method::GET, "/api/v1/subscriptions" | "/api/v1/subscriptions/") => {
                Some(Self::Subscriptions)
            }
            (&Method::GET, "/api/v1/events") => Some(Self::Events),
            (&Method::GET, "/api/v1/auth/status") => Some(Self::Status),
            (&Method::POST, "/api/v1/auth/setup") => Some(Self::Setup),
            (&Method::POST, "/api/v1/auth/login") => Some(Self::Login),
            (&Method::POST, "/api/v1/auth/logout") => Some(Self::Logout),
            (&Method::GET, "/api/v1/auth/me" | "/api/v1/profile" | "/api/v1/profile/") => {
                Some(Self::Me)
            }
            (&Method::PATCH, "/api/v1/profile" | "/api/v1/profile/") => Some(Self::Profile),
            (&Method::POST, "/api/v1/profile/password") => Some(Self::Password),
            (&Method::GET, "/api/v1/profile/sessions") => Some(Self::Sessions),
            (&Method::POST, "/api/v1/profile/sessions/revoke-others") => Some(Self::RevokeOthers),
            (&Method::DELETE, p)
                if p.strip_prefix("/api/v1/profile/sessions/")
                    .is_some_and(|id| !id.is_empty() && !id.contains('/')) =>
            {
                Some(Self::Revoke)
            }
            _ => None,
        }
    }
}

impl Auth {
    pub async fn new(
        db: PgPool,
        secure: bool,
        scheduler: Option<crate::proxy::Proxy>,
        config: Option<&crate::config::Config>,
    ) -> Result<Self> {
        let library_root = stream::load()?;
        let deezer = deezer::Deezer::load()?;
        match std::env::var("YTMDL_RUST_PROVIDERS").as_deref() {
            Ok("1") => {
                providers::registry()?;
            }
            Ok("0") | Err(std::env::VarError::NotPresent) => {}
            _ => return Err(internal()),
        }
        let native_settings = match config {
            Some(cfg) => Some(settings::native::Native::load(&db, cfg).await?),
            None => None,
        };
        let scheduler = if config.is_some() {
            Some(runtime::Backend::Local(runtime::Local {
                max_waiting: config.map_or(50, |cfg| cfg.downloads.max_waiting_jobs_per_user),
                skip_existing: config.is_none_or(|cfg| cfg.downloads.skip_existing),
                db: db.clone(),
                root: library_root.clone(),
                dispatcher: Default::default(),
                metadata: if deezer.is_some() {
                    vec!["deezer".into()]
                } else {
                    vec![]
                },
            }))
        } else {
            scheduler.map(runtime::Backend::Go)
        };
        let mut this = Self {
            media_config: config.map(|c| c.media_sessions.clone()).unwrap_or_default(),
            db,
            scheduler,
            library_root,
            native_settings,
            covers: Default::default(),
            reports: Default::default(),
            deezer,
            lrclib: lyrics::Provider::load()?,
            updates: update::Updates::load()?,
            health: Default::default(),
            diagnostics: Default::default(),
            scans: Default::default(),
            stations: Default::default(),
            mixes: mixes::cache::Feeds::load(config.is_some())?,
            syncs: subscriptions::sync::Runtime::load()?,
            naming: Default::default(),
            completion: Default::default(),
            identity: Default::default(),
            events: Default::default(),
            devices: Default::default(),
            limiter: limit::Limiter::default(),
            setup: setup::Setup::load()?,
            dummy: password::hash(cookies::token()?).await?,
            secure,
        };
        if config.is_some() && std::env::var("YTMDL_RUST_PROVIDERS").as_deref() == Ok("1") {
            let names = providers::worker::names(&this)?;
            if let Some(runtime::Backend::Local(local)) = &mut this.scheduler {
                local.metadata = names
            }
        }
        Ok(this)
    }
    pub async fn handle(&self, route: Route, ip: IpAddr, req: Request) -> Response {
        let id = RequestId::generate();
        let mut res = match self.run(route, ip, req, &id).await {
            Ok(res) => res,
            Err(e) => {
                let mut response = id.error(&e);
                if let Some(wait) = e.retry_after() {
                    response.headers_mut().insert(
                        header::RETRY_AFTER,
                        (wait.as_secs_f64().ceil() as u64).into(),
                    );
                }
                response
            }
        };
        res.headers_mut()
            .entry(header::CACHE_CONTROL)
            .or_insert("no-store".parse().unwrap());
        res
    }
    async fn run(
        &self,
        route: Route,
        ip: IpAddr,
        req: Request,
        id: &RequestId,
    ) -> Result<Response> {
        let (parts, body) = req.into_parts();
        let headers = &parts.headers;
        let raw = cookies::get(headers, cookies::SESSION);
        let session = match raw {
            Some(t) => store::verify(&self.db, t).await?,
            None => None,
        };
        let active = raw.filter(|_| session.is_some());
        if !matches!(
            route,
            Route::Login
                | Route::Status
                | Route::Setup
                | Route::Device(device::Action::Start | device::Action::Poll)
        ) && session.is_none()
        {
            return Err(unauthorized());
        }
        if (matches!(
            route,
            Route::Admin
                | Route::Media
                | Route::Cover
                | Route::MatchNames
                | Route::Reorganize
                | Route::Fingerprint
                | Route::DeleteLibrary
                | Route::Audit
                | Route::ApplyRepairs
                | Route::PreviewRepairs
                | Route::Purge
                | Route::RemoveDuplicates
                | Route::Restore
                | Route::Recover
                | Route::Storage
                | Route::Updates
                | Route::Metadata
                | Route::JobHistory
                | Route::Settings
                | Route::QueueControl(_)
                | Route::ProbeProvider
                | Route::RetryBlocked
        ) || (matches!(route, Route::Scan) && parts.method == Method::DELETE)
            || (matches!(route, Route::Subscriptions | Route::Completion)
                && parts.method != Method::GET)
            || (matches!(route, Route::Artwork)
                && matches!(parts.method, Method::PUT | Method::DELETE)))
            && !session.as_ref().is_some_and(|s| s.user.role == "admin")
        {
            return Err(AppError::new(
                Code::Forbidden,
                "Administratorrechte erforderlich.",
            ));
        }
        if !matches!(parts.method, Method::GET | Method::HEAD) {
            cookies::check(headers, active)?
        }
        if matches!(route, Route::RemoveLyrics | Route::Reorganize)
            || matches!(route, Route::Scan) && parts.method == Method::DELETE
        {
            storage::check(self.library_root.clone().ok_or_else(internal)?).await?;
        }
        if let Route::Device(action) = route {
            return device::handle(self, action, ip, session.as_ref(), headers, body, id).await;
        }
        if matches!(route, Route::Login | Route::Setup) {
            let agent = headers
                .get(header::USER_AGENT)
                .and_then(|v| v.to_str().ok())
                .unwrap_or("");
            if matches!(route, Route::Setup) {
                return self
                    .setup
                    .as_ref()
                    .ok_or_else(internal)?
                    .create(self, ip, agent, decode(headers, body).await?, id)
                    .await;
            }
            return self
                .login(ip, agent, decode(headers, body).await?, id)
                .await;
        }
        let mut res = if matches!(route, Route::Status) {
            if let Some(s) = &session {
                id.ok(Status {
                    setup_required: false,
                    authenticated: true,
                    user: Some(&s.user),
                })
            } else {
                let empty: bool = sqlx::query_scalar("SELECT NOT EXISTS(SELECT 1 FROM users)")
                    .fetch_one(&self.db)
                    .await?;
                id.ok(Status {
                    setup_required: empty,
                    authenticated: false,
                    user: None,
                })
            }
        } else {
            let s = session.as_ref().ok_or_else(unauthorized)?;
            match route {
                Route::Resolve => id.ok(resolve::resolve(&parts.uri).await?),
                Route::MatchNames => {
                    subscriptions::matching::handle(
                        self,
                        ip,
                        active.ok_or_else(unauthorized)?,
                        headers,
                        body,
                        id,
                    )
                    .await?
                }
                Route::ExportSubscriptions => subscriptions::export(&self.db, id).await?,
                Route::Subscriptions => {
                    subscriptions::handle(
                        self,
                        self.scheduler.as_ref().ok_or_else(internal)?,
                        ip,
                        active.ok_or_else(unauthorized)?,
                        &parts,
                        body,
                        id,
                    )
                    .await?
                }
                Route::Listening => {
                    listening::handle(&self.db, &s.user.id, &parts, body, id).await?
                }
                Route::NamingStatus => id.ok(self.naming.snapshot().await),
                Route::Completion => completion::handle(self, &parts, id).await?,
                Route::IdentityStatus => id.ok(self.identity.snapshot().await),
                Route::BackfillLyrics => {
                    lyrics::backfill(self, parts.method == Method::POST, id).await?
                }
                Route::RefreshLyrics => lyrics::handle(self, parts.uri.path(), id).await?,
                Route::RemoveLyrics => {
                    let key = stream::lyrics_key(parts.uri.path()).ok_or_else(internal)?;
                    tokio::spawn(stream::remove_lyrics(
                        self.db.clone(),
                        self.library_root.clone().ok_or_else(internal)?,
                        key.into(),
                    ))
                    .await
                    .map_err(|_| internal())??;
                    id.ok(serde_json::json!({"ok":true}))
                }
                Route::Lyrics => {
                    stream::lyrics(
                        &self.db,
                        self.library_root.as_ref().ok_or_else(internal)?,
                        stream::lyrics_key(parts.uri.path()).ok_or_else(internal)?,
                        id,
                    )
                    .await?
                }
                Route::Metadata => metadata::update(&self.db, headers, body, id).await?,
                Route::Duplicates => {
                    duplicates::handle(&self.db, &s.user.id, &parts, body, id).await?
                }
                Route::JobHistory => jobs::clear(&self.db, s, &parts, body, id).await?,
                Route::ReadSettings => {
                    self.native_settings
                        .as_ref()
                        .ok_or_else(internal)?
                        .read(&self.db, id)
                        .await?
                }
                Route::Settings => {
                    if let Some(native) = &self.native_settings {
                        return native.update(&self.db, headers, body, id).await;
                    }
                    settings::update(
                        self,
                        ip,
                        active.ok_or_else(unauthorized)?,
                        headers,
                        body,
                        id,
                    )
                    .await?
                }
                Route::QueueControl(paused) => {
                    queue::control(self, ip, active.ok_or_else(unauthorized)?, paused, id).await?
                }
                Route::Queue | Route::ProbeProvider => {
                    queue::summary(
                        &self.db,
                        self.scheduler.as_ref().ok_or_else(internal)?,
                        ip,
                        active.ok_or_else(unauthorized)?,
                        matches!(route, Route::ProbeProvider),
                        id,
                    )
                    .await?
                }
                Route::RetryBlocked => jobs::blocked(&self.db, s, &parts, body, id).await?,
                Route::Admission => {
                    jobs::admission::create(
                        self,
                        s,
                        ip,
                        active.ok_or_else(unauthorized)?,
                        &parts,
                        body,
                        id,
                    )
                    .await?
                }
                Route::JobControl => jobs::control(&self.db, s, &parts, body, id).await?,
                Route::Events => {
                    self.events
                        .open(
                            self,
                            ip,
                            s,
                            active.ok_or_else(unauthorized)?,
                            &parts.uri,
                            id,
                        )
                        .await?
                }
                Route::Jobs => jobs::read(&self.db, s, &parts.uri, id).await?,
                Route::Cover => cover::handle(self, ip, &parts, body, id).await?,
                Route::Artwork => artwork::handle(self, &parts, body, id).await?,
                Route::Stream => {
                    stream::handle(
                        &self.db,
                        self.library_root.as_ref().ok_or_else(internal)?,
                        &parts,
                    )
                    .await?
                }
                Route::LibraryStats => {
                    library::stats(
                        &self.db,
                        self.scans.health(),
                        self.scheduler.as_ref().ok_or_else(internal)?,
                        ip,
                        active.ok_or_else(unauthorized)?,
                        id,
                    )
                    .await?
                }
                Route::Mixes => {
                    mixes::handle(&self.db, &self.mixes, &s.user.id, &parts, id).await?
                }
                Route::Radio => {
                    self.stations
                        .handle(&self.db, &s.user.id, &parts.uri, id)
                        .await?
                }
                Route::Library => library::handle(&self.db, &s.user.id, &parts, id).await?,
                Route::Collections => {
                    collections::handle(&self.db, &s.user.id, &parts, body, id).await?
                }
                Route::Media => media::handle(self, &parts, body, id).await?,
                Route::Providers => providers::handle(self, &parts.uri, id).await?,
                Route::Deezer => {
                    deezer::handle(self.deezer.as_ref().ok_or_else(internal)?, &parts.uri, id)
                        .await?
                }
                Route::Scan => scan::handle(self, &parts, id).await?,
                Route::Compat => compat::report(self, id).await?,
                Route::Reorganize => compat::apply(self, headers, body, id).await?,
                Route::Retag => retag::handle(self, parts.uri.path(), id).await?,
                Route::Loudness => loudness::handle(self, parts.uri.path(), id).await?,
                Route::Updates => update::handle(self, &parts, body, id).await?,
                Route::Storage => {
                    storage::handle(self, ip, active, parts.method == Method::POST, id).await?
                }
                Route::Recover => trash::restore::recover(self, id).await?,
                Route::Restore => trash::restore::handle(self, parts.uri.path(), id).await?,
                Route::RemoveDuplicates => {
                    trash::remove::handle(self, &s.user.id, &parts, body, id).await?
                }
                Route::Purge => trash::handle(self, &parts, body, id).await?,
                Route::DeleteLibrary => deletion::handle(self, parts.uri.path(), id).await?,
                Route::Audit => audit::handle(self, &s.user.id, &parts, body, id).await?,
                Route::ApplyRepairs => repairs::apply::handle(self, &parts, body, id).await?,
                Route::PreviewRepairs => repairs::preview(self, &parts, body, id).await?,
                Route::Fingerprint => fingerprint::handle(self, &parts, id).await?,
                Route::Admin => admin::handle(&self.db, s, &parts, body, id).await?,
                Route::Me => id.ok(&s.user),
                Route::Profile => {
                    let input: Rename = decode(headers, body).await?;
                    id.ok(store::rename(&self.db, &s.user, &input.display_name).await?)
                }
                Route::Password => {
                    let input: Password = decode(headers, body).await?;
                    store::change_password(&self.db, s, input.current_password, input.new_password)
                        .await?;
                    id.no_content()
                }
                Route::Sessions => id.ok(store::sessions(&self.db, s).await?),
                Route::RevokeOthers => {
                    store::revoke_others(&self.db, s).await?;
                    id.no_content()
                }
                Route::Logout | Route::Revoke => {
                    let target = if matches!(route, Route::Logout) {
                        &s.id
                    } else {
                        parts.uri.path().rsplit('/').next().ok_or_else(internal)?
                    };
                    store::revoke(&self.db, s, target).await?;
                    let mut r = id.no_content();
                    if target == s.id {
                        cookies::session(r.headers_mut(), "", self.secure)
                    }
                    r
                }
                _ => unreachable!(),
            }
        };
        if cookies::get(headers, cookies::CSRF).is_none() {
            let value = match active {
                Some(t) => cookies::bound(t),
                None => cookies::token()?,
            };
            cookies::csrf(res.headers_mut(), &value, self.secure);
        }
        Ok(res)
    }
    async fn login(
        &self,
        ip: IpAddr,
        agent: &str,
        input: Login,
        id: &RequestId,
    ) -> Result<Response> {
        let name = input.username.trim().to_lowercase();
        let attempt = self.limiter.reserve(ip, &name)?;
        let result = self
            .authenticate(&name, input.password, agent, ip, id)
            .await;
        if !matches!(&result,Err(e) if e.code==Code::InvalidCredentials) {
            self.limiter.release(ip, attempt)
        }
        result
    }
    async fn authenticate(
        &self,
        name: &str,
        password: String,
        agent: &str,
        ip: IpAddr,
        id: &RequestId,
    ) -> Result<Response> {
        let row =
            sqlx::query("SELECT id,enabled,password_hash FROM users WHERE lower(username)=$1")
                .bind(name)
                .fetch_optional(&self.db)
                .await?;
        let hash = match &row {
            Some(r) => r.try_get::<String, _>("password_hash")?,
            None => self.dummy.clone(),
        };
        let valid = password::verify(password, hash.clone()).await?;
        let row = row.filter(|_| valid).ok_or_else(|| {
            AppError::new(
                Code::InvalidCredentials,
                "Benutzername oder Passwort ist falsch.",
            )
        })?;
        if !row.try_get::<bool, _>("enabled")? {
            return Err(AppError::new(
                Code::Unauthenticated,
                "Dieses Benutzerkonto ist deaktiviert.",
            ));
        }
        let token = cookies::token()?;
        let user = store::start(
            &self.db,
            row.try_get("id")?,
            &hash,
            agent,
            &ip.to_string(),
            &token,
        )
        .await?;
        let mut res = id.ok(user);
        cookies::session(res.headers_mut(), &token, self.secure);
        cookies::csrf(res.headers_mut(), &cookies::bound(&token), self.secure);
        Ok(res)
    }
}
