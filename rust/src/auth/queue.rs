use super::runtime::Backend;
use super::{Result, internal, runtime};
use axum::response::Response;
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::PgPool;
use std::net::IpAddr;
use ytmdl_server::response::RequestId;

#[derive(Default, Deserialize)]
struct Runtime {
    current: Vec<Value>,
    storage_healthy: bool,
    paused: bool,
    provider_pauses: Vec<Value>,
    pause_text: String,
    blocked_codes: Vec<String>,
}
fn text(seconds: i64) -> String {
    let minutes = (seconds + 30) / 60;
    if seconds < 3600 {
        if minutes <= 1 {
            return "< 1 Minute".into();
        }
        return format!("ca. {minutes} Min.");
    }
    if seconds < 86400 {
        let (h, m) = (minutes / 60, minutes % 60);
        if m < 5 {
            return format!("ca. {h} Std.");
        }
        return format!("ca. {h} Std. {m} Min.");
    }
    let days = (seconds + 43200) / 86400;
    if days == 1 {
        "ca. 1 Tag".into()
    } else {
        format!("ca. {days} Tage")
    }
}
fn estimate(
    state: &Runtime,
    remaining: i64,
    active: i64,
    retries: i64,
    paused: i64,
    hour: i64,
    six: i64,
) -> (Option<i64>, &'static str, String, f64) {
    let wait = |reason, msg: &str| (None, reason, msg.to_owned(), 0.0);
    if state.paused {
        return wait("paused", "Queue pausiert");
    }
    if !state.storage_healthy {
        return wait("waiting_for_storage", "Auf Speicher warten");
    }
    if remaining == 0 {
        if paused > 0 {
            return wait("paused", "Queue pausiert");
        }
        return wait("idle", "Keine ausstehenden Downloads");
    }
    if !state.provider_pauses.is_empty() {
        return wait("provider_paused", &state.pause_text);
    }
    if active == 0 && remaining == retries {
        return wait("retry_wait", "Wartet auf erneuten Versuch");
    }
    let (rate, n) = if hour >= 5 {
        (hour as f64, hour)
    } else if six >= 10 {
        (six as f64 / 6.0, six)
    } else {
        return wait("none", "Berechnung läuft …");
    };
    let confidence = match n {
        0..20 => "low",
        20..100 => "medium",
        _ => "high",
    };
    let seconds = (remaining as f64 / rate * 3600.0).round() as i64;
    (Some(seconds), confidence, text(seconds), rate)
}
pub(super) async fn control(
    auth: &super::Auth,
    ip: IpAddr,
    raw: &str,
    paused: bool,
    id: &RequestId,
) -> Result<Response> {
    let proxy = auth.scheduler.as_ref().ok_or_else(internal)?;
    let mut tx = auth.db.begin().await?;
    super::jobs::require_listener(&mut tx).await?;
    sqlx::query(
        "INSERT INTO settings (key,value,updated_at) VALUES ('queue.paused',$1,now())
        ON CONFLICT(key) DO UPDATE SET value=excluded.value,updated_at=excluded.updated_at",
    )
    .bind(paused.to_string())
    .execute(&mut *tx)
    .await?;
    sqlx::query("SELECT pg_notify('ytmdl_settings_changed','')")
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    // A successful POST means the dispatcher has observed the desired state.
    tokio::time::timeout(std::time::Duration::from_secs(3), async {
        loop {
            let state: Runtime =
                runtime::snapshot(proxy, ip, raw, "/api/v1/jobs/runtime/snapshot", None).await?;
            if state.paused == paused {
                return Ok(id.ok(json!({"paused":paused})));
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
    })
    .await
    .map_err(|_| internal())?
}

pub(super) async fn summary(
    db: &PgPool,
    proxy: &Backend,
    ip: IpAddr,
    raw: &str,
    probe: bool,
    id: &RequestId,
) -> Result<Response> {
    let ended = if probe {
        let Backend::Local(local) = proxy else {
            return Err(internal());
        };
        local
            .dispatcher
            .get()
            .and_then(std::sync::Weak::upgrade)
            .ok_or_else(internal)?
            .probe_now()
    } else {
        false
    };
    let state: Runtime =
        runtime::snapshot(proxy, ip, raw, "/api/v1/jobs/runtime/snapshot", None).await?;
    let data: String = sqlx::query_scalar(include_str!("queue.sql"))
        .bind(&state.blocked_codes)
        .fetch_one(db)
        .await?;
    let mut result: Value = serde_json::from_str(&data).map_err(|_| internal())?;
    let count = |name: &str| result[name].as_i64().ok_or_else(internal);
    let (seconds, confidence, eta, rate) = estimate(
        &state,
        count("remaining_items")?,
        count("active_items")?,
        count("retry_wait_items")?,
        count("paused_jobs")?,
        count("completed_last_hour")?,
        count("completed_six")?,
    );
    result
        .as_object_mut()
        .ok_or_else(internal)?
        .remove("completed_six");
    result["eta_seconds"] = json!(seconds);
    result["eta_confidence"] = json!(confidence);
    result["eta_text"] = json!(eta);
    result["throughput_items_per_hour"] = json!(rate);
    result["current"] = json!(state.current);
    result["provider_pauses"] = json!(state.provider_pauses);
    result["storage_healthy"] = json!(state.storage_healthy);
    Ok(id.ok(if probe {
        json!({"pause_ended":ended,"summary":result})
    } else {
        result
    }))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn estimate_precedence() {
        let mut state = Runtime::default();
        assert_eq!(
            estimate(&state, 10, 0, 10, 0, 20, 20).1,
            "waiting_for_storage"
        );
        state.storage_healthy = true;
        assert_eq!(estimate(&state, 10, 0, 10, 0, 20, 20).1, "retry_wait");
        assert_eq!(
            estimate(&state, 10, 1, 1, 0, 20, 20),
            (Some(1800), "medium", "ca. 30 Min.".into(), 20.0)
        );
        assert_eq!(estimate(&state, 12, 1, 0, 0, 1, 12).0, Some(21600));
        state.provider_pauses.push(json!({}));
        assert_eq!(estimate(&state, 1, 1, 0, 0, 5, 10).1, "provider_paused");
        state.paused = true;
        assert_eq!(estimate(&state, 1, 1, 0, 0, 5, 10).1, "paused");
        assert_eq!(text(7199), "ca. 2 Std.");
        assert_eq!(text(129600), "ca. 2 Tage");
    }
}
