use super::{Result, collections::tracks, decode};
use axum::{
    body::Body,
    http::{Method, request::Parts},
    response::Response,
};
use serde::Deserialize;
use serde_json::json;
use sqlx::{PgPool, Row};
use ytmdl_server::{
    apperr::{AppError, Code},
    response::RequestId,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Review {
    group_key: String,
    fingerprint: String,
    outcome: String,
    #[serde(default)]
    preferred_track_id: String,
}

fn valid(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}
fn invalid() -> AppError {
    AppError::new(Code::InvalidRequest, "Ungültige Vergleichsentscheidung.")
}
pub fn matches(method: &Method, path: &str) -> bool {
    match *method {
        Method::GET => path == "/api/v1/library/duplicates",
        Method::POST => path == "/api/v1/library/duplicates/review",
        Method::DELETE => path
            .strip_prefix("/api/v1/library/duplicates/review/")
            .is_some_and(|s| !s.is_empty() && !s.contains('/')),
        _ => false,
    }
}

// Sharing the grouping SQL keeps the snapshot fingerprints compatible during migration.
macro_rules! groups {
    ($select:literal) => {
        concat!(
            include_str!("../../../backend/internal/database/repository/duplicate_groups.sql"),
            $select
        )
    };
}

pub async fn handle(
    db: &PgPool,
    user: &str,
    parts: &Parts,
    body: Body,
    id: &RequestId,
) -> Result<Response> {
    if parts.method == Method::DELETE {
        let key = parts.uri.path().rsplit('/').next().ok_or_else(invalid)?;
        if !valid(key) {
            return Err(invalid());
        }
        sqlx::query("DELETE FROM duplicate_reviews WHERE user_id=$1 AND group_key=$2")
            .bind(user)
            .bind(key)
            .execute(db)
            .await?;
        return Ok(id.no_content());
    }
    let zone = catalog_zone(db).await?;
    if parts.method == Method::POST {
        let review: Review = decode(&parts.headers, body).await?;
        if !valid(&review.group_key)
            || !valid(&review.fingerprint)
            || !matches!(
                (
                    review.outcome.as_str(),
                    review.preferred_track_id.is_empty()
                ),
                ("distinct", true) | ("preferred", false)
            )
        {
            return Err(invalid());
        }
        let mut tx = db.begin().await?;
        sqlx::query("SELECT set_config('TimeZone',$1,true)")
            .bind(&zone)
            .execute(&mut *tx)
            .await?;
        let snapshot = sqlx::query_as::<_, (String, Vec<String>)>(groups!(
            "SELECT fingerprint,ids FROM grouped WHERE key=$1"
        ))
        .bind(&review.group_key)
        .fetch_optional(&mut *tx)
        .await?;
        let (_, ids) = snapshot
            .filter(|(fp, _)| fp == &review.fingerprint)
            .ok_or_else(|| {
                AppError::new(
                    Code::Conflict,
                    "Die Versionen haben sich geändert. Bitte neu vergleichen.",
                )
            })?;
        if ids.len() > 100
            || (review.outcome == "preferred" && !ids.contains(&review.preferred_track_id))
        {
            return Err(invalid());
        }
        sqlx::query("INSERT INTO duplicate_reviews(user_id,group_key,fingerprint,outcome,preferred_track_id)
            VALUES($1,$2,$3,$4,NULLIF($5,'')) ON CONFLICT(user_id,group_key) DO UPDATE SET
            fingerprint=excluded.fingerprint,outcome=excluded.outcome,preferred_track_id=excluded.preferred_track_id,updated_at=now()")
            .bind(user).bind(review.group_key).bind(review.fingerprint).bind(review.outcome).bind(review.preferred_track_id).execute(&mut *tx).await?;
        tx.commit().await?;
        return Ok(id.no_content());
    }
    let param = |name: &str| {
        url::form_urlencoded::parse(parts.uri.query().unwrap_or_default().as_bytes())
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.into_owned())
            .unwrap_or_default()
    };
    let offset = param("offset").parse::<i64>().unwrap_or_default().max(0);
    let after = param("after");
    if !after.is_empty() && !valid(&after) {
        return Err(invalid());
    }
    let mut tx = db.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
        .execute(&mut *tx)
        .await?;
    sqlx::query("SELECT set_config('TimeZone',$1,true)")
        .bind(&zone)
        .execute(&mut *tx)
        .await?;
    let rows=sqlx::query(groups!("SELECT g.key,g.count,g.ids[1:100],g.fingerprint,g.source,
        CASE WHEN r.fingerprint=g.fingerprint THEN r.outcome ELSE '' END,COALESCE(r.preferred_track_id,'')
        FROM grouped g LEFT JOIN duplicate_reviews r ON r.user_id=$1 AND r.group_key=g.key
        WHERE ($2 OR r.group_key IS NULL OR r.fingerprint<>g.fingerprint) AND ($4='' OR g.key>$4)
        ORDER BY g.key LIMIT 20 OFFSET $3")).bind(user).bind(param("review")!="open").bind(offset).bind(after).fetch_all(&mut *tx).await?;
    let lists = rows
        .iter()
        .map(|r| r.try_get::<Vec<String>, _>(2))
        .collect::<sqlx::Result<Vec<_>>>()?;
    let ids = lists.iter().flatten().cloned().collect();
    let mut items = tracks(&mut tx, user, "", Some(ids)).await?.into_iter();
    let mut result = Vec::new();
    for (row, list) in rows.iter().zip(lists) {
        result.push(
            json!({"key":row.try_get::<&str,_>(0)?,"count":row.try_get::<i64,_>(1)?,
            "tracks":items.by_ref().take(list.len()).collect::<Vec<_>>(),
            "fingerprint":row.try_get::<&str,_>(3)?,"source":row.try_get::<&str,_>(4)?,
            "outcome":row.try_get::<&str,_>(5)?,"preferred_track_id":row.try_get::<&str,_>(6)?}),
        );
    }
    tx.commit().await?;
    Ok(id.ok(result))
}

pub(super) async fn catalog_zone<'a>(
    db: impl sqlx::Executor<'a, Database = sqlx::Postgres>,
) -> Result<String> {
    // JSONB timestamp rendering contributes to the persisted fingerprint.
    // SQLx defaults to UTC even when the previous pgx connection used another zone.
    Ok(match std::env::var("YTMDL_CATALOG_TIME_ZONE") {
        Ok(value) => value,
        Err(std::env::VarError::NotPresent) => {
            sqlx::query_scalar("SELECT reset_val FROM pg_settings WHERE name='TimeZone'")
                .fetch_one(db)
                .await?
        }
        Err(_) => return Err(super::internal()),
    })
}
