//! Persisted session metadata and health. Cookie contents never reach the database.
use crate::auth::Result;
use chrono::{DateTime, Utc};
use serde::Serialize;
use sqlx::{PgPool, Row, postgres::PgRow};
use ytmdl_server::apperr::{AppError, Code};

pub(super) const FAMILY: &str = "youtube";
pub(super) const LEGACY: &str = "legacy:default_cookiefile";
pub(super) type Time = DateTime<Utc>;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Status {
    #[default]
    Unknown,
    Healthy,
    Cooldown,
    RateLimited,
    BotChallenge,
    AuthFailed,
}
const STATUSES: [(Status, &str); 6] = [
    (Status::Unknown, "unknown"),
    (Status::Healthy, "healthy"),
    (Status::Cooldown, "cooldown"),
    (Status::RateLimited, "rate_limited"),
    (Status::BotChallenge, "bot_challenge"),
    (Status::AuthFailed, "auth_failed"),
];
impl Status {
    fn name(self) -> &'static str {
        STATUSES
            .iter()
            .find(|(status, _)| *status == self)
            .map_or("unknown", |(_, name)| name)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Health {
    pub status: Status,
    pub failures: i32,
    pub last_used: Option<Time>,
    pub last_success: Option<Time>,
    pub last_failure: Option<Time>,
    pub reason: String,
    pub cooldown: Option<Time>,
}

// No Debug: the account label is personal data.
#[derive(Clone, Default)]
pub(super) struct Session {
    pub id: String,
    pub family: String,
    pub name: String,
    pub account: String,
    pub cookie_ref: String,
    pub enabled: bool,
    pub health: Health,
    pub created_at: Time,
    pub updated_at: Time,
}

pub(super) fn missing(id: &str) -> AppError {
    AppError::new(
        Code::SessionNotFound,
        format!("Media session {id:?} was not found."),
    )
}

macro_rules! columns {
    () => {
        "id::text AS id,provider_family,name,account,cookie_ref,enabled,health_status,
        consecutive_failures,last_used_at,last_success_at,last_failure_at,last_failure_reason,
        cooldown_until,created_at,updated_at"
    };
}

fn read(row: &PgRow) -> Result<Session> {
    let status: &str = row.try_get("health_status")?;
    Ok(Session {
        id: row.try_get("id")?,
        family: row.try_get("provider_family")?,
        name: row.try_get("name")?,
        account: row.try_get("account")?,
        cookie_ref: row.try_get("cookie_ref")?,
        enabled: row.try_get("enabled")?,
        health: Health {
            status: STATUSES
                .iter()
                .find(|(_, name)| *name == status)
                .ok_or_else(crate::auth::internal)?
                .0,
            failures: row.try_get("consecutive_failures")?,
            last_used: row.try_get("last_used_at")?,
            last_success: row.try_get("last_success_at")?,
            last_failure: row.try_get("last_failure_at")?,
            reason: row.try_get("last_failure_reason")?,
            cooldown: row.try_get("cooldown_until")?,
        },
        created_at: row.try_get("created_at")?,
        updated_at: row.try_get("updated_at")?,
    })
}

pub(super) async fn list(db: &PgPool) -> Result<Vec<Session>> {
    sqlx::query(concat!(
        "SELECT ",
        columns!(),
        " FROM media_sessions ORDER BY created_at,id"
    ))
    .fetch_all(db)
    .await?
    .iter()
    .map(read)
    .collect()
}

pub(super) async fn get(db: &PgPool, id: &str) -> Result<Session> {
    let row = sqlx::query(concat!(
        "SELECT ",
        columns!(),
        " FROM media_sessions WHERE id=$1::uuid"
    ))
    .bind(id)
    .fetch_optional(db)
    .await?
    .ok_or_else(|| missing(id))?;
    read(&row)
}

pub(super) async fn create(
    db: &PgPool,
    name: &str,
    account: &str,
    enabled: bool,
) -> Result<Session> {
    let row = sqlx::query(concat!(
        "INSERT INTO media_sessions(provider_family,name,account,cookie_ref,enabled)
        VALUES ($1,$2,$3,'',$4) RETURNING ",
        columns!()
    ))
    .bind(FAMILY)
    .bind(name)
    .bind(account)
    .bind(enabled)
    .fetch_one(db)
    .await?;
    read(&row)
}

pub(super) async fn update(
    db: &PgPool,
    id: &str,
    name: Option<&str>,
    account: Option<&str>,
    enabled: Option<bool>,
) -> Result<Session> {
    let row = sqlx::query(concat!(
        "UPDATE media_sessions SET name=coalesce($2,name),account=coalesce($3,account),
        enabled=coalesce($4,enabled),updated_at=now() WHERE id=$1::uuid RETURNING ",
        columns!()
    ))
    .bind(id)
    .bind(name)
    .bind(account)
    .bind(enabled)
    .fetch_optional(db)
    .await?
    .ok_or_else(|| missing(id))?;
    read(&row)
}

/// Records installed cookies. Replaced credentials start over as unknown but
/// keep their history. One statement, so health and reference cannot diverge.
pub(super) async fn install(
    db: &PgPool,
    id: &str,
    cookie_ref: &str,
    account: Option<&str>,
    replaced: bool,
) -> Result<Session> {
    let row = sqlx::query(concat!(
        "UPDATE media_sessions SET cookie_ref=$2,account=coalesce($3,account),
        health_status=CASE WHEN $4 THEN 'unknown' ELSE health_status END,
        consecutive_failures=CASE WHEN $4 THEN 0 ELSE consecutive_failures END,
        cooldown_until=CASE WHEN $4 THEN NULL ELSE cooldown_until END,
        updated_at=now() WHERE id=$1::uuid RETURNING ",
        columns!()
    ))
    .bind(id)
    .bind(cookie_ref)
    .bind(account)
    .bind(replaced)
    .fetch_optional(db)
    .await?
    .ok_or_else(|| missing(id))?;
    read(&row)
}

/// Writes a complete snapshot, so a later write always supersedes an earlier one.
pub(super) async fn save_health(db: &PgPool, id: &str, health: &Health) -> Result<()> {
    let saved = sqlx::query(
        "UPDATE media_sessions SET health_status=$2,consecutive_failures=$3,last_used_at=$4,
        last_success_at=$5,last_failure_at=$6,last_failure_reason=$7,cooldown_until=$8,
        updated_at=now() WHERE id=$1::uuid",
    )
    .bind(id)
    .bind(health.status.name())
    .bind(health.failures)
    .bind(health.last_used)
    .bind(health.last_success)
    .bind(health.last_failure)
    .bind(&health.reason)
    .bind(health.cooldown)
    .execute(db)
    .await?;
    if saved.rows_affected() == 0 {
        return Err(missing(id));
    }
    Ok(())
}

pub(super) async fn delete(db: &PgPool, id: &str) -> Result<()> {
    let gone = sqlx::query("DELETE FROM media_sessions WHERE id=$1::uuid")
        .bind(id)
        .execute(db)
        .await?;
    if gone.rows_affected() == 0 {
        return Err(missing(id));
    }
    Ok(())
}
