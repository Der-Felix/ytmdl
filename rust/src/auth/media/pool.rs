//! Runtime pool: leasing, pacing, health transitions and family-wide pauses.
use super::{
    limiter::Limiter,
    session::{self, FAMILY, Health, LEGACY, Session, Status, Time},
    storage::Storage,
};
use crate::auth::{Result, internal};
use chrono::{SubsecRound, TimeDelta, Utc};
use sqlx::PgPool;
use std::{
    collections::{BTreeMap, HashSet, VecDeque},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::Duration,
};
use tokio::sync::{Notify, OwnedSemaphorePermit, Semaphore, watch};
use ytmdl_server::apperr::{AppError, Code, Scope};

/// `Ok` is a verified media acquisition, `Err` a failure this session may have caused.
pub(super) type Outcome<'a> = std::result::Result<(), &'a AppError>;

const RETRY: Duration = Duration::from_secs(15 * 60);
const MIN_RETRY: Duration = Duration::from_secs(5);
const WRITE_LIMIT: Duration = Duration::from_secs(5);
const STEPS: [i64; 3] = [120, 240, 360];
const PAUSED: &str =
    "YouTube acquisition is temporarily paused after a provider protection response.";

pub(super) struct Config {
    pub leases: usize,
    pub session_rate: f64,
    pub session_burst: u32,
    pub family_rate: f64,
    pub family_burst: u32,
    pub allow_unknown: bool,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            leases: 1,
            session_rate: 0.5,
            session_burst: 1,
            family_rate: 2.0,
            family_burst: 4,
            allow_unknown: true,
        }
    }
}

/// Identifies one runtime session. A session recreated under the same id gets a
/// new gate, so a stale lease can never change it.
struct Gate {
    slot: Arc<Semaphore>,
    limiter: Limiter,
}
struct Entry {
    session: Session,
    gate: Arc<Gate>,
    leases: usize,
    refs: usize,
    persisted: Option<Time>,
}
#[derive(Default)]
struct State {
    entries: Vec<Entry>,
    paused_until: Option<Time>,
    strikes: usize,
    limited_at: Option<Time>,
}
impl State {
    fn find(&mut self, id: &str) -> Option<&mut Entry> {
        self.entries.iter_mut().find(|e| e.session.id == id)
    }
    fn by_gate(&mut self, gate: &Arc<Gate>) -> Option<&mut Entry> {
        self.entries.iter_mut().find(|e| Arc::ptr_eq(&e.gate, gate))
    }
    fn pause(&self, now: Time) -> Option<Duration> {
        left(self.paused_until?, now)
    }
    fn configured(&self) -> bool {
        self.entries.iter().any(|e| usable(&e.session))
    }
    /// The earliest end of a session cooldown.
    fn retry(&self, now: Time) -> Option<Duration> {
        self.entries
            .iter()
            .filter(|e| usable(&e.session))
            .filter_map(|e| left(e.session.health.cooldown?, now))
            .min()
    }
    fn hold_family(&mut self, code: Code, now: Time) {
        let length = if code == Code::ProviderRateLimited {
            if self
                .limited_at
                .is_some_and(|at| now - at > TimeDelta::minutes(30))
            {
                self.strikes = 0;
            }
            // A response to a request already in flight when the pause began
            // proves nothing new and does not escalate.
            if self.pause(now).is_none() || self.strikes == 0 {
                self.strikes += 1;
            }
            self.limited_at = Some(now);
            let step = STEPS[self.strikes.min(STEPS.len()) - 1];
            // Up to ten percent either way, so waiting work does not resume in lock step.
            let spread = f64::from(getrandom::u32().unwrap_or(u32::MAX / 2)) / f64::from(u32::MAX);
            TimeDelta::milliseconds((step as f64 * 1000.0 * (0.9 + 0.2 * spread)) as i64)
        } else {
            TimeDelta::minutes(1)
        };
        self.paused_until = self.paused_until.max(Some(now + length));
    }
}

fn left(until: Time, now: Time) -> Option<Duration> {
    (until - now).to_std().ok().filter(|d| !d.is_zero())
}
fn usable(session: &Session) -> bool {
    session.enabled && !session.cookie_ref.trim().is_empty()
}
fn wait(message: &'static str, delay: Duration) -> AppError {
    AppError::new(Code::SessionUnavailable, message).with_retry_after(delay.max(MIN_RETRY))
}
fn busy() -> AppError {
    AppError::new(
        Code::SessionInUse,
        "Media session is currently in use by an active download operation.",
    )
}
fn in_use(entry: &Entry) -> bool {
    entry.leases > 0 || entry.refs > 0 || entry.gate.slot.available_permits() == 0
}

#[derive(Default)]
struct Writes {
    queue: VecDeque<(u64, String, Health)>,
    last: u64,
    running: bool,
    sealed: bool,
    flying: Option<String>,
    forgotten: bool,
    /// Sessions whose newest snapshot never reached the database.
    failed: BTreeMap<String, AppError>,
}

#[derive(Debug, PartialEq)]
pub(super) enum Availability {
    Eligible,
    Busy,
    Cooling(Duration),
    Unusable,
}

pub(super) struct Pool {
    config: Config,
    storage: Arc<Storage>,
    db: Option<PgPool>,
    limiter: Limiter,
    state: Mutex<State>,
    writes: Mutex<Writes>,
    written: watch::Sender<u64>,
    /// FIFO queue of callers that accept any session.
    waiters: Notify,
    /// Callers that exclude sessions. They must not consume a wakeup of the queue.
    capacity: Notify,
    /// Counts confirmed recoveries. The worker subscribes to wake waiting jobs.
    pub recovered: watch::Sender<u64>,
    #[cfg(test)]
    skew: std::sync::atomic::AtomicI64,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Pool {
    pub(super) fn new(mut config: Config, storage: Arc<Storage>, db: Option<PgPool>) -> Arc<Self> {
        let base = Config::default();
        config.leases = config.leases.max(1);
        for (rate, default) in [
            (&mut config.session_rate, base.session_rate),
            (&mut config.family_rate, base.family_rate),
        ] {
            if !rate.is_finite() || *rate <= 0.0 {
                *rate = default;
            }
        }
        Arc::new(Self {
            limiter: Limiter::new(config.family_rate, config.family_burst),
            config,
            storage,
            db,
            state: Default::default(),
            writes: Default::default(),
            written: watch::Sender::new(0),
            waiters: Notify::new(),
            capacity: Notify::new(),
            recovered: watch::Sender::new(0),
            #[cfg(test)]
            skew: Default::default(),
        })
    }

    // PostgreSQL keeps microseconds. Memory and row must compare equal.
    pub(super) fn now(&self) -> Time {
        let now = Utc::now();
        #[cfg(test)]
        let now = now + TimeDelta::seconds(self.skew.load(std::sync::atomic::Ordering::Relaxed));
        now.trunc_subsecs(6)
    }

    /// How many leases this session may hold now. Anything unproven gets one.
    fn limit(&self, session: &Session, now: Time) -> usize {
        if !usable(session) {
            return 0;
        }
        match session.health.status {
            Status::Healthy => self.config.leases,
            Status::Unknown => self.config.allow_unknown.into(),
            Status::AuthFailed => 0,
            Status::Cooldown | Status::RateLimited | Status::BotChallenge => {
                session.health.cooldown.is_some_and(|t| t <= now).into()
            }
        }
    }
    /// Least loaded, then least recently used, then by id.
    fn best<'a>(
        &self,
        state: &'a mut State,
        now: Time,
        excluded: Option<&HashSet<String>>,
    ) -> Option<&'a mut Entry> {
        state
            .entries
            .iter_mut()
            .filter(|e| !excluded.is_some_and(|ids| ids.contains(&e.session.id)))
            .filter(|e| e.leases < self.limit(&e.session, now))
            .min_by(|a, b| {
                let key = |e: &Entry| {
                    (
                        e.leases,
                        e.session.health.last_used,
                        e.session.id.to_owned(),
                    )
                };
                key(a).cmp(&key(b))
            })
    }
    /// Call after every change that can free or remove capacity.
    fn wake(&self, state: &mut State) {
        if self.best(state, self.now(), None).is_some() {
            self.waiters.notify_one();
        } else if state.entries.iter().all(|e| e.leases == 0) {
            // No release will follow. Everyone must learn that nothing is available.
            self.waiters.notify_waiters();
        }
        self.capacity.notify_waiters();
    }

    /// Adds a session or takes over its metadata. Live health is newer than the
    /// row and stays, unless `replaced` credentials make it meaningless.
    pub(super) fn sync(&self, session: &Session, replaced: bool) {
        if session.family != FAMILY {
            return;
        }
        let mut state = lock(&self.state);
        if let Some(entry) = state.find(&session.id) {
            let mut health = std::mem::take(&mut entry.session.health);
            if replaced {
                health.status = Status::Unknown;
                health.failures = 0;
                health.cooldown = None;
            }
            entry.session = Session {
                health,
                ..session.clone()
            };
        } else {
            state.entries.push(Entry {
                session: session.clone(),
                gate: Arc::new(Gate {
                    slot: Arc::new(Semaphore::new(1)),
                    limiter: Limiter::new(self.config.session_rate, self.config.session_burst),
                }),
                leases: 0,
                refs: 0,
                persisted: None,
            });
        }
        self.wake(&mut state);
    }
    pub(super) fn remove(&self, id: &str) {
        let mut state = lock(&self.state);
        // The row is gone. A snapshot that can never be stored must not be reported forever.
        let mut writes = lock(&self.writes);
        writes.queue.retain(|(_, key, _)| key != id);
        writes.forgotten |= writes.flying.as_deref() == Some(id);
        writes.failed.remove(id);
        drop(writes);
        state.entries.retain(|e| e.session.id != id);
        self.wake(&mut state);
    }

    pub(super) fn health(&self, id: &str) -> Option<Health> {
        lock(&self.state).find(id).map(|e| e.session.health.clone())
    }
    pub(super) fn in_use(&self, id: &str) -> bool {
        lock(&self.state).find(id).is_some_and(|e| in_use(e))
    }
    /// Keeps processes off the cookie file while an administrator changes it.
    pub(super) fn claim(&self, id: &str) -> Result<Option<Execution>> {
        let mut state = lock(&self.state);
        let Some(entry) = state.find(id) else {
            return Ok(None);
        };
        if in_use(entry) {
            return Err(busy());
        }
        let permit = entry.gate.slot.clone().try_acquire_owned();
        Ok(Some(Execution(permit.map_err(|_| busy())?)))
    }

    /// Waits for an eligible session.
    pub(super) async fn acquire(self: &Arc<Self>) -> Result<Lease> {
        self.lease(None).await?.ok_or_else(internal)
    }
    /// Waits for a session not tried yet. None when no such session can qualify.
    #[cfg(test)]
    pub(super) async fn acquire_excluding(
        self: &Arc<Self>,
        excluded: &HashSet<String>,
    ) -> Result<Option<Lease>> {
        self.lease(Some(excluded)).await
    }
    async fn lease(self: &Arc<Self>, excluded: Option<&HashSet<String>>) -> Result<Option<Lease>> {
        let source = if excluded.is_some() {
            &self.capacity
        } else {
            &self.waiters
        };
        loop {
            let changed = source.notified();
            tokio::pin!(changed);
            let lease = {
                let mut state = lock(&self.state);
                let now = self.now();
                let allowed = |e: &&Entry| !excluded.is_some_and(|ids| ids.contains(&e.session.id));
                let mut candidates = state.entries.iter().filter(allowed);
                if !candidates.any(|e| usable(&e.session)) {
                    if excluded.is_some() {
                        return Ok(None);
                    }
                    self.waiters.notify_waiters();
                    return Err(AppError::new(
                        Code::SessionNotFound,
                        "no eligible media sessions available in pool",
                    ));
                }
                if let Some(rest) = state.pause(now) {
                    self.waiters.notify_waiters();
                    return Err(wait(PAUSED, rest));
                }
                let found = self.best(&mut state, now, excluded).map(|entry| {
                    entry.leases += 1;
                    entry.session.health.last_used = Some(now);
                    let lease = Lease {
                        pool: self.clone(),
                        gate: entry.gate.clone(),
                        #[cfg(test)]
                        id: entry.session.id.clone(),
                        cookie: PathBuf::new(),
                        open: true,
                    };
                    (lease, entry.session.cookie_ref.clone())
                });
                if found.is_some() {
                    if self.best(&mut state, now, None).is_some() {
                        self.waiters.notify_one();
                    }
                } else if state.entries.iter().filter(allowed).all(|e| e.leases == 0) {
                    if excluded.is_some() {
                        return Ok(None);
                    }
                    self.waiters.notify_waiters();
                    return Err(wait(
                        "Configured YouTube sessions are temporarily unavailable; the item will wait for session eligibility.",
                        state.retry(now).unwrap_or(RETRY),
                    ));
                } else {
                    // Registered under the lock, so no release can slip past.
                    changed.as_mut().enable();
                }
                found
            };
            if let Some((mut lease, reference)) = lease {
                lease.cookie = self.storage.resolve(&reference)?;
                return Ok(Some(lease));
            }
            changed.await;
        }
    }

    fn end(self: &Arc<Self>, gate: &Arc<Gate>, outcome: Option<Outcome<'_>>) {
        let mut state = lock(&self.state);
        if let Some(entry) = state.by_gate(gate) {
            entry.leases = entry.leases.saturating_sub(1);
        }
        if let Some(outcome) = outcome {
            self.settle(&mut state, gate, outcome);
        }
        self.wake(&mut state);
    }
    /// Records an outcome that arrived without a lease, such as a finished
    /// download. Pass the returned ticket to `stored` to wait for the write.
    pub(super) fn record(self: &Arc<Self>, id: &str, outcome: Outcome<'_>) -> u64 {
        let mut state = lock(&self.state);
        let Some(gate) = state.find(id).map(|e| e.gate.clone()) else {
            return 0;
        };
        let ticket = self.settle(&mut state, &gate, outcome);
        self.wake(&mut state);
        ticket
    }
    fn settle(self: &Arc<Self>, state: &mut State, gate: &Arc<Gate>, outcome: Outcome<'_>) -> u64 {
        let now = self.now();
        let mut recovered = false;
        match outcome {
            // No request was made for this session, so there is nothing to attribute.
            Err(e) if e.code.is_session_wait() => return 0,
            Ok(()) => {
                state.strikes = 0;
                state.limited_at = None;
                recovered = state.paused_until.take().is_some();
            }
            Err(e) if e.code.scope() == Scope::Provider => state.hold_family(e.code, now),
            Err(_) => {}
        }
        let mut ticket = 0;
        if let Some(entry) = state.by_gate(gate) {
            let health = &mut entry.session.health;
            health.last_used = Some(now);
            let changed = match outcome {
                Ok(()) => {
                    let clean = Health {
                        status: Status::Healthy,
                        last_used: Some(now),
                        last_success: Some(now),
                        ..Default::default()
                    };
                    recovered |= health.status != Status::Healthy;
                    health.last_success = Some(now);
                    // A success that changes nothing else is written once a minute.
                    let due = entry
                        .persisted
                        .is_none_or(|at| now - at >= TimeDelta::minutes(1));
                    let changed = *health != clean || due;
                    *health = clean;
                    changed
                }
                Err(e) if e.code.scope() == Scope::Session => {
                    fail(health, e, now);
                    true
                }
                Err(_) => false,
            };
            entry.session.updated_at = now;
            if changed && entry.session.id != LEGACY {
                entry.persisted = Some(now);
                ticket = self.enqueue(&entry.session.id, health.clone());
            }
        }
        if recovered {
            self.recovered.send_modify(|n| *n += 1);
        }
        ticket
    }

    fn enqueue(self: &Arc<Self>, id: &str, health: Health) -> u64 {
        let Some(db) = self.db.clone() else { return 0 };
        let mut writes = lock(&self.writes);
        if writes.sealed {
            return 0;
        }
        writes.last += 1;
        let ticket = writes.last;
        writes.queue.push_back((ticket, id.to_owned(), health));
        if !std::mem::replace(&mut writes.running, true) {
            tokio::spawn(self.clone().drain(db));
        }
        ticket
    }
    /// The only writer, so an old snapshot can never overwrite a newer one.
    async fn drain(self: Arc<Self>, db: PgPool) {
        loop {
            let (ticket, id, health) = {
                let mut writes = lock(&self.writes);
                let Some(job) = writes.queue.pop_front() else {
                    writes.running = false;
                    self.written.send_replace(writes.last);
                    return;
                };
                writes.flying = Some(job.1.clone());
                writes.forgotten = false;
                job
            };
            let saved =
                tokio::time::timeout(WRITE_LIMIT, session::save_health(&db, &id, &health)).await;
            let mut writes = lock(&self.writes);
            writes.flying = None;
            match saved.unwrap_or_else(|_| Err(internal())) {
                _ if writes.forgotten => {}
                Ok(()) => {
                    writes.failed.remove(&id);
                }
                Err(e) => {
                    writes.failed.insert(id, e);
                }
            }
            self.written.send_replace(ticket);
        }
    }
    pub(super) async fn stored(&self, ticket: u64) {
        let _ = self
            .written
            .subscribe()
            .wait_for(|done| *done >= ticket)
            .await;
    }
    /// Waits for every queued snapshot and reports those that were never stored.
    pub(super) async fn flush(&self) -> Result<()> {
        let last = lock(&self.writes).last;
        self.stored(last).await;
        if lock(&self.writes).failed.is_empty() {
            return Ok(());
        }
        Err(AppError::new(
            Code::Internal,
            "Media session health could not be stored.",
        ))
    }
    /// Final flush for shutdown. Later outcomes only change memory.
    pub(super) async fn close(&self, limit: Duration) -> Result<()> {
        lock(&self.writes).sealed = true;
        tokio::time::timeout(limit, self.flush())
            .await
            .unwrap_or_else(|_| Err(internal()))
    }

    async fn start(&self, gate: &Gate, leased: bool) -> Result<Execution> {
        let paused = || match lock(&self.state).pause(self.now()) {
            Some(rest) if leased => Err(wait(PAUSED, rest)),
            _ => Ok(()),
        };
        paused()?;
        let slot = gate.slot.clone().acquire_owned().await;
        let slot = Execution(slot.map_err(|_| internal())?);
        let family = self.limiter.wait().await;
        let own = gate.limiter.wait().await;
        // The pause can begin while this caller waits behind another request.
        paused()?;
        family.spend();
        own.spend();
        Ok(slot)
    }
    /// Admits one yt-dlp process for downloads and probes. None for unknown sessions.
    pub(super) async fn execution(&self, id: &str) -> Result<Option<Execution>> {
        let gate = lock(&self.state).find(id).map(|e| e.gate.clone());
        match gate {
            Some(gate) => self.start(&gate, false).await.map(Some),
            None => Ok(None),
        }
    }
    /// Marks a session busy from source resolution until its download ends.
    #[cfg(test)]
    pub(super) fn retain(self: &Arc<Self>, id: &str) -> Option<Retained> {
        let mut state = lock(&self.state);
        let entry = state.find(id)?;
        entry.refs += 1;
        Some(Retained(self.clone(), entry.gate.clone()))
    }
    #[cfg(test)]
    pub(super) fn cookie(&self, id: &str) -> Option<PathBuf> {
        let reference = lock(&self.state).find(id)?.session.cookie_ref.clone();
        self.storage.resolve(&reference).ok()
    }

    pub(super) fn cooling(&self) -> bool {
        lock(&self.state).pause(self.now()).is_some()
    }
    pub(super) fn has_sessions(&self) -> bool {
        !lock(&self.state).entries.is_empty()
    }
    pub(super) fn availability(&self) -> Availability {
        let mut state = lock(&self.state);
        let now = self.now();
        if let Some(rest) = state.pause(now) {
            Availability::Cooling(rest.max(MIN_RETRY))
        } else if !state.configured() {
            Availability::Unusable
        } else if self.best(&mut state, now, None).is_some() {
            Availability::Eligible
        } else if state.entries.iter().any(|e| e.leases > 0) {
            Availability::Busy
        } else if let Some(rest) = state.retry(now) {
            Availability::Cooling(rest.max(MIN_RETRY))
        } else {
            Availability::Unusable
        }
    }
    /// Downloads the sessions can serve at once. None when none is configured.
    pub(super) fn worker_capacity(&self) -> Option<usize> {
        let state = lock(&self.state);
        let now = self.now();
        state.configured().then(|| match state.pause(now) {
            Some(_) => 0,
            None => state
                .entries
                .iter()
                .map(|e| self.limit(&e.session, now))
                .sum(),
        })
    }
}

fn fail(health: &mut Health, error: &AppError, now: Time) {
    let repeated = health.status == Status::BotChallenge;
    health.failures += 1;
    health.last_failure = Some(now);
    let mut text = error.message.trim();
    text = &text[..text.floor_char_boundary(200)];
    health.reason = format!("[{}] {text}", error.code.as_str());
    match error.code {
        Code::SessionRateLimited => {
            let minutes = match health.failures {
                ..=1 => 1,
                2 => 2,
                3 => 5,
                4 => 15,
                5 => 30,
                _ => 60,
            };
            health.status = Status::RateLimited;
            health.cooldown = Some(now + TimeDelta::minutes(minutes));
        }
        Code::SessionBotChallenge => {
            health.status = Status::BotChallenge;
            health.cooldown = Some(now + TimeDelta::hours(if repeated { 72 } else { 24 }));
        }
        Code::SessionAuthFailed => {
            health.status = Status::AuthFailed;
            health.cooldown = None;
        }
        _ => {}
    }
}

/// The exclusive right to run one process on a session's writable cookie file.
pub(super) struct Execution(#[expect(dead_code, reason = "held until drop")] OwnedSemaphorePermit);

#[cfg(test)]
pub(super) struct Retained(Arc<Pool>, Arc<Gate>);
#[cfg(test)]
impl Drop for Retained {
    fn drop(&mut self) {
        if let Some(entry) = lock(&self.0.state).by_gate(&self.1) {
            entry.refs = entry.refs.saturating_sub(1);
        }
    }
}

/// Dropping a lease frees it without judging the session.
pub(super) struct Lease {
    pool: Arc<Pool>,
    gate: Arc<Gate>,
    #[cfg(test)]
    id: String,
    cookie: PathBuf,
    open: bool,
}
impl Lease {
    #[cfg(test)]
    pub(super) fn id(&self) -> &str {
        &self.id
    }
    pub(super) fn cookie(&self) -> &Path {
        &self.cookie
    }
    /// Admits one metadata request. Refused with a wait state during a family pause.
    pub(super) async fn execution(&self) -> Result<Execution> {
        self.pool.start(&self.gate, true).await
    }
    /// Only for outcomes this session caused. Drop the lease otherwise.
    pub(super) fn release(mut self, outcome: Outcome<'_>) {
        self.open = false;
        self.pool.end(&self.gate, Some(outcome));
    }
}
impl Drop for Lease {
    fn drop(&mut self) {
        if self.open {
            self.pool.end(&self.gate, None);
        }
    }
}

#[cfg(test)]
mod tests;
