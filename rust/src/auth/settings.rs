pub(crate) mod native;

use super::{
    Auth, Result, decode, internal, runtime,
    subscriptions::{Filter, rank},
};
use axum::{body::Body, http::HeaderMap, response::Response};
use serde_json::{Value, json};
use sqlx::PgConnection;
use std::{collections::HashMap, net::IpAddr, time::Duration};
use ytmdl_server::{
    apperr::{AppError, Code},
    response::RequestId,
};

fn invalid() -> AppError {
    AppError::new(Code::InvalidRequest, "Ungültige Einstellungen.")
}
fn time(s: &str) -> bool {
    let Some((h, m)) = s.split_once(':') else {
        return false;
    };
    h.parse::<u8>().is_ok_and(|v| v < 24) && m.parse::<u8>().is_ok_and(|v| v < 60)
}
fn rate(s: &str) -> bool {
    if s.is_empty() {
        return true;
    }
    let digits = s.strip_suffix(['K', 'k', 'M', 'm', 'G', 'g']).unwrap_or(s);
    !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())
}

// Return only known writable keys. Normalize values before touching storage
// so a bad field at the end cannot leave earlier runtime changes applied.
fn normalize(key: &str, value: &mut Value) -> Result<&'static str> {
    let name = match key {
        "max_workers" if value.as_u64().is_some_and(|v| (1..=16).contains(&v)) => {
            "downloads.max_workers"
        }
        "max_waiting_jobs_per_user" if value.as_u64().is_some_and(|v| v <= 1000) => {
            "downloads.max_waiting_jobs_per_user"
        }
        "match_min_score" if value.as_f64().is_some_and(|v| v > 0.0 && v <= 100.0) => {
            "matching.min_score"
        }
        "subscription_default_release_filter" => {
            let filter: Filter = serde_json::from_value(value.clone()).map_err(|_| invalid())?;
            if filter == Filter::default() {
                return Err(invalid());
            }
            *value = json!(filter);
            "subscriptions.default_release_filter"
        }
        _ if value.is_boolean() => match key {
            "skip_existing" => "downloads.skip_existing",
            "auto_workers" => "downloads.auto_workers",
            "schedule_enabled" => "downloads.schedule_enabled",
            "embed_cover" => "library.embed_cover",
            "write_cover_file" => "library.write_cover_file",
            "lyrics_enabled" => "library.lyrics_enabled",
            "lyrics_write_sidecar" => "library.lyrics_write_sidecar",
            "lyrics_genius_enabled" => "library.lyrics_genius_enabled",
            "complete_releases" => "library.complete_releases",
            "subscription_default_auto_download" => "subscriptions.default_auto_download",
            "subscription_include_appearances" => "subscriptions.include_appearances",
            _ => return Err(invalid()),
        },
        _ => {
            let text = value.as_str().ok_or_else(invalid)?.trim();
            let name = match key {
                "rate_limit" if rate(text) => "downloads.rate_limit",
                "schedule_start" if time(text) => "downloads.schedule_start",
                "schedule_end" if time(text) => "downloads.schedule_end",
                "schedule_timezone" => "downloads.schedule_timezone",
                "subscription_default_priority" if rank(text).is_some() => {
                    "subscriptions.default_priority"
                }
                _ => return Err(invalid()),
            };
            *value = json!(
                if text == "urgent" && key == "subscription_default_priority" {
                    "very_high"
                } else {
                    text
                }
            );
            name
        }
    };
    Ok(name)
}

/// A decoded update: the normalised request fields and the rows they become.
struct Change {
    fields: serde_json::Map<String, Value>,
    values: Vec<(&'static str, String)>,
}
impl Change {
    async fn read(headers: &HeaderMap, body: Body) -> Result<Self> {
        let mut fields: serde_json::Map<String, Value> = decode(headers, body).await?;
        fields.retain(|_, v| !v.is_null());
        if fields.is_empty() {
            return Err(invalid());
        }
        let mut values = Vec::new();
        for (key, value) in &mut fields {
            let name = normalize(key, value)?;
            let text = value
                .as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| value.to_string());
            values.push((name, text));
        }
        Ok(Self { fields, values })
    }
    /// Serialise writers, then check what only the database can answer.
    async fn lock(&self, conn: &mut PgConnection) -> Result<()> {
        sqlx::query("SELECT pg_advisory_xact_lock(192701,3)")
            .execute(&mut *conn)
            .await?;
        if let Some(name) = self.fields.get("schedule_timezone").and_then(Value::as_str)
            && !zone(conn, name).await?
        {
            return Err(invalid());
        }
        Ok(())
    }
    fn schedules(&self) -> bool {
        ["schedule_start", "schedule_end", "schedule_enabled"]
            .iter()
            .any(|key| self.fields.contains_key(*key))
    }
}

async fn zone(conn: &mut PgConnection, name: &str) -> Result<bool> {
    Ok(matches!(name, "" | "Local" | "UTC")
        || sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT 1 FROM pg_timezone_names WHERE name=$1)",
        )
        .bind(name)
        .fetch_one(conn)
        .await?)
}

/// Whether the schedule would be enabled with an empty window.
fn schedule(
    fields: &serde_json::Map<String, Value>,
    stored: &HashMap<String, String>,
    current: &Value,
) -> bool {
    let effective = |key: &str| {
        if !fields.contains_key(key)
            && let Some(value) = stored.get(&format!("downloads.{key}"))
        {
            return value.clone();
        }
        let v = fields.get(key).unwrap_or(&current[key]);
        v.as_str()
            .map(str::to_owned)
            .unwrap_or_else(|| v.to_string())
    };
    effective("schedule_enabled") == "true"
        && effective("schedule_start") == effective("schedule_end")
}

async fn save(conn: &mut PgConnection, values: Vec<(&'static str, String)>) -> Result<()> {
    let (keys, params): (Vec<_>, Vec<_>) = values.into_iter().unzip();
    sqlx::query(
        "INSERT INTO settings (key,value,updated_at)
        SELECT key,value,now() FROM unnest($1::text[],$2::text[]) AS changed(key,value)
        ON CONFLICT(key) DO UPDATE SET value=excluded.value,updated_at=excluded.updated_at",
    )
    .bind(keys)
    .bind(params)
    .execute(&mut *conn)
    .await?;
    sqlx::query("SELECT pg_notify('ytmdl_settings_changed','')")
        .execute(conn)
        .await?;
    Ok(())
}

/// Update through a running Go backend, which owns the effective values.
pub(super) async fn update(
    auth: &Auth,
    ip: IpAddr,
    raw: &str,
    headers: &HeaderMap,
    body: Body,
    id: &RequestId,
) -> Result<Response> {
    let proxy = auth.scheduler.as_ref().ok_or_else(internal)?;
    let snapshot = || runtime::snapshot::<Value>(proxy, ip, raw, "/api/v1/settings", None);
    let change = Change::read(headers, body).await?;
    let mut tx = auth.db.begin().await?;
    super::jobs::require_listener(&mut tx).await?;
    change.lock(&mut tx).await?;
    if change.schedules() {
        let current = snapshot().await?;
        let stored = sqlx::query_as::<_,(String,String)>(
            "SELECT key,value FROM settings WHERE key IN ('downloads.schedule_enabled','downloads.schedule_start','downloads.schedule_end')")
            .fetch_all(&mut *tx).await?.into_iter().collect();
        if schedule(&change.fields, &stored, &current) {
            return Err(invalid());
        }
    }
    save(&mut tx, change.values).await?;
    tx.commit().await?;
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            let state = snapshot().await?;
            if change.fields.iter().all(|(k, v)| {
                state[k] == *v || (k == "match_min_score" && state[k].as_f64() == v.as_f64())
            }) {
                return Ok(id.ok(state));
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .map_err(|_| internal())?
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_values() {
        for value in ["", "0", "999", "5M", "1k", "20G"] {
            assert!(rate(value))
        }
        for value in ["K", "1.5", "9GiB", "-4"] {
            assert!(!rate(value))
        }
        assert!(time("23:59") && !time("24:00") && !time("11:60"));
    }
}
