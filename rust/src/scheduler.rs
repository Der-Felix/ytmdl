//! Choose due IDs once per tick. Use the native worker for configured catalogues.
//! Remaining providers go to the paired Go scheduler.
use crate::auth::Auth;
use sqlx::PgPool;
use std::sync::Arc;
use std::{env, time::Duration};
use tokio::{
    sync::oneshot,
    time::{self, Instant, MissedTickBehavior},
};
pub struct Scheduler {
    period: Duration,
    batch: i64,
}
impl Scheduler {
    pub fn load() -> Result<Option<Self>, &'static str> {
        match env::var("YTMDL_RUST_SUBSCRIPTION_SCHEDULER").as_deref() {
            Ok("1") => {}
            Ok("0") | Err(env::VarError::NotPresent) => return Ok(None),
            _ => return Err("invalid subscription scheduler mode"),
        }
        match env::var("MUSICDL_SUBSCRIPTIONS_ENABLED").as_deref() {
            Ok("true" | "1") | Err(env::VarError::NotPresent) => {}
            Ok("false" | "0") => return Ok(None),
            _ => return Err("invalid subscription enable flag"),
        }
        let seconds = env::var("YTMDL_RUST_SUBSCRIPTION_INTERVAL_SECONDS")
            .unwrap_or_else(|_| "900".into())
            .parse::<u64>()
            .ok()
            .filter(|n| (1..=86400).contains(n))
            .ok_or("invalid subscription check interval")?;
        let batch = env::var("MUSICDL_SUBSCRIPTION_BATCH_SIZE")
            .unwrap_or_else(|_| "25".into())
            .parse::<i64>()
            .ok()
            .filter(|n| *n > 0)
            .ok_or("invalid subscription batch size")?
            .min(200);
        Ok(Some(Self {
            period: Duration::from_secs(seconds),
            batch,
        }))
    }
    async fn notify(&self, db: &PgPool, auth: &Auth) -> sqlx::Result<bool> {
        let mut tx = db.begin().await?;
        let ready: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM pg_locks WHERE locktype='advisory'
            AND database=(SELECT oid FROM pg_database WHERE datname=current_database())
            AND classid=192701 AND objid=4 AND objsubid=2 AND mode='ExclusiveLock' AND granted)",
        )
        .fetch_one(&mut *tx)
        .await?;

        // Notifications only become visible at commit. A lost notification
        // leaves next_sync_at untouched, so the next check retries that ID.
        let selected=sqlx::query_as::<_,(String,String)>("SELECT id,provider FROM artist_subscriptions WHERE enabled AND next_sync_at<=now() ORDER BY next_sync_at,id LIMIT $1")
            .bind(self.batch).fetch_all(&mut *tx).await?;
        let (native, other): (Vec<_>, Vec<_>) = selected
            .into_iter()
            .partition(|(_, provider)| auth.syncs_provider(provider));
        if ready && !other.is_empty() {
            let ids: Vec<_> = other.iter().map(|(id, _)| id.clone()).collect();
            sqlx::query("SELECT pg_notify('ytmdl_subscription_due',id) FROM artist_subscriptions WHERE id=ANY($1) AND enabled AND next_sync_at<=now()").bind(ids).execute(&mut *tx).await?;
        }
        tx.commit().await?;
        for (id, _) in native {
            let _ = auth.start_sync(&id, true).await;
        }
        Ok(ready || other.is_empty())
    }
    pub async fn run(self, db: PgPool, auth: Arc<Auth>, mut stop: oneshot::Receiver<()>) {
        let mut ticks = time::interval(self.period);
        ticks.set_missed_tick_behavior(MissedTickBehavior::Skip);
        loop {
            tokio::select! {biased;_=&mut stop=>return,_=ticks.tick()=>{}}
            let sent = tokio::select! {_=&mut stop=>return,result=self.notify(&db,&auth)=>result};
            if !matches!(sent, Ok(true)) {
                eprintln!("Scheduled sync worker unavailable. Retrying.");
                ticks.reset_at(Instant::now() + self.period.min(Duration::from_secs(5)));
            }
        }
    }
}
