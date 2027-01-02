//! Provider-wide pauses. A block that concerns a whole provider family puts its
//! items back to waiting without spending their attempts. After the pause one
//! item probes, and only its verified download reopens the family.
//! All of this is process memory. After a restart the first block starts over.
use super::{Dispatcher, Origin, lock};
use chrono::{DateTime, Datelike, Local, NaiveDateTime, Utc};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    error::Error,
    fmt,
    sync::Mutex,
    time::{Duration, Instant},
};
use ytmdl_server::apperr::{AppError, Code, Scope};

const MINUTE: Duration = Duration::from_secs(60);
const PROTECTION: [Duration; 4] = [
    Duration::from_secs(5 * 60),
    Duration::from_secs(15 * 60),
    Duration::from_secs(30 * 60),
    Duration::from_secs(60 * 60),
];
const RATE_LIMIT: [Duration; 3] = [MINUTE, Duration::from_secs(120), Duration::from_secs(300)];
/// Distinct items in a row without any usable audio that pause the family.
const STREAK: usize = 3;
pub(super) const SUSPECT_HOLD: Duration = Duration::from_secs(10 * 60);
const MAX_SUSPECTS: usize = 10_000;

/// Failures a server-side block causes. Such items can be requeued in one step.
pub(super) const BLOCKED: [Code; 6] = [
    Code::SessionBotChallenge,
    Code::SessionAuthFailed,
    Code::SessionRateLimited,
    Code::SessionUnavailable,
    Code::ProviderRateLimited,
    Code::ToolExtractionBroken,
];

/// Attach as the cause of `TRACK_NOT_FOUND` when a source offered no audio
/// format. One such track fails alone, several in a row mean a broken tool.
#[derive(Debug)]
pub struct NoUsableFormat;
impl fmt::Display for NoUsableFormat {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("no usable audio format")
    }
}
impl Error for NoUsableFormat {}

pub(super) fn extraction_failure(err: &AppError) -> bool {
    if err.code == Code::ToolExtractionBroken {
        return true;
    }
    let mut cause = err.source();
    while let Some(e) = cause {
        if e.is::<NoUsableFormat>() {
            return err.code == Code::TrackNotFound;
        }
        cause = e.source();
    }
    false
}
/// Whether the error pauses the family, and whether the item spends an attempt.
/// A demand to sign in can concern a single item, so that one does.
pub(super) fn block(code: Code) -> Option<bool> {
    match code {
        Code::SessionBotChallenge | Code::SessionRateLimited | Code::ProviderRateLimited => {
            Some(false)
        }
        Code::SessionAuthFailed => Some(true),
        _ => None,
    }
}

/// `youtube` and `ytmusic` share one platform and therefore one pause.
pub(super) fn family(provider: &str) -> String {
    match provider.trim().to_ascii_lowercase().as_str() {
        "ytmusic" | "youtube-family" => "youtube".into(),
        name => name.into(),
    }
}

fn random() -> f64 {
    getrandom::u32().map_or(0.5, |n| f64::from(n) / f64::from(u32::MAX))
}
/// Add up to ten percent, at most 30 seconds, so waiting items spread out.
pub(super) fn spread(wait: Duration) -> Duration {
    wait + wait.mul_f64(0.1 * random()).min(Duration::from_secs(30))
}
pub(super) fn backoff(attempt: i32) -> Duration {
    let seconds = match attempt {
        ..=1 => 5,
        2 => 15,
        3 => 45,
        4 => 120,
        _ => 300,
    };
    Duration::from_secs(seconds).mul_f64(0.8 + 0.4 * random())
}

/// Rate-limit cooldowns shared with the media pipeline.
#[derive(Default)]
pub struct Cooldowns(Mutex<HashMap<String, Instant>>);
impl Cooldowns {
    /// Start a short cooldown after a rate limit, at most five minutes.
    pub fn trigger(&self, provider: &str, wait: Duration) {
        self.extend(provider, wait.min(5 * MINUTE));
    }
    pub(super) fn hold(&self, provider: &str, wait: Duration) {
        self.extend(provider, wait.min(60 * MINUTE));
    }
    fn extend(&self, provider: &str, wait: Duration) {
        let platform = crate::throughput::family(provider);
        crate::METRICS.inc(&["cooldown", platform, "trigger"]);
        crate::METRICS.add_duration(&["cooldown", platform, "ms"], wait);
        let until = Instant::now() + wait;
        let mut all = lock(&self.0);
        let current = all.entry(family(provider)).or_insert(until);
        *current = until.max(*current);
    }
    pub fn remaining(&self, provider: &str) -> Option<Duration> {
        let until = *lock(&self.0).get(&family(provider))?;
        until
            .checked_duration_since(Instant::now())
            .filter(|wait| !wait.is_zero())
    }
    pub fn clear(&self, provider: &str) {
        lock(&self.0).remove(&family(provider));
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Phase {
    Open,
    Paused,
    ProbeReady,
    Probing,
}
#[derive(Clone)]
struct Pause {
    code: Code,
    level: usize,
    since: DateTime<Utc>,
    until: DateTime<Utc>,
    probe: Option<String>,
}
impl Pause {
    fn phase(&self, now: DateTime<Utc>) -> Phase {
        if now < self.until {
            Phase::Paused
        } else if self.probe.is_some() {
            Phase::Probing
        } else {
            Phase::ProbeReady
        }
    }
}
#[derive(Default)]
struct Breaker {
    streak: HashSet<String>,
    downloads: u64,
    /// Held items with the download count at that time.
    suspects: HashMap<String, u64>,
}
impl Breaker {
    fn suspect(&mut self, item: &str) {
        // Forgetting a suspect only grants one more held attempt.
        if self.suspects.len() >= MAX_SUSPECTS {
            self.suspects.clear();
        }
        self.suspects.insert(item.into(), self.downloads);
    }
}
#[derive(Default)]
struct Families {
    pauses: HashMap<String, Pause>,
    breakers: HashMap<String, Breaker>,
}
impl Families {
    fn phase(&self, family: &str, now: DateTime<Utc>) -> Phase {
        self.pauses
            .get(family)
            .map_or(Phase::Open, |p| p.phase(now))
    }
    fn block(&mut self, family: &str, code: Code, now: DateTime<Utc>) -> Duration {
        let pause = self.pauses.entry(family.into()).or_insert(Pause {
            code,
            level: 0,
            since: now,
            until: now,
            probe: None,
        });
        // Items already in flight report the same event again.
        if now < pause.until {
            return (pause.until - now).to_std().unwrap_or_default();
        }
        let steps: &[Duration] = match code {
            Code::SessionRateLimited | Code::ProviderRateLimited => &RATE_LIMIT,
            _ => &PROTECTION,
        };
        let wait = steps[pause.level.min(steps.len() - 1)];
        pause.level += 1;
        pause.code = code;
        pause.probe = None;
        pause.until = now + wait;
        wait
    }
}

#[derive(Debug, PartialEq)]
pub(super) enum Verdict {
    /// A track without audio.
    Fail,
    Suspect,
    Paused(Duration),
}

#[derive(Default)]
pub(super) struct Pauses(Mutex<Families>);
impl Pauses {
    pub fn phase(&self, family: &str, now: DateTime<Utc>) -> Phase {
        lock(&self.0).phase(family, now)
    }
    /// Record a refusal. Returns the time until the next probe.
    pub fn block(&self, family: &str, code: Code, now: DateTime<Utc>) -> Duration {
        lock(&self.0).block(family, code, now)
    }
    /// Let an item start. After a pause exactly one gets through as the probe.
    pub fn admit(&self, family: &str, item: &str, fallback: bool, now: DateTime<Utc>) -> bool {
        let mut all = lock(&self.0);
        match all.phase(family, now) {
            Phase::Open => true,
            Phase::Paused => fallback,
            Phase::Probing => false,
            Phase::ProbeReady => {
                if let Some(pause) = all.pauses.get_mut(family) {
                    pause.probe = Some(item.into());
                }
                true
            }
        }
    }
    /// A probe that ended without a verdict hands over to the next item.
    pub fn finished(&self, family: &str, item: &str) {
        if let Some(pause) = lock(&self.0).pauses.get_mut(family)
            && pause.probe.as_deref() == Some(item)
        {
            pause.probe = None;
        }
    }
    /// A verified download. One that finishes during a pause started before the
    /// block and proves nothing about it.
    pub fn succeeded(&self, family: &str, item: &str, now: DateTime<Utc>) {
        let mut all = lock(&self.0);
        let breaker = all.breakers.entry(family.into()).or_default();
        breaker.downloads += 1;
        breaker.streak.clear();
        breaker.suspects.remove(item);
        if all.phase(family, now) != Phase::Paused {
            all.pauses.remove(family);
        }
    }
    pub fn probe_now(&self, family: &str, now: DateTime<Utc>) -> bool {
        let mut all = lock(&self.0);
        let Some(pause) = all.pauses.get_mut(family) else {
            return false;
        };
        pause.until = pause.until.min(now);
        pause.probe = None;
        true
    }
    /// An item ended without any usable audio format.
    pub fn no_audio(&self, family: &str, item: &str, code: Code, now: DateTime<Utc>) -> Verdict {
        let mut all = lock(&self.0);
        let phase = all.phase(family, now);
        let probe = all
            .pauses
            .get(family)
            .is_some_and(|p| p.probe.as_deref() == Some(item));
        let breaker = all.breakers.entry(family.into()).or_default();
        if phase == Phase::Paused || probe {
            breaker.suspect(item);
            return Verdict::Paused(all.block(family, Code::ExtractionFailing, now));
        }
        if phase == Phase::Probing {
            breaker.suspect(item);
            return Verdict::Suspect;
        }
        let held = breaker.suspects.get(item).copied();
        if held.is_some_and(|downloads| downloads != breaker.downloads) {
            // The tool worked in between, so this track has no audio.
            breaker.suspects.remove(item);
            return Verdict::Fail;
        }
        breaker.streak.insert(item.into());
        if breaker.streak.len() >= STREAK || code == Code::ToolExtractionBroken {
            breaker.suspect(item);
            breaker.streak.clear();
            return Verdict::Paused(all.block(family, Code::ExtractionFailing, now));
        }
        if held.is_some() {
            // Its one free hold is used and the queue cannot prove a broken tool.
            breaker.suspects.remove(item);
            return Verdict::Fail;
        }
        breaker.suspect(item);
        Verdict::Suspect
    }
}

/// The family a refusal pauses. Media sessions exist for YouTube only.
pub(super) fn blocked_family(code: Code, family: String) -> String {
    if code.scope() == Scope::Session || family.is_empty() {
        "youtube".into()
    } else {
        family
    }
}

fn texts(family: &str, code: Code, phase: Phase, resumes: Option<&str>) -> (String, String) {
    let name = match family {
        "youtube" => "YouTube",
        "soundcloud" => "SoundCloud",
        other => other,
    };
    let extraction = matches!(code, Code::ExtractionFailing | Code::ToolExtractionBroken);
    let reason = match code {
        Code::SessionBotChallenge => "verlangt eine Bot-Prüfung.",
        Code::SessionAuthFailed => "verlangt eine Anmeldung.",
        Code::SessionRateLimited | Code::ProviderRateLimited => "begrenzt gerade die Anfragen.",
        _ if extraction => "liefert keine Tonspuren (yt-dlp kann die Player-Prüfung nicht lösen).",
        _ => "nimmt gerade keine Anfragen an.",
    };
    let (goal, hint) = if extraction {
        (
            "ob wieder Tonspuren kommen",
            " Hilft meist ein Update des Servers.",
        )
    } else {
        ("ob die Sperre aufgehoben ist", "")
    };
    let next = match (phase, resumes) {
        (Phase::Probing, _) => format!("Ein einzelner Download prüft gerade, {goal}."),
        (Phase::Paused, Some(time)) => {
            format!("Downloads pausieren bis {time}, dann wird erneut geprüft.{hint}")
        }
        _ => format!("Der nächste Download prüft, {goal}.{hint}"),
    };
    let short = match (resumes, extraction) {
        (Some(time), true) => format!("Keine Tonspuren, pausiert bis {time}"),
        (Some(time), false) => format!("{name} pausiert bis {time}"),
        (None, true) => "Tonspuren werden erneut geprüft".into(),
        (None, false) => format!("{name} wird erneut geprüft"),
    };
    (format!("{name} {reason} {next}"), short)
}

impl Dispatcher {
    /// Wall clock in the schedule's time zone. PostgreSQL holds the zone data.
    pub(super) async fn local_time(&self, time: DateTime<Utc>) -> NaiveDateTime {
        let zone = self.settings.borrow().schedule_timezone.clone();
        if !matches!(zone.as_str(), "" | "Local")
            && let Ok(local) = sqlx::query_scalar("SELECT $1::timestamptz AT TIME ZONE $2")
                .bind(time)
                .bind(zone)
                .fetch_one(&self.db)
                .await
        {
            return local;
        }
        time.with_timezone(&Local).naive_local()
    }

    /// Pauses for display, with the short text of the first one. A wait of the
    /// session pool is shown too, because it stops the queue just the same.
    pub(super) async fn pause_views(&self) -> (Vec<Value>, String) {
        let now = Utc::now();
        let default = self.default_media();
        let mut pauses: Vec<_> = lock(&self.pauses.0)
            .pauses
            .iter()
            .map(|(family, pause)| (family.clone(), pause.clone()))
            .collect();
        pauses.sort_by(|a, b| a.0.cmp(&b.0));
        let own = family(&default);
        if !own.is_empty() && !pauses.iter().any(|(name, _)| *name == own) {
            let pause = Pause {
                code: Code::SessionUnavailable,
                level: 0,
                since: now,
                until: now,
                probe: None,
            };
            pauses.push((own.clone(), pause));
        }
        let mut views = Vec::new();
        let mut first = String::new();
        for (name, pause) in pauses {
            let mut phase = pause.phase(now);
            let mut resumes = pause.until;
            let provider = if name == own { &default } else { &name };
            if phase != Phase::Probing
                && let Some(wait) = self.executor.provider_wait(provider, Origin::Subscription)
                && now + wait > resumes
            {
                resumes = now + wait;
                phase = Phase::Paused;
            }
            if pause.level == 0 && phase != Phase::Paused {
                continue;
            }
            let time = if phase == Phase::Paused {
                let (local, today) = (self.local_time(resumes).await, self.local_time(now).await);
                let same = (local.year(), local.ordinal()) == (today.year(), today.ordinal());
                Some(
                    local
                        .format(if same { "%H:%M" } else { "%d.%m. %H:%M" })
                        .to_string(),
                )
            } else {
                None
            };
            let (message, short) = texts(&name, pause.code, phase, time.as_deref());
            let mut view = json!({
                "provider": name,
                "reason_code": pause.code.as_str(),
                "phase": match phase {
                    Phase::Open => "",
                    Phase::Paused => "paused",
                    Phase::ProbeReady => "probe_ready",
                    Phase::Probing => "probing",
                },
                "message": message,
                "since": pause.since,
                "level": pause.level,
            });
            if phase == Phase::Paused {
                view["resumes_at"] = json!(resumes);
            }
            if views.is_empty() {
                first = short;
            }
            views.push(view);
        }
        (views, first)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn at(minutes: i64) -> DateTime<Utc> {
        DateTime::from_timestamp(1_800_000_000 + minutes * 60, 0).unwrap()
    }
    #[test]
    fn one_probe_and_escalation() {
        let p = Pauses::default();
        let code = Code::SessionBotChallenge;
        assert!(p.admit("youtube", "a", false, at(0)));
        assert_eq!(p.block("youtube", code, at(0)), 5 * MINUTE);
        assert_eq!(p.block("youtube", code, at(2)), 3 * MINUTE);
        assert!(!p.admit("youtube", "a", false, at(4)));
        assert!(p.admit("youtube", "a", true, at(4)));
        assert!(p.admit("soundcloud", "a", false, at(4)));
        // A download from before the block does not end the pause.
        p.succeeded("youtube", "a", at(4));
        assert_eq!(p.phase("youtube", at(4)), Phase::Paused);
        assert!(p.admit("youtube", "b", false, at(5)));
        assert!(!p.admit("youtube", "c", true, at(5)));
        p.finished("youtube", "c");
        assert_eq!(p.phase("youtube", at(5)), Phase::Probing);
        p.finished("youtube", "b");
        assert!(p.admit("youtube", "c", false, at(5)));
        assert_eq!(p.block("youtube", code, at(6)), 15 * MINUTE);
        assert!(p.probe_now("youtube", at(7)));
        assert!(p.admit("youtube", "d", false, at(7)));
        p.succeeded("youtube", "d", at(8));
        assert_eq!(p.phase("youtube", at(8)), Phase::Open);
        assert_eq!(p.block("youtube", code, at(9)), 5 * MINUTE);
    }
    #[test]
    fn missing_audio_is_one_track_or_the_tool() {
        let p = Pauses::default();
        let code = Code::TrackNotFound;
        assert_eq!(p.no_audio("youtube", "a", code, at(0)), Verdict::Suspect);
        p.succeeded("youtube", "other", at(1));
        assert_eq!(p.no_audio("youtube", "a", code, at(2)), Verdict::Fail);
        assert_eq!(p.no_audio("youtube", "b", code, at(3)), Verdict::Suspect);
        assert_eq!(p.no_audio("youtube", "b", code, at(4)), Verdict::Fail);
        assert_eq!(p.no_audio("youtube", "c", code, at(5)), Verdict::Suspect);
        assert_eq!(
            p.no_audio("youtube", "d", code, at(5)),
            Verdict::Paused(5 * MINUTE)
        );
        assert!(p.admit("youtube", "e", false, at(10)));
        assert_eq!(
            p.no_audio("youtube", "e", code, at(10)),
            Verdict::Paused(15 * MINUTE)
        );
        let q = Pauses::default();
        assert!(matches!(
            q.no_audio("youtube", "a", Code::ToolExtractionBroken, at(0)),
            Verdict::Paused(_)
        ));
    }
    #[test]
    fn failure_classes_and_delays() {
        let missing = || AppError::new(Code::TrackNotFound, "x");
        assert!(!extraction_failure(&missing()));
        assert!(extraction_failure(&missing().with_cause(NoUsableFormat)));
        assert!(!extraction_failure(
            &AppError::new(Code::MatchFailed, "x").with_cause(NoUsableFormat)
        ));
        assert_eq!(block(Code::MediaUnavailable), None);
        assert_eq!(block(Code::MediaAgeRestricted), None);
        assert_eq!(family(" YTMusic "), "youtube");
        for _ in 0..50 {
            assert!((4.0..=6.0).contains(&backoff(1).as_secs_f64()));
            let wait = spread(60 * MINUTE).as_secs();
            assert!((3600..=3630).contains(&wait));
        }
        let cooldowns = Cooldowns::default();
        cooldowns.trigger("ytmusic", 60 * MINUTE);
        assert!(cooldowns.remaining("youtube").unwrap() <= 5 * MINUTE);
        cooldowns.clear("youtube");
        assert!(cooldowns.remaining("ytmusic").is_none());
    }
    #[test]
    fn german_texts() {
        let (message, short) = texts(
            "youtube",
            Code::SessionBotChallenge,
            Phase::Paused,
            Some("12:30"),
        );
        assert_eq!(
            message,
            "YouTube verlangt eine Bot-Prüfung. Downloads pausieren bis 12:30, dann wird erneut geprüft."
        );
        assert_eq!(short, "YouTube pausiert bis 12:30");
    }
}
