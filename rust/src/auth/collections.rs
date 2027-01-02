use super::{Result, decode, internal, store::timestamp};
use axum::{
    body::Body,
    http::{Method, request::Parts},
    response::Response,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::{PgConnection, PgPool, Row};
use std::collections::HashSet;
use ytmdl_server::{
    apperr::{AppError, Code},
    response::RequestId,
};

fn invalid(s: &str) -> AppError {
    AppError::new(Code::InvalidRequest, s)
}
fn missing() -> AppError {
    AppError::new(Code::PlaylistNotFound, "Playlist nicht gefunden.")
}
fn track_missing() -> AppError {
    AppError::new(Code::TrackNotFound, "Track nicht gefunden.")
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Rules {
    #[serde(skip_serializing_if = "String::is_empty")]
    genre: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    artist_id: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    favorites: bool,
    #[serde(skip_serializing_if = "zero")]
    added_days: i32,
    sort: String,
    limit: i32,
}
fn zero(n: &i32) -> bool {
    *n == 0
}
impl Rules {
    fn validated(mut self) -> Result<Self> {
        self.genre = self.genre.trim().into();
        self.artist_id = self.artist_id.trim().into();
        if self.genre.chars().count() > 80
            || self.genre.chars().any(char::is_control)
            || self.artist_id.len() > 200
            || !(0..=3650).contains(&self.added_days)
            || !(1..=500).contains(&self.limit)
        {
            return Err(invalid(
                "Ungültige Playlist-Regeln (1–500 Titel, maximal 3650 Tage).",
            ));
        }
        if !matches!(
            self.sort.as_str(),
            "recent" | "title" | "frequent" | "last_played"
        ) {
            return Err(invalid("Ungültige Playlist-Sortierung."));
        }
        Ok(self)
    }
    async fn members(&self, conn: &mut PgConnection, user: &str) -> Result<Vec<(String, i32)>> {
        Ok(sqlx::query_as(r#"SELECT t.id,t.duration_ms FROM tracks t
            LEFT JOIN listening_history h ON h.track_id=t.id AND h.user_id=$1
            WHERE EXISTS(SELECT 1 FROM files WHERE track_id=t.id)
            AND ($2='' OR t.artist_id=$2)
            AND ($3::text='' OR EXISTS (SELECT 1 FROM artists a,jsonb_array_elements_text(a.genres_json) g
                WHERE a.id=t.artist_id AND lower(g COLLATE "pg_c_utf8")=lower($3 COLLATE "pg_c_utf8")))
            AND (NOT $4 OR EXISTS (SELECT 1 FROM favorite_tracks WHERE track_id=t.id AND user_id=$1))
            AND ($5::int=0 OR t.created_at>=now()-$5::int*interval '1 day')
            ORDER BY CASE WHEN $6='title' THEN lower(t.title) END,
            CASE WHEN $6='recent' THEN t.created_at END DESC,
            CASE WHEN $6='frequent' THEN COALESCE(h.play_count,0) END DESC,
            CASE WHEN $6='last_played' THEN h.last_played_at END DESC NULLS LAST,t.id LIMIT $7"#)
            .bind(user).bind(&self.artist_id).bind(&self.genre).bind(self.favorites).bind(self.added_days)
            .bind(&self.sort).bind(self.limit).fetch_all(conn).await?)
    }
}

pub(super) async fn tracks(
    conn: &mut PgConnection,
    user: &str,
    playlist: &str,
    members: Option<Vec<String>>,
) -> Result<Vec<Value>> {
    let rows = sqlx::query(include_str!("collection_tracks.sql"))
        .bind(user)
        .bind(playlist)
        .bind(members)
        .fetch_all(conn)
        .await?;
    let mut result = Vec::with_capacity(rows.len());
    for row in rows {
        let mut track: Value = serde_json::from_str(row.try_get(0)?).map_err(|_| internal())?;
        track["created_at"] = json!(timestamp(row.try_get(1)?));
        if let Some(t) = row.try_get::<Option<DateTime<Utc>>, _>(2)? {
            track["lyrics_checked_at"] = json!(timestamp(t))
        }
        if !playlist.is_empty() {
            track["position"] = json!(result.len() + 1);
            track["added_at"] = json!(timestamp(row.try_get(3)?));
        }
        result.push(track)
    }
    Ok(result)
}

async fn favorites(
    db: &PgPool,
    user: &str,
    method: &Method,
    key: &str,
    id: &RequestId,
) -> Result<Response> {
    if method == Method::GET {
        if key.is_empty() {
            return Ok(id.ok(tracks(&mut *db.acquire().await?, user, "", None).await?));
        }
        if key == "ids" {
            return Ok(id.ok(sqlx::query_scalar::<_,String>("SELECT track_id FROM favorite_tracks WHERE user_id=$1 ORDER BY created_at DESC,track_id").bind(user).fetch_all(db).await?));
        }
        let favorited: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM favorite_tracks WHERE user_id=$1 AND track_id=$2)",
        )
        .bind(user)
        .bind(key)
        .fetch_one(db)
        .await?;
        return Ok(id.ok(json!({"favorited":favorited})));
    }
    if method == Method::PUT {
        let exists:bool=sqlx::query_scalar("WITH candidate AS (SELECT id FROM tracks WHERE id=$2 FOR KEY SHARE),
            inserted AS (INSERT INTO favorite_tracks(user_id,track_id,created_at) SELECT $1,id,now() FROM candidate ON CONFLICT DO NOTHING)
            SELECT EXISTS(SELECT 1 FROM candidate)").bind(user).bind(key).fetch_one(db).await?;
        if !exists {
            return Err(track_missing());
        }
    } else {
        sqlx::query("DELETE FROM favorite_tracks WHERE user_id=$1 AND track_id=$2")
            .bind(user)
            .bind(key)
            .execute(db)
            .await?;
    }
    Ok(id.no_content())
}

async fn read(
    conn: &mut PgConnection,
    user: &str,
    key: &str,
    detail: bool,
    covers: bool,
) -> Result<Vec<Value>> {
    let rows=sqlx::query("SELECT p.id,p.name,p.description,p.created_at,p.updated_at,p.smart_rules::text,
        count(pt.track_id),COALESCE(sum(t.duration_ms),0)::bigint FROM playlists p
        LEFT JOIN playlist_tracks pt ON pt.playlist_id=p.id LEFT JOIN tracks t ON t.id=pt.track_id
        WHERE p.user_id=$1 AND ($2='' OR p.id=$2) GROUP BY p.id ORDER BY p.updated_at DESC,p.created_at DESC,p.id")
        .bind(user).bind(key).fetch_all(&mut *conn).await?;
    let mut smart = json!({});
    let mut result = Vec::with_capacity(rows.len());
    for row in rows {
        let mut item = json!({"id":row.try_get::<&str,_>(0)?,"user_id":user,"name":row.try_get::<&str,_>(1)?,
            "description":row.try_get::<&str,_>(2)?,"created_at":timestamp(row.try_get(3)?),
            "updated_at":timestamp(row.try_get(4)?),"track_count":row.try_get::<i64,_>(6)?,"duration_ms":row.try_get::<i64,_>(7)?});
        let mut members = None;
        if let Some(raw) = row.try_get::<Option<&str>, _>(5)? {
            let rules = serde_json::from_str::<Rules>(raw)
                .map_err(|_| internal())?
                .validated()?;
            let selected = rules.members(conn, user).await?;
            item["smart_rules"] = json!(rules);
            item["track_count"] = json!(selected.len());
            item["duration_ms"] = json!(selected.iter().map(|(_, ms)| i64::from(*ms)).sum::<i64>());
            members = Some(selected.into_iter().map(|(id, _)| id).collect());
        }
        if detail {
            item["tracks"] = Value::Array(tracks(conn, user, key, members).await?)
        } else if covers && let Some(ids) = members {
            smart[item["id"].as_str().ok_or_else(internal)?] = json!(ids);
        }
        result.push(item);
    }
    if covers && !result.is_empty() {
        let mut previews: std::collections::HashMap<String, String> =
            sqlx::query_as::<_, (String, String)>(include_str!("playlist_covers.sql"))
                .bind(user)
                .bind(smart.to_string())
                .fetch_all(conn)
                .await?
                .into_iter()
                .collect();
        for item in &mut result {
            let key = item["id"].as_str().ok_or_else(internal)?;
            item["covers"] = match previews.remove(key) {
                Some(raw) => serde_json::from_str(&raw).map_err(|_| internal())?,
                None => json!([]),
            };
        }
    }
    Ok(result)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Metadata {
    name: String,
    #[serde(default)]
    description: String,
    smart_rules: Option<Rules>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Single {
    track_id: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Batch {
    track_ids: Vec<String>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RuleChange {
    smart_rules: Value,
}

pub fn matches(method: &Method, path: &str) -> bool {
    let Some(rest) = path.strip_prefix("/api/v1/") else {
        return false;
    };
    let fields = rest.split('/').collect::<Vec<_>>();
    match fields.as_slice() {
        ["favorites"] | ["favorites", ""] => method == Method::GET,
        ["favorites", _] => matches!(*method, Method::GET | Method::PUT | Method::DELETE),
        ["playlists"] | ["playlists", ""] => matches!(*method, Method::GET | Method::POST),
        ["playlists", _] => matches!(*method, Method::GET | Method::PATCH | Method::DELETE),
        ["playlists", key, "tracks"] | ["playlists", key, "tracks", "bulk"]
            if !key.is_empty() && method == Method::POST =>
        {
            true
        }
        ["playlists", key, "rules"] | ["playlists", key, "tracks", "reorder"]
            if !key.is_empty() && method == Method::PUT =>
        {
            true
        }
        ["playlists", key, "tracks", tid] => {
            !key.is_empty() && !tid.is_empty() && method == Method::DELETE
        }
        _ => false,
    }
}
enum Edit {
    Add(Vec<String>, bool),
    Order(Vec<String>),
    Remove(String),
}
async fn edit(conn: &mut PgConnection, user: &str, key: &str, change: Edit) -> Result<()> {
    let smart: bool = sqlx::query_scalar(
        "SELECT smart_rules IS NOT NULL FROM playlists WHERE id=$1 AND user_id=$2 FOR UPDATE",
    )
    .bind(key)
    .bind(user)
    .fetch_optional(&mut *conn)
    .await?
    .ok_or_else(missing)?;
    if smart {
        return Err(invalid(
            "Intelligente Playlists werden durch ihre Regeln gepflegt.",
        ));
    }
    let mut ids = sqlx::query_scalar::<_, String>(
        "SELECT track_id FROM playlist_tracks WHERE playlist_id=$1 ORDER BY position FOR UPDATE",
    )
    .bind(key)
    .fetch_all(&mut *conn)
    .await?;
    let mut seen: HashSet<String> = ids.iter().cloned().collect();
    match change {
        Edit::Add(add, single) => {
            if !(1..=100).contains(&add.len()) {
                return Err(invalid("Bitte 1–100 Titel auswählen."));
            }
            let found = sqlx::query_scalar::<_, String>(
                "SELECT id FROM tracks WHERE id=ANY($1) FOR KEY SHARE",
            )
            .bind(&add)
            .fetch_all(&mut *conn)
            .await?
            .into_iter()
            .collect::<HashSet<_>>();
            for track in add {
                if !found.contains(&track) {
                    return Err(track_missing());
                }
                if seen.insert(track.clone()) {
                    ids.push(track)
                } else if single {
                    return Err(AppError::new(
                        Code::AlreadyExists,
                        "Der Track ist bereits in dieser Playlist vorhanden.",
                    ));
                }
            }
        }
        Edit::Order(order) => {
            if order.is_empty() || order.len() != ids.len() || !order.iter().all(|t| seen.remove(t))
            {
                return Err(invalid(
                    "Reorder-Anfrage muss alle Tracks der Playlist genau einmal enthalten.",
                ));
            }
            ids = order;
        }
        Edit::Remove(track) => {
            if !seen.contains(&track) {
                return Err(track_missing());
            }
            sqlx::query("DELETE FROM playlist_tracks WHERE playlist_id=$1 AND track_id=$2")
                .bind(key)
                .bind(&track)
                .execute(&mut *conn)
                .await?;
            ids.retain(|t| *t != track);
        }
    }
    // A single set-based write preserves added_at and closes gaps after cascaded deletes.
    sqlx::query(
        "INSERT INTO playlist_tracks(playlist_id,track_id,position,added_at)
        SELECT $1,tid,pos::int,now() FROM unnest($2::text[]) WITH ORDINALITY AS x(tid,pos)
        ON CONFLICT(playlist_id,track_id) DO UPDATE SET position=excluded.position
        WHERE playlist_tracks.position<>excluded.position",
    )
    .bind(key)
    .bind(ids)
    .execute(&mut *conn)
    .await?;
    sqlx::query("UPDATE playlists SET updated_at=now() WHERE id=$1")
        .bind(key)
        .execute(conn)
        .await?;
    Ok(())
}

pub async fn handle(
    db: &PgPool,
    user: &str,
    parts: &Parts,
    body: Body,
    id: &RequestId,
) -> Result<Response> {
    let method = &parts.method;
    let mut fields = parts.uri.path().trim_start_matches("/api/v1/").split('/');
    let resource = fields.next().ok_or_else(internal)?;
    let mut key = fields.next().unwrap_or_default().to_owned();
    if resource == "favorites" {
        return favorites(db, user, method, &key, id).await;
    }
    let suffix = fields.collect::<Vec<_>>();
    let headers = &parts.headers;
    let creating = method == Method::POST && key.is_empty();
    let mut detail = !key.is_empty();
    // Decode the bounded request before acquiring a pooled connection.
    let mut metadata = None;
    let mut rules = None;
    let mut edit_request = None;
    match (method, suffix.as_slice()) {
        (&Method::PATCH | &Method::POST, []) => {
            let input: Metadata = decode(headers, body).await?;
            let name = input.name.trim().to_owned();
            if name.is_empty() || name.len() > 128 {
                return Err(invalid("Ungültiger Playlist-Name."));
            }
            if !creating && input.smart_rules.is_some() {
                return Err(invalid("Bitte die Regeln separat ändern."));
            }
            metadata = Some((
                name,
                input.description.trim().to_owned(),
                input.smart_rules.map(Rules::validated).transpose()?,
            ));
            detail = false;
        }
        (&Method::PUT, ["rules"]) => {
            let input: RuleChange = decode(headers, body).await?;
            rules = Some(
                serde_json::from_value::<Option<Rules>>(input.smart_rules)
                    .map_err(|_| invalid("Ungültige Playlist-Regeln."))?
                    .map(Rules::validated)
                    .transpose()?,
            );
        }
        (&Method::POST, ["tracks"]) => {
            let input: Single = decode(headers, body).await?;
            if input.track_id.trim().is_empty() {
                return Err(invalid("Track-ID ist erforderlich."));
            }
            edit_request = Some(Edit::Add(vec![input.track_id.trim().into()], true));
        }
        (&Method::POST, ["tracks", "bulk"]) => {
            edit_request = Some(Edit::Add(
                decode::<Batch>(headers, body).await?.track_ids,
                false,
            ))
        }
        (&Method::PUT, ["tracks", "reorder"]) => {
            edit_request = Some(Edit::Order(decode::<Batch>(headers, body).await?.track_ids))
        }
        (&Method::DELETE, ["tracks", track]) => edit_request = Some(Edit::Remove((*track).into())),
        (&Method::DELETE | &Method::GET, []) => {}
        _ => return Err(missing()),
    }
    let mut tx = db.begin().await?;
    if method == Method::GET {
        sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
            .execute(&mut *tx)
            .await?;
    } else if let Some((name, description, smart)) = metadata {
        if creating{
            key=uuid::Uuid::new_v4().simple().to_string();
            sqlx::query("INSERT INTO playlists(id,user_id,name,description,smart_rules,created_at,updated_at)
                VALUES($1,$2,$3,$4,$5::jsonb,now(),now())")
                .bind(&key).bind(user).bind(name).bind(description).bind(smart.map(|r|json!(r).to_string())).execute(&mut *tx).await?;
        }else if sqlx::query("UPDATE playlists SET name=$3,description=$4,updated_at=now() WHERE id=$1 AND user_id=$2")
            .bind(&key).bind(user).bind(name).bind(description).execute(&mut *tx).await?.rows_affected()==0{return Err(missing())}
    } else if let Some(change) = edit_request {
        edit(&mut tx, user, &key, change).await?;
    } else {
        let result = if let Some(value) = rules {
            sqlx::query("UPDATE playlists SET smart_rules=$3::jsonb,updated_at=now() WHERE id=$1 AND user_id=$2")
                .bind(&key).bind(user).bind(value.map(|r|json!(r).to_string())).execute(&mut *tx).await?
        } else {
            sqlx::query("DELETE FROM playlists WHERE id=$1 AND user_id=$2")
                .bind(&key)
                .bind(user)
                .execute(&mut *tx)
                .await?
        };
        if result.rows_affected() == 0 {
            return Err(missing());
        }
        tx.commit().await?;
        return Ok(id.no_content());
    }
    let covers =
        key.is_empty() && *method == Method::GET && super::listening::param(parts, "covers") == "1";
    let mut items = read(&mut tx, user, &key, detail, covers).await?;
    tx.commit().await?;
    if key.is_empty() {
        return Ok(id.ok(items));
    }
    let item = items.pop().ok_or_else(missing)?;
    Ok(if creating {
        id.created(item)
    } else {
        id.ok(item)
    })
}
