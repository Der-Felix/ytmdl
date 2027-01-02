use super::{Result, collections::tracks, decode, internal, store::timestamp};
use axum::{
    body::Body,
    http::{Method, request::Parts},
    response::Response,
};
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::{PgConnection, PgPool, Row};
use ytmdl_server::{
    apperr::{AppError, Code},
    response::RequestId,
};

fn invalid(s: &str) -> AppError {
    AppError::new(Code::InvalidRequest, s)
}
fn conflict(s: &str) -> AppError {
    AppError::new(Code::Conflict, s)
}
pub(super) fn param(parts: &Parts, key: &str) -> String {
    url::form_urlencoded::parse(parts.uri.query().unwrap_or_default().as_bytes())
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.into_owned())
        .unwrap_or_default()
}
pub fn matches(method: &Method, path: &str) -> bool {
    if path == "/api/v1/history/stats"
        || path == "/api/v1/library/genres"
        || artist_top(path).is_some()
    {
        return method == Method::GET;
    }
    match path {
        "/api/v1/history" | "/api/v1/playback/handoff" => {
            matches!(*method, Method::GET | Method::POST | Method::DELETE)
        }
        "/api/v1/history/skips" => method == Method::POST,
        "/api/v1/listening-preferences" | "/api/v1/listening-preferences/" => {
            matches!(*method, Method::GET | Method::PUT | Method::DELETE)
        }
        _ => {
            method == Method::DELETE
                && path
                    .strip_prefix("/api/v1/listening-preferences/")
                    .is_some_and(|s| !s.contains('/'))
        }
    }
}
pub async fn handle(
    db: &PgPool,
    user: &str,
    parts: &Parts,
    body: Body,
    id: &RequestId,
) -> Result<Response> {
    let path = parts.uri.path();
    if path == "/api/v1/history/stats" {
        return stats(db, user, parts, id).await;
    }
    if path == "/api/v1/library/genres" {
        return Ok(id.ok(sqlx::query_scalar::<_, String>(
            r#"SELECT DISTINCT ON (lower(g COLLATE "pg_c_utf8")) g FROM artists,
            jsonb_array_elements_text(genres_json) g ORDER BY lower(g COLLATE "pg_c_utf8"),g"#,
        )
        .fetch_all(db)
        .await?));
    }
    if path.ends_with("/playback/handoff") {
        return handoff(db, user, parts, body, id).await;
    }
    if path.starts_with("/api/v1/listening-preferences") {
        return preferences(db, user, parts, body, id).await;
    }
    if parts.method == Method::GET {
        let frequent = match param(parts, "sort").as_str() {
            "recent" | "" => false,
            "frequent" => true,
            _ => return Err(invalid("Ungültige Verlaufssortierung.")),
        };
        let mut tx = db.begin().await?;
        sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
            .execute(&mut *tx)
            .await?;
        let rows = if let Some(artist) = artist_top(path) {
            sqlx::query("SELECT l.track_id,l.play_count,l.last_played_at FROM listening_history l JOIN tracks t ON t.id=l.track_id
                WHERE l.user_id=$1 AND t.artist_id=$2 AND EXISTS(SELECT 1 FROM files WHERE track_id=t.id)
                ORDER BY l.play_count DESC,l.last_played_at DESC,l.track_id LIMIT $3")
                .bind(user).bind(artist).bind(limit(parts,20)?).fetch_all(&mut *tx).await?
        } else {
            sqlx::query(
                "SELECT track_id,play_count,last_played_at FROM listening_history WHERE user_id=$1
            ORDER BY CASE WHEN $2 THEN play_count END DESC,last_played_at DESC,track_id LIMIT 100",
            )
            .bind(user)
            .bind(frequent)
            .fetch_all(&mut *tx)
            .await?
        };
        let ids = rows
            .iter()
            .map(|r| r.try_get(0))
            .collect::<sqlx::Result<Vec<String>>>()?;
        let mut out = tracks(&mut tx, user, "", Some(ids)).await?;
        for (track, row) in out.iter_mut().zip(rows) {
            track["play_count"] = json!(row.try_get::<i64, _>(1)?);
            track["last_played_at"] = json!(timestamp(row.try_get(2)?));
        }
        tx.commit().await?;
        return Ok(id.ok(out));
    }
    if parts.method == Method::DELETE {
        sqlx::query(
            "WITH plays AS (DELETE FROM playback_events WHERE user_id=$1),
            history AS (DELETE FROM listening_history WHERE user_id=$1),
            skips AS (DELETE FROM skip_events WHERE user_id=$1)
            DELETE FROM track_skips WHERE user_id=$1",
        )
        .bind(user)
        .execute(db)
        .await?;
        return Ok(id.no_content());
    }
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Event {
        track_id: String,
        event_id: String,
    }
    let event: Event = decode(&parts.headers, body).await?;
    if !(16..=100).contains(&event.event_id.len()) || event.track_id.len() > 200 {
        return Err(invalid("Ungültiger Wiedergabeeintrag."));
    }
    let record = if path.ends_with("/skips") {
        sqlx::query("WITH inserted AS (INSERT INTO skip_events(user_id,event_id,track_id)
            SELECT $1,$2,id FROM tracks WHERE id=$3 ON CONFLICT DO NOTHING RETURNING track_id)
            INSERT INTO track_skips(user_id,track_id) SELECT $1,track_id FROM inserted
            ON CONFLICT(user_id,track_id) DO UPDATE SET skip_count=track_skips.skip_count+1,last_skipped_at=now()")
    } else {
        sqlx::query("WITH inserted AS (INSERT INTO playback_events(user_id,event_id,track_id)
            SELECT $1,$2,id FROM tracks WHERE id=$3 ON CONFLICT DO NOTHING RETURNING track_id)
            INSERT INTO listening_history(user_id,track_id) SELECT $1,track_id FROM inserted
            ON CONFLICT(user_id,track_id) DO UPDATE SET play_count=listening_history.play_count+1,last_played_at=now()")
    };
    record
        .bind(user)
        .bind(event.event_id)
        .bind(event.track_id)
        .execute(db)
        .await?;
    Ok(id.no_content())
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Handoff {
    queue_ids: Vec<String>,
    queue_index: usize,
    position_seconds: f64,
    repeat_mode: String,
    source_name: String,
    #[serde(rename = "id")]
    _id: Option<String>,
    #[serde(rename = "queue")]
    _queue: Option<Vec<Value>>,
    #[serde(rename = "created_at")]
    _created: Option<String>,
    #[serde(rename = "expires_at")]
    _expires: Option<String>,
}

async fn handoff(
    db: &PgPool,
    user: &str,
    parts: &Parts,
    body: Body,
    id: &RequestId,
) -> Result<Response> {
    if parts.method == Method::DELETE {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Delete {
            id: String,
        }
        let input: Delete = decode(&parts.headers, body).await?;
        let result = sqlx::query("DELETE FROM playback_handoffs WHERE user_id=$1 AND id=$2")
            .bind(user)
            .bind(input.id)
            .execute(db)
            .await?;
        if result.rows_affected() != 1 {
            return Err(conflict("Die Übergabe hat sich geändert. Bitte neu laden."));
        }
        return Ok(id.no_content());
    }
    let saving = parts.method == Method::POST;
    let input = if saving {
        let mut h: Handoff = decode(&parts.headers, body).await?;
        h.source_name = h.source_name.trim().into();
        if !(1..=500).contains(&h.queue_ids.len())
            || h.queue_index >= h.queue_ids.len()
            || !(0.0..=86400.0).contains(&h.position_seconds)
            || h.source_name.chars().count() > 80
            || h.source_name.chars().any(char::is_control)
            || !matches!(h.repeat_mode.as_str(), "off" | "track" | "queue")
            || h.queue_ids
                .iter()
                .any(|key| !(1..=200).contains(&key.len()))
        {
            return Err(invalid("Ungültige Warteschlange oder Position."));
        }
        Some(h)
    } else {
        None
    };
    let mut tx = db.begin().await?;
    if let Some(h) = input {
        let valid: bool = sqlx::query_scalar(
            "SELECT NOT EXISTS(SELECT 1 FROM unnest($1::text[]) q
            WHERE NOT EXISTS(SELECT 1 FROM files WHERE track_id=q))",
        )
        .bind(&h.queue_ids)
        .fetch_one(&mut *tx)
        .await?;
        if !valid {
            return Err(conflict(
                "Die Warteschlange enthält nicht mehr verfügbare Titel.",
            ));
        }
        sqlx::query("INSERT INTO playback_handoffs(user_id,id,queue_ids,queue_index,position_seconds,repeat_mode,source_name)
            VALUES($1,$2,to_jsonb($3::text[]),$4,$5,$6,$7)
            ON CONFLICT(user_id) DO UPDATE SET id=excluded.id,queue_ids=excluded.queue_ids,queue_index=excluded.queue_index,
            position_seconds=excluded.position_seconds,repeat_mode=excluded.repeat_mode,source_name=excluded.source_name,
            created_at=now(),expires_at=now()+interval '15 minutes'")
            .bind(user).bind(uuid::Uuid::new_v4().simple().to_string()).bind(h.queue_ids).bind(h.queue_index as i32)
            .bind(h.position_seconds).bind(h.repeat_mode).bind(h.source_name).execute(&mut *tx).await?;
    } else {
        sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
            .execute(&mut *tx)
            .await?;
    }
    let row=sqlx::query("SELECT id,ARRAY(SELECT jsonb_array_elements_text(queue_ids)),queue_index,position_seconds,
        repeat_mode,source_name,created_at,expires_at FROM playback_handoffs WHERE user_id=$1 AND expires_at>now()")
        .bind(user).fetch_optional(&mut *tx).await?;
    let Some(row) = row else {
        return Ok(id.ok(Value::Null));
    };
    let keys: Vec<String> = row.try_get(1)?;
    let index = row.try_get::<i32, _>(2)? as usize;
    let mut seconds: f64 = row.try_get(3)?;
    let mut queue = Value::Null;
    if !saving {
        let data = tracks(&mut tx, user, "", Some(keys.clone())).await?;
        if data.len() != keys.len()
            || index >= data.len()
            || data.iter().any(|t| t.get("file_path").is_none())
        {
            return Err(conflict(
                "Eine übergebene Datei fehlt inzwischen. Bitte neu übertragen.",
            ));
        }
        let duration = data[index]["duration_ms"].as_f64().unwrap_or_default();
        if duration > 0.0 {
            seconds = seconds.min((duration / 1000.0 - 0.25).max(0.0))
        }
        queue = Value::Array(data);
    }
    tx.commit().await?;
    Ok(id.ok(
        json!({"id":row.try_get::<&str,_>(0)?,"queue_ids":keys,"queue":queue,
        "queue_index":index,"position_seconds":seconds,"repeat_mode":row.try_get::<&str,_>(4)?,
        "source_name":row.try_get::<&str,_>(5)?,"created_at":timestamp(row.try_get(6)?),
        "expires_at":timestamp(row.try_get(7)?)}),
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Preference {
    kind: String,
    target: String,
}

async fn lookup(
    conn: &mut PgConnection,
    user: &str,
    kind: &str,
    target: &str,
) -> Result<Vec<Value>> {
    let rows = sqlx::query(
        r#"SELECT e.id,e.kind,COALESCE(e.artist_id,e.track_id,e.genre),
        COALESCE(a.name,t.title,e.genre,''),COALESCE(ta.name,''),e.created_at
        FROM listening_exclusions e LEFT JOIN artists a ON a.id=e.artist_id
        LEFT JOIN tracks t ON t.id=e.track_id LEFT JOIN artists ta ON ta.id=t.artist_id
        WHERE e.user_id=$1 AND ($2='' OR (e.kind=$2 AND
            COALESCE(e.artist_id,e.track_id,lower(btrim(e.genre) COLLATE "pg_c_utf8"))=
            CASE WHEN $2='genre' THEN lower($3::text COLLATE "pg_c_utf8") ELSE $3 END))
        ORDER BY e.created_at DESC,e.id"#,
    )
    .bind(user)
    .bind(kind)
    .bind(target)
    .fetch_all(conn)
    .await?;
    rows.into_iter().map(|row|{
        let mut item=json!({"id":row.try_get::<&str,_>(0)?,"kind":row.try_get::<&str,_>(1)?,
            "target":row.try_get::<&str,_>(2)?,"name":row.try_get::<&str,_>(3)?,"created_at":timestamp(row.try_get(5)?)});
        let artist:&str=row.try_get(4)?;
        if !artist.is_empty(){item["artist_name"]=json!(artist)}
        Ok(item)
    }).collect()
}
async fn preferences(
    db: &PgPool,
    user: &str,
    parts: &Parts,
    body: Body,
    id: &RequestId,
) -> Result<Response> {
    if parts.method == Method::GET {
        return Ok(id.ok(lookup(&mut *db.acquire().await?, user, "", "").await?));
    }
    let deleting = parts.method == Method::DELETE;
    if deleting
        && let Some(key) = parts
            .uri
            .path()
            .strip_prefix("/api/v1/listening-preferences/")
            .filter(|s| !s.is_empty())
    {
        let res = sqlx::query("DELETE FROM listening_exclusions WHERE user_id=$1 AND id=$2")
            .bind(user)
            .bind(key)
            .execute(db)
            .await?;
        if res.rows_affected() == 0 {
            return Err(AppError::new(
                Code::PreferenceNotFound,
                "Einstellung nicht gefunden.",
            ));
        }
        return Ok(id.no_content());
    }
    let input = if deleting {
        Preference {
            kind: param(parts, "kind"),
            target: param(parts, "target"),
        }
    } else {
        decode(&parts.headers, body).await?
    };
    let kind = input.kind.trim();
    let target = input.target.trim();
    match kind {
        "artist" | "track" if (1..=200).contains(&target.len()) => {}
        "genre"
            if (1..=80).contains(&target.chars().count())
                && !target.chars().any(char::is_control) => {}
        _ => return Err(invalid("Ungültige Höreinstellung.")),
    }
    let mut tx = db.begin().await?;
    // Serialize the per-account quota check with updates from concurrent clients.
    sqlx::query("SELECT id FROM users WHERE id=$1 FOR UPDATE")
        .bind(user)
        .fetch_one(&mut *tx)
        .await?;
    let existing = lookup(&mut tx, user, kind, target).await?.pop();
    if deleting {
        if let Some(item) = existing {
            sqlx::query("DELETE FROM listening_exclusions WHERE user_id=$1 AND id=$2")
                .bind(user)
                .bind(item["id"].as_str().ok_or_else(internal)?)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        return Ok(id.no_content());
    }
    if let Some(item) = existing {
        tx.commit().await?;
        return Ok(id.ok(item));
    }
    if kind == "artist"
        && sqlx::query("SELECT id FROM artists WHERE id=$1 FOR KEY SHARE")
            .bind(target)
            .fetch_optional(&mut *tx)
            .await?
            .is_none()
    {
        return Err(AppError::new(
            Code::ArtistNotFound,
            "Künstler nicht gefunden.",
        ));
    }
    if kind == "track"
        && sqlx::query("SELECT id FROM tracks WHERE id=$1 FOR KEY SHARE")
            .bind(target)
            .fetch_optional(&mut *tx)
            .await?
            .is_none()
    {
        return Err(AppError::new(Code::TrackNotFound, "Titel nicht gefunden."));
    }
    let count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM listening_exclusions WHERE user_id=$1")
            .bind(user)
            .fetch_one(&mut *tx)
            .await?;
    if count >= 1000 {
        return Err(invalid("Höchstens 1000 Ausschlüsse sind möglich."));
    }
    sqlx::query("INSERT INTO listening_exclusions(id,user_id,kind,artist_id,track_id,genre)
        VALUES($1,$2,$3,CASE WHEN $3='artist' THEN $4::text END,CASE WHEN $3='track' THEN $4::text END,
        CASE WHEN $3='genre' THEN $4::text END) ON CONFLICT DO NOTHING")
        .bind(uuid::Uuid::new_v4().simple().to_string()).bind(user).bind(kind).bind(target).execute(&mut *tx).await?;
    let item = lookup(&mut tx, user, kind, target)
        .await?
        .pop()
        .ok_or_else(internal)?;
    tx.commit().await?;
    Ok(id.ok(item))
}

fn artist_top(path: &str) -> Option<&str> {
    path.strip_prefix("/api/v1/library/artists/")?
        .strip_suffix("/top-tracks")
        .filter(|s| !s.is_empty() && !s.contains('/'))
}
fn limit(parts: &Parts, max: i64) -> Result<i64> {
    let offset = param(parts, "offset");
    if !offset.trim().is_empty() && !offset.trim().parse::<i64>().is_ok_and(|v| v >= 0) {
        return Err(invalid("Ungültiger Offset."));
    }
    let raw = param(parts, "limit");
    if raw.trim().is_empty() {
        return Ok(10);
    }
    raw.trim()
        .parse::<i64>()
        .ok()
        .filter(|n| *n > 0)
        .map(|n| n.min(max))
        .ok_or_else(|| invalid("Ungültiges Limit."))
}
pub(super) async fn zone(conn: &mut sqlx::PgConnection, parts: &Parts) -> Result<String> {
    let requested = param(parts, "tz");
    let fallback = std::env::var("TZ").unwrap_or_default();
    let mut tz = if requested.trim().is_empty() {
        fallback.trim().trim_start_matches(':')
    } else {
        requested.trim()
    };
    if tz.is_empty()
        || tz.len() > 64
        || tz == "Local"
        || (tz != "UTC"
            && !sqlx::query_scalar::<_, bool>(
                "SELECT EXISTS(SELECT 1 FROM pg_timezone_names WHERE name=$1)",
            )
            .bind(tz)
            .fetch_one(conn)
            .await?)
    {
        if !requested.trim().is_empty() {
            return Err(invalid("Unbekannte Zeitzone."));
        }
        tz = "UTC";
    }
    Ok(tz.to_owned())
}

async fn stats(db: &PgPool, user: &str, parts: &Parts, id: &RequestId) -> Result<Response> {
    use chrono::{DateTime, TimeDelta, Utc};
    let limit = limit(parts, 50)?;
    let period = param(parts, "period");
    let period = match period.trim() {
        "" => "month",
        s => s,
    };
    let now = Utc::now();
    let from = match period {
        "week" => Some(now - TimeDelta::days(7)),
        "month" => Some(now - TimeDelta::days(30)),
        "year" => Some(now - TimeDelta::days(365)),
        "all" => None,
        _ => return Err(invalid("Ungültiger Zeitraum (week, month, year oder all).")),
    };
    let bucket = if matches!(period, "week" | "month") {
        "day"
    } else {
        "month"
    };
    let mut tx = db.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
        .execute(&mut *tx)
        .await?;
    let zone = zone(&mut tx, parts).await?;
    let tz = zone.as_str();
    let (since, timed): (Option<DateTime<Utc>>, i64) =
        sqlx::query_as("SELECT min(played_at),count(*) FROM playback_events WHERE user_id=$1")
            .bind(user)
            .fetch_one(&mut *tx)
            .await?;
    let raw: String = sqlx::query_scalar(include_str!("stats.sql"))
        .bind(user)
        .bind(from)
        .bind(now)
        .bind(limit)
        .bind(bucket)
        .bind(tz)
        .bind(from.or(since).unwrap_or(now))
        .bind(timed)
        .fetch_one(&mut *tx)
        .await?;
    let mut data: Value = serde_json::from_str(&raw).map_err(|_| internal())?;
    let top = data["top_tracks"].as_array_mut().ok_or_else(internal)?;
    let ids = top
        .iter()
        .map(|t| t["id"].as_str().map(String::from).ok_or_else(internal))
        .collect::<Result<Vec<_>>>()?;
    let results = tracks(&mut tx, user, "", Some(ids)).await?;
    for (entry, track) in top.iter_mut().zip(results) {
        *entry = json!({"track":track,"plays":entry["plays"]});
    }
    tx.commit().await?;
    data["period"] = json!(period);
    data["from"] = json!(from.map(timestamp));
    data["to"] = json!(timestamp(now));
    data["since"] = json!(since.map(timestamp));
    data["complete"] = json!(match from {
        Some(start) => since.is_none_or(|t| t <= start),
        None => data["totals"]["untimed_plays"] == 0,
    });
    data["source"] = json!(if from.is_some() {
        "events"
    } else {
        "aggregate"
    });
    data["time_zone"] = json!(tz);
    Ok(id.ok(data))
}
