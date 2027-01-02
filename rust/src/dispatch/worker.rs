//! Runs one item or one catalogue lookup through the pipeline and records how
//! it ended.
use super::{
    Dispatcher, Item, ItemStatus, Job, Outcome, Plan, Result, Settings, Status, lock,
    pause::{self, Verdict},
    store::{self, Change},
};
use chrono::Utc;
use serde_json::{Value, json};
use std::{
    future::Future,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    sync::{OwnedSemaphorePermit, mpsc},
    time::{Instant, sleep},
};
use tokio_util::sync::CancellationToken;
use ytmdl_server::apperr::{AppError, Code};

const PROGRESS: Duration = Duration::from_millis(750);
const MAX_ATTEMPTS: i32 = 5;

fn cancelled() -> AppError {
    AppError::new(Code::JobCancelled, "The job was cancelled.")
}
fn crashed(_: tokio::task::JoinError) -> AppError {
    AppError::new(Code::Internal, "An unexpected internal error occurred.")
}

/// Handed to [`super::Executor::resolve`].
pub struct ResolveRun {
    dispatcher: Arc<Dispatcher>,
    pub job: Job,
}
impl ResolveRun {
    /// Report a resolving state. A move the state machine forbids is ignored.
    pub async fn progress(&self, status: Status, current: usize, total: usize) -> Result<()> {
        let d = &self.dispatcher;
        if let Some(job) = store::set_status(&d.db, &self.job.id, status, ("", "")).await? {
            d.publish(
                "job.status",
                &job,
                json!({"current":current,"total":total,"error_code":"","error_message":""}),
            );
        }
        Ok(())
    }
}

/// Handed to [`super::Executor::execute`]. Every state change fails once the item
/// was cancelled. Return that error as it is.
pub struct ItemRun {
    dispatcher: Arc<Dispatcher>,
    pub job: Job,
    pub item: Item,
    cancel: CancellationToken,
    reported: Mutex<Instant>,
}
impl ItemRun {
    /// Resolves when the job is cancelled, the time limit passed or the service
    /// stops. Kill subprocesses and return any error.
    pub async fn cancelled(&self) {
        self.cancel.cancelled().await;
    }
    pub fn is_cancelled(&self) -> bool {
        self.cancel.is_cancelled()
    }
    pub fn settings(&self) -> Settings {
        self.dispatcher.settings.borrow().clone()
    }

    /// An attempt starts: a provider is asked from here on.
    pub async fn matching(&self) -> Result<()> {
        self.step(
            ItemStatus::Matching,
            Change {
                attempts: Some(self.item.attempts + 1),
                clear_retry: true,
                ..Default::default()
            },
        )
        .await
    }
    pub async fn downloading(&self, provider: &str, id: &str, url: &str, score: f64) -> Result<()> {
        let change = Change {
            provider,
            media_id: id,
            media_url: url,
            score,
            ..Default::default()
        };
        self.step(ItemStatus::Downloading, change).await
    }
    /// Publish download progress in percent. Calls in quick succession are dropped.
    pub fn progress(&self, percent: f64) {
        {
            let mut reported = lock(&self.reported);
            if reported.elapsed() < PROGRESS {
                return;
            }
            *reported = Instant::now();
        }
        let d = &self.dispatcher;
        if let Some(flight) = lock(&d.running).items.get_mut(&self.item.id) {
            flight.preview["progress_percent"] = json!(percent);
        }
        let mut job = self.job.clone();
        job.status = Status::Downloading;
        d.publish(
            "job.progress",
            &job,
            json!({
                "item_id": self.item.id, "item_status": "downloading", "track": self.item.label,
                "current": self.item.position + 1, "total": job.total, "download_percent": percent,
            }),
        );
    }
    /// `provider` delivered audio that passed verification. This is what ends a
    /// provider pause. Tagging follows.
    pub async fn verified(&self, provider: &str) -> Result<()> {
        let d = &self.dispatcher;
        d.pauses
            .succeeded(&pause::family(provider), &self.item.id, Utc::now());
        self.step(ItemStatus::Tagging, Change::default()).await
    }
    /// A complete result lies in staging. A later attempt only has to move it.
    pub async fn staged(&self, path: &str, size: i64, sha256: &str) -> Result<()> {
        self.store(Change {
            staged: Some((path, size, sha256)),
            ..Default::default()
        })
        .await
    }
    /// Wait for the single library slot. Keep the permit until the catalogue
    /// row is committed.
    pub async fn finalizing(&self) -> Result<OwnedSemaphorePermit> {
        self.step(ItemStatus::Finalizing, Change::default()).await?;
        tokio::select! {
            biased;
            _ = self.cancel.cancelled() => Err(cancelled()),
            permit = self.dispatcher.finalizer.clone().acquire_owned() => permit.map_err(|_| cancelled()),
        }
    }

    async fn store(&self, change: Change<'_>) -> Result<()> {
        if self.is_cancelled()
            || !store::update_item(&self.dispatcher.db, &self.item.id, &change).await?
        {
            return Err(cancelled());
        }
        Ok(())
    }
    async fn step(&self, status: ItemStatus, mut change: Change<'_>) -> Result<()> {
        change.status = Some(status);
        let score = change.score;
        self.store(change).await?;
        let d = &self.dispatcher;
        if let Some(flight) = lock(&d.running).items.get_mut(&self.item.id) {
            flight.preview["phase"] = json!(status.as_str());
            flight.preview["progress_percent"] = json!(0);
        }
        d.publish_item(&self.job, &self.item, status, score, None);
        Ok(())
    }
}

fn preview(job: &Job, item: &Item) -> Value {
    let text = |key: &str| item.track[key].as_str().unwrap_or_default();
    let mut artist = item.track["artists"]
        .as_array()
        .map(|names| {
            names
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(", ")
        })
        .unwrap_or_default();
    if artist.is_empty() {
        artist = text("album_artist").into();
    }
    let mut track = text("title");
    if track.is_empty() {
        track = &item.label;
    }
    if artist.is_empty()
        && let Some((name, title)) = item.label.split_once(" - ")
    {
        artist = name.trim().into();
        track = title.trim();
    }
    let release = Some(text("album")).filter(|s| !s.is_empty());
    let number = item.track["track_number"].as_i64().filter(|n| *n > 0);
    json!({
        "job_id": job.id, "item_id": item.id, "artist": artist, "track": track,
        "release": release.unwrap_or(&job.label),
        "track_number": number.unwrap_or(i64::from(item.position) + 1),
        "phase": "pending", "progress_percent": 0, "started_at": Utc::now(),
    })
}

/// Frees the worker slot however the worker ends.
struct Slot {
    dispatcher: Arc<Dispatcher>,
    item: String,
    family: String,
}
impl Drop for Slot {
    fn drop(&mut self) {
        let d = &self.dispatcher;
        d.pauses.finished(&self.family, &self.item);
        lock(&d.running).items.remove(&self.item);
        d.idle.notify_one();
        d.wake.notify_one();
    }
}

impl Dispatcher {
    pub(super) fn start_worker(self: &Arc<Self>, job: &str, item: String, family: String) {
        let flight = super::Flight {
            job: job.into(),
            preview: Value::Null,
        };
        lock(&self.running).items.insert(item.clone(), flight);
        // Registered before the item is checked, so a later cancel always arrives.
        let token = self.job_token(job);
        let slot = Slot {
            dispatcher: self.clone(),
            item,
            family,
        };
        tokio::spawn(async move {
            let d = &slot.dispatcher;
            if d.work(&slot, token).await.is_err() {
                // Without a pause a failing read would be repeated at once.
                let _ = d.unless_stopping(sleep(Duration::from_secs(1))).await;
            }
        });
    }

    async fn unless_stopping<T>(&self, work: impl Future<Output = T>) -> Option<T> {
        tokio::select! {
            biased;
            _ = self.stopping.cancelled() => None,
            value = work => Some(value),
        }
    }

    async fn work(self: &Arc<Self>, slot: &Slot, token: CancellationToken) -> Result<()> {
        // The queue was read a moment ago. Check again what is still wanted.
        let Some(item) = store::item(&self.db, &slot.item).await? else {
            return Ok(());
        };
        let Some(job) = store::job(&self.db, &item.job_id).await? else {
            return Ok(());
        };
        if job.status.terminal() || job.paused || item.status.terminal() {
            return Ok(());
        }
        if let Some(flight) = lock(&self.running).items.get_mut(&item.id) {
            flight.preview = preview(&job, &item);
        }
        let cancel = token.child_token();
        let run = ItemRun {
            dispatcher: self.clone(),
            job: job.clone(),
            item: item.clone(),
            cancel: cancel.clone(),
            reported: Mutex::new(Instant::now()),
        };
        let mut task = tokio::spawn(self.executor.clone().execute(run));
        let mut late = false;
        let result = tokio::select! {
            result = &mut task => result,
            _ = sleep(self.track_timeout) => {
                late = true;
                cancel.cancel();
                task.await
            }
        };
        let mut result = result.map_err(crashed).and_then(|r| r);
        if result.is_err() && cancel.is_cancelled() {
            // Why the run ended decides, not what the interrupted step reported.
            if self.stopping.is_cancelled() {
                return Ok(());
            }
            result = Err(if late {
                AppError::new(
                    Code::TrackTimeout,
                    "The track did not finish within its time limit.",
                )
            } else {
                cancelled()
            });
        }
        match result {
            Ok(Outcome::Completed { track_id, file_id }) => {
                let change = Change {
                    track_id: Some(&track_id),
                    file_id: Some(&file_id),
                    ..Default::default()
                };
                self.end_item(&job, &item, ItemStatus::Completed, change, None)
                    .await
            }
            Ok(Outcome::Skipped { track_id, reason }) => {
                let change = Change {
                    track_id: track_id.as_deref(),
                    ..Default::default()
                };
                self.end_item(&job, &item, ItemStatus::Skipped, change, Some(&reason))
                    .await
            }
            Err(err) => self.failed(&job, &item, &slot.family, err).await,
        }
        Ok(())
    }

    /// Decide what a failure means for the item and its provider.
    async fn failed(&self, job: &Job, item: &Item, family: &str, err: AppError) {
        let code = err.code;
        let end = match code {
            Code::JobCancelled => Some(ItemStatus::Cancelled),
            Code::AlreadyExists => Some(ItemStatus::Skipped),
            _ => None,
        };
        if let Some(status) = end {
            return self
                .end_item(job, item, status, Change::default(), Some(&err))
                .await;
        }
        let floor = Duration::from_secs(5);
        if code.is_storage_wait() || code.is_space_wait() {
            let status = if code.is_storage_wait() {
                ItemStatus::WaitingStorage
            } else {
                ItemStatus::WaitingSpace
            };
            // A check that disagrees with the health report must not spin.
            let change = Change {
                retry_in: Some(floor),
                ..Default::default()
            };
            return self.record(job, item, status, change, code, &err).await;
        }
        let now = Utc::now();
        let mut attempts = item.attempts;
        let mut stored = code;
        let delay = if let Some(spends) = pause::block(code) {
            attempts += i32::from(spends);
            let family = pause::blocked_family(code, family.into());
            let other = code.scope() == ytmdl_server::apperr::Scope::Session
                && self.executor.usable_session();
            pause::spread(if other {
                Duration::from_secs(30)
            } else {
                let wait = self.pauses.block(&family, code, now);
                self.cooldowns.hold(&family, wait);
                wait.max(floor)
            })
        } else if code.is_session_wait() {
            let wait = err.retry_after().filter(|wait| *wait >= floor);
            pause::spread(wait.unwrap_or(Duration::from_secs(15 * 60)))
        } else {
            let family = pause::blocked_family(Code::TrackNotFound, family.into());
            let verdict = if pause::extraction_failure(&err) {
                self.pauses.no_audio(&family, &item.id, code, now)
            } else {
                Verdict::Fail
            };
            match verdict {
                Verdict::Suspect => pause::spread(pause::SUSPECT_HOLD),
                Verdict::Paused(wait) => {
                    self.cooldowns.hold(&family, wait);
                    stored = Code::ExtractionFailing;
                    // Another item should probe first.
                    pause::spread(wait.max(floor)) + Duration::from_secs(60)
                }
                Verdict::Fail if code.retryable() => {
                    attempts += 1;
                    let wait = pause::backoff(attempts);
                    err.retry_after()
                        .into_iter()
                        .chain(self.cooldowns.remaining(&family))
                        .max()
                        .filter(|hint| *hint > wait)
                        .map_or(wait, pause::spread)
                }
                Verdict::Fail => {
                    return self
                        .end_item(job, item, ItemStatus::Failed, Change::default(), Some(&err))
                        .await;
                }
            }
        };
        let limit = if item.max_attempts > 0 {
            item.max_attempts
        } else {
            MAX_ATTEMPTS
        };
        if attempts > item.attempts && attempts >= limit {
            let change = Change {
                attempts: Some(attempts),
                ..Default::default()
            };
            return self
                .end_item(job, item, ItemStatus::Failed, change, Some(&err))
                .await;
        }
        let change = Change {
            attempts: Some(attempts),
            retry_in: Some(delay),
            ..Default::default()
        };
        self.record(job, item, ItemStatus::RetryWait, change, stored, &err)
            .await;
    }

    async fn end_item(
        &self,
        job: &Job,
        item: &Item,
        status: ItemStatus,
        mut change: Change<'_>,
        err: Option<&AppError>,
    ) {
        change.clear_retry = true;
        change.status = Some(status);
        if let Some(err) = err {
            change.error = (err.code.as_str(), &err.message);
        }
        // False means the item already ended, for example through a cancel.
        // Either way its final state is stored and staging can go.
        if let Some(changed) = self.persist(item, &change).await {
            self.executor.discard(vec![item.id.clone()]).await;
            if changed {
                crate::METRICS.outcome(status.as_str(), err.map(|e| e.code));
                self.publish_item(job, item, status, 0.0, err.map(|e| (e.code, e)));
            }
        }
    }

    async fn record(
        &self,
        job: &Job,
        item: &Item,
        status: ItemStatus,
        mut change: Change<'_>,
        code: Code,
        err: &AppError,
    ) {
        change.status = Some(status);
        change.error = (code.as_str(), &err.message);
        match self.persist(item, &change).await {
            Some(true) => {
                crate::METRICS.outcome(status.as_str(), Some(code));
                self.publish_item(job, item, status, 0.0, Some((code, err)))
            }
            Some(false) => self.executor.discard(vec![item.id.clone()]).await,
            None => {}
        }
    }

    /// An outcome that is not stored would leave the item active forever, so
    /// keep trying until the database is back or the service stops.
    async fn persist(&self, item: &Item, change: &Change<'_>) -> Option<bool> {
        loop {
            match store::update_item(&self.db, &item.id, change).await {
                Ok(changed) => return Some(changed),
                Err(_) => eprintln!("Download result could not be stored. Retrying."),
            }
            self.unless_stopping(sleep(Duration::from_secs(1))).await?;
        }
    }

    pub(super) fn publish_item(
        &self,
        job: &Job,
        item: &Item,
        status: ItemStatus,
        score: f64,
        err: Option<(Code, &AppError)>,
    ) {
        let mut data = json!({
            "item_id": item.id, "item_status": status.as_str(), "track": item.label,
            "current": item.position + 1, "total": job.total,
        });
        if score > 0.0 {
            data["match_score"] = json!(score);
        }
        if let Some((code, err)) = err {
            data["error_code"] = json!(code.as_str());
            data["error_message"] = json!(err.message);
        }
        self.publish("job.item", job, data);
    }

    pub(super) async fn run_resolver(
        self: Arc<Self>,
        mut pending: mpsc::UnboundedReceiver<String>,
    ) {
        while let Some(Some(id)) = self.unless_stopping(pending.recv()).await {
            if self.resolve(&id).await.is_err() {
                eprintln!("Job could not be prepared. Retrying.");
                let _ = self.unless_stopping(sleep(Duration::from_secs(1))).await;
                self.queue_resolve(id);
            }
        }
    }

    /// Turn a job into its list of tracks. An error means the database failed
    /// and the lookup has to run again.
    async fn resolve(self: &Arc<Self>, id: &str) -> Result<()> {
        // Registered before the job is read, so a later cancel always arrives.
        let token = self.job_token(id);
        let job = store::job(&self.db, id).await?;
        let Some(job) = job.filter(|job| !job.status.terminal()) else {
            self.end_job(id);
            return Ok(());
        };
        if store::has_items(&self.db, id).await? {
            self.wake.notify_one();
            return Ok(());
        }
        let run = ResolveRun {
            dispatcher: self.clone(),
            job,
        };
        let mut task = tokio::spawn(self.executor.clone().resolve(run));
        let result: Result<Plan> = tokio::select! {
            biased;
            _ = token.cancelled() => {
                task.abort();
                let _ = task.await;
                // A cancel is already stored. After a stop the next start resumes.
                return Ok(());
            }
            result = &mut task => result.map_err(crashed).and_then(|r| r),
        };
        let plan = match result {
            Ok(plan) => plan,
            Err(err) => {
                let (status, error) = if err.code == Code::JobCancelled {
                    (Status::Cancelled, cancelled())
                } else {
                    (Status::Failed, err)
                };
                let stored = (error.code.as_str(), error.message.as_str());
                if let Some(job) = store::end_job(&self.db, id, status, stored).await? {
                    self.end_job(id);
                    self.publish_end(&job, &error.message);
                }
                return Ok(());
            }
        };
        let Some(job) = store::add_items(&self.db, id, &plan).await? else {
            return Ok(());
        };
        if job.status.terminal() {
            self.end_job(id);
            self.publish_end(&job, "");
        } else {
            self.publish(
                "job.status",
                &job,
                json!({"current":0,"total":job.total,"error_code":"","error_message":""}),
            );
            self.wake.notify_one();
        }
        Ok(())
    }
}
