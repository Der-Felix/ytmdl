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

/// Frequent words that the other listed languages do not share, as the lyrics index stores them:
/// lower case and without diacritics.
pub(super) const LANGUAGES: [(&str, &str); 9] = [
    (
        "de",
        "ich und nicht das ist mit auf wir sie der ein mich mein dich wenn auch",
    ),
    (
        "en",
        "the and you your that with this when what of they have just know never from",
    ),
    (
        "fr",
        "je les est pas dans que une pour mais avec sur moi qui tout nous mon",
    ),
    (
        "es",
        "el los una pero yo con cuando porque muy las hay ella quiero donde estoy mi",
    ),
    (
        "it",
        "che non il di sono questo perche piu della anche quando cosi io tutto come gli",
    ),
    (
        "pt",
        "nao voce eu uma meu minha pra mais quando vou tudo sem mas isso ele tem",
    ),
    (
        "nl",
        "ik niet een het van je dat met zijn maar voor heb mijn naar ook wat",
    ),
    (
        "tr",
        "bir bu ne ben sen beni seni icin gibi cok yok bana sana ama kadar degil",
    ),
    (
        "pl",
        "nie jest jak mnie tylko juz moje gdy kiedy przez dla czy mam ciebie wiem bede",
    ),
];

/// All categories must match; within one, any value does. A single genre or artist
/// stays in `genre`/`artist_id`, the only fields the other clients know.
#[derive(Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Rules {
    #[serde(skip_serializing_if = "String::is_empty")]
    genre: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    genres: Vec<String>,
    #[serde(skip_serializing_if = "String::is_empty")]
    artist_id: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    artist_ids: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    languages: Vec<String>,
    #[serde(skip_serializing_if = "zero")]
    year_from: i32,
    #[serde(skip_serializing_if = "zero")]
    year_to: i32,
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
fn merge(single: &mut String, many: &mut Vec<String>) {
    let mut seen = HashSet::new();
    *many = std::iter::once(std::mem::take(single))
        .chain(many.drain(..))
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty() && seen.insert(value.clone()))
        .collect();
    if many.len() == 1 {
        *single = many.remove(0);
    }
}
fn all<'a>(single: &'a str, many: &'a [String]) -> Vec<&'a str> {
    std::iter::once(single)
        .filter(|value| !value.is_empty())
        .chain(many.iter().map(String::as_str))
        .collect()
}
impl Rules {
    fn genres(&self) -> Vec<&str> {
        all(&self.genre, &self.genres)
    }
    fn artists(&self) -> Vec<&str> {
        all(&self.artist_id, &self.artist_ids)
    }
    fn validated(mut self) -> Result<Self> {
        merge(&mut self.genre, &mut self.genres);
        merge(&mut self.artist_id, &mut self.artist_ids);
        self.languages.sort();
        self.languages.dedup();
        if self.genres.len() > 50 || self.artist_ids.len() > 100 {
            return Err(invalid(
                "Bitte höchstens 50 Genres und 100 Künstler wählen.",
            ));
        }
        if !self
            .languages
            .iter()
            .all(|code| LANGUAGES.iter().any(|(known, _)| known == code))
        {
            return Err(invalid("Unbekannte Sprache in den Playlist-Regeln."));
        }
        if !(0..=9999).contains(&self.year_from)
            || !(0..=9999).contains(&self.year_to)
            || self.year_to != 0 && self.year_from > self.year_to
        {
            return Err(invalid(
                "Ungültiger Zeitraum: „Jahr von“ darf nicht nach „Jahr bis“ liegen.",
            ));
        }
        if self
            .genres()
            .iter()
            .any(|genre| genre.chars().count() > 80 || genre.chars().any(char::is_control))
            || self.artists().iter().any(|artist| artist.len() > 200)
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
        let (codes, words): (Vec<&str>, Vec<&str>) = LANGUAGES
            .iter()
            .flat_map(|(code, words)| words.split(' ').map(move |word| (*code, word)))
            .unzip();
        // Two words of a wanted language: a single one, such as "ne", is common elsewhere too.
        let plausible = LANGUAGES
            .iter()
            .filter(|(code, _)| self.languages.iter().any(|wanted| wanted == code))
            .flat_map(|(_, words)| {
                words
                    .match_indices(' ')
                    .map(move |(at, _)| words.split_at(at))
            })
            .map(|(before, rest)| {
                let word = before.rsplit(' ').next().unwrap_or(before);
                format!("{word}&({})", rest.trim_start().replace(' ', "|"))
            })
            .collect::<Vec<_>>()
            .join("|");
        Ok(sqlx::query_as(include_str!("playlist_members.sql"))
            .bind(user)
            .bind(self.artists())
            .bind(self.genres())
            .bind(self.favorites)
            .bind(self.added_days)
            .bind(&self.sort)
            .bind(self.limit)
            .bind(self.year_from)
            .bind(self.year_to)
            .bind(&self.languages)
            .bind((!plausible.is_empty()).then_some(plausible))
            .bind(codes)
            .bind(words)
            .fetch_all(conn)
            .await?)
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
        let mut artists = None;
        if let Some(raw) = row.try_get::<Option<&str>, _>(5)? {
            let rules = serde_json::from_str::<Rules>(raw)
                .map_err(|_| internal())?
                .validated()?;
            let selected = rules.members(conn, user).await?;
            item["smart_rules"] = json!(rules);
            artists = Some(
                rules
                    .artists()
                    .into_iter()
                    .map(str::to_owned)
                    .collect::<Vec<_>>(),
            )
            .filter(|ids| !ids.is_empty());
            item["track_count"] = json!(selected.len());
            item["duration_ms"] = json!(selected.iter().map(|(_, ms)| i64::from(*ms)).sum::<i64>());
            members = Some(selected.into_iter().map(|(id, _)| id).collect());
        }
        if detail {
            if let Some(ids) = artists {
                item["smart_artists"] = sqlx::query_as::<_, (String, String)>(
                    "SELECT id,name FROM artists WHERE id=ANY($1) ORDER BY name,id",
                )
                .bind(ids)
                .fetch_all(&mut *conn)
                .await?
                .into_iter()
                .map(|(id, name)| json!({"id":id,"name":name}))
                .collect();
            }
            item["tracks"] = Value::Array(tracks(conn, user, key, members).await?)
        } else if covers && let Some(ids) = members {
            smart[item["id"].as_str().ok_or_else(internal)?] = json!(ids);
        }
        result.push(item);
    }
    if covers {
        // The overview always starts with the favorites; the hearts are their only source.
        let (count, ms, newest): (i64, i64, Vec<String>) = sqlx::query_as(
            "SELECT count(*),COALESCE(sum(t.duration_ms),0)::bigint,
                COALESCE((array_agg(t.id ORDER BY f.created_at DESC,t.id))[1:50],'{}')
            FROM favorite_tracks f JOIN tracks t ON t.id=f.track_id WHERE f.user_id=$1",
        )
        .bind(user)
        .fetch_one(&mut *conn)
        .await?;
        smart["favorites"] = json!(newest);
        result.insert(
            0,
            json!({"id":"favorites","kind":"favorites","user_id":user,"name":"Favoriten",
            "description":"Alle Titel mit deinem Herz","track_count":count,"duration_ms":ms}),
        );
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rules_keep_single_values_compatible_and_reject_nonsense() {
        let rules = |value: Value| serde_json::from_value::<Rules>(value).unwrap().validated();
        let stored = |value: Value| json!(rules(value).ok().unwrap());
        let base = json!({"sort":"title","limit":20});
        let with = |key: &str, value: Value| {
            let mut all = base.clone();
            all[key] = value;
            all
        };
        assert_eq!(stored(base.clone()), base);
        assert_eq!(
            stored(with("genres", json!([" Pop ", "Pop", ""]))),
            with("genre", json!("Pop"))
        );
        let mut both = with("artist_id", json!("a"));
        both["artist_ids"] = json!(["b", "a"]);
        assert_eq!(stored(both), with("artist_ids", json!(["a", "b"])));
        assert_eq!(
            stored(with("languages", json!(["de", "de"]))),
            with("languages", json!(["de"]))
        );
        assert!(rules(with("languages", json!(["xx"]))).is_err());
        assert!(rules(with("languages", json!(["de", "xx"]))).is_err());
        assert!(rules(with("year_from", json!(-1))).is_err());
        let mut years = with("year_from", json!(2000));
        assert!(rules(years.clone()).is_ok());
        years["year_to"] = json!(1999);
        assert!(rules(years).is_err());
    }

    #[test]
    fn language_words_match_the_index_form() {
        for (code, words) in LANGUAGES {
            let words = words.split(' ').collect::<Vec<_>>();
            assert_eq!(words.iter().collect::<HashSet<_>>().len(), 16, "{code}");
            for word in words {
                assert_eq!(super::super::library::search::fold(word).0, word);
            }
        }
    }
}
