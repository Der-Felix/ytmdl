//! SQL for the job lifecycle. Every state change checks the stored state, so a
//! worker can never revive work that was cancelled meanwhile.
use super::{
    Origin, Plan, Result,
    state::{self, ItemStatus, Status},
};
use serde_json::Value;
use sqlx::{PgConnection, PgPool, Row, postgres::PgRow};
use std::{collections::HashMap, time::Duration};
use ytmdl_server::apperr::{AppError, Code};

#[derive(Clone, Debug)]
pub struct Job {
    pub id: String,
    /// `artist`, `release` or `track`.
    pub kind: String,
    pub status: Status,
    pub label: String,
    /// 0 is low, 3 is very high.
    pub priority: i32,
    pub paused: bool,
    pub metadata_provider: String,
    pub media_provider: String,
    pub target_id: String,
    pub options: Value,
    pub total: i32,
    pub completed: i32,
    pub failed: i32,
    pub skipped: i32,
    pub(super) error_code: String,
}
impl Job {
    /// Jobs from before the origin was stored: only subscriptions queued
    /// releases automatically, so artist and track jobs are manual.
    pub fn origin(&self) -> Origin {
        match self.options["origin"].as_str() {
            Some("manual") => Origin::Manual,
            Some("subscription") => Origin::Subscription,
            _ if self.kind != "release" => Origin::Manual,
            _ => Origin::Subscription,
        }
    }
    pub(super) fn priority_name(&self) -> &'static str {
        match self.priority {
            0 => "low",
            2 => "high",
            3 => "very_high",
            _ => "normal",
        }
    }
    pub(super) fn summary(&self) -> Value {
        serde_json::json!({"total":self.total,"completed":self.completed,"failed":self.failed,"skipped":self.skipped})
    }
}

#[derive(Clone, Debug)]
pub struct Item {
    pub id: String,
    pub job_id: String,
    pub position: i32,
    pub status: ItemStatus,
    pub label: String,
    pub track: Value,
    /// Attempts spent before this one.
    pub attempts: i32,
    pub max_attempts: i32,
    pub staging_relpath: String,
    pub staged_size: i64,
    pub staged_sha256: String,
}

/// What the scheduler needs to know about an item.
pub(super) struct Entry {
    pub id: String,
    pub status: ItemStatus,
    pub staged: bool,
    pub due: bool,
    pub error_code: String,
    pub error_message: String,
}

fn damaged() -> AppError {
    AppError::new(Code::Internal, "A stored job could not be decoded.")
}
fn read_job(row: &PgRow) -> Result<Job> {
    Ok(Job {
        id: row.try_get("id")?,
        kind: row.try_get("type")?,
        status: Status::from_wire(row.try_get("status")?).ok_or_else(damaged)?,
        label: row.try_get("label")?,
        priority: row.try_get("priority")?,
        paused: row.try_get("paused")?,
        metadata_provider: row.try_get("metadata_provider")?,
        media_provider: row.try_get("media_provider")?,
        target_id: row.try_get("target_id")?,
        options: serde_json::from_str(row.try_get("options")?).map_err(|_| damaged())?,
        total: row.try_get("total")?,
        completed: row.try_get("completed")?,
        failed: row.try_get("failed")?,
        skipped: row.try_get("skipped")?,
        error_code: row.try_get("error_code")?,
    })
}
fn read_item(row: &PgRow) -> Result<Item> {
    Ok(Item {
        id: row.try_get("id")?,
        job_id: row.try_get("job_id")?,
        position: row.try_get("position")?,
        status: ItemStatus::from_wire(row.try_get("status")?).ok_or_else(damaged)?,
        label: row.try_get("label")?,
        track: serde_json::from_str(row.try_get("track")?).map_err(|_| damaged())?,
        attempts: row.try_get("attempts")?,
        max_attempts: row.try_get("max_attempts")?,
        staging_relpath: row.try_get("staging_relpath")?,
        staged_size: row.try_get("staged_size")?,
        staged_sha256: row.try_get("staged_sha256")?,
    })
}

macro_rules! job_columns {
    () => {
        "id,type,status,label,priority,paused,metadata_provider,media_provider,target_id,
         options_json::text AS options,total,completed,failed,skipped,error_code"
    };
}
macro_rules! item_columns {
    () => {
        "id,job_id,position,status,label,track_json::text AS track,attempts,max_attempts,
         staging_relpath,staged_size,staged_sha256"
    };
}

pub(super) async fn settings(db: &PgPool) -> Result<HashMap<String, String>> {
    Ok(
        sqlx::query_as::<_, (String, String)>("SELECT key,value FROM settings")
            .fetch_all(db)
            .await?
            .into_iter()
            .collect(),
    )
}

/// Return everything a process left mid-flight to a startable state. Attempts,
/// staged files and waiting items stay as they are.
pub(super) async fn reset_interrupted(db: &PgPool) -> Result<()> {
    let mut tx = db.begin().await?;
    sqlx::query(
        "UPDATE jobs SET status='queued',error_code='',error_message='',updated_at=now()
        WHERE status NOT IN ('queued','completed','failed','cancelled')",
    )
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "UPDATE job_items SET status='pending',started_at=NULL,updated_at=now()
        WHERE status IN ('matching','downloading','tagging','finalizing')",
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// Unpaused open jobs whose tracks are still unknown.
pub(super) async fn unresolved(db: &PgPool) -> Result<Vec<String>> {
    Ok(sqlx::query_scalar(
        "SELECT id FROM jobs j WHERE NOT paused AND status NOT IN ('completed','failed','cancelled')
        AND NOT EXISTS (SELECT 1 FROM job_items i WHERE i.job_id=j.id)
        ORDER BY priority DESC,created_at,id",
    )
    .fetch_all(db)
    .await?)
}

/// Those of `ids` that are stored as finished. Unknown IDs are left out.
pub(super) async fn ended_items(db: &PgPool, ids: &[String]) -> Result<Vec<String>> {
    Ok(sqlx::query_scalar(
        "SELECT id FROM job_items WHERE id=ANY($1)
        AND status IN ('completed','failed','skipped','cancelled')",
    )
    .bind(ids)
    .fetch_all(db)
    .await?)
}
pub(super) async fn cancelled_items(db: &PgPool, job: &str) -> Result<Vec<String>> {
    Ok(
        sqlx::query_scalar("SELECT id FROM job_items WHERE job_id=$1 AND status='cancelled'")
            .bind(job)
            .fetch_all(db)
            .await?,
    )
}
pub(super) async fn cancelled_jobs(db: &PgPool, ids: Vec<String>) -> Result<Vec<String>> {
    Ok(
        sqlx::query_scalar("SELECT id FROM jobs WHERE id=ANY($1) AND status='cancelled'")
            .bind(ids)
            .fetch_all(db)
            .await?,
    )
}

pub(super) async fn job(db: &PgPool, id: &str) -> Result<Option<Job>> {
    sqlx::query(concat!("SELECT ", job_columns!(), " FROM jobs WHERE id=$1"))
        .bind(id)
        .fetch_optional(db)
        .await?
        .map(|row| read_job(&row))
        .transpose()
}
pub(super) async fn item(db: &PgPool, id: &str) -> Result<Option<Item>> {
    sqlx::query(concat!(
        "SELECT ",
        item_columns!(),
        " FROM job_items WHERE id=$1"
    ))
    .bind(id)
    .fetch_optional(db)
    .await?
    .map(|row| read_item(&row))
    .transpose()
}
pub(super) async fn has_items(db: &PgPool, job: &str) -> Result<bool> {
    Ok(
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM job_items WHERE job_id=$1)")
            .bind(job)
            .fetch_one(db)
            .await?,
    )
}

/// Open, unpaused jobs in dispatch order.
pub(super) async fn queue(db: &PgPool) -> Result<Vec<Job>> {
    sqlx::query(concat!(
        "SELECT ",
        job_columns!(),
        " FROM jobs WHERE status NOT IN ('completed','failed','cancelled') AND NOT paused
        ORDER BY priority DESC,created_at,id"
    ))
    .fetch_all(db)
    .await?
    .iter()
    .map(read_job)
    .collect()
}
pub(super) async fn entries(db: &PgPool, jobs: Vec<String>) -> Result<HashMap<String, Vec<Entry>>> {
    let rows = sqlx::query(
        "SELECT id,job_id,status,staged_sha256<>'' AS staged,error_code,error_message,
        next_retry_at IS NULL OR next_retry_at<=now() AS due
        FROM job_items WHERE job_id=ANY($1) ORDER BY job_id,position",
    )
    .bind(jobs)
    .fetch_all(db)
    .await?;
    let mut all = HashMap::<String, Vec<Entry>>::new();
    for row in rows {
        all.entry(row.try_get("job_id")?).or_default().push(Entry {
            id: row.try_get("id")?,
            status: ItemStatus::from_wire(row.try_get("status")?).ok_or_else(damaged)?,
            staged: row.try_get("staged")?,
            due: row.try_get("due")?,
            error_code: row.try_get("error_code")?,
            error_message: row.try_get("error_message")?,
        });
    }
    Ok(all)
}

/// Lock an open job for a state change.
async fn lock_open(conn: &mut PgConnection, id: &str) -> Result<Option<Job>> {
    let row = sqlx::query(concat!(
        "SELECT ",
        job_columns!(),
        " FROM jobs WHERE id=$1 FOR UPDATE"
    ))
    .bind(id)
    .fetch_optional(conn)
    .await?;
    let job = row.map(|row| read_job(&row)).transpose()?;
    Ok(job.filter(|job| !job.status.terminal()))
}
async fn write(
    conn: &mut PgConnection,
    job: &mut Job,
    next: Status,
    error: (&str, &str),
) -> Result<()> {
    sqlx::query(
        "UPDATE jobs SET started_at=CASE WHEN status='queued' AND $2<>'queued' THEN coalesce(started_at,now()) ELSE started_at END,
        status=$2,error_code=$3,error_message=$4,updated_at=now(),
        finished_at=CASE WHEN $5 THEN now() ELSE finished_at END WHERE id=$1",
    )
    .bind(&job.id)
    .bind(next.as_str())
    .bind(error.0)
    .bind(error.1)
    .bind(next.terminal())
    .execute(conn)
    .await?;
    job.status = next;
    job.error_code = error.0.into();
    Ok(())
}

/// Move an open job to another state. `None` when the move is not allowed.
pub(super) async fn set_status(
    db: &PgPool,
    id: &str,
    next: Status,
    error: (&str, &str),
) -> Result<Option<Job>> {
    let mut tx = db.begin().await?;
    let Some(mut job) = lock_open(&mut tx, id).await? else {
        return Ok(None);
    };
    if !job.status.can_become(next) {
        return Ok(None);
    }
    write(&mut tx, &mut job, next, error).await?;
    tx.commit().await?;
    Ok(Some(job))
}

/// Store the resolved tracks. `None` when the job ended meanwhile.
pub(super) async fn add_items(db: &PgPool, id: &str, plan: &Plan) -> Result<Option<Job>> {
    let mut tx = db.begin().await?;
    let Some(mut job) = lock_open(&mut tx, id).await? else {
        return Ok(None);
    };
    let ids: Vec<_> = plan
        .tracks
        .iter()
        .map(|_| uuid::Uuid::new_v4().simple().to_string())
        .collect();
    let tracks: Vec<_> = plan.tracks.iter().map(|t| t.track.to_string()).collect();
    let labels: Vec<_> = plan.tracks.iter().map(|t| t.label.as_str()).collect();
    sqlx::query(
        "INSERT INTO job_items(id,job_id,position,status,track_json,label,max_attempts,created_at,updated_at)
        SELECT t.id,$1,(t.n-1)::int,'pending',t.track::jsonb,t.label,5,now(),now()
        FROM unnest($2::text[],$3::text[],$4::text[]) WITH ORDINALITY AS t(id,track,label,n)",
    )
    .bind(id)
    .bind(&ids)
    .bind(tracks)
    .bind(labels)
    .execute(&mut *tx)
    .await?;
    job.total = ids.len().try_into().map_err(|_| damaged())?;
    if let Some(label) = &plan.label {
        job.label.clone_from(label);
    }
    sqlx::query("UPDATE jobs SET total=$2,label=$3 WHERE id=$1")
        .bind(id)
        .bind(job.total)
        .bind(&job.label)
        .execute(&mut *tx)
        .await?;
    let next = if ids.is_empty() {
        Status::Completed
    } else {
        Status::Matching
    };
    write(&mut tx, &mut job, next, ("", "")).await?;
    tx.commit().await?;
    Ok(Some(job))
}

/// End an open job and cancel what is left of it.
pub(super) async fn end_job(
    db: &PgPool,
    id: &str,
    next: Status,
    error: (&str, &str),
) -> Result<Option<Job>> {
    let mut tx = db.begin().await?;
    let Some(mut job) = lock_open(&mut tx, id).await? else {
        return Ok(None);
    };
    sqlx::query(
        "UPDATE job_items SET status='cancelled',updated_at=now(),finished_at=coalesce(finished_at,now())
        WHERE job_id=$1 AND status NOT IN ('completed','failed','skipped','cancelled')",
    )
    .bind(id)
    .execute(&mut *tx)
    .await?;
    write(&mut tx, &mut job, next, error).await?;
    tx.commit().await?;
    Ok(Some(job))
}

/// Close a job whose items have all ended. The lock keeps a concurrent retry
/// from being overwritten.
pub(super) async fn finalize(db: &PgPool, id: &str) -> Result<Option<(Job, String)>> {
    let mut tx = db.begin().await?;
    let Some(mut job) = lock_open(&mut tx, id).await? else {
        return Ok(None);
    };
    let rows: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT status,error_code,error_message FROM job_items WHERE job_id=$1 ORDER BY position",
    )
    .bind(id)
    .fetch_all(&mut *tx)
    .await?;
    let items = rows
        .iter()
        .map(|(s, c, m)| Some((ItemStatus::from_wire(s)?, c.as_str(), m.as_str())))
        .collect::<Option<Vec<_>>>()
        .ok_or_else(damaged)?;
    let (next, code, message) = state::derive(items.iter().copied());
    if !next.terminal() {
        return Ok(None);
    }
    let count = |status| items.iter().filter(|(s, ..)| *s == status).count() as i32;
    job.completed = count(ItemStatus::Completed);
    job.failed = count(ItemStatus::Failed);
    job.skipped = count(ItemStatus::Skipped);
    sqlx::query("UPDATE jobs SET completed=$2,failed=$3,skipped=$4 WHERE id=$1")
        .bind(id)
        .bind(job.completed)
        .bind(job.failed)
        .bind(job.skipped)
        .execute(&mut *tx)
        .await?;
    write(&mut tx, &mut job, next, (code, message)).await?;
    tx.commit().await?;
    Ok(Some((job, message.to_owned())))
}

/// Fields a worker changes. Empty fields keep the stored value, except the
/// error, which always describes the new state.
#[derive(Default)]
pub(super) struct Change<'a> {
    pub status: Option<ItemStatus>,
    pub provider: &'a str,
    pub media_id: &'a str,
    pub media_url: &'a str,
    pub score: f64,
    pub track_id: Option<&'a str>,
    pub file_id: Option<&'a str>,
    pub attempts: Option<i32>,
    pub retry_in: Option<Duration>,
    pub clear_retry: bool,
    pub staged: Option<(&'a str, i64, &'a str)>,
    pub error: (&'a str, &'a str),
}
/// Returns false when the item already ended or is gone.
pub(super) async fn update_item(db: &PgPool, id: &str, change: &Change<'_>) -> Result<bool> {
    let (path, size, hash) = change
        .staged
        .map_or((None, None, None), |(p, s, h)| (Some(p), Some(s), Some(h)));
    let done = sqlx::query(
        "UPDATE job_items SET
        started_at=CASE WHEN status='pending' THEN coalesce(started_at,now()) ELSE started_at END,
        status=coalesce($2,status),
        media_provider=coalesce(nullif($3,''),media_provider),media_id=coalesce(nullif($4,''),media_id),
        media_url=coalesce(nullif($5,''),media_url),
        match_score=CASE WHEN $6>0 THEN $6 ELSE match_score END,
        track_id=coalesce($7,track_id),file_id=coalesce($8,file_id),attempts=coalesce($9,attempts),
        next_retry_at=CASE WHEN $10 THEN NULL ELSE coalesce(now()+$11*interval '1 second',next_retry_at) END,
        staging_relpath=coalesce($12,staging_relpath),staged_size=coalesce($13,staged_size),
        staged_sha256=coalesce($14,staged_sha256),error_code=$15,error_message=$16,updated_at=now(),
        finished_at=CASE WHEN $17 THEN now() ELSE finished_at END
        WHERE id=$1 AND status NOT IN ('completed','failed','skipped','cancelled')",
    )
    .bind(id)
    .bind(change.status.map(ItemStatus::as_str))
    .bind(change.provider)
    .bind(change.media_id)
    .bind(change.media_url)
    .bind(change.score)
    .bind(change.track_id)
    .bind(change.file_id)
    .bind(change.attempts)
    .bind(change.clear_retry)
    .bind(change.retry_in.map(|d| d.as_secs_f64()))
    .bind(path)
    .bind(size)
    .bind(hash)
    .bind(change.error.0)
    .bind(change.error.1)
    .bind(change.status.is_some_and(ItemStatus::terminal))
    .execute(db)
    .await?;
    Ok(done.rows_affected() == 1)
}

pub(super) async fn wake_session_waiters(db: &PgPool) -> Result<u64> {
    Ok(sqlx::query(
        "UPDATE job_items SET next_retry_at=now(),updated_at=now() WHERE status='retry_wait'
        AND error_code='SESSION_UNAVAILABLE' AND (next_retry_at IS NULL OR next_retry_at>now())",
    )
    .execute(db)
    .await?
    .rows_affected())
}
