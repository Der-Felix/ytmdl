//! Runtime settings the queue and its pipeline follow.
use std::collections::HashMap;

pub(super) const MAX_WORKERS: usize = 16;

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub queue_paused: bool,
    /// Fixed worker count, also used in automatic mode without a media session.
    pub max_workers: usize,
    pub auto_workers: bool,
    /// Zero turns the limit off.
    pub max_waiting_jobs_per_user: i64,
    pub skip_existing: bool,
    pub rate_limit: String,
    pub schedule_enabled: bool,
    pub schedule_start: String,
    pub schedule_end: String,
    /// Empty for the time zone of the server process.
    pub schedule_timezone: String,
    pub embed_cover: bool,
    pub write_cover_file: bool,
    pub lyrics_enabled: bool,
    pub lyrics_write_sidecar: bool,
    pub lyrics_genius_enabled: bool,
    pub complete_releases: bool,
    pub match_min_score: f64,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            queue_paused: false,
            max_workers: 2,
            auto_workers: false,
            max_waiting_jobs_per_user: 50,
            skip_existing: true,
            rate_limit: String::new(),
            schedule_enabled: false,
            schedule_start: "22:00".into(),
            schedule_end: "06:00".into(),
            schedule_timezone: String::new(),
            embed_cover: true,
            write_cover_file: false,
            lyrics_enabled: true,
            lyrics_write_sidecar: true,
            lyrics_genius_enabled: false,
            complete_releases: true,
            match_min_score: 70.0,
        }
    }
}

fn minute(time: &str) -> Option<u32> {
    let (hour, minute) = time.trim().split_once(':')?;
    let (hour, minute) = (hour.parse::<u32>().ok()?, minute.parse::<u32>().ok()?);
    (hour < 24 && minute < 60).then_some(hour * 60 + minute)
}

impl Settings {
    /// Apply stored values. A damaged row keeps the current value.
    pub(super) fn apply(&mut self, stored: &HashMap<String, String>, startup: bool) {
        let get = |key: &str| stored.get(key).map(|v| v.trim());
        let flag = |key: &str| match get(key)?.to_ascii_lowercase().as_str() {
            "true" | "1" | "t" => Some(true),
            "false" | "0" | "f" => Some(false),
            _ => None,
        };
        for (key, field) in [
            ("queue.paused", &mut self.queue_paused),
            ("downloads.skip_existing", &mut self.skip_existing),
            ("downloads.schedule_enabled", &mut self.schedule_enabled),
            ("library.embed_cover", &mut self.embed_cover),
            ("library.write_cover_file", &mut self.write_cover_file),
            ("library.lyrics_enabled", &mut self.lyrics_enabled),
            (
                "library.lyrics_write_sidecar",
                &mut self.lyrics_write_sidecar,
            ),
            (
                "library.lyrics_genius_enabled",
                &mut self.lyrics_genius_enabled,
            ),
            ("library.complete_releases", &mut self.complete_releases),
        ] {
            if let Some(value) = flag(key) {
                *field = value;
            }
        }
        let workers = get("downloads.max_workers")
            .and_then(|v| v.parse().ok())
            .filter(|n| (1..=MAX_WORKERS).contains(n));
        if let Some(n) = workers {
            self.max_workers = n;
        }
        if let Some(auto) = flag("downloads.auto_workers") {
            self.auto_workers = auto;
        } else if startup {
            // Servers that never saved a mode keep a deliberately low count.
            self.auto_workers = workers.is_none_or(|n| n >= 4);
        }
        if let Some(n) = get("downloads.max_waiting_jobs_per_user")
            .and_then(|v| v.parse().ok())
            .filter(|n| (0..=1000).contains(n))
        {
            self.max_waiting_jobs_per_user = n;
        }
        if let Some(score) = get("matching.min_score")
            .and_then(|v| v.parse::<f64>().ok())
            .filter(|v| *v > 0.0 && *v <= 100.0)
        {
            self.match_min_score = score;
        }
        for (key, field) in [
            ("downloads.schedule_start", &mut self.schedule_start),
            ("downloads.schedule_end", &mut self.schedule_end),
        ] {
            if let Some(value) = get(key).filter(|v| minute(v).is_some()) {
                *field = value.to_owned();
            }
        }
        for (key, field) in [
            ("downloads.rate_limit", &mut self.rate_limit),
            ("downloads.schedule_timezone", &mut self.schedule_timezone),
        ] {
            if let Some(value) = get(key) {
                *field = value.to_owned();
            }
        }
    }

    /// Whether downloads may start at this local minute of the day.
    pub(super) fn window_open(&self, now: u32) -> bool {
        if !self.schedule_enabled {
            return true;
        }
        match (minute(&self.schedule_start), minute(&self.schedule_end)) {
            (Some(start), Some(end)) if start < end => (start..end).contains(&now),
            (Some(start), Some(end)) if start > end => now >= start || now < end,
            _ => true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn stored(values: &[(&str, &str)]) -> HashMap<String, String> {
        values
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }
    #[test]
    fn worker_mode_and_damaged_rows() {
        let mut s = Settings::default();
        s.apply(&stored(&[("downloads.max_workers", "3")]), true);
        assert!(!s.auto_workers && s.max_workers == 3);
        s.apply(&stored(&[]), true);
        assert!(s.auto_workers);
        s.apply(
            &stored(&[
                ("downloads.auto_workers", "false"),
                ("downloads.max_workers", "99"),
                ("downloads.schedule_start", "25:00"),
                ("queue.paused", "maybe"),
            ]),
            false,
        );
        assert!(!s.auto_workers && s.max_workers == 3 && !s.queue_paused);
        assert_eq!(s.schedule_start, "22:00");
    }
    #[test]
    fn download_window() {
        let mut s = Settings::default();
        assert!(s.window_open(720));
        s.schedule_enabled = true;
        assert!(s.window_open(22 * 60) && s.window_open(359));
        assert!(!s.window_open(360) && !s.window_open(720));
        (s.schedule_start, s.schedule_end) = ("08:00".into(), "18:00".into());
        assert!(s.window_open(480) && !s.window_open(1080));
        s.schedule_end = "08:00".into();
        assert!(s.window_open(0));
    }
}
