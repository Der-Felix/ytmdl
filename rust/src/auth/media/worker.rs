//! Keep session paths, permits and outcome accounting inside the media service.
use super::{
    Auth, Result, SERVICE,
    pool::{Availability, Lease, Pool},
    service,
};
use crate::{
    dispatch::{Cooldowns, Dispatcher, NoUsableFormat},
    transport::{Failure, Family, Gate, Pause, Permit, Work},
};
use std::{path::Path, sync::Arc, time::Duration};
use ytmdl_server::apperr::AppError;

pub(crate) async fn close_sessions() -> Result<()> {
    if let Some(service) = SERVICE.get() {
        service.pool.close(Duration::from_secs(10)).await?;
    }
    Ok(())
}
pub(in crate::auth) struct Sessions {
    pool: Option<Arc<Pool>>,
    cooldowns: Arc<Cooldowns>,
}
impl Sessions {
    pub async fn new(auth: &Auth, cooldowns: Arc<Cooldowns>) -> Result<Self> {
        let pool = if std::env::var("YTMDL_RUST_MEDIA").as_deref() == Ok("1") {
            Some(service(auth).await?.pool.clone())
        } else {
            None
        };
        Ok(Self { pool, cooldowns })
    }
    pub fn watch(&self, worker: &Arc<Dispatcher>, mut stop: tokio::sync::watch::Receiver<bool>) {
        let Some(pool) = &self.pool else { return };
        let mut recovery = pool.recovered.subscribe();
        let weak = Arc::downgrade(worker);
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _=stop.changed()=>break,
                    result=recovery.changed()=>{
                        if result.is_err(){break}
                        let Some(worker)=weak.upgrade() else{break};
                        let _=worker.wake_session_waiters().await;
                    }
                }
            }
        });
    }
    pub fn capacity(&self) -> Option<usize> {
        self.pool.as_ref()?.worker_capacity()
    }
    pub fn usable(&self) -> bool {
        self.pool.as_ref().is_some_and(|p| {
            matches!(
                p.availability(),
                Availability::Eligible | Availability::Busy
            )
        })
    }
    pub async fn enter(&self) -> Result<Access<'_>> {
        let mut access = Access {
            lease: None,
            cooldowns: &self.cooldowns,
            pause: None,
        };
        if let Some(pool) = &self.pool
            && pool.has_sessions()
        {
            match pool.availability() {
                Availability::Cooling(d) => access.pause = Some(Pause::Until(d)),
                Availability::Unusable => access.pause = Some(Pause::NoSession),
                _ => access.lease = Some(pool.acquire().await?),
            }
        }
        Ok(access)
    }
}
pub(in crate::auth) struct Access<'a> {
    lease: Option<Lease>,
    cooldowns: &'a Cooldowns,
    pause: Option<Pause>,
}
impl Access<'_> {
    pub fn cookie(&self) -> Option<&Path> {
        self.lease.as_ref().map(Lease::cookie)
    }
    pub fn failure(&mut self, failure: Failure) -> AppError {
        if failure.code == ytmdl_server::apperr::Code::ProviderRateLimited
            && let Some(family) = failure.family
        {
            self.cooldowns.trigger(
                family.name(),
                failure.retry_after.unwrap_or(Duration::from_secs(60)),
            );
        }
        let charge = failure.charges_session();
        let no_format = failure.no_usable_format;
        let mut err = AppError::from(failure);
        if no_format {
            err = err.with_cause(NoUsableFormat)
        }
        if charge && let Some(lease) = self.lease.take() {
            lease.release(Err(&err))
        }
        err
    }
    pub fn success(self, family: Family) {
        if family == Family::YouTube
            && let Some(lease) = self.lease
        {
            lease.release(Ok(()))
        }
    }
}
impl Gate for Access<'_> {
    fn paused(&self, family: Family) -> Option<Pause> {
        self.cooldowns
            .remaining(family.name())
            .map(Pause::Until)
            .or(if family == Family::YouTube {
                self.pause
            } else {
                None
            })
    }
    fn enter(&self, family: Family) -> Work<'_, Result<Permit>> {
        Box::pin(async move {
            if family == Family::YouTube
                && let Some(lease) = &self.lease
            {
                let start = std::time::Instant::now();
                let permit = lease.execution().await?;
                crate::METRICS.add_duration(&["session", "wait", "ms"], start.elapsed());
                crate::METRICS.inc(&["ytdlp", family.name(), "requests"]);
                return Ok(Box::new(permit) as Permit);
            }
            crate::METRICS.inc(&["ytdlp", family.name(), "requests"]);
            Ok(Box::new(()) as Permit)
        })
    }
}
