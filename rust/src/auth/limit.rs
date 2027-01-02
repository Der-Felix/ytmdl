use std::{
    collections::HashMap,
    net::IpAddr,
    sync::Mutex,
    time::{Duration, Instant},
};
use ytmdl_server::apperr::{AppError, Code};

#[derive(Default)]
pub struct Limiter(Mutex<HashMap<IpAddr, Vec<Attempt>>>);

struct Attempt {
    name: String,
    at: Instant,
    id: uuid::Uuid,
}
const WINDOW: Duration = Duration::from_secs(300);
const MAX: usize = 5;

impl Limiter {
    // One lock covers admission and reservation. Successful attempts only
    // release their own slot in the IP budget, just like the Go service.
    pub fn reserve(&self, ip: IpAddr, name: &str) -> super::Result<uuid::Uuid> {
        let mut by_ip = self.0.lock().map_err(|_| super::internal())?;
        let now = Instant::now();
        by_ip.retain(|_, attempts| {
            attempts.retain(|a| now.duration_since(a.at) < WINDOW);
            !attempts.is_empty()
        });
        let attempts = by_ip.entry(ip).or_default();
        if attempts.len() >= MAX {
            let seconds = (WINDOW - now.duration_since(attempts[0].at)).as_secs() + 1;
            let source = if attempts.iter().all(|a| a.name == name) {
                ""
            } else {
                " von dieser IP"
            };
            return Err(AppError::new(
                Code::RateLimited,
                format!(
                    "Zu viele fehlgeschlagene Login-Versuche{source}. Bitte warte {seconds} Sekunden."
                ),
            ));
        }
        let id = uuid::Uuid::new_v4();
        attempts.push(Attempt {
            name: name.to_owned(),
            at: now,
            id,
        });
        Ok(id)
    }
    pub fn release(&self, ip: IpAddr, id: uuid::Uuid) {
        if let Ok(mut map) = self.0.lock()
            && let Some(entries) = map.get_mut(&ip)
        {
            entries.retain(|a| a.id != id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn concurrent_reservations_cannot_oversubscribe() {
        let limit = Limiter::default();
        let ip = "127.0.0.1".parse().unwrap();
        let ids = std::thread::scope(|s| {
            let workers: Vec<_> = (0..20)
                .map(|_| s.spawn(|| limit.reserve(ip, "test")))
                .collect();
            workers
                .into_iter()
                .filter_map(|w| w.join().unwrap().ok())
                .collect::<Vec<_>>()
        });
        assert_eq!(ids.len(), 5);
        assert!(limit.reserve(ip, "other").is_err());
        limit.release(ip, ids[0]);
        assert!(limit.reserve(ip, "other").is_ok());
        assert!(limit.reserve(ip, "test").is_err());
    }
}
