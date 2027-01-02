//! Administration of media sessions. Views never contain cookie references or paths.
use super::{
    cookies::{self, invalid},
    pool::Pool,
    probe::{Probe, Prober},
    session::{self, FAMILY, Health, LEGACY, Session, Status, Time, missing},
    stamp, stamp_some,
    storage::{LEGACY_REF, Storage},
};
use crate::auth::Result;
use axum::body::Bytes;
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};
use ytmdl_server::apperr::{AppError, Code};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Create {
    name: Option<String>,
    account: Option<String>,
    provider_family: Option<String>,
    enabled: Option<bool>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Update {
    name: Option<String>,
    account: Option<String>,
    enabled: Option<bool>,
}

#[derive(Serialize)]
pub(super) struct View {
    id: String,
    name: String,
    account: String,
    provider_family: String,
    enabled: bool,
    health_status: Status,
    has_credentials: bool,
    in_use: bool,
    #[serde(skip_serializing_if = "Option::is_none", serialize_with = "stamp_some")]
    cooldown_until: Option<Time>,
    #[serde(skip_serializing_if = "Option::is_none", serialize_with = "stamp_some")]
    last_used_at: Option<Time>,
    #[serde(skip_serializing_if = "Option::is_none", serialize_with = "stamp_some")]
    last_success_at: Option<Time>,
    #[serde(skip_serializing_if = "Option::is_none", serialize_with = "stamp_some")]
    last_failure_at: Option<Time>,
    #[serde(skip_serializing_if = "str::is_empty")]
    last_failure_reason: &'static str,
    #[serde(skip_serializing_if = "str::is_empty")]
    last_probe_failure: &'static str,
    #[serde(skip_serializing_if = "Option::is_none", serialize_with = "stamp_some")]
    last_probe_at: Option<Time>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    last_probe_ok: bool,
    #[serde(serialize_with = "stamp")]
    created_at: Time,
    #[serde(serialize_with = "stamp")]
    updated_at: Time,
}
#[derive(Serialize)]
pub(super) struct Tested {
    session: Option<View>,
    probe: Option<Probe>,
}

/// Kept in memory only. A passed probe does not prove that downloads work.
struct Last {
    started: Instant,
    outcome: Option<(&'static str, Time)>,
}

pub(super) struct Service {
    pub db: PgPool,
    pub storage: Arc<Storage>,
    pub pool: Arc<Pool>,
    pub prober: Prober,
    pub probes: Probes,
}
#[derive(Default)]
pub(super) struct Probes(Mutex<HashMap<String, Last>>);
impl Probes {
    fn lock(&self) -> MutexGuard<'_, HashMap<String, Last>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The stored reason may carry provider wording. Only a category leaves the server.
fn public_reason(reason: &str) -> &'static str {
    let text = reason.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|word| text.contains(word));
    if text.is_empty() {
        ""
    } else if has(&["rate limit", "rate-limit", "rate_limit", "429"]) {
        "Session rate limited by provider"
    } else if has(&["bot"]) {
        "Session encountered bot challenge"
    } else if has(&["auth", "login", "cookie"]) {
        "Session authentication expired or failed"
    } else {
        "Provider failure"
    }
}
fn name(raw: &str) -> Result<&str> {
    match raw.trim() {
        "" => Err(invalid("Session name must not be empty.")),
        name => Ok(name),
    }
}
fn managed(id: &str, message: &'static str) -> Result<()> {
    if id == LEGACY {
        return Err(invalid(message));
    }
    Ok(())
}

impl Service {
    pub(super) async fn load(&self) -> Result<()> {
        for session in session::list(&self.db).await? {
            self.pool.sync(&session, false);
        }
        if let Some(legacy) = self.legacy() {
            self.pool.sync(&legacy, false);
        }
        Ok(())
    }
    fn legacy(&self) -> Option<Session> {
        self.storage.legacy()?;
        let now = self.pool.now();
        Some(Session {
            id: LEGACY.into(),
            family: FAMILY.into(),
            name: "Legacy Cookie File".into(),
            cookie_ref: LEGACY_REF.into(),
            enabled: true,
            health: Health::default(),
            created_at: now,
            updated_at: now,
            ..Default::default()
        })
    }

    fn view(&self, session: Session) -> View {
        let live = self.pool.health(&session.id).unwrap_or_default();
        let legacy = session.id == LEGACY;
        let health = session.health;
        let probes = self.probes.lock();
        let probe = probes.get(&session.id).and_then(|last| last.outcome);
        View {
            has_credentials: self.storage.has(&session.cookie_ref),
            in_use: self.pool.in_use(&session.id),
            health_status: if legacy { live.status } else { health.status },
            cooldown_until: health.cooldown,
            // Routine successes reach the row once a minute. Show the newer time.
            last_used_at: if legacy {
                None
            } else {
                health.last_used.max(live.last_used)
            },
            last_success_at: if legacy {
                None
            } else {
                health.last_success.max(live.last_success)
            },
            last_failure_at: health.last_failure,
            last_failure_reason: public_reason(&health.reason),
            last_probe_failure: probe.map_or("", |(category, _)| category),
            last_probe_at: probe.map(|(_, at)| at),
            last_probe_ok: probe.is_some_and(|(category, _)| category.is_empty()),
            id: session.id,
            name: session.name,
            account: session.account,
            provider_family: session.family,
            enabled: session.enabled,
            created_at: session.created_at,
            updated_at: session.updated_at,
        }
    }

    pub(super) async fn list(&self) -> Result<Vec<View>> {
        let mut sessions = session::list(&self.db).await?;
        sessions.extend(self.legacy());
        sessions.sort_by_cached_key(|s| (!s.enabled, s.name.to_lowercase(), s.id.clone()));
        Ok(sessions.into_iter().map(|s| self.view(s)).collect())
    }
    async fn find(&self, id: &str) -> Result<Session> {
        if id == LEGACY {
            return self.legacy().ok_or_else(|| missing(id));
        }
        session::get(&self.db, id).await
    }
    pub(super) async fn get(&self, id: &str) -> Result<View> {
        Ok(self.view(self.find(id).await?))
    }

    pub(super) async fn create(&self, input: Create) -> Result<View> {
        let name = name(input.name.as_deref().unwrap_or_default())?;
        let family = input.provider_family.as_deref().unwrap_or_default();
        if !family.trim().is_empty() && family != FAMILY {
            return Err(invalid("Invalid provider family."));
        }
        let account = cookies::account(input.account.as_deref().unwrap_or_default())?;
        let enabled = input.enabled.unwrap_or(true);
        let session = session::create(&self.db, name, &account, enabled).await?;
        self.pool.sync(&session, false);
        Ok(self.view(session))
    }
    pub(super) async fn update(&self, id: &str, input: Update) -> Result<View> {
        managed(id, "Legacy session metadata cannot be modified.")?;
        let name = input.name.as_deref().map(name).transpose()?;
        let account = input.account.as_deref().map(cookies::account).transpose()?;
        let session =
            session::update(&self.db, id, name, account.as_deref(), input.enabled).await?;
        self.pool.sync(&session, false);
        Ok(self.view(session))
    }

    /// An `account` from the form wins over the one named in the file.
    pub(super) async fn upload(
        &self,
        id: &str,
        data: Bytes,
        account: Option<String>,
    ) -> Result<Tested> {
        managed(
            id,
            "Legacy session cookies are managed externally via environment configuration and cannot be modified through the admin API.",
        )?;
        let account = account.as_deref().map(cookies::account).transpose()?;
        let session = session::get(&self.db, id).await?;
        self.pool.sync(&session, false);
        drop(self.pool.claim(&session.id)?);
        cookies::validate(&data)?;
        let account = account.or_else(|| cookies::embedded_account(&data));
        let replaced = self.storage.has(&session.cookie_ref);
        let candidate = self.storage.save(&session.id, data).await?;
        let mut probe = None;
        if replaced {
            // The current file stays untouched unless the new credentials pass.
            let tested = self
                .prober
                .probe(&self.pool, &session.id, candidate.path())
                .await;
            let failure = match tested {
                Ok((report, None)) => {
                    probe = Some(report);
                    None
                }
                Ok((_, Some(e))) | Err(e) => Some(e),
            };
            if let Some(e) = failure {
                return Err(AppError::new(
                    Code::SessionAuthFailed,
                    "Replacement cookie credentials failed verification probe; previous credentials preserved.",
                )
                .with_cause(e));
            }
        }
        // A download that started meanwhile writes its cookie jar back when it
        // ends. The claim refuses that case and keeps new processes waiting.
        let claim = self.pool.claim(&session.id)?;
        // An older queued snapshot must not land on top of the reset below.
        let _ = self.pool.flush().await;
        let reference = self.storage.promote(&session.id, &candidate)?;
        let saved = session::install(
            &self.db,
            &session.id,
            &reference,
            account.as_deref(),
            replaced,
        )
        .await;
        let session = match saved {
            Ok(session) => session,
            Err(e) => {
                if !replaced {
                    let _ = self.storage.delete(&reference);
                }
                return Err(e);
            }
        };
        self.pool.sync(&session, replaced);
        drop(claim);
        // New cookies do not end a pause of the whole provider.
        if replaced && !self.pool.cooling() {
            self.pool.recovered.send_modify(|n| *n += 1);
        }
        Ok(Tested {
            session: Some(self.view(session)),
            probe,
        })
    }

    pub(super) async fn probe(&self, id: &str) -> Result<Tested> {
        let session = self.find(id).await?;
        if !self.storage.has(&session.cookie_ref) {
            return Err(invalid("Cannot probe session without credentials."));
        }
        let cookie = self.storage.resolve(&session.cookie_ref)?;
        self.pool.sync(&session, false);
        let id = session.id.as_str();
        {
            let mut probes = self.probes.lock();
            let last = probes.get(id);
            if last.is_some_and(|l| l.started.elapsed() < Duration::from_secs(2)) {
                return Err(AppError::new(
                    Code::RateLimited,
                    "A probe for this session was recently executed. Please wait a moment before trying again.",
                ));
            }
            let outcome = last.and_then(|l| l.outcome);
            let started = Instant::now();
            probes.insert(id.into(), Last { started, outcome });
        }
        let (report, error) = self.prober.probe(&self.pool, id, &cookie).await?;
        // Metadata alone proves no download, so a passed probe changes no health.
        if let Some(error) = &error {
            let ticket = self.pool.record(id, Err(error));
            self.pool.stored(ticket).await;
        }
        if let Some(last) = self.probes.lock().get_mut(id) {
            last.outcome = Some((report.failure_category, report.tested_at));
        }
        Ok(Tested {
            session: self.get(id).await.ok(),
            probe: Some(report),
        })
    }

    pub(super) async fn delete(&self, id: &str) -> Result<()> {
        managed(
            id,
            "Legacy session cannot be deleted through the admin API.",
        )?;
        let session = session::get(&self.db, id).await?;
        self.pool.sync(&session, false);
        let _claim = self.pool.claim(&session.id)?;
        session::delete(&self.db, &session.id).await?;
        self.pool.remove(&session.id);
        self.probes.lock().remove(&session.id);
        if session.cookie_ref.is_empty() {
            return Ok(());
        }
        self.storage.delete(&session.cookie_ref)
    }
}

#[test]
fn reasons_are_reduced_to_categories() {
    for (stored, public) in [
        ("", ""),
        (
            "[SESSION_RATE_LIMITED] x",
            "Session rate limited by provider",
        ),
        (
            "[SESSION_BOT_CHALLENGE] x",
            "Session encountered bot challenge",
        ),
        (
            "[SESSION_AUTH_FAILED] x",
            "Session authentication expired or failed",
        ),
        ("/private/path secret", "Provider failure"),
    ] {
        assert_eq!(public_reason(stored), public);
    }
}
