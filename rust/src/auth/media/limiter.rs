//! Token bucket. Tokens go negative so concurrent callers queue behind each other.
use std::{
    sync::{Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

pub(super) struct Limiter {
    rate: f64,
    burst: f64,
    state: Mutex<(f64, Instant)>,
}

/// A reserved process start. Dropping it unspent returns the token, so a
/// cancelled wait never leaves later callers in debt.
pub(super) struct Ticket<'a>(Option<&'a Limiter>);
impl Ticket<'_> {
    pub(super) fn spend(mut self) {
        self.0 = None;
    }
}
impl Drop for Ticket<'_> {
    fn drop(&mut self) {
        if let Some(limiter) = self.0 {
            let mut state = limiter.lock();
            state.0 = (state.0 + 1.0).min(limiter.burst);
        }
    }
}

impl Limiter {
    pub(super) fn new(rate: f64, burst: u32) -> Self {
        let burst = f64::from(burst.max(1));
        Self {
            rate,
            burst,
            state: Mutex::new((burst, Instant::now())),
        }
    }
    fn lock(&self) -> MutexGuard<'_, (f64, Instant)> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
    fn reserve(&self, now: Instant) -> Duration {
        let mut state = self.lock();
        let refill = now.saturating_duration_since(state.1).as_secs_f64() * self.rate;
        state.0 = (state.0 + refill).min(self.burst) - 1.0;
        state.1 = now.max(state.1);
        Duration::from_secs_f64((-state.0 / self.rate).max(0.0))
    }
    pub(super) async fn wait(&self) -> Ticket<'_> {
        let delay = self.reserve(Instant::now());
        let ticket = Ticket(Some(self));
        if !delay.is_zero() {
            tokio::time::sleep(delay).await;
        }
        ticket
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn paces_queues_and_refunds() {
        let limiter = Limiter::new(2.0, 2);
        let now = Instant::now() + Duration::from_secs(1);
        let waits: Vec<_> = (0..4)
            .map(|_| limiter.reserve(now).as_millis() as u64)
            .collect();
        assert_eq!(waits, [0, 0, 500, 1000]);
        assert!(limiter.reserve(now + Duration::from_secs(60)).is_zero());

        let limiter = Limiter::new(0.01, 1);
        limiter.wait().await.spend();
        let waiting = tokio::time::timeout(Duration::from_millis(5), limiter.wait()).await;
        assert!(waiting.is_err());
        assert!(limiter.lock().0 > -0.01, "cancelled wait kept its token");
    }
}
