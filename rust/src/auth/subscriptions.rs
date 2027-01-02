pub(super) mod matching;
pub(super) mod sync;
use super::runtime::Backend;
use super::{Result, internal, store::timestamp};
use axum::{body::Body, http::header, response::Response};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::{PgPool, Row, postgres::PgRow};
use std::{collections::HashSet, net::IpAddr};
use ytmdl_server::{
    apperr::{AppError, Code},
    response::{Meta, RequestId},
};

#[derive(Default, Deserialize)]
struct Snapshot {
    active: HashSet<String>,
    last_result: Option<Value>,
    metadata_names: Option<HashSet<String>>,
    defaults: Option<Defaults>,
    include_appearances: bool,
}
async fn appearances(db: &PgPool) -> Result<bool> {
    let value: Option<String> = sqlx::query_scalar(
        "SELECT value FROM settings WHERE key='subscriptions.include_appearances'",
    )
    .fetch_optional(db)
    .await?;
    Ok(!matches!(
        value.as_deref().map(str::trim),
        Some("0" | "f" | "F" | "false" | "False" | "FALSE")
    ))
}

async fn snapshot(proxy: &Backend, ip: IpAddr, raw: &str, key: Option<&str>) -> Result<Snapshot> {
    super::runtime::snapshot(
        proxy,
        ip,
        raw,
        "/api/v1/subscriptions/runtime/snapshot",
        key,
    )
    .await
}

#[derive(Default, Serialize, Deserialize, PartialEq, Clone)]
#[serde(default)]
pub(super) struct Filter {
    albums: bool,
    singles: bool,
    eps: bool,
    live: bool,
    compilations: bool,
    remixes: bool,
}

impl Filter {
    pub(super) fn primary() -> Self {
        Self {
            albums: true,
            singles: true,
            eps: true,
            ..Default::default()
        }
    }
}
fn encode(row: PgRow, state: &Snapshot) -> Result<Value> {
    let id: String = row.try_get("id")?;
    let appearances: Option<bool> = row.try_get("include_appearances")?;
    let filter = serde_json::from_str::<Filter>(row.try_get("filter_text")?)
        .unwrap_or_else(|_| Filter::primary());
    let priority = match row.try_get::<i32, _>("download_priority")? {
        0 => "low",
        2 => "high",
        3 => "very_high",
        _ => "normal",
    };
    let mut item = json!({
        "id":id,"syncing":state.active.contains(&id),
        "enabled":row.try_get::<bool,_>("enabled")?,
        "auto_download":row.try_get::<bool,_>("auto_download")?,
        "include_appearances":appearances,
        "effective_include_appearances":appearances.unwrap_or(state.include_appearances),
        "download_priority":priority,"release_filter":filter,
    });
    for key in [
        "artist_name",
        "artist_source_id",
        "provider",
        "last_sync_status",
        "last_error",
        "artist_image_url",
    ] {
        let text: &str = row.try_get(key)?;
        if !text.is_empty() || !matches!(key, "last_error" | "artist_image_url") {
            item[key] = json!(text)
        }
    }
    for key in ["created_at", "updated_at", "next_sync_at", "last_sync_at"] {
        if let Some(t) = row.try_get::<Option<DateTime<Utc>>, _>(key)? {
            item[key] = json!(timestamp(t))
        }
    }
    Ok(item)
}

pub(super) async fn handle(
    auth: &super::Auth,
    proxy: &Backend,
    ip: IpAddr,
    raw: &str,
    parts: &axum::http::request::Parts,
    body: Body,
    id: &RequestId,
) -> Result<Response> {
    let db = &auth.db;
    if parts.method == axum::http::Method::PATCH
        && parts.uri.path() == "/api/v1/subscriptions/batch"
    {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Batch {
            ids: Vec<String>,
            patch: Patch,
        }
        let mut batch: Batch = super::decode(&parts.headers, body).await?;
        if batch.ids.is_empty()
            || batch.ids.len() > 5000
            || batch
                .ids
                .iter()
                .any(|id| id.trim().is_empty() || id.len() > 256)
        {
            return Err(AppError::new(
                Code::InvalidRequest,
                "Zwischen 1 und 5.000 Abos auswählen.",
            ));
        }
        batch.ids.sort_unstable();
        batch.ids.dedup();
        let count = batch.ids.len();
        batch.patch.update(db, &batch.ids).await?;
        return Ok(id.ok(json!({"updated":count})));
    }
    if let Some(key) = sync::key(parts.uri.path()) {
        if let Some(data) = auth.start_sync(key, false).await? {
            return Ok(id.data(axum::http::StatusCode::ACCEPTED, data));
        }
        let request = axum::http::Request::from_parts(parts.clone(), body);
        return Ok(proxy
            .forward(std::net::SocketAddr::new(ip, 0), request)
            .await);
    }
    let key = parts
        .uri
        .path()
        .strip_prefix("/api/v1/subscriptions/")
        .unwrap_or_default();
    if parts.method == axum::http::Method::POST {
        if key.is_empty() {
            let input: Create = super::decode(&parts.headers, body).await?;
            input.validate()?;
            return input
                .save(db, snapshot(proxy, ip, raw, None).await?, id)
                .await;
        }
        let payload = super::decode_with_limit(&parts.headers, body, 8 << 20).await?;
        let names = snapshot(proxy, ip, raw, None)
            .await?
            .metadata_names
            .ok_or_else(internal)?;
        return transfer::import(db, payload, names, key == "import/apply", id).await;
    }
    if !key.is_empty() {
        if parts.method == axum::http::Method::DELETE {
            let mut tx = db.begin().await?;
            super::jobs::require_listener(&mut tx).await?;
            let removed = sqlx::query("DELETE FROM artist_subscriptions WHERE id=$1")
                .bind(key)
                .execute(&mut *tx)
                .await?;
            if removed.rows_affected() == 0 {
                return Err(AppError::new(
                    Code::SubscriptionNotFound,
                    "Subscription does not exist.",
                ));
            }
            sqlx::query("SELECT pg_notify('ytmdl_subscription_deleted',$1)")
                .bind(key)
                .execute(&mut *tx)
                .await?;
            tx.commit().await?;
            auth.syncs.forget(key).await;
            return Ok(id.no_content());
        }
        let changing = parts.method == axum::http::Method::PATCH;
        let patch = if changing {
            Some(super::decode::<Patch>(&parts.headers, body).await?)
        } else {
            None
        };
        // A report is published only after its database update commits. Read
        // it first so a finished report can never accompany a stale pending row.
        let local = matches!(proxy, Backend::Local(_));
        let state = if local {
            let mut state = Snapshot {
                include_appearances: appearances(db).await?,
                ..Default::default()
            };
            auth.syncs.merge(&mut state, Some(key)).await;
            Some(state)
        } else if changing {
            Some(snapshot(proxy, ip, raw, None).await?)
        } else {
            None
        };
        let row=if let Some(patch)=patch {patch.apply(db,key).await?}else{
            sqlx::query("SELECT *,release_filter::text AS filter_text FROM artist_subscriptions WHERE id=$1").bind(key).fetch_optional(db).await?
        }.ok_or_else(||AppError::new(Code::SubscriptionNotFound,"Subscription does not exist."))?;
        let mut state = match state {
            Some(state) => state,
            None if auth.syncs_provider(row.try_get("provider")?) => Snapshot {
                include_appearances: appearances(db).await?,
                ..Default::default()
            },
            None => snapshot(proxy, ip, raw, Some(key)).await?,
        };
        if !local {
            auth.syncs.merge(&mut state, Some(key)).await;
        }
        let sub = encode(row, &state)?;
        if changing {
            return Ok(id.ok(sub));
        }
        let mut data = json!({"subscription":sub});
        if let Some(result) = state.last_result {
            data["last_result"] = result;
        }
        return Ok(id.ok(data));
    }
    let query = parts.uri.query().unwrap_or_default();
    let param = |key: &str| {
        url::form_urlencoded::parse(query.as_bytes())
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.trim().to_owned())
            .unwrap_or_default()
    };
    let number = |key: &str, default: i64, min: i64, message: &str| -> Result<i64> {
        let text = param(key);
        if text.is_empty() {
            return Ok(default);
        }
        text.parse().ok().filter(|n| *n >= min).ok_or_else(|| {
            AppError::new(
                Code::InvalidRequest,
                format!("{key} {message}, got {text:?}."),
            )
        })
    };
    let limit = number("limit", 100, 1, "must be a positive number")?.min(500);
    let offset = number("offset", 0, 0, "must not be negative")?;
    let total_requested = matches!(param("include_total").as_str(), "1" | "true");
    let rows=sqlx::query("SELECT id,provider,artist_source_id,artist_name,artist_image_url,enabled,auto_download,
        last_sync_at,next_sync_at,last_sync_status,last_error,created_at,updated_at,release_filter::text AS filter_text,
        download_priority,include_appearances,CASE WHEN $5 THEN count(*) OVER() ELSE 0 END AS matched FROM artist_subscriptions
        WHERE ($1::text='' OR provider=$1) AND ($2::text='' OR artist_source_id=$2)
        ORDER BY artist_name,provider,id LIMIT $3 OFFSET $4")
        .bind(param("provider")).bind(param("artist_source_id")).bind(limit).bind(offset).bind(total_requested).fetch_all(db);
    let rows = rows.await?;
    let total = if let Some(row) = rows.first() {
        row.try_get::<i64, _>("matched")?
    } else if total_requested && offset > 0 {
        sqlx::query_scalar("SELECT count(*) FROM artist_subscriptions WHERE ($1::text='' OR provider=$1) AND ($2::text='' OR artist_source_id=$2)").bind(param("provider")).bind(param("artist_source_id")).fetch_one(db).await?
    } else {
        0
    };
    let mut state = if auth.native_sync()
        && rows.iter().all(|r| {
            r.try_get::<&str, _>("provider")
                .is_ok_and(|p| auth.syncs_provider(p))
        }) {
        Snapshot {
            include_appearances: appearances(db).await?,
            ..Default::default()
        }
    } else {
        snapshot(proxy, ip, raw, None).await?
    };
    auth.syncs.merge(&mut state, None).await;
    let items = rows
        .into_iter()
        .map(|row| encode(row, &state))
        .collect::<Result<Vec<_>>>()?;
    let meta = Meta {
        count: items.len(),
        total: total as usize,
        limit: limit as usize,
        offset: offset as usize,
    };
    Ok(id.list(items, meta))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Patch {
    enabled: Option<bool>,
    auto_download: Option<bool>,
    release_filter: Option<Filter>,
    download_priority: Option<String>,
    #[serde(default, deserialize_with = "appearance")]
    include_appearances: Option<Option<bool>>,
}
fn appearance<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> std::result::Result<Option<Option<bool>>, D::Error> {
    Option::<bool>::deserialize(d).map(Some)
}
impl Patch {
    async fn apply(self, db: &PgPool, key: &str) -> Result<Option<PgRow>> {
        Ok(self.update(db, &[key.to_owned()]).await?.pop())
    }
    async fn update(self, db: &PgPool, keys: &[String]) -> Result<Vec<PgRow>> {
        let priority = self
            .download_priority
            .as_deref()
            .map(|p| {
                rank(p).ok_or_else(|| AppError::new(Code::InvalidRequest, "Invalid priority."))
            })
            .transpose()?;
        if priority.is_none()
            && self.enabled.is_none()
            && self.auto_download.is_none()
            && self.release_filter.is_none()
            && self.include_appearances.is_none()
        {
            return Err(AppError::new(Code::InvalidRequest, "No fields supplied."));
        }
        let mut tx = db.begin().await?;
        // Lock in stable order so overlapping selections cannot deadlock.
        let locked = sqlx::query_scalar::<_, String>(
            "SELECT id FROM artist_subscriptions WHERE id=ANY($1) ORDER BY id FOR UPDATE",
        )
        .bind(keys)
        .fetch_all(&mut *tx)
        .await?;
        if locked.len() != keys.len() {
            return Err(AppError::new(
                Code::SubscriptionNotFound,
                "Subscription does not exist.",
            ));
        }
        let rows=sqlx::query("UPDATE artist_subscriptions SET enabled=coalesce($1,enabled),
            auto_download=coalesce($2,auto_download),release_filter=coalesce($3::text::jsonb,release_filter),
            download_priority=coalesce($4,download_priority),include_appearances=CASE WHEN $5 THEN $6 ELSE include_appearances END,
            updated_at=now() WHERE id=ANY($7) RETURNING *,release_filter::text AS filter_text")
        .bind(self.enabled).bind(self.auto_download).bind(self.release_filter.map(|f|serde_json::to_string(&f)).transpose().map_err(|_|internal())?).bind(priority)
        .bind(self.include_appearances.is_some()).bind(self.include_appearances.flatten()).bind(keys).fetch_all(&mut *tx).await?;
        if rows.len() != keys.len() {
            return Err(internal());
        }
        tx.commit().await?;
        Ok(rows)
    }
}

pub(super) async fn export(db: &PgPool, id: &RequestId) -> Result<Response> {
    let rows=sqlx::query("SELECT artist_name,provider,artist_source_id,artist_image_url,enabled,auto_download,
        release_filter::text AS filter_text,download_priority,include_appearances FROM artist_subscriptions ORDER BY artist_name,provider,id").fetch_all(db).await?;
    let mut subs = Vec::with_capacity(rows.len());
    for row in rows {
        let name = row.try_get::<&str, _>("artist_name")?.trim();
        let filter =
            serde_json::from_str::<Filter>(row.try_get("filter_text")?).unwrap_or_default();
        let priority = match row.try_get::<i32, _>("download_priority")? {
            0 => "low",
            2 => "high",
            3 => "very_high",
            _ => "normal",
        };
        let mut item = json!({"artist_name":if name.is_empty(){"Unknown Artist"}else{name},
            "provider":row.try_get::<&str,_>("provider")?,"artist_source_id":row.try_get::<&str,_>("artist_source_id")?,
            "enabled":row.try_get::<bool,_>("enabled")?,"auto_download":row.try_get::<bool,_>("auto_download")?,
            "release_filter":if filter.albums||filter.eps||filter.singles||filter.live||filter.compilations||filter.remixes{filter}else{Filter::primary()},
            "download_priority":priority});
        let image: &str = row.try_get("artist_image_url")?;
        if !image.is_empty() {
            item["artist_image_url"] = json!(image);
        }
        if let Some(v) = row.try_get::<Option<bool>, _>("include_appearances")? {
            item["include_appearances"] = json!(v);
        }
        subs.push(item);
    }
    let now = Utc::now();
    let mut response=id.ok(json!({"format":"ytmdl-subscriptions","version":1,"exported_at":timestamp(now),"subscriptions":subs}));
    response.headers_mut().insert(
        header::CONTENT_DISPOSITION,
        format!(
            "attachment; filename=\"ytmdl-subscriptions-{}.json\"",
            now.date_naive()
        )
        .parse()
        .map_err(|_| internal())?,
    );
    Ok(response)
}
mod transfer;

#[derive(Deserialize)]
struct Defaults {
    auto_download: bool,
    download_priority: String,
    release_filter: Filter,
}
#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Create {
    provider: String,
    artist_source_id: String,
    artist_name: String,
    artist_image_url: String,
    auto_download: Option<bool>,
    download_priority: Option<String>,
    release_filter: Option<Filter>,
    include_appearances: Option<bool>,
}
pub(super) fn rank(priority: &str) -> Option<i32> {
    match priority {
        "low" => Some(0),
        "normal" => Some(1),
        "high" => Some(2),
        "very_high" | "urgent" => Some(3),
        _ => None,
    }
}
impl Create {
    fn validate(&self) -> Result<()> {
        if self.provider.trim().is_empty() || self.artist_source_id.trim().is_empty() {
            return Err(AppError::new(
                Code::InvalidRequest,
                "Provider and artist source ID are required.",
            ));
        }
        Ok(())
    }
    async fn save(self, db: &PgPool, state: Snapshot, id: &RequestId) -> Result<Response> {
        if !state
            .metadata_names
            .as_ref()
            .ok_or_else(internal)?
            .contains(&self.provider)
        {
            return Err(AppError::new(
                Code::ProviderNotFound,
                "Unknown metadata provider.",
            ));
        }
        let defaults = state.defaults.as_ref().ok_or_else(internal)?;
        let priority = self
            .download_priority
            .as_deref()
            .and_then(rank)
            .or_else(|| rank(&defaults.download_priority))
            .unwrap_or(0);
        let filter = self
            .release_filter
            .as_ref()
            .filter(|f| **f != Filter::default())
            .unwrap_or(&defaults.release_filter);
        let filter = if *filter == Filter::default() {
            Filter::primary()
        } else {
            filter.clone()
        };
        let row=sqlx::query("INSERT INTO artist_subscriptions
          (id,provider,artist_source_id,artist_name,artist_image_url,enabled,auto_download,next_sync_at,
           last_sync_status,created_at,updated_at,release_filter,download_priority,include_appearances)
          VALUES ($1,$2,$3,coalesce(nullif($4::text,''),'Unknown Artist'),$5,true,$6,now(),'pending',now(),now(),$7::text::jsonb,$8,$9)
          ON CONFLICT (provider,artist_source_id) DO UPDATE SET
            artist_name=coalesce(nullif($4::text,''),artist_subscriptions.artist_name),
            artist_image_url=coalesce(nullif($5::text,''),artist_subscriptions.artist_image_url),
            updated_at=excluded.updated_at RETURNING *,release_filter::text AS filter_text")
        .bind(uuid::Uuid::new_v4().simple().to_string()).bind(self.provider).bind(self.artist_source_id.trim()).bind(self.artist_name.trim())
        .bind(self.artist_image_url.trim()).bind(self.auto_download.unwrap_or(defaults.auto_download))
        .bind(serde_json::to_string(&filter).map_err(|_|internal())?).bind(priority).bind(self.include_appearances).fetch_one(db).await?;
        let location = format!("/api/v1/subscriptions/{}", row.try_get::<&str, _>("id")?);
        let mut response = id.created(encode(row, &state)?);
        response
            .headers_mut()
            .insert(header::LOCATION, location.parse().map_err(|_| internal())?);
        Ok(response)
    }
}
