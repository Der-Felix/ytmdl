use super::super::{
    Auth, Result, decode, internal, runtime,
    store::Session,
    subscriptions::{Filter, rank},
    unauthorized,
};
use super::{job, require_listener};
use axum::{
    body::Body,
    http::{StatusCode, header, request::Parts},
    response::Response,
};
use serde::Deserialize;
use serde_json::json;
use std::net::IpAddr;
use ytmdl_server::{
    apperr::{AppError, Code},
    response::RequestId,
};

#[derive(Deserialize)]
struct Policy {
    accepting: bool,
    max_waiting: i64,
    skip_existing: bool,
    metadata: Vec<String>,
    media: Vec<String>,
}
#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Input {
    provider: String,
    media_provider: String,
    priority: Option<String>,
    skip_existing: Option<bool>,
    track_id: Option<String>,
    artist_id: Option<String>,
    release_id: Option<String>,
    release_filter: Option<Filter>,
}
fn invalid() -> AppError {
    AppError::new(Code::InvalidRequest, "Ungültige Auftragsdaten.")
}
impl Input {
    fn target(&self, kind: &str) -> Result<&str> {
        match kind {
            "artist"
                if self.track_id.is_none()
                    && self.release_id.is_none()
                    && self.release_filter.as_ref() != Some(&Filter::default()) =>
            {
                self.artist_id.as_deref()
            }
            "release"
                if self.track_id.is_none()
                    && self.artist_id.is_none()
                    && self.release_filter.is_none() =>
            {
                self.release_id.as_deref()
            }
            "track" if self.artist_id.is_none() && self.release_filter.is_none() => {
                self.track_id.as_deref()
            }
            _ => None,
        }
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .ok_or_else(invalid)
    }
}
pub(in crate::auth) fn redownload_key(path: &str) -> Option<&str> {
    path.strip_prefix("/api/v1/library/tracks/")?
        .strip_suffix("/redownload")
        .filter(|s| !s.is_empty() && !s.contains('/'))
}
async fn origin(conn: &mut sqlx::PgConnection, key: &str) -> Result<(Input, String)> {
    use sqlx::Row;
    let row = sqlx::query(
        "SELECT title,artists_json::text AS artists,release_id FROM tracks WHERE id=$1 FOR UPDATE",
    )
    .bind(key)
    .fetch_optional(&mut *conn)
    .await?
    .ok_or_else(|| AppError::new(Code::TrackNotFound, "Titel nicht gefunden."))?;
    let (provider,target)=sqlx::query_as::<_,(String,String)>("SELECT provider,source_id FROM track_sources WHERE track_id=$1 AND kind='metadata' ORDER BY provider,source_id LIMIT 1 FOR SHARE")
 .bind(key).fetch_optional(&mut *conn).await?.ok_or_else(invalid)?;
    if provider.trim().is_empty() || target.trim().is_empty() {
        return Err(invalid());
    }
    let title: String = row.try_get("title")?;
    let title = if title.trim().is_empty() {
        "Unknown Title"
    } else {
        title.trim()
    };
    let artists = serde_json::from_str::<Vec<String>>(row.try_get("artists")?).unwrap_or_default();
    let artist = artists
        .iter()
        .map(|s| s.trim())
        .find(|s| !s.is_empty())
        .unwrap_or("Unknown Artist");
    Ok((
        Input {
            provider,
            track_id: Some(target),
            release_id: row.try_get("release_id")?,
            ..Default::default()
        },
        format!("{artist} - {title}"),
    ))
}
pub(in crate::auth) async fn create(
    auth: &Auth,
    s: &Session,
    ip: IpAddr,
    raw: &str,
    parts: &Parts,
    body: Body,
    id: &RequestId,
) -> Result<Response> {
    let path = parts.uri.path();
    let redownload = redownload_key(path);
    let kind = if redownload.is_some() {
        "track"
    } else {
        path.rsplit('/').next().ok_or_else(invalid)?
    };
    let request = if redownload.is_none() {
        let input: Input = decode(&parts.headers, body).await?;
        input.target(kind)?;
        Some(input)
    } else {
        None
    };
    let policy: Policy = runtime::snapshot(
        auth.scheduler.as_ref().ok_or_else(internal)?,
        ip,
        raw,
        "/api/v1/jobs/runtime/admission",
        None,
    )
    .await?;
    if !policy.accepting {
        return Err(AppError::new(
            Code::ShuttingDown,
            "Die Warteschlange wird beendet.",
        ));
    }
    let provider = |name: &str, names: &[String]| -> Result<String> {
        if name.is_empty() {
            return Ok(names.first().cloned().unwrap_or_default());
        }
        names
            .iter()
            .find(|n| n.as_str() == name)
            .cloned()
            .ok_or_else(|| AppError::new(Code::ProviderNotFound, "Unbekannter Anbieter."))
    };
    let mut tx = auth.db.begin().await?;
    let (input, label) = match (redownload, request) {
        (Some(key), _) => origin(&mut tx, key).await?,
        (_, Some(input)) => {
            let label = format!("{kind} {}", input.target(kind)?);
            (input, label)
        }
        _ => return Err(invalid()),
    };
    let target = input.target(kind)?;
    if kind == "track" {
        sqlx::query("SELECT pg_advisory_xact_lock(192702,hashtext($1))")
            .bind(target)
            .execute(&mut *tx)
            .await?;
        if redownload.is_some() && sqlx::query_scalar::<_,bool>("SELECT EXISTS(SELECT 1 FROM jobs WHERE type='track' AND target_id=$1 AND status NOT IN ('completed','failed','cancelled'))").bind(target).fetch_one(&mut *tx).await?{
            return Err(AppError::new(Code::AlreadyExists,"Für diesen Titel läuft bereits ein Auftrag."))
        }
    }
    let metadata = provider(&input.provider, &policy.metadata)?;
    if metadata.is_empty() {
        return Err(AppError::new(
            Code::ProviderNotFound,
            "Kein Metadatenanbieter.",
        ));
    }
    let media = provider(&input.media_provider, &policy.media)?;
    let priority = input.priority.as_deref().and_then(rank).unwrap_or(2);
    let mut options = json!({"release_filter":input.release_filter.clone().unwrap_or_else(Filter::primary),
        "skip_existing":input.skip_existing.unwrap_or(policy.skip_existing),"origin":"manual"});
    if kind == "track"
        && let Some(release) = input
            .release_id
            .as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty())
    {
        options["release_id"] = json!(release);
    }
    let role: String =
        sqlx::query_scalar("SELECT role FROM users WHERE id=$1 AND enabled FOR NO KEY UPDATE")
            .bind(&s.user.id)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or_else(unauthorized)?;
    if role != "admin" && policy.max_waiting > 0 {
        let waiting: i64 = sqlx::query_scalar(include_str!(
            "../../../../backend/internal/database/repository/waiting_jobs.sql"
        ))
        .bind(&s.user.id)
        .fetch_one(&mut *tx)
        .await?;
        if waiting >= policy.max_waiting {
            return Err(AppError::new(
                Code::JobLimitReached,
                format!(
                    "Maximal {} wartende Aufträge pro Konto.",
                    policy.max_waiting
                ),
            ));
        }
    }
    require_listener(&mut tx).await?;
    let key = uuid::Uuid::new_v4().simple().to_string();
    let row=sqlx::query(concat!("WITH page AS (INSERT INTO jobs(id,type,status,label,metadata_provider,media_provider,target_id,options_json,priority,created_by,created_at,updated_at)
        VALUES($1,$2,'queued',$3,$4,$5,$6,$7::text::jsonb,$8,$9,now(),now()) RETURNING *) ",include_str!("../job_page.sql")))
        .bind(&key).bind(kind).bind(label).bind(metadata).bind(media).bind(target).bind(options.to_string()).bind(priority).bind(&s.user.id).fetch_one(&mut *tx).await?;
    let data = job(row, s)?;
    sqlx::query("SELECT pg_notify('ytmdl_job_controls',$1)")
        .bind(json!({"id":key,"created":true}).to_string())
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    if redownload.is_some() {
        return Ok(id.ok(data));
    }
    let mut response = id.data(StatusCode::ACCEPTED, data);
    response.headers_mut().insert(
        header::LOCATION,
        format!("/api/v1/jobs/{key}")
            .parse()
            .map_err(|_| internal())?,
    );
    Ok(response)
}
