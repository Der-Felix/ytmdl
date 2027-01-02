//! Follows changes other parts of the server commit. Notifications carry only
//! an ID and what changed. The state itself is always read from the tables.
use super::{Dispatcher, Result, Status, lock, store};
use serde::Deserialize;
use serde_json::json;
use sqlx::{
    PgPool,
    postgres::{PgListener, PgNotification, PgPoolOptions},
};
use std::{
    sync::{Arc, atomic::Ordering},
    time::Duration,
};
use tokio::time::{sleep, timeout};
use ytmdl_server::apperr::{AppError, Code};

#[derive(Default, Deserialize)]
#[serde(default)]
struct Change {
    created: bool,
    wake: bool,
    id: String,
    priority: bool,
    pause: bool,
    retry: bool,
    item: String,
    cancel: bool,
}

/// One database session that listens and holds the queue locks. Both end with it.
pub(super) struct Connection {
    /// Holds just this session, so closing it releases the locks.
    pool: PgPool,
    listener: PgListener,
}
impl Connection {
    pub async fn open(db: &PgPool) -> Result<Self> {
        let pool = PgPoolOptions::new()
            .max_connections(1)
            .idle_timeout(None)
            .max_lifetime(None)
            .acquire_timeout(Duration::from_secs(5))
            .connect_with((*db.connect_options()).clone())
            .await?;
        let listener = PgListener::connect_with(&pool).await?;
        let mut this = Self { pool, listener };
        match this.lead().await {
            Ok(()) => Ok(this),
            Err(err) => {
                this.close().await;
                Err(err)
            }
        }
    }
    async fn lead(&mut self) -> Result<()> {
        // A lost session must end here instead of silently reconnecting unlocked.
        self.listener.eager_reconnect(false);
        self.listener
            .listen_all(["ytmdl_job_controls", "ytmdl_settings_changed"])
            .await?;
        // Two dispatchers would reset and run each other's items. The Go queue
        // is only visible through the lock it takes with YTMDL_RUST_JOB_CONTROLS.
        let free: bool = sqlx::query_scalar(
            "SELECT pg_try_advisory_lock(192701,6) AND NOT EXISTS(SELECT 1 FROM pg_locks
            WHERE locktype='advisory' AND classid=192701 AND objid=1 AND objsubid=2 AND granted
            AND database=(SELECT oid FROM pg_database WHERE datname=current_database()))",
        )
        .fetch_one(&mut self.listener)
        .await?;
        if !free {
            return Err(AppError::new(
                Code::Conflict,
                "Another process already runs the download queue.",
            ));
        }
        Ok(())
    }
    /// API handlers admit queue changes only while this lock is held.
    pub async fn announce(&mut self) -> Result<()> {
        sqlx::query("SELECT pg_advisory_lock_shared(192701,1)")
            .execute(&mut self.listener)
            .await?;
        Ok(())
    }
    pub async fn close(self) {
        drop(self.listener);
        let _ = timeout(Duration::from_secs(5), self.pool.close()).await;
    }
}

impl Dispatcher {
    pub(super) async fn listen(self: Arc<Self>, mut connection: Connection) {
        loop {
            let lost = tokio::select! {
                biased;
                _ = self.release.cancelled() => false,
                _ = self.follow(&mut connection.listener) => true,
            };
            connection.close().await;
            if !lost {
                return;
            }
            self.leading.store(false, Ordering::Release);
            eprintln!("Job control connection lost. Reconnecting.");
            connection = loop {
                tokio::select! {
                    biased;
                    _ = self.release.cancelled() => return,
                    _ = sleep(Duration::from_secs(1)) => {}
                }
                if let Ok(next) = self.reconnect().await {
                    break next;
                }
            };
        }
    }

    async fn reconnect(&self) -> Result<Connection> {
        let mut connection = Connection::open(&self.db).await?;
        match self.catch_up(&mut connection).await {
            Ok(()) => Ok(connection),
            Err(err) => {
                connection.close().await;
                Err(err)
            }
        }
    }
    /// Make up for notifications that were lost with the previous session.
    async fn catch_up(&self, connection: &mut Connection) -> Result<()> {
        self.reload(false).await?;
        let known = lock(&self.running).jobs.keys().cloned().collect();
        for id in store::cancelled_jobs(&self.db, known).await? {
            self.end_job(&id);
        }
        for id in store::unresolved(&self.db).await? {
            self.queue_resolve(id);
        }
        connection.announce().await?;
        self.leading.store(true, Ordering::Release);
        self.wake.notify_one();
        Ok(())
    }

    /// Returns when the session is lost or a change could not be read.
    async fn follow(&self, listener: &mut PgListener) {
        while let Ok(Some(message)) = listener.try_recv().await {
            if self.apply(&message).await.is_err() {
                return;
            }
        }
    }

    async fn apply(&self, message: &PgNotification) -> Result<()> {
        if message.channel() == "ytmdl_settings_changed" {
            return self.reload(false).await;
        }
        let Ok(change) = serde_json::from_str::<Change>(message.payload()) else {
            return Ok(());
        };
        if change.wake {
            self.wake.notify_one();
            return Ok(());
        }
        let Some(job) = store::job(&self.db, &change.id).await? else {
            return Ok(());
        };
        if change.created && job.status == Status::Queued && !job.paused {
            self.publish("job.created", &job, json!({}));
            self.queue_resolve(job.id);
            return Ok(());
        }
        if change.priority {
            let priority = json!({"priority":job.priority_name()});
            self.publish("job.priority_changed", &job, priority);
        }
        if change.cancel && job.status == Status::Cancelled {
            self.end_job(&job.id);
            // Running items remove their own staging once they have stopped.
            let mut items = store::cancelled_items(&self.db, &job.id).await?;
            {
                let running = lock(&self.running);
                items.retain(|id| !running.items.contains_key(id));
            }
            self.executor.discard(items).await;
            self.publish("job.cancelled", &job, json!({"summary":job.summary()}));
        }
        if change.retry {
            if change.item.is_empty() {
                self.publish("job.retried", &job, json!({}));
            } else if let Some(item) = store::item(&self.db, &change.item).await?
                && item.job_id == job.id
            {
                self.publish_item(&job, &item, item.status, 0.0, None);
            }
        }
        if change.pause {
            let name = if job.paused {
                "job.paused"
            } else {
                "job.resumed"
            };
            self.publish(name, &job, json!({"paused":job.paused}));
            // A job paused before its tracks were known is skipped by recovery.
            if !job.paused && !job.status.terminal() && job.total == 0 {
                self.queue_resolve(job.id);
            }
        }
        self.wake.notify_one();
        Ok(())
    }
}
