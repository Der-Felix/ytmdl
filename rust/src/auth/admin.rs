use super::{
    Result, decode, password,
    store::{Session, User},
};
use axum::{
    body::Body,
    http::{Method, request::Parts},
    response::Response,
};
use serde::Deserialize;
use sqlx::{PgPool, Row};
use ytmdl_server::{
    apperr::{AppError, Code},
    response::{Meta, RequestId},
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Create {
    username: String,
    #[serde(default)]
    display_name: String,
    password: String,
    role: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Update {
    role: Option<String>,
    enabled: Option<bool>,
    display_name: Option<String>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Reset {
    password: String,
}

fn absent() -> AppError {
    AppError::new(Code::UserNotFound, "Benutzer wurde nicht gefunden.")
}
fn invalid(message: &str) -> AppError {
    AppError::new(Code::InvalidRequest, message)
}
fn role(value: &str) -> Result<()> {
    if !matches!(value, "admin" | "user") {
        return Err(invalid("Ungültige Benutzerrolle."));
    }
    Ok(())
}

pub fn matches(method: &Method, path: &str) -> bool {
    if matches!(
        path,
        "/api/v1/library/trash" | "/api/v1/library/audio-analysis"
    ) {
        return *method == Method::GET;
    }
    let Some(tail) = path.strip_prefix("/api/v1/users") else {
        return false;
    };
    if tail.is_empty() || tail == "/" {
        return matches!(*method, Method::GET | Method::POST);
    }
    let Some(target) = tail.strip_prefix('/') else {
        return false;
    };
    match target.split_once('/') {
        None => matches!(*method, Method::GET | Method::PATCH | Method::DELETE),
        Some((id, "reset-password")) => !id.is_empty() && *method == Method::POST,
        _ => false,
    }
}

async fn list(db: &PgPool, parts: &Parts, id: &RequestId) -> Result<Response> {
    let query = parts.uri.query().unwrap_or_default();
    let number = |key: &str| {
        url::form_urlencoded::parse(query.as_bytes())
            .find(|(k, _)| k == key)
            .and_then(|(_, v)| v.parse::<i64>().ok())
    };
    let limit = number("limit").filter(|v| *v > 0).unwrap_or(50).min(200);
    let offset = number("offset").unwrap_or(0).max(0);
    let total: i64 = sqlx::query_scalar("SELECT count(*) FROM users")
        .fetch_one(db)
        .await?;
    let rows=sqlx::query("SELECT id,username,display_name,role,enabled,created_at,updated_at,last_login_at FROM users ORDER BY created_at ASC LIMIT $1 OFFSET $2")
        .bind(limit).bind(offset).fetch_all(db).await?;
    let users = rows.iter().map(User::read).collect::<Result<Vec<_>>>()?;
    let meta = Meta {
        count: users.len(),
        total: total as usize,
        limit: limit as usize,
        offset: offset as usize,
    };
    Ok(id.list(users, meta))
}

enum Mutation {
    Create(Create, String),
    Update(Update),
    Reset(String),
    Delete,
}

async fn mutation(parts: &Parts, body: Body, target: &str) -> Result<Mutation> {
    match parts.method {
        Method::DELETE => Ok(Mutation::Delete),
        Method::PATCH => {
            let mut input: Update = decode(&parts.headers, body).await?;
            if let Some(value) = &input.role {
                role(value)?
            }
            if let Some(name) = &mut input.display_name {
                *name = name.trim().into();
                if name.is_empty() {
                    return Err(invalid("Der Anzeigename darf nicht leer sein."));
                }
                if name.len() > 64 {
                    return Err(invalid(
                        "Der Anzeigename darf maximal 64 Zeichen lang sein.",
                    ));
                }
            }
            Ok(Mutation::Update(input))
        }
        Method::POST if target.is_empty() => {
            let mut input: Create = decode(&parts.headers, body).await?;
            input.username = username(&input.username)?;
            password::validate(&input.password)?;
            role(&input.role)?;
            let hash = password::hash(std::mem::take(&mut input.password)).await?;
            Ok(Mutation::Create(input, hash))
        }
        Method::POST => {
            let input: Reset = decode(&parts.headers, body).await?;
            password::validate(&input.password)?;
            Ok(Mutation::Reset(password::hash(input.password).await?))
        }
        _ => unreachable!(),
    }
}

pub async fn handle(
    db: &PgPool,
    actor: &Session,
    parts: &Parts,
    body: Body,
    id: &RequestId,
) -> Result<Response> {
    match parts.uri.path() {
        "/api/v1/library/trash" => return trash(db, parts, id).await,
        "/api/v1/library/audio-analysis" => return analysis(db, id).await,
        _ => {}
    }
    let target = parts
        .uri
        .path()
        .trim_start_matches("/api/v1/users")
        .trim_start_matches('/')
        .split('/')
        .next()
        .unwrap_or_default();
    if parts.method == Method::GET {
        if target.is_empty() {
            return list(db, parts, id).await;
        }
        let row=sqlx::query("SELECT id,username,display_name,role,enabled,created_at,updated_at,last_login_at FROM users WHERE id=$1")
            .bind(target).fetch_optional(db).await?.ok_or_else(absent)?;
        return Ok(id.ok(User::read(&row)?));
    }
    let change = mutation(parts, body, target).await?;
    let mut tx = db.begin().await?;
    // Serialize with the original Go repository, including mixed-version requests.
    sqlx::query("SELECT pg_advisory_xact_lock(7311402659003)")
        .execute(&mut *tx)
        .await?;
    let authorized:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM users u JOIN sessions s ON s.user_id=u.id WHERE u.id=$1 AND s.id=$2 AND u.enabled AND u.role='admin' AND s.expires_at>=now() AND s.last_seen_at>=now()-interval '168 hours')")
        .bind(&actor.user.id).bind(&actor.id).fetch_one(&mut *tx).await?;
    if !authorized {
        return Err(super::unauthorized());
    }
    if !target.is_empty() {
        let row = sqlx::query("SELECT role,enabled FROM users WHERE id=$1 FOR UPDATE")
            .bind(target)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or_else(absent)?;
        let removing = match &change {
            Mutation::Delete => true,
            Mutation::Update(u) => u.enabled == Some(false) || u.role.as_deref() == Some("user"),
            _ => false,
        };
        if removing
            && row.try_get::<bool, _>("enabled")?
            && row.try_get::<&str, _>("role")? == "admin"
        {
            let another: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM users WHERE enabled AND role='admin' AND id<>$1)",
            )
            .bind(target)
            .fetch_one(&mut *tx)
            .await?;
            if !another {
                let msg = if matches!(change, Mutation::Delete) {
                    "Der letzte aktive Administrator kann nicht gelöscht werden."
                } else {
                    "Der letzte aktive Administrator kann nicht deaktiviert oder herabgestuft werden."
                };
                return Err(AppError::new(Code::LastAdmin, msg));
            }
        }
    }
    let res = match change {
        Mutation::Create(input, hash) => {
            let name = match input.display_name.trim() {
                "" => &input.username,
                value => value,
            };
            let row=sqlx::query("INSERT INTO users (id,username,display_name,password_hash,role,enabled,created_at,updated_at) VALUES ($1,$2,$3,$4,$5,true,now(),now()) ON CONFLICT DO NOTHING RETURNING id,username,display_name,role,enabled,created_at,updated_at,last_login_at")
              .bind(uuid::Uuid::new_v4().simple().to_string()).bind(&input.username).bind(name).bind(hash).bind(input.role).fetch_optional(&mut *tx).await?
              .ok_or_else(||AppError::new(Code::AlreadyExists,"Ein Benutzer mit diesem Benutzernamen existiert bereits."))?;
            id.created(User::read(&row)?)
        }
        Mutation::Delete => {
            sqlx::query("DELETE FROM users WHERE id=$1")
                .bind(target)
                .execute(&mut *tx)
                .await?;
            id.no_content()
        }
        Mutation::Update(u) => {
            let row=sqlx::query("UPDATE users SET role=coalesce($2,role), enabled=coalesce($3,enabled),display_name=coalesce($4,display_name),updated_at=now() WHERE id=$1 RETURNING id,username,display_name,role,enabled,created_at,updated_at,last_login_at")
                .bind(target).bind(u.role).bind(u.enabled).bind(u.display_name).fetch_one(&mut *tx).await?;
            if u.enabled == Some(false) {
                sqlx::query("DELETE FROM sessions WHERE user_id=$1")
                    .bind(target)
                    .execute(&mut *tx)
                    .await?;
            }
            id.ok(User::read(&row)?)
        }
        Mutation::Reset(hash) => {
            sqlx::query("UPDATE users SET password_hash=$2,updated_at=now() WHERE id=$1")
                .bind(target)
                .bind(hash)
                .execute(&mut *tx)
                .await?;
            sqlx::query("DELETE FROM sessions WHERE user_id=$1")
                .bind(target)
                .execute(&mut *tx)
                .await?;
            id.no_content()
        }
    };
    tx.commit().await?;
    Ok(res)
}

pub(super) fn username(raw: &str) -> Result<String> {
    let name = raw.trim().to_lowercase();
    if !(3..=32).contains(&name.len()) {
        return Err(invalid(
            "Der Benutzername muss zwischen 3 und 32 Zeichen lang sein.",
        ));
    }
    if !name
        .bytes()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_-.".contains(&b))
    {
        return Err(invalid(
            "Der Benutzername darf nur Buchstaben, Ziffern, Unterstriche, Bindestriche und Punkte enthalten.",
        ));
    }
    Ok(name)
}

async fn trash(db: &PgPool, parts: &Parts, id: &RequestId) -> Result<Response> {
    let offset = url::form_urlencoded::parse(parts.uri.query().unwrap_or_default().as_bytes())
        .find(|(k, _)| k == "offset")
        .and_then(|(_, v)| v.parse::<i64>().ok())
        .unwrap_or_default()
        .max(0);
    let rows=sqlx::query("SELECT id,track_id,title,state,created_at,expires_at FROM library_trash
        ORDER BY CASE WHEN state IN ('preparing','restoring') THEN '-infinity'::timestamptz ELSE expires_at END,
        created_at DESC,id DESC LIMIT 20 OFFSET $1").bind(offset).fetch_all(db).await?;
    let mut entries = Vec::with_capacity(rows.len());
    for row in rows {
        entries.push(serde_json::json!({
            "id":row.try_get::<&str,_>("id")?,"track_id":row.try_get::<&str,_>("track_id")?,
            "title":row.try_get::<&str,_>("title")?,"state":row.try_get::<&str,_>("state")?,
            "created_at":super::store::timestamp(row.try_get("created_at")?),
            "expires_at":super::store::timestamp(row.try_get("expires_at")?)
        }));
    }
    Ok(id.ok(entries))
}
async fn analysis(db: &PgPool, id: &RequestId) -> Result<Response> {
    let row=sqlx::query("WITH current_files AS (
        SELECT t.id,a.state FROM tracks t
        JOIN LATERAL (SELECT id,updated_at FROM files WHERE track_id=t.id ORDER BY id LIMIT 1) f ON true
        LEFT JOIN audio_fingerprints a ON a.track_id=t.id AND a.file_id=f.id AND a.file_updated_at=f.updated_at
    )
    SELECT count(*) FILTER(WHERE state IS NULL) AS pending,
           count(*) FILTER(WHERE state='ready') AS ready,
           count(*) FILTER(WHERE state='inconclusive') AS inconclusive,
           count(*) FILTER(WHERE state='failed') AS failed,
           ARRAY(SELECT id FROM current_files WHERE state IS NULL ORDER BY id LIMIT 20) AS next_ids
    FROM current_files").fetch_one(db).await?;
    let mut data = serde_json::json!({"next_ids":row.try_get::<Vec<String>,_>("next_ids")?});
    for key in ["pending", "ready", "inconclusive", "failed"] {
        data[key] = serde_json::json!(row.try_get::<i64, _>(key)?);
    }
    Ok(id.ok(data))
}
