//! Picks ready items in priority order and hands them to workers.
use super::{
    Dispatcher, Origin, Result, lock,
    pause::Phase,
    state::{self, ItemStatus, Status},
    store::{self, Entry, Job},
};
use chrono::{Timelike, Utc};
use serde_json::json;
use std::{
    collections::{HashMap, VecDeque},
    sync::Arc,
    time::Duration,
};
use tokio::time::{Instant, MissedTickBehavior, interval};

const TICK: Duration = Duration::from_secs(5);
/// How often the whole queue is read. In between a pass stops once it has
/// enough ready work, so a long queue does not keep a free worker waiting.
const FULL_SCAN: Duration = Duration::from_secs(60);
const JOBS_PER_WORKER: usize = 4;
const BATCH: usize = 200;

struct Candidate {
    job: Job,
    ready: VecDeque<Entry>,
    family: String,
    /// An independent provider can serve this job during the pause.
    fallback: bool,
}

impl Dispatcher {
    pub(super) async fn run_queue(self: Arc<Self>) {
        let mut ticks = interval(TICK);
        ticks.set_missed_tick_behavior(MissedTickBehavior::Delay);
        let mut scanned = None;
        loop {
            tokio::select! {
                biased;
                _ = self.stopping.cancelled() => return,
                _ = self.wake.notified() => {}
                _ = ticks.tick() => {}
            }
            if self.pass(&mut scanned).await.is_err() {
                eprintln!("Download queue could not be read. Retrying.");
            }
        }
    }

    fn free(&self) -> usize {
        if self.stopping.is_cancelled() {
            return 0;
        }
        self.effective_workers()
            .saturating_sub(lock(&self.running).items.len())
    }

    async fn pass(self: &Arc<Self>, scanned: &mut Option<Instant>) -> Result<()> {
        let free = self.free();
        if free == 0
            || self.settings.borrow().queue_paused
            || !self.leading.load(std::sync::atomic::Ordering::Acquire)
        {
            return Ok(());
        }
        let enough = if scanned.is_none_or(|at| at.elapsed() >= FULL_SCAN) {
            *scanned = Some(Instant::now());
            usize::MAX
        } else {
            free * JOBS_PER_WORKER
        };
        let mut candidates = self.candidates(enough).await?;
        let count: usize = candidates.iter().map(|c| c.ready.len()).sum();
        crate::METRICS.gauge("items.ready", count as i64);
        if count == 0 {
            crate::METRICS.inc(&["dispatch", "free_worker_without_ready_item"]);
        }
        // One worker per job first, then fill up in priority order.
        let several = candidates.len() > 1;
        for candidate in &mut candidates {
            let active = lock(&self.running)
                .items
                .values()
                .any(|f| f.job == candidate.job.id);
            if self.free() > 0 && !(several && active) {
                self.start_next(candidate);
            }
        }
        for candidate in &mut candidates {
            while self.free() > 0 && self.start_next(candidate) {}
        }
        Ok(())
    }

    fn start_next(self: &Arc<Self>, candidate: &mut Candidate) -> bool {
        let (family, fallback) = (&candidate.family, candidate.fallback);
        // A staged result only moves into the library and asks no provider.
        let next = candidate.ready.iter().position(|entry| {
            entry.staged || self.pauses.admit(family, &entry.id, fallback, Utc::now())
        });
        let Some(entry) = next.and_then(|i| candidate.ready.remove(i)) else {
            return false;
        };
        self.start_worker(&candidate.job.id, entry.id, family.clone());
        true
    }

    async fn candidates(&self, enough: usize) -> Result<Vec<Candidate>> {
        let health = self.health().await;
        let local = self.local_time(Utc::now()).await;
        let window = self
            .settings
            .borrow()
            .window_open(local.hour() * 60 + local.minute());
        let mut held_items = 0;
        let mut found = Vec::new();
        let mut waits = HashMap::new();
        let mut held = |provider: &str, origin: Origin| {
            *waits
                .entry((provider.to_owned(), origin))
                .or_insert_with(|| self.executor.provider_wait(provider, origin).is_some())
        };
        let default = self.default_media();
        let jobs = store::queue(&self.db).await?;
        for batch in jobs.chunks(BATCH) {
            let ids = batch.iter().map(|job| job.id.clone()).collect();
            let mut entries = store::entries(&self.db, ids).await?;
            for job in batch {
                if found.len() >= enough || self.stopping.is_cancelled() {
                    return Ok(found);
                }
                // Without items the job still waits for its catalogue lookup.
                let Some(items) = entries.remove(&job.id) else {
                    continue;
                };
                if items.iter().all(|i| i.status.terminal()) {
                    self.finalize(&job.id).await?;
                    continue;
                }
                let job = self.follow_items(job, &items).await?;
                let family = self.family(&job);
                let provider = match job.media_provider.trim() {
                    "" => default.as_str(),
                    name => name,
                };
                let origin = job.origin();
                let (blocked, fallback) = match self.pauses.phase(&family, Utc::now()) {
                    Phase::Open => (false, false),
                    Phase::Paused => {
                        let fallback = origin == Origin::Manual && !held(provider, origin);
                        (!fallback, fallback)
                    }
                    Phase::Probing => (true, false),
                    // A probe that could only wait would learn nothing.
                    Phase::ProbeReady => (held(provider, origin), false),
                };
                let running = |id: &str| lock(&self.running).items.contains_key(id);
                let ready: VecDeque<_> = items
                    .into_iter()
                    .filter(|item| match item.status {
                        _ if blocked && !item.staged => {
                            held_items += 1;
                            false
                        }
                        ItemStatus::Pending => window,
                        _ if !item.due => false,
                        ItemStatus::RetryWait => window && !held(provider, origin),
                        ItemStatus::WaitingStorage if item.staged => health.library,
                        ItemStatus::WaitingStorage => {
                            window && (health.library || health.offline_staging)
                        }
                        ItemStatus::WaitingSpace => window && health.staging_space,
                        _ => false,
                    })
                    .filter(|item| !running(&item.id))
                    .collect();
                if !ready.is_empty() {
                    found.push(Candidate {
                        job,
                        ready,
                        family,
                        fallback,
                    });
                }
            }
        }
        crate::METRICS.gauge("items.held_for_provider", held_items);
        Ok(found)
    }

    /// Store the aggregate state of a job when its items moved on.
    async fn follow_items(&self, job: &Job, items: &[Entry]) -> Result<Job> {
        let (next, code, message) = state::derive(
            items
                .iter()
                .map(|i| (i.status, i.error_code.as_str(), i.error_message.as_str())),
        );
        let stale = next != job.status || (next == Status::RetryWait && code != job.error_code);
        if stale
            && job.status.can_become(next)
            && let Some(job) = store::set_status(&self.db, &job.id, next, (code, message)).await?
        {
            self.publish(
                "job.status",
                &job,
                json!({"error_code":code,"error_message":message}),
            );
            return Ok(job);
        }
        Ok(job.clone())
    }

    async fn finalize(&self, id: &str) -> Result<()> {
        let Some((job, message)) = store::finalize(&self.db, id).await? else {
            return Ok(());
        };
        self.end_job(id);
        self.publish_end(&job, &message);
        Ok(())
    }

    pub(super) fn publish_end(&self, job: &Job, message: &str) {
        let (name, extra) = match job.status {
            Status::Completed => (
                "job.completed",
                json!({"current":job.completed+job.failed+job.skipped,"total":job.total,"summary":job.summary()}),
            ),
            Status::Cancelled => ("job.cancelled", json!({"summary":job.summary()})),
            _ => (
                "job.failed",
                json!({"error_code":job.error_code,"error_message":message}),
            ),
        };
        self.publish(name, job, extra);
    }
}
