use super::{Result, cookies, internal};
use chrono::{DateTime, Utc};
use serde::Serialize;
use sqlx::{PgPool, Row, postgres::PgRow};
use ytmdl_server::apperr::{AppError, Code};

// Go marshals UTC time with RFC3339Nano, dropping trailing fractional zeros.
pub(super) fn timestamp(value: DateTime<Utc>) -> String {
    let full = value.to_rfc3339_opts(chrono::SecondsFormat::Nanos, true);
    let trimmed = full
        .trim_end_matches('Z')
        .trim_end_matches('0')
        .trim_end_matches('.');
    format!("{trimmed}Z")
}

#[derive(Serialize)]
pub struct User {
    pub id: String,
    username: String,
    display_name: String,
    pub role: String,
    enabled: bool,
    created_at: String,
    updated_at: String,
    last_login_at: Option<String>,
}
impl User {
    pub(super) fn read(row: &PgRow) -> Result<Self> {
        Ok(Self {
            id: row.try_get("id")?,
            username: row.try_get("username")?,
            display_name: row.try_get("display_name")?,
            role: row.try_get("role")?,
            enabled: row.try_get("enabled")?,
            created_at: timestamp(row.try_get("created_at")?),
            updated_at: timestamp(row.try_get("updated_at")?),
            last_login_at: row
                .try_get::<Option<DateTime<Utc>>, _>("last_login_at")?
                .map(timestamp),
        })
    }
}
pub struct Session {
    pub id: String,
    pub user: User,
}

pub async fn verify(db: &PgPool, raw: &str) -> Result<Option<Session>> {
    if raw.len() != 64 || !raw.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Ok(None);
    }
    let row=sqlx::query("SELECT s.id AS sid, s.expires_at < now() OR s.last_seen_at < now()-interval '168 hours' AS expired,
        s.last_seen_at < now()-interval '15 minutes' AS touch,
        u.id,u.username,u.display_name,u.role,u.enabled,u.created_at,u.updated_at,u.last_login_at
        FROM sessions s JOIN users u ON u.id=s.user_id WHERE s.token_hash=$1")
        .bind(cookies::hash(raw)).fetch_optional(db).await?;
    let Some(row) = row else { return Ok(None) };
    let user = User::read(&row)?;
    let id: String = row.try_get("sid")?;
    if !user.enabled || row.try_get::<bool, _>("expired")? {
        sqlx::query("DELETE FROM sessions WHERE id=$1 AND (expires_at < now() OR last_seen_at < now()-interval '168 hours' OR NOT EXISTS (SELECT 1 FROM users WHERE id=sessions.user_id AND enabled))")
        .bind(id).execute(db).await?;
        return Ok(None);
    }
    if row.try_get::<bool, _>("touch")? {
        sqlx::query("UPDATE sessions SET last_seen_at=now() WHERE id=$1 AND last_seen_at < now()-interval '15 minutes'")
        .bind(&id).execute(db).await?;
    }
    Ok(Some(Session { id, user }))
}

pub async fn start(
    db: &PgPool,
    user_id: &str,
    verified_hash: &str,
    agent: &str,
    ip: &str,
    raw: &str,
) -> Result<User> {
    let mut tx = db.begin().await?;
    // Refuse to mint a session if the password or account changed during Argon2.
    let row = sqlx::query(
        "UPDATE users SET last_login_at=now() WHERE id=$1 AND enabled AND password_hash=$2
        RETURNING id,username,display_name,role,enabled,created_at,updated_at,last_login_at",
    )
    .bind(user_id)
    .bind(verified_hash)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(super::unauthorized)?;
    let user = User::read(&row)?;
    insert_session(&mut tx, user_id, agent, ip, raw).await?;
    tx.commit().await?;
    Ok(user)
}

pub async fn rename(db: &PgPool, user: &User, name: &str) -> Result<User> {
    let name = name.trim();
    if name.is_empty() {
        return Err(AppError::new(
            Code::InvalidRequest,
            "Der Anzeigename darf nicht leer sein.",
        ));
    }
    if name.len() > 64 {
        return Err(AppError::new(
            Code::InvalidRequest,
            "Der Anzeigename darf maximal 64 Zeichen lang sein.",
        ));
    }
    let row=sqlx::query("UPDATE users SET display_name=$1,updated_at=now() WHERE id=$2 AND enabled RETURNING id,username,display_name,role,enabled,created_at,updated_at,last_login_at")
        .bind(name).bind(&user.id).fetch_one(db).await?;
    User::read(&row)
}

#[derive(Serialize)]
pub struct Summary {
    id: String,
    user_agent: String,
    ip_address: String,
    created_at: String,
    expires_at: String,
    last_seen_at: String,
    is_current: bool,
}
pub async fn sessions(db: &PgPool, current: &Session) -> Result<Vec<Summary>> {
    let rows=sqlx::query("SELECT id,user_agent,ip_address,created_at,expires_at,last_seen_at FROM sessions WHERE user_id=$1 ORDER BY last_seen_at DESC")
        .bind(&current.user.id).fetch_all(db).await?;
    rows.iter()
        .map(|r| {
            let id: String = r.try_get("id")?;
            Ok(Summary {
                is_current: id == current.id,
                id,
                user_agent: r.try_get("user_agent")?,
                ip_address: r.try_get("ip_address")?,
                created_at: timestamp(r.try_get("created_at")?),
                expires_at: timestamp(r.try_get("expires_at")?),
                last_seen_at: timestamp(r.try_get("last_seen_at")?),
            })
        })
        .collect()
}
pub async fn revoke(db: &PgPool, current: &Session, target: &str) -> Result<()> {
    let owner: Option<String> = sqlx::query_scalar("SELECT user_id FROM sessions WHERE id=$1")
        .bind(target)
        .fetch_optional(db)
        .await?;
    match owner {
        None => {
            return Err(AppError::new(
                Code::SessionNotFound,
                "Sitzung wurde nicht gefunden.",
            ));
        }
        Some(owner) if owner != current.user.id => {
            return Err(AppError::new(
                Code::Forbidden,
                "Keine Berechtigung für diese Sitzung.",
            ));
        }
        _ => {}
    }
    sqlx::query("DELETE FROM sessions WHERE id=$1 AND user_id=$2")
        .bind(target)
        .bind(&current.user.id)
        .execute(db)
        .await?;
    Ok(())
}
pub async fn revoke_others(db: &PgPool, current: &Session) -> Result<()> {
    sqlx::query("DELETE FROM sessions WHERE user_id=$1 AND id<>$2")
        .bind(&current.user.id)
        .bind(&current.id)
        .execute(db)
        .await?;
    Ok(())
}
pub async fn change_password(
    db: &PgPool,
    current: &Session,
    old: String,
    new: String,
) -> Result<()> {
    super::password::validate(&new)?;
    let hash: String =
        sqlx::query_scalar("SELECT password_hash FROM users WHERE id=$1 AND enabled")
            .bind(&current.user.id)
            .fetch_one(db)
            .await?;
    if !super::password::verify(old, hash.clone()).await? {
        return Err(AppError::new(
            Code::InvalidCredentials,
            "Das aktuelle Passwort ist nicht korrekt.",
        ));
    }
    let next = super::password::hash(new).await?;
    let mut tx = db.begin().await?;
    let updated=sqlx::query("UPDATE users SET password_hash=$1,updated_at=now() WHERE id=$2 AND password_hash=$3 AND enabled
        AND EXISTS(SELECT 1 FROM sessions WHERE id=$4 AND user_id=$2)")
        .bind(next).bind(&current.user.id).bind(hash).bind(&current.id).execute(&mut *tx).await?;
    if updated.rows_affected() != 1 {
        return Err(internal());
    }
    sqlx::query("DELETE FROM sessions WHERE user_id=$1 AND id<>$2")
        .bind(&current.user.id)
        .bind(&current.id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(())
}

pub async fn insert_session(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    user_id: &str,
    agent: &str,
    ip: &str,
    raw: &str,
) -> Result<()> {
    sqlx::query("INSERT INTO sessions(id,user_id,token_hash,user_agent,ip_address,created_at,expires_at,last_seen_at)
        VALUES ($1,$2,$3,$4,$5,now(),now()+interval '720 hours',now())")
        .bind(uuid::Uuid::new_v4().simple().to_string()).bind(user_id).bind(cookies::hash(raw)).bind(agent).bind(ip).execute(&mut **tx).await?;
    Ok(())
}
