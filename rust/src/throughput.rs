//! Counts pipeline events so an operator can read acquisitions, provider
//! requests, rate limits, cooldown time and failure reasons of every hour.
//!
//! Names are joined from text compiled into the program. Nothing taken from a
//! request or a provider answer can become part of one.

// Counters are connected as their subsystems move to Rust.

#[cfg(test)]
mod tests;

use crate::logging::{Level, Logger, Value};
use chrono::{DateTime, Utc};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};
use tokio::time::{Instant, MissedTickBehavior, interval_at};
use tokio_util::sync::CancellationToken;
use ytmdl_server::apperr::Code;

/// A level such as the number of runnable items.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Gauge {
    pub last: i64,
    pub max: i64,
}

/// Everything recorded between two drains.
#[derive(Clone, Debug)]
pub struct Window {
    pub start: DateTime<Utc>,
    pub end: DateTime<Utc>,
    pub counts: BTreeMap<String, u64>,
    pub gauges: BTreeMap<&'static str, Gauge>,
}

pub struct Recorder(Mutex<Window>);

/// Platform label for a provider name that is only known at runtime.
pub fn family(provider: &str) -> &'static str {
    match provider.trim().to_ascii_lowercase().as_str() {
        "youtube" | "ytmusic" | "youtube-family" => "youtube",
        "soundcloud" => "soundcloud",
        _ => "other",
    }
}

impl Recorder {
    pub fn new() -> Self {
        Self::starting(Utc::now())
    }
    fn starting(start: DateTime<Utc>) -> Self {
        Self(Mutex::new(Window {
            start,
            end: start,
            counts: BTreeMap::new(),
            gauges: BTreeMap::new(),
        }))
    }

    pub fn inc(&self, name: &[&'static str]) {
        self.add(name, 1);
    }
    pub fn add(&self, name: &[&'static str], n: u64) {
        if n == 0 {
            return;
        }
        let mut window = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let count = window.counts.entry(name.join(".")).or_default();
        *count = count.saturating_add(n);
    }
    /// Add to a counter in milliseconds.
    pub fn add_duration(&self, name: &[&'static str], duration: Duration) {
        self.add(name, duration.as_millis() as u64);
    }
    pub fn gauge(&self, name: &'static str, value: i64) {
        let mut window = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let gauge = window.gauges.entry(name).or_insert(Gauge {
            last: value,
            max: value,
        });
        gauge.last = value;
        gauge.max = gauge.max.max(value);
    }
    /// Count how one attempt ended.
    pub fn outcome(&self, status: &'static str, code: Option<Code>) {
        match code {
            None => self.inc(&["items", status]),
            Some(code) if status == "skipped" || code == Code::AlreadyExists => {
                self.inc(&["items", "skipped"]);
            }
            Some(code) if code.is_session_wait() => self.inc(&["items", "session_wait"]),
            Some(code) => self.inc(&["items", "error", code.as_str()]),
        }
    }

    /// Return the current window and start the next one.
    pub fn drain(&self) -> Window {
        self.drain_at(Utc::now())
    }
    fn drain_at(&self, end: DateTime<Utc>) -> Window {
        let mut window = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let mut next = Window {
            start: end,
            end,
            counts: BTreeMap::new(),
            gauges: window.gauges.clone(),
        };
        // A level carries over, its peak does not.
        for gauge in next.gauges.values_mut() {
            gauge.max = gauge.last;
        }
        let mut done = std::mem::replace(&mut *window, next);
        done.end = end;
        done
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Workers {
    pub max: usize,
    pub auto: bool,
    pub effective: usize,
}

/// Log one summary per interval. Stopping logs a last partial one, so cancel
/// `stop` only after the workers have ended.
pub async fn report(
    recorder: Arc<Recorder>,
    logger: Logger,
    interval: Duration,
    workers: impl Fn() -> Workers + Send,
    stop: CancellationToken,
) {
    let mut ticks = interval_at(Instant::now() + interval, interval);
    ticks.set_missed_tick_behavior(MissedTickBehavior::Delay);
    loop {
        let partial = tokio::select! {
            biased;
            () = stop.cancelled() => true,
            _ = ticks.tick() => false,
        };
        summarize(&logger, &recorder.drain(), workers(), partial);
        if partial {
            return;
        }
    }
}

fn summarize(logger: &Logger, window: &Window, workers: Workers, partial: bool) {
    let levels: Vec<(String, i64)> = window
        .gauges
        .iter()
        .flat_map(|(name, g)| {
            [
                (format!("{name}.last"), g.last),
                (format!("{name}.max"), g.max),
            ]
        })
        .collect();
    let mut attrs: Vec<(&str, Value)> = vec![
        ("window_start", window.start.into()),
        ("window_end", window.end.into()),
        (
            "window_seconds",
            (window.end - window.start).num_seconds().into(),
        ),
        ("partial", partial.into()),
        ("max_workers", (workers.max as u64).into()),
        ("auto_workers", workers.auto.into()),
        ("effective_workers", (workers.effective as u64).into()),
    ];
    attrs.extend(
        window
            .counts
            .iter()
            .map(|(name, n)| (name.as_str(), (*n).into())),
    );
    attrs.extend(levels.iter().map(|(name, n)| (name.as_str(), (*n).into())));
    logger.log(Level::Info, "throughput summary", &attrs);
}
