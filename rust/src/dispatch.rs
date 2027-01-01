//! Persistent job queue: recovery, catalogue resolution, item scheduling,
//! retries and provider pauses. PostgreSQL holds all job state.
//!
//! API handlers keep writing jobs themselves and announce every change on
//! `ytmdl_job_controls` or `ytmdl_settings_changed` in the same transaction.
//! The work itself lives behind [`Executor`].
mod control;
mod pause;
mod queue;
mod settings;
mod state;
mod store;
#[cfg(test)]
mod tests;
mod worker;

pub use pause::{Cooldowns, NoUsableFormat};
pub use settings::Settings;
pub use state::{ItemStatus, Status};
pub use store::{Item, Job};
pub use worker::{ItemRun, ResolveRun};

use chrono::{SecondsFormat, Utc};
use serde_json::{Value, json};
use sqlx::PgPool;
use std::{
    collections::HashMap,
    future::Future,
    pin::Pin,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::{
    sync::{Notify, Semaphore, broadcast, mpsc, watch},
    task::JoinHandle,
};
use tokio_util::sync::CancellationToken;
use ytmdl_server::apperr::{AppError, Code};

pub type Result<T> = std::result::Result<T, AppError>;
pub type Work<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// What the pipeline can do right now, without asking the network.
#[derive(Clone, Copy, Debug)]
pub struct Health {
    /// The library accepts writes.
    pub library: bool,
    /// Downloads may go to staging while the library is away.
    pub offline_staging: bool,
    /// Staging has room for another download.
    pub staging_space: bool,
}

/// Registered provider names. The first one of each kind is the default.
#[derive(Clone, Debug, Default)]
pub struct Providers {
    pub metadata: Vec<String>,
    pub media: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Origin {
    Manual,
    Subscription,
}

/// Result of catalogue resolution, in download order.
#[derive(Debug, Default)]
pub struct Plan {
    /// Replaces the job label when set.
    pub label: Option<String>,
    pub tracks: Vec<PlannedTrack>,
}
#[derive(Debug)]
pub struct PlannedTrack {
    /// Stored as `track_json` and handed back unchanged in [`Item::track`].
    pub track: Value,
    pub label: String,
}

#[derive(Debug)]
pub enum Outcome {
    /// The catalogue row is committed.
    Completed { track_id: String, file_id: String },
    /// Final without spending an attempt, for example already in the library.
    Skipped {
        track_id: Option<String>,
        reason: AppError,
    },
}

/// The pipeline behind the queue. Methods that are not async answer from
/// memory. They run on every dispatch pass.
///
/// `execute` must return soon after [`ItemRun::cancelled`] resolves. It is never
/// dropped halfway, because a file may already be in the library. `resolve` is
/// read-only and is dropped on cancellation.
pub trait Executor: Send + Sync + 'static {
    fn providers(&self) -> Providers;
    fn resolve(self: Arc<Self>, run: ResolveRun) -> Work<'static, Result<Plan>>;
    fn execute(self: Arc<Self>, run: ItemRun) -> Work<'static, Result<Outcome>>;

    /// Called on every pass. Cache slow checks.
    fn health(&self) -> Work<'_, Health> {
        Box::pin(async {
            Health {
                library: true,
                offline_staging: false,
                staging_space: true,
            }
        })
    }
    /// How long an attempt would only wait for `provider`, taking the fallback
    /// that `origin` allows into account.
    fn provider_wait(&self, _provider: &str, _origin: Origin) -> Option<Duration> {
        None
    }
    /// Another media session can take over after one was refused.
    fn usable_session(&self) -> bool {
        false
    }
    /// Parallel downloads the configured media sessions can serve. `None`
    /// without a session.
    fn capacity(&self) -> Option<usize> {
        None
    }
    /// Item IDs that own a staging directory. Read once at startup.
    fn staged_items(&self) -> Work<'_, Vec<String>> {
        Box::pin(async { Vec::new() })
    }
    /// Remove staging of items whose final state is stored.
    fn discard(&self, _items: Vec<String>) -> Work<'_, ()> {
        Box::pin(async {})
    }
}

pub struct Options {
    pub db: PgPool,
    pub executor: Arc<dyn Executor>,
    /// Share this with the media pipeline so running attempts see a pause.
    pub cooldowns: Arc<Cooldowns>,
    /// Values used until the settings table says otherwise.
    pub settings: Settings,
    pub track_timeout: Duration,
}

/// One message for the event stream. `data` has the JSON shape of the Go broker.
#[derive(Clone, Debug)]
pub struct Event {
    pub name: &'static str,
    pub job: String,
    pub data: Value,
}

struct Flight {
    job: String,
    preview: Value,
}
#[derive(Default)]
struct Running {
    /// By item ID.
    items: HashMap<String, Flight>,
    /// By job ID.
    jobs: HashMap<String, CancellationToken>,
}

pub struct Dispatcher {
    db: PgPool,
    executor: Arc<dyn Executor>,
    cooldowns: Arc<Cooldowns>,
    pauses: pause::Pauses,
    settings: watch::Sender<Settings>,
    events: broadcast::Sender<Event>,
    track_timeout: Duration,
    running: Mutex<Running>,
    wake: Notify,
    idle: Notify,
    resolving: mpsc::UnboundedSender<String>,
    finalizer: Arc<Semaphore>,
    /// Parent of every run. Cancelled on shutdown only.
    stopping: CancellationToken,
    /// Ends the control connection after interrupted work is stored.
    release: CancellationToken,
    accepting: AtomicBool,
    /// This process holds the queue lock and hears notifications.
    leading: AtomicBool,
    tasks: Mutex<Vec<JoinHandle<()>>>,
    listener: Mutex<Option<JoinHandle<()>>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Dispatcher {
    /// Recover the queue and begin dispatching. Fails when the database is away
    /// or another process already runs this queue.
    pub async fn start(options: Options) -> Result<Arc<Self>> {
        let (resolving, pending) = mpsc::unbounded_channel();
        let this = Arc::new(Self {
            db: options.db,
            executor: options.executor,
            pauses: pause::Pauses::default(),
            cooldowns: options.cooldowns,
            settings: watch::Sender::new(options.settings),
            events: broadcast::Sender::new(256),
            track_timeout: options.track_timeout,
            running: Default::default(),
            wake: Notify::new(),
            idle: Notify::new(),
            resolving,
            finalizer: Arc::new(Semaphore::new(1)),
            stopping: CancellationToken::new(),
            release: CancellationToken::new(),
            accepting: AtomicBool::new(true),
            leading: AtomicBool::new(false),
            tasks: Default::default(),
            listener: Default::default(),
        });
        let mut connection = control::Connection::open(&this.db).await?;
        if let Err(err) = this.recover(&mut connection).await {
            connection.close().await;
            return Err(err);
        }
        *lock(&this.listener) = Some(tokio::spawn(this.clone().listen(connection)));
        *lock(&this.tasks) = vec![
            tokio::spawn(this.clone().run_resolver(pending)),
            tokio::spawn(this.clone().run_queue()),
        ];
        Ok(this)
    }

    async fn recover(&self, connection: &mut control::Connection) -> Result<()> {
        self.reload(true).await?;
        store::reset_interrupted(&self.db).await?;
        // No worker runs yet, so every stored final state is final.
        let staged = self.executor.staged_items().await;
        let ended = store::ended_items(&self.db, &staged).await?;
        if !ended.is_empty() {
            self.executor.discard(ended).await;
        }
        for job in store::unresolved(&self.db).await? {
            self.queue_resolve(job);
        }
        // API writes are admitted from here on.
        connection.announce().await?;
        self.leading.store(true, Ordering::Release);
        self.wake.notify_one();
        Ok(())
    }

    /// Refuse new jobs while open requests finish.
    pub fn begin_shutdown(&self) {
        self.accepting.store(false, Ordering::Release);
    }

    /// Interrupt all work, wait for it and put it back into the queue.
    pub async fn stop(&self) {
        self.begin_shutdown();
        self.stopping.cancel();
        let tasks = std::mem::take(&mut *lock(&self.tasks));
        for task in tasks {
            let _ = task.await;
        }
        while !lock(&self.running).items.is_empty() {
            self.idle.notified().await;
        }
        let reset = store::reset_interrupted(&self.db);
        if !matches!(
            tokio::time::timeout(Duration::from_secs(10), reset).await,
            Ok(Ok(()))
        ) {
            eprintln!("Interrupted jobs were not requeued. The next start recovers them.");
        }
        self.release.cancel();
        let listener = lock(&self.listener).take();
        if let Some(task) = listener {
            let _ = task.await;
        }
    }

    pub fn events(&self) -> broadcast::Receiver<Event> {
        self.events.subscribe()
    }
    /// Live settings. The receiver also reports changes.
    pub fn settings(&self) -> watch::Receiver<Settings> {
        self.settings.subscribe()
    }

    /// Workers that may run now. Automatic mode follows the media sessions.
    pub fn effective_workers(&self) -> usize {
        let capacity = self.executor.capacity();
        let settings = self.settings.borrow();
        match capacity {
            Some(capacity) if settings.auto_workers => capacity.clamp(2, settings::MAX_WORKERS),
            _ => settings.max_workers,
        }
    }

    /// Body of `/api/v1/jobs/runtime/admission`.
    pub fn admission(&self) -> Value {
        let providers = self.executor.providers();
        let settings = self.settings.borrow();
        json!({
            "accepting": self.accepting.load(Ordering::Acquire) && self.leading.load(Ordering::Acquire),
            "max_waiting": settings.max_waiting_jobs_per_user,
            "skip_existing": settings.skip_existing,
            "metadata": providers.metadata,
            "media": providers.media,
        })
    }

    /// Body of `/api/v1/jobs/runtime/snapshot`.
    pub async fn snapshot(&self) -> Value {
        let (pauses, text) = self.pause_views().await;
        let health = self.health().await;
        let mut current: Vec<Value> = lock(&self.running)
            .items
            .values()
            .filter(|f| !f.preview.is_null())
            .map(|f| f.preview.clone())
            .collect();
        current.sort_by_cached_key(|v| (v["started_at"].to_string(), v["item_id"].to_string()));
        json!({
            "current": current,
            "storage_healthy": health.library || health.offline_staging,
            "paused": self.settings.borrow().queue_paused,
            "provider_pauses": pauses,
            "pause_text": text,
            "blocked_codes": pause::BLOCKED.map(Code::as_str),
        })
    }

    /// End the pause of the default media provider and let one item probe it.
    pub fn probe_now(&self) -> bool {
        let family = pause::family(&self.default_media());
        let paused = self.pauses.probe_now(&family, Utc::now());
        self.cooldowns.clear(&family);
        self.wake.notify_one();
        paused
    }

    /// A media session recovered: retry what waited for one.
    pub async fn wake_session_waiters(&self) -> Result<u64> {
        self.cooldowns.clear("youtube");
        self.pauses.probe_now("youtube", Utc::now());
        let count = store::wake_session_waiters(&self.db).await?;
        self.wake.notify_one();
        Ok(count)
    }

    fn default_media(&self) -> String {
        self.executor
            .providers()
            .media
            .into_iter()
            .next()
            .unwrap_or_default()
    }
    /// The provider family a job's items are paused under.
    fn family(&self, job: &Job) -> String {
        match job.media_provider.trim() {
            "" => pause::family(&self.default_media()),
            name => pause::family(name),
        }
    }

    /// A hanging mount must not stop work that does not need it.
    async fn health(&self) -> Health {
        tokio::time::timeout(Duration::from_secs(5), self.executor.health())
            .await
            .unwrap_or(Health {
                library: false,
                offline_staging: false,
                staging_space: false,
            })
    }

    async fn reload(&self, startup: bool) -> Result<()> {
        let stored = store::settings(&self.db).await?;
        self.settings.send_modify(|s| s.apply(&stored, startup));
        self.wake.notify_one();
        Ok(())
    }

    fn queue_resolve(&self, job: String) {
        let _ = self.resolving.send(job);
    }

    fn job_token(&self, job: &str) -> CancellationToken {
        lock(&self.running)
            .jobs
            .entry(job.to_owned())
            .or_insert_with(|| self.stopping.child_token())
            .clone()
    }
    fn end_job(&self, job: &str) {
        if let Some(token) = lock(&self.running).jobs.remove(job) {
            token.cancel();
        }
    }

    fn publish(&self, name: &'static str, job: &Job, extra: Value) {
        let mut data = json!({
            "type": name,
            "time": Utc::now().to_rfc3339_opts(SecondsFormat::AutoSi, true),
            "job_id": job.id,
            "status": job.status.as_str(),
            "label": job.label,
        });
        if let (Some(data), Value::Object(extra)) = (data.as_object_mut(), extra) {
            data.extend(extra);
        }
        // Without a connected client there is nobody to tell.
        let _ = self.events.send(Event {
            name,
            job: job.id.clone(),
            data,
        });
    }
}
