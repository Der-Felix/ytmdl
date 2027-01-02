use super::{Result, collections::tracks, internal};
use axum::{http::Uri, response::Response};
use serde_json::{Value, json};
use sqlx::{PgConnection, PgPool};
use std::{
    collections::{HashSet, VecDeque},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use ytmdl_server::{
    apperr::{AppError, Code},
    response::RequestId,
};

#[derive(Default)]
pub(super) struct Stations(Mutex<VecDeque<Arc<Station>>>);
struct Station {
    user: String,
    token: String,
    expires: Instant,
    title: String,
    seed: Value,
    ids: Vec<String>,
}
fn invalid() -> AppError {
    AppError::new(Code::InvalidRequest, "Ungültige Radio-Auswahl.")
}
fn number(s: &str, default: usize, min: usize) -> Result<usize> {
    if s.is_empty() {
        return Ok(default);
    }
    s.parse().ok().filter(|v| *v >= min).ok_or_else(invalid)
}
impl Stations {
    pub async fn handle(
        &self,
        db: &PgPool,
        user: &str,
        uri: &Uri,
        id: &RequestId,
    ) -> Result<Response> {
        let station = uri.path().ends_with("/station");
        let params = url::form_urlencoded::parse(uri.query().unwrap_or_default().as_bytes());
        let get = |key: &str| {
            params
                .clone()
                .find(|(k, _)| k == key)
                .map(|(_, v)| v.into_owned())
                .unwrap_or_default()
        };
        let limit = number(get("limit").trim(), if station { 25 } else { 50 }, 1)?
            .min(if station { 100 } else { 500 });
        number(get("offset").trim(), 0, 0)?;
        let mut excluded = vec![];
        for (_, v) in params.filter(|(k, _)| k == "exclude") {
            for key in v.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                if excluded.len() >= 500 {
                    return Err(invalid());
                }
                excluded.push(key.to_string());
            }
        }
        let cursor = get("cursor");
        let mut offset = 0;
        let cached = if station && !cursor.trim().is_empty() {
            let (token, raw) = cursor.trim().split_once('.').ok_or_else(invalid)?;
            if token.is_empty() || token.len() > 64 {
                return Err(invalid());
            }
            offset = raw
                .parse::<usize>()
                .ok()
                .filter(|n| *n <= 500)
                .ok_or_else(invalid)?;
            self.0
                .lock()
                .map_err(|_| internal())?
                .iter()
                .find(|s| s.user == user && s.token == token && s.expires > Instant::now())
                .cloned()
        } else {
            None
        };
        let mut conn = db.acquire().await?;
        let current = if let Some(cached) = cached {
            cached
        } else {
            let seeds = [get("seed"), get("artist"), get("release")];
            let genre = get("genre");
            let nonce = get("nonce");
            let mut omit = if station { vec![] } else { excluded.clone() };
            omit.retain(|v| v.len() <= 200);
            let fresh = Arc::new(
                compute(
                    &mut conn,
                    user,
                    seeds,
                    genre.trim(),
                    &nonce,
                    omit,
                    if station { 500 } else { limit },
                )
                .await?,
            );
            if !station {
                return Ok(id.ok(tracks(&mut conn, user, "", Some(fresh.ids.clone())).await?));
            }
            let mut cache = self.0.lock().map_err(|_| internal())?;
            cache.retain(|s| s.expires > Instant::now());
            if cache.len() >= 64 {
                cache.pop_front();
            }
            cache.push_back(fresh.clone());
            fresh
        };
        let excluded: HashSet<_> = excluded.into_iter().collect();
        let mut end = offset.min(current.ids.len());
        let mut page = vec![];
        while end < current.ids.len() && page.len() < limit {
            let key = &current.ids[end];
            if !excluded.contains(key) {
                page.push(key.clone());
            }
            end += 1;
        }
        // Preferences can change after the station was computed.
        let ids=sqlx::query_scalar(concat!("WITH ",include_str!("../../../backend/internal/database/repository/radio/exclusions.sql"),
            " SELECT t.id FROM unnest($2::text[]) WITH ORDINALITY AS u(id,n) JOIN tracks t ON t.id=u.id WHERE ",
            include_str!("../../../backend/internal/database/repository/radio/filter.sql")," ORDER BY u.n"))
            .bind(user).bind(page).fetch_all(&mut *conn).await?;
        let batch = tracks(&mut conn, user, "", Some(ids)).await?;
        let next = (end < current.ids.len()).then(|| format!("{}.{end}", current.token));
        Ok(id.ok(json!({"title":current.title,"seed":current.seed,"tracks":batch,"next_cursor":next,"remaining":current.ids.len()-end})))
    }
}
async fn compute(
    conn: &mut PgConnection,
    user: &str,
    seeds: [String; 3],
    genre: &str,
    nonce: &str,
    exclude: Vec<String>,
    limit: usize,
) -> Result<Station> {
    let seeds = seeds.each_ref().map(|s| s.trim());
    if seeds.iter().filter(|s| !s.is_empty()).count() > 1
        || seeds.iter().any(|s| s.len() > 200)
        || nonce.len() > 100
        || genre.chars().count() > 80
        || genre.chars().any(char::is_control)
    {
        return Err(invalid());
    }
    let mut query = include_str!(concat!(env!("OUT_DIR"), "/general.sql"));
    let mut seed_id = "";
    let (seed, title) = if let Some(index) = seeds.iter().position(|v| !v.is_empty()) {
        seed_id = seeds[index];
        let (kind, lookup, rank, code) = match index {
            0 => (
                "track",
                "SELECT title FROM tracks WHERE id=$1 AND EXISTS(SELECT 1 FROM files WHERE track_id=$1)",
                include_str!(concat!(env!("OUT_DIR"), "/track.sql")),
                Code::TrackNotFound,
            ),
            1 => (
                "artist",
                "SELECT name FROM artists WHERE id=$1",
                include_str!(concat!(env!("OUT_DIR"), "/artist.sql")),
                Code::ArtistNotFound,
            ),
            _ => (
                "release",
                "SELECT title FROM releases WHERE id=$1",
                include_str!(concat!(env!("OUT_DIR"), "/release.sql")),
                Code::ReleaseNotFound,
            ),
        };
        let name: String = sqlx::query_scalar(lookup)
            .bind(seed_id)
            .fetch_optional(&mut *conn)
            .await?
            .ok_or_else(|| AppError::new(code, "Radio-Ausgangspunkt nicht gefunden."))?;
        query = rank;
        (
            json!({"kind":kind,"name":name,"id":seed_id}),
            format!("Radio: {name}"),
        )
    } else if !genre.is_empty() {
        (
            json!({"kind":"genre","name":genre}),
            format!("Radio: {genre}"),
        )
    } else {
        (
            json!({"kind":"personal","name":"Dein Radio"}),
            "Dein Radio".into(),
        )
    };
    let ids = sqlx::query_scalar(query)
        .bind(user)
        .bind(seed_id)
        .bind(genre)
        .bind(nonce)
        .bind(exclude)
        .bind(limit as i64)
        .fetch_all(conn)
        .await?;
    Ok(Station {
        user: user.to_owned(),
        token: uuid::Uuid::new_v4().simple().to_string(),
        expires: Instant::now() + Duration::from_secs(6 * 3600),
        title,
        seed,
        ids,
    })
}
