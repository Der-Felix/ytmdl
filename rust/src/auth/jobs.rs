use super::{
    Result, internal,
    store::{Session, timestamp},
};
use axum::{http::Uri, response::Response};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::{PgPool, Row, postgres::PgRow};
use ytmdl_server::{
    apperr::{AppError, Code},
    response::{Meta, RequestId},
};

pub fn matches(path: &str) -> bool {
    path == "/api/v1/jobs"
        || path
            .strip_prefix("/api/v1/jobs/")
            .is_some_and(|p| p != "summary" && !p.contains('/'))
}
fn invalid() -> AppError {
    AppError::new(Code::InvalidRequest, "Ungültiger Auftragsfilter.")
}
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Announcement {
    date: String,
    source: String,
    checked_at: String,
}
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Options {
    #[serde(skip_serializing_if = "Option::is_none")]
    release_announcement: Option<Announcement>,
    release_filter: super::subscriptions::Filter,
    skip_existing: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    copies_only: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    release_id: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    origin: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    canonical_artist_id: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    artist_source_id: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    artist_name: String,
}

fn dates(row: &PgRow, item: &mut Value) -> Result<()> {
    for name in ["created_at", "updated_at", "started_at", "finished_at"] {
        if let Some(t) = row.try_get::<Option<DateTime<Utc>>, _>(name)? {
            item[name] = json!(timestamp(t))
        }
    }
    for name in ["error_message", "error_code"] {
        let text: &str = row.try_get(name)?;
        if !text.is_empty() {
            item[name] = json!(text)
        }
    }
    Ok(())
}
fn job(row: PgRow, user: &Session) -> Result<Value> {
    let own = row.try_get::<Option<&str>, _>("created_by")? == Some(&user.user.id);
    let admin = user.user.role == "admin";
    let priority = match row.try_get::<i32, _>("priority")? {
        0 => "low",
        2 => "high",
        3 => "very_high",
        _ => "normal",
    };
    let options =
        serde_json::from_str::<Options>(row.try_get("options")?).unwrap_or_else(|_| Options {
            skip_existing: true,
            release_filter: super::subscriptions::Filter::primary(),
            ..Default::default()
        });
    let mut result = json!({"can_manage":own||admin,"own":own,"priority":priority,"paused":row.try_get::<bool,_>("paused")?,"options":options});
    if admin
        && let Some(name) = row
            .try_get::<Option<&str>, _>("creator")?
            .filter(|s| !s.is_empty())
    {
        result["created_by_name"] = json!(name);
    }
    for key in [
        "id",
        "type",
        "status",
        "label",
        "metadata_provider",
        "media_provider",
        "target_id",
    ] {
        result[key] = json!(row.try_get::<&str, _>(key)?)
    }
    for key in ["total", "completed", "skipped", "failed"] {
        result[key] = json!(row.try_get::<i64, _>(key)?)
    }
    dates(&row, &mut result)?;
    Ok(result)
}
fn item(row: PgRow) -> Result<Value> {
    // Whitelist the public Track fields. Stored provider additions stay private.
    let raw: Value = serde_json::from_str(row.try_get("track")?).map_err(|_| internal())?;
    let mut track = json!({"artists":serde_json::from_value::<Option<Vec<String>>>(raw["artists"].clone()).map_err(|_|internal())?});
    for key in [
        "id",
        "title",
        "album",
        "album_artist",
        "source_provider",
        "source_id",
        "source_url",
    ] {
        track[key] = json!(raw[key].as_str().unwrap_or_default())
    }
    for key in [
        "track_number",
        "track_total",
        "disc_number",
        "disc_total",
        "duration_ms",
        "year",
    ] {
        track[key] = json!(raw[key].as_i64().unwrap_or_default())
    }
    for key in [
        "isrc",
        "lyrics_state",
        "lyrics_provider",
        "lyrics_checked_at",
        "cover_url",
        "release_id",
        "release_type",
    ] {
        if let Some(value) = raw[key].as_str().filter(|v| !v.is_empty()) {
            track[key] = json!(value)
        }
    }
    if raw["compilation"] == true {
        track["compilation"] = json!(true)
    }
    let mut out = json!({"track":track,"match_score":row.try_get::<f64,_>("match_score")?});
    for key in ["id", "job_id", "label", "status"] {
        out[key] = json!(row.try_get::<&str, _>(key)?)
    }
    for key in ["position", "attempts", "max_attempts"] {
        out[key] = json!(row.try_get::<i32, _>(key)?)
    }
    for key in [
        "track_id",
        "file_id",
        "media_provider",
        "media_id",
        "media_url",
        "staging_relpath",
        "staged_sha256",
    ] {
        if let Some(value) = row
            .try_get::<Option<&str>, _>(key)?
            .filter(|s| !s.is_empty())
        {
            out[key] = json!(value)
        }
    }
    let size: i64 = row.try_get("staged_size")?;
    if size != 0 {
        out["staged_size"] = json!(size)
    }
    if let Some(t) = row.try_get::<Option<DateTime<Utc>>, _>("next_retry_at")? {
        out["next_retry_at"] = json!(timestamp(t))
    }
    dates(&row, &mut out)?;
    Ok(out)
}

pub async fn read(db: &PgPool, s: &Session, uri: &Uri, id: &RequestId) -> Result<Response> {
    let key = uri.path().strip_prefix("/api/v1/jobs/").unwrap_or_default();
    let param = |name: &str| {
        url::form_urlencoded::parse(if key.is_empty() {
            uri.query().unwrap_or_default().as_bytes()
        } else {
            b""
        })
        .find(|(k, _)| k == name)
        .map(|(_, v)| v.trim().to_owned())
        .unwrap_or_default()
    };
    let number = |name: &str, default: i64, min: i64| match param(name).as_str() {
        "" => Ok(default),
        v => v
            .parse::<i64>()
            .ok()
            .filter(|n| *n >= min)
            .ok_or_else(invalid),
    };
    let limit = number("limit", 50, 1)?.min(200);
    let offset = number("offset", 0, 0)?;
    let view = param("view");
    let status = param("status");
    let kind = param("type");
    if !matches!(
        view.as_str(),
        "" | "all" | "active" | "queued" | "paused" | "done" | "failed"
    ) || !matches!(kind.as_str(), "" | "artist" | "release" | "track")
        || !matches!(
            status.as_str(),
            "" | "queued"
                | "resolving_artist"
                | "resolving_releases"
                | "resolving_tracks"
                | "deduplicating"
                | "matching"
                | "downloading"
                | "tagging"
                | "finalizing"
                | "retry_wait"
                | "waiting_for_storage"
                | "waiting_for_space"
                | "completed"
                | "failed"
                | "cancelled"
        )
    {
        return Err(invalid());
    }
    let priority = match param("priority").as_str() {
        "" => -1,
        "low" => 0,
        "normal" => 1,
        "high" => 2,
        "very_high" | "urgent" => 3,
        _ => return Err(invalid()),
    };
    let mut tx = db.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
        .execute(&mut *tx)
        .await?;
    macro_rules! filtered{
        ($start:literal,$end:literal,$select:expr)=>{sqlx::query(concat!($start," FROM jobs WHERE ($1='' OR id=$1) AND ($2='' OR type=$2)
            AND ($3='' OR status=$3) AND ($4=-1 OR priority=$4) AND CASE $5
            WHEN 'active' THEN status NOT IN ('completed','cancelled','failed','queued')
            WHEN 'queued' THEN status='queued'
            WHEN 'paused' THEN paused AND status NOT IN ('completed','failed','cancelled')
            WHEN 'done' THEN status IN ('completed','cancelled') WHEN 'failed' THEN status='failed' ELSE true END ",$end,$select))
            .bind(key).bind(&kind).bind(&status).bind(priority).bind(&view)};
    }
    let rows = filtered!(
        "WITH page AS (SELECT *",
        "ORDER BY created_at DESC,id DESC LIMIT $6 OFFSET $7)
",
        include_str!("job_page.sql")
    )
    .bind(limit.min(100))
    .bind(offset)
    .fetch_all(&mut *tx)
    .await?;
    let mut list = rows
        .into_iter()
        .map(|row| job(row, s))
        .collect::<Result<Vec<_>>>()?;
    let response = if key.is_empty() {
        let total: i64 = filtered!("SELECT count(*)", "", "")
            .fetch_one(&mut *tx)
            .await?
            .try_get(0)?;
        let meta = Meta {
            count: list.len(),
            total: total as usize,
            limit: limit as usize,
            offset: offset as usize,
        };
        id.list(list, meta)
    } else {
        let job = list
            .pop()
            .ok_or_else(|| AppError::new(Code::JobNotFound, "Auftrag nicht gefunden."))?;
        let rows = sqlx::query(concat!(include_str!("job_items.sql"), " ORDER BY position"))
            .bind(key)
            .fetch_all(&mut *tx)
            .await?;
        let items = rows.into_iter().map(item).collect::<Result<Vec<_>>>()?;
        id.ok(json!({"job":job,"items":items,"summary":{"total":job["total"],"completed":job["completed"],"failed":job["failed"],"skipped":job["skipped"]}}))
    };
    tx.commit().await?;
    Ok(response)
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct History {
    older_than_days: i32,
    statuses: Vec<String>,
}
pub async fn clear(
    db: &PgPool,
    s: &Session,
    parts: &axum::http::request::Parts,
    body: axum::body::Body,
    id: &RequestId,
) -> Result<Response> {
    let bytes = axum::body::to_bytes(body, 1 << 20)
        .await
        .map_err(|_| invalid())?;
    let History {
        older_than_days,
        mut statuses,
    } = if bytes.is_empty() {
        History::default()
    } else {
        super::decode(&parts.headers, bytes.into()).await?
    };
    let param = |name: &str| {
        url::form_urlencoded::parse(parts.uri.query().unwrap_or_default().as_bytes())
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.trim().to_owned())
            .unwrap_or_default()
    };
    let mut days = match older_than_days {
        0 => 30,
        d if d >= 7 => d,
        _ => return Err(invalid()),
    };
    let raw = param("older_than_days");
    if !raw.is_empty() {
        days = raw.parse().ok().filter(|d| *d >= 7).ok_or_else(invalid)?;
    }
    if days > 2000000 {
        return Err(invalid());
    }
    if statuses.is_empty() {
        let raw = param("statuses");
        statuses = if raw.is_empty() {
            vec!["completed".into(), "cancelled".into()]
        } else {
            raw.split(',').map(|s| s.trim().to_owned()).collect()
        };
    }
    if statuses
        .iter()
        .any(|s| !matches!(s.as_str(), "completed" | "cancelled" | "failed"))
    {
        return Err(invalid());
    }
    let mut tx = db.begin().await?;
    if sqlx::query("SELECT id FROM users WHERE id=$1 AND role='admin' AND enabled FOR SHARE")
        .bind(&s.user.id)
        .fetch_optional(&mut *tx)
        .await?
        .is_none()
    {
        return Err(AppError::new(Code::Forbidden, "Admin required."));
    }
    let (jobs,items):(i64,i64)=sqlx::query_as("WITH candidates AS MATERIALIZED (
        SELECT id FROM jobs WHERE created_at<now()-($1::int*interval '24 hours') AND status=ANY($2::text[]) ORDER BY id FOR UPDATE
    ), deleted AS (DELETE FROM jobs j USING candidates c WHERE j.id=c.id RETURNING j.id)
    SELECT count(DISTINCT d.id),count(i.id) FROM deleted d LEFT JOIN job_items i ON i.job_id=d.id")
    .bind(days).bind(statuses).fetch_one(&mut *tx).await?;
    tx.commit().await?;
    Ok(id.ok(json!({"deleted_jobs":jobs,"deleted_items":items})))
}

use axum::http::{Method, request::Parts};
pub fn control_key<'a>(method: &Method, path: &'a str) -> Option<&'a str> {
    let tail = path.strip_prefix("/api/v1/jobs/")?;
    let key = match *method {
        Method::PATCH => tail,
        Method::DELETE if tail != "history" => tail,
        Method::POST if tail.ends_with("/retry") => {
            let (key, child) = tail.strip_suffix("/retry")?.split_once("/items/")?;
            if child.is_empty() || child.contains('/') {
                return None;
            }
            key
        }
        Method::POST => tail
            .strip_suffix("/pause")
            .or_else(|| tail.strip_suffix("/resume"))
            .or_else(|| tail.strip_suffix("/retry-failed"))?,
        _ => return None,
    };
    (!key.is_empty() && !key.contains('/')).then_some(key)
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Control {
    priority: Option<String>,
    paused: Option<bool>,
}
pub async fn control(
    db: &PgPool,
    s: &Session,
    parts: &Parts,
    body: axum::body::Body,
    id: &RequestId,
) -> Result<Response> {
    let key = control_key(&parts.method, parts.uri.path()).ok_or_else(invalid)?;
    let input = if parts.method == Method::PATCH {
        super::decode::<Control>(&parts.headers, body).await
    } else {
        Ok(Control {
            priority: None,
            paused: match parts.uri.path().rsplit('/').next() {
                Some("pause") if parts.method == Method::POST => Some(true),
                Some("resume") if parts.method == Method::POST => Some(false),
                _ => None,
            },
        })
    };
    let mut tx = db.begin().await?;
    let allowed: bool = sqlx::query_scalar(
        "SELECT u.enabled AND (u.role='admin' OR j.created_by IS NOT DISTINCT FROM u.id)
        FROM jobs j CROSS JOIN users u WHERE j.id=$1 AND u.id=$2 FOR UPDATE OF j FOR SHARE OF u",
    )
    .bind(key)
    .bind(&s.user.id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| AppError::new(Code::JobNotFound, "Auftrag nicht gefunden."))?;
    if !allowed {
        return Err(AppError::new(
            Code::Forbidden,
            "Keine Berechtigung für diesen Auftrag.",
        ));
    }
    let input = input?;
    let rank: Option<i32> = match input.priority.as_deref() {
        Some("low") => Some(0),
        Some("normal") => Some(1),
        Some("high") => Some(2),
        Some("very_high" | "urgent") => Some(3),
        None if input.paused.is_some() || parts.method != Method::PATCH => None,
        _ => return Err(invalid()),
    };
    require_listener(&mut tx).await?;
    let mut change = json!({"id":key,"priority":rank.is_some(),"pause":input.paused.is_some()});
    let path = parts.uri.path();
    let mut retried = None;
    let mut single = None;
    if parts.method == Method::DELETE {
        cancel(&mut tx, key).await?;
        change["cancel"] = json!(true);
    } else if parts.method == Method::POST
        && (path.ends_with("/retry") || path.ends_with("/retry-failed"))
    {
        let target = path
            .strip_suffix("/retry")
            .and_then(|v| v.rsplit('/').next());
        let n = retry(&mut tx, key, target).await?;
        change["retry"] = json!(true);
        if let Some(target) = target {
            change["item"] = json!(target);
            single = Some(item(
                sqlx::query(concat!(include_str!("job_items.sql"), " AND id=$2"))
                    .bind(key)
                    .bind(target)
                    .fetch_one(&mut *tx)
                    .await?,
            )?);
        } else {
            retried = Some(n);
        }
    } else {
        sqlx::query("UPDATE jobs SET priority=coalesce($2,priority),paused=coalesce($3,paused),updated_at=clock_timestamp() WHERE id=$1")
        .bind(key).bind(rank).bind(input.paused).execute(&mut *tx).await?;
    }
    let response = if let Some(row) = single {
        row
    } else {
        let row = sqlx::query(concat!(
            "WITH page AS (SELECT * FROM jobs WHERE id=$1) ",
            include_str!("job_page.sql")
        ))
        .bind(key)
        .fetch_one(&mut *tx)
        .await?;
        let job = job(row, s)?;
        if let Some(n) = retried {
            json!({"job":job,"retried":n,"skipped":0})
        } else {
            job
        }
    };
    sqlx::query("SELECT pg_notify('ytmdl_job_controls',$1)")
        .bind(change.to_string())
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(id.ok(response))
}

async fn retry(conn: &mut sqlx::PgConnection, key: &str, target: Option<&str>) -> Result<u64> {
    let n = sqlx::query(
        "UPDATE job_items SET status='pending',attempts=0,error_code='',error_message='',
        next_retry_at=NULL,updated_at=clock_timestamp()
        WHERE job_id=$1 AND (($2::text IS NULL AND status='failed') OR
        (id=$2 AND status IN('failed','retry_wait')))",
    )
    .bind(key)
    .bind(target)
    .execute(&mut *conn)
    .await?
    .rows_affected();
    if n == 0 {
        if target.is_some() {
            return Err(AppError::new(
                Code::InvalidRequest,
                "The item is not in a retryable state.",
            ));
        }
        return Ok(0);
    }
    sqlx::query("UPDATE jobs SET status='queued',error_code='',error_message='',updated_at=clock_timestamp(),finished_at=NULL
        WHERE id=$1 AND status IN('failed','completed','cancelled')").bind(key).execute(conn).await?;
    Ok(n)
}
async fn cancel(conn: &mut sqlx::PgConnection, key: &str) -> Result<()> {
    let n=sqlx::query("UPDATE jobs SET status='cancelled',error_code='JOB_CANCELLED',error_message='The job was cancelled.',
        updated_at=now(),started_at=CASE WHEN status='queued' THEN coalesce(started_at,now()) ELSE started_at END,finished_at=now()
        WHERE id=$1 AND status NOT IN('completed','cancelled','failed')").bind(key).execute(&mut *conn).await?.rows_affected();
    if n == 0 {
        return Err(AppError::new(
            Code::InvalidRequest,
            "The job has already finished.",
        ));
    }
    sqlx::query("UPDATE job_items SET status='cancelled',updated_at=now(),finished_at=coalesce(finished_at,now())
        WHERE job_id=$1 AND status NOT IN('completed','failed','skipped','cancelled')").bind(key).execute(&mut *conn).await?;
    sqlx::query("UPDATE jobs SET (completed,failed,skipped)=(SELECT count(*) FILTER(WHERE status='completed'),
        count(*) FILTER(WHERE status='failed'),count(*) FILTER(WHERE status='skipped') FROM job_items WHERE job_id=$1)
        WHERE id=$1").bind(key).execute(conn).await?;
    Ok(())
}

pub(super) async fn require_listener(conn: &mut sqlx::PgConnection) -> Result<()> {
    let listening:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM pg_locks WHERE locktype='advisory'
        AND database=(SELECT oid FROM pg_database WHERE datname=current_database()) AND classid=192701 AND objid=1 AND objsubid=2 AND mode='ShareLock' AND granted)").fetch_one(conn).await?;
    if !listening {
        return Err(internal());
    }
    Ok(())
}
#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Blocked {
    include_zero_score_matches: bool,
    include_no_audio_formats: bool,
}

pub(super) async fn blocked(
    db: &PgPool,
    s: &Session,
    parts: &Parts,
    body: axum::body::Body,
    id: &RequestId,
) -> Result<Response> {
    let bytes = axum::body::to_bytes(body, 1 << 20)
        .await
        .map_err(|_| invalid())?;
    let options: Blocked = if bytes.is_empty() {
        Blocked::default()
    } else {
        super::decode(&parts.headers, bytes.into()).await?
    };
    let mut tx = db.begin().await?;
    if sqlx::query("SELECT id FROM users WHERE id=$1 AND role='admin' AND enabled FOR SHARE")
        .bind(&s.user.id)
        .fetch_optional(&mut *tx)
        .await?
        .is_none()
    {
        return Err(AppError::new(Code::Forbidden, "Admin required."));
    }
    require_listener(&mut tx).await?;
    let codes = [
        Code::SessionBotChallenge,
        Code::SessionAuthFailed,
        Code::SessionRateLimited,
        Code::SessionUnavailable,
        Code::ProviderRateLimited,
        Code::ToolExtractionBroken,
    ]
    .map(Code::as_str);
    let patterns = [
        "No usable audio format for candidate:%",
        "Keine der % passenden Quellen bot eine nutzbare Tonspur.%",
        "Keine der % passenden Quellen konnte aufgelöst werden.%",
    ];
    let (items,jobs):(i64,i64)=sqlx::query_as("WITH eligible AS MATERIALIZED (
        SELECT id,job_id FROM job_items WHERE status='failed' AND (error_code=ANY($1::text[]) OR
        ($2 AND error_code='MATCH_FAILED' AND error_message LIKE '%(best score 0.0, required %') OR
        ($3 AND error_code='TRACK_NOT_FOUND' AND error_message LIKE ANY($4::text[])))
    ), locked AS MATERIALIZED (
        SELECT id FROM jobs WHERE id IN (SELECT job_id FROM eligible) ORDER BY id FOR UPDATE
    ), reset AS (
        UPDATE job_items i SET status='pending',attempts=0,error_code='',error_message='',next_retry_at=NULL,updated_at=now()
        FROM eligible e JOIN locked l ON e.job_id=l.id WHERE i.id=e.id AND i.job_id=l.id AND i.status='failed' RETURNING i.job_id
    ), requeued AS (
        UPDATE jobs SET status='queued',error_code='',error_message='',updated_at=now(),finished_at=NULL
        WHERE id IN(SELECT job_id FROM reset) AND status IN('completed','cancelled','failed')
    ) SELECT count(*),count(DISTINCT job_id) FROM reset")
    .bind(codes.as_slice()).bind(options.include_zero_score_matches).bind(options.include_no_audio_formats).bind(patterns.as_slice()).fetch_one(&mut *tx).await?;
    sqlx::query(r#"SELECT pg_notify('ytmdl_job_controls','{"wake":true}')"#)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(id.ok(json!({"items":items,"jobs":jobs})))
}
pub(super) mod admission;
