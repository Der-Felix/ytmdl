pub(crate) mod cache;
mod extra;
mod score;
use super::{
    Result,
    collections::tracks,
    internal,
    listening::{param, zone},
};
use axum::{http::request::Parts, response::Response};
use chrono::{Datelike, NaiveDateTime, Timelike, Utc};
use score::Candidate;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sqlx::{PgConnection, PgPool, Postgres, Transaction};
use std::collections::{HashMap, HashSet};
use ytmdl_server::{
    apperr::{AppError, Code},
    response::RequestId,
};

macro_rules! query {
    ($name:literal) => {
        include_str!(concat!(env!("OUT_DIR"), "/mix-", $name, ".sql"))
    };
}
struct Spec {
    kind: &'static str,
    sql: &'static str,
    title: String,
    description: String,
    key: String,
    extra: Option<(Vec<String>, Vec<f64>)>,
}
impl Spec {
    fn new(
        kind: &'static str,
        sql: &'static str,
        title: &str,
        description: &str,
        key: &str,
    ) -> Self {
        Self {
            kind,
            sql,
            title: title.into(),
            description: description.into(),
            key: key.into(),
            extra: None,
        }
    }
    fn id(&self) -> String {
        let key = match self.kind {
            "genre" => self.key.to_lowercase(),
            "artist" => self.key.clone(),
            "daypart" | "decade" => return format!("{}-{}", self.kind, self.key),
            _ => return self.kind.into(),
        };
        format!("{}-{}", self.kind, hex::encode(&Sha256::digest(key)[..6]))
    }
}
const PERIODS: [(&str, &str, &str); 4] = [
    ("morning", "Dein Morgen-Mix", "Was du morgens gern hörst"),
    (
        "afternoon",
        "Dein Nachmittags-Mix",
        "Was du nachmittags gern hörst",
    ),
    ("evening", "Dein Abend-Mix", "Was du abends gern hörst"),
    ("night", "Dein Nacht-Mix", "Was du nachts gern hörst"),
];
fn period(hour: u32) -> usize {
    match hour {
        5..11 => 0,
        11..17 => 1,
        17..22 => 2,
        _ => 3,
    }
}
async fn daypart(
    conn: &mut PgConnection,
    user: &str,
    tz: &str,
    clock: NaiveDateTime,
    key: &str,
) -> Result<Option<Spec>> {
    let idx = if let Some(part) = key.strip_prefix("daypart-") {
        let Some(idx) = PERIODS.iter().position(|v| v.0 == part) else {
            return Ok(None);
        };
        idx
    } else {
        period(clock.hour())
    };
    let rows:Vec<(String,NaiveDateTime)>=sqlx::query_as("SELECT track_id,played_at AT TIME ZONE $2 FROM playback_events WHERE user_id=$1 AND played_at>now()-interval '120 days' ORDER BY played_at DESC LIMIT 20000")
        .bind(user).bind(tz).fetch_all(conn).await?;
    let weekend = |t: NaiveDateTime| t.weekday().number_from_monday() >= 6;
    let mut scores = HashMap::<String, f64>::new();
    let mut count = 0;
    for (track, time) in rows {
        if period(time.hour()) == idx {
            count += 1;
            *scores.entry(track).or_default() += if weekend(time) == weekend(clock) {
                1.5
            } else {
                1.0
            };
        }
    }
    if count < 20 {
        return Ok(None);
    }
    let mut weights = scores.into_iter().collect::<Vec<_>>();
    weights.sort_by(|(a, x), (b, y)| y.total_cmp(x).then_with(|| a.cmp(b)));
    let (k, t, d) = PERIODS[idx];
    let mut spec = Spec::new("daypart", query!("daypart"), t, d, k);
    spec.extra = Some(weights.into_iter().take(500).unzip());
    Ok(Some(spec))
}
async fn genres(conn: &mut PgConnection, user: &str) -> Result<Vec<Spec>> {
    let signals: Vec<(String, f64)> = sqlx::query_as(include_str!(
        "../../../backend/internal/database/repository/mixes/userGenres.sql"
    ))
    .bind(user)
    .fetch_all(&mut *conn)
    .await?;
    let excluded: Vec<String> = sqlx::query_scalar(
        "SELECT genre FROM listening_exclusions WHERE user_id=$1 AND kind='genre'",
    )
    .bind(user)
    .fetch_all(&mut *conn)
    .await?;
    let mut seen: HashSet<_> = signals
        .iter()
        .filter(|(_, w)| *w < 0.0)
        .map(|(g, _)| g.to_lowercase())
        .collect();
    let mut names = signals
        .into_iter()
        .filter(|(_, w)| *w > 0.0)
        .filter(|(g, _)| seen.insert(g.to_lowercase()))
        .take(8)
        .collect::<Vec<_>>();
    if names.len() < 6 {
        let library: Vec<(String, f64)> = sqlx::query_as(include_str!(
            "../../../backend/internal/database/repository/mixes/libraryGenres.sql"
        ))
        .fetch_all(conn)
        .await?;
        names.extend(
            library
                .into_iter()
                .filter(|(g, _)| seen.insert(g.to_lowercase())),
        );
    }
    Ok(names
        .into_iter()
        .filter(|(g, _)| {
            !excluded
                .iter()
                .any(|e| e.trim().to_lowercase() == g.to_lowercase())
        })
        .map(|(g, _)| Spec::new("genre", query!("genre"), "", "", &g))
        .collect())
}
async fn other_specs(
    conn: &mut PgConnection,
    user: &str,
    tz: &str,
    clock: NaiveDateTime,
    key: &str,
) -> Result<Vec<Spec>> {
    let wants = |kind: &str| key.is_empty() || key.split_once('-').is_some_and(|(k, _)| k == kind);
    let mut result = vec![];
    if wants("daypart") {
        result.extend(daypart(conn, user, tz, clock, key).await?);
    }
    if wants("artist") {
        let artists: Vec<(String, String)> =
            sqlx::query_as(include_str!(concat!(env!("OUT_DIR"), "/topArtists.sql")))
                .bind(user)
                .fetch_all(&mut *conn)
                .await?;
        for (id, name) in artists {
            result.push(Spec::new(
                "artist",
                query!("artist"),
                &format!("Mix: {name}"),
                &format!("{name} und ähnliche Künstler"),
                &id,
            ));
        }
    }
    result.extend([
        Spec::new(
            "favorites",
            query!("favorites"),
            "Favoriten-Mix",
            "Deine Favoriten, länger nicht Gehörtes zuerst",
            "",
        ),
        Spec::new(
            "on_repeat",
            query!("onRepeat"),
            "In Dauerschleife",
            "Deine meistgespielten Titel der letzten 30 Tage",
            "",
        ),
        Spec::new(
            "rediscover",
            query!("rediscover"),
            "Wiederentdecken",
            "Früher oft gehört, seit Wochen nicht mehr",
            "",
        ),
        Spec::new(
            "forgotten_favorites",
            query!("forgotten"),
            "Vergessene Favoriten",
            "Favoriten, die du seit Monaten nicht gehört hast",
            "",
        ),
    ]);
    if wants("decade") {
        let decades: Vec<i32> = sqlx::query_scalar(include_str!(
            "../../../backend/internal/database/repository/mixes/userDecades.sql"
        ))
        .bind(user)
        .fetch_all(conn)
        .await?;
        for d in decades {
            let short = if d > 1900 && d < 2000 { d % 100 } else { d };
            result.push(Spec::new(
                "decade",
                query!("decade"),
                &format!("Deine {short}er"),
                &format!("Deine Titel aus den {d}er-Jahren und mehr aus dem Jahrzehnt"),
                &d.to_string(),
            ));
        }
    }
    result.extend([
        Spec::new(
            "unheard",
            query!("unheard"),
            "Noch nicht gehört",
            "Unbekannte Titel deiner Künstler",
            "",
        ),
        Spec::new(
            "new",
            query!("new"),
            "Neu in der Mediathek",
            "In den letzten 30 Tagen hinzugekommen",
            "",
        ),
    ]);
    Ok(result)
}
fn describe(spec: &Spec, picked: &[&Candidate], number: usize) -> Value {
    let mut covers = vec![];
    let mut releases = vec![];
    for track in picked {
        if !track.release.is_empty() && !releases.contains(&&track.release) {
            covers.push(&track.id);
            releases.push(&track.release);
            if covers.len() == 4 {
                break;
            }
        }
    }
    for track in picked {
        if covers.len() == 4 {
            break;
        }
        if !covers.contains(&&track.id) {
            covers.push(&track.id);
        }
    }
    let group = match spec.kind {
        "unheard" | "new" => "discover",
        "decade" | "rediscover" | "forgotten_favorites" => "rewind",
        _ => "made_for_you",
    };
    let mut item = json!({"id":spec.id(),"kind":spec.kind,"title":spec.title,"description":spec.description,
        "group":group,"track_count":picked.len(),"cover_track_ids":covers,"cover_release_ids":releases,"cover_hashes":[]});
    match spec.kind {
        "genre" => {
            item["genre"] = json!(spec.key);
            item["title"] = json!(format!("Dein Mix {number}"));
            item["description"] = json!(if picked.iter().any(|c| c.liked()) {
                format!(
                    "Deine Favoriten aus {} und Titel, die du kaum kennst",
                    spec.key
                )
            } else {
                format!("Eine Auswahl aus {} in deiner Mediathek", spec.key)
            });
        }
        "artist" => item["artist_id"] = json!(spec.key),
        "decade" => item["decade"] = json!(spec.key.parse::<i32>().unwrap_or_default()),
        "daypart" => item["daypart"] = json!(spec.key),
        _ => {}
    }
    item
}
/// Everything read in one of these sees the same library and history.
async fn begin(db: &PgPool) -> Result<Transaction<'static, Postgres>> {
    let mut tx = db.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
        .execute(&mut *tx)
        .await?;
    Ok(tx)
}
pub(super) async fn handle(
    db: &PgPool,
    feeds: &cache::Feeds,
    user: &str,
    parts: &Parts,
    id: &RequestId,
) -> Result<Response> {
    let key = parts
        .uri
        .path()
        .strip_prefix("/api/v1/library/mixes/")
        .unwrap_or_default();
    let missing = || AppError::new(Code::PlaylistNotFound, "Mix nicht gefunden.");
    if key.len() > 100 {
        return Err(missing());
    }
    if !key.is_empty() {
        let mut tx = begin(db).await?;
        let tz = zone(&mut tx, parts).await?;
        let mut result = generate(&mut tx, user, &tz, key, false).await?;
        tx.commit().await?;
        return Ok(id.ok(result.pop().ok_or_else(missing)?));
    }
    // The preview is the start of the full feed.
    let preview = param(parts, "preview") == "1";
    let size = if preview { 4 } else { usize::MAX };
    let requested = param(parts, "tz");
    let cached = async || {
        let mut feed = feeds.get(db, user, &requested).await?;
        feed.truncate(size);
        Some(feed)
    };
    if let Some(feed) = cached().await {
        return Ok(id.ok(feed));
    }
    let _permit = match feeds.gate.try_acquire() {
        Ok(permit) => permit,
        Err(_) => {
            let permit = feeds.gate.acquire().await.map_err(|_| internal())?;
            // Another request may have computed it while this one waited.
            if let Some(feed) = cached().await {
                return Ok(id.ok(feed));
            }
            permit
        }
    };
    let mut tx = begin(db).await?;
    let tz = zone(&mut tx, parts).await?;
    let mark = if feeds.enabled && !preview {
        Some(cache::Mark::read(&mut tx, user, &tz).await?)
    } else {
        None
    };
    let result = generate(&mut tx, user, &tz, "", preview).await?;
    tx.commit().await?;
    if let Some(mark) = mark {
        if mark.store(db, user, &tz, &result).await.is_err() {
            eprintln!("mix cache unavailable");
        }
    } else if feeds.enabled {
        feeds.ask(db, user, &tz).await;
    }
    Ok(id.ok(result))
}
/// All mixes, the first four (`preview`) or the one with the id `key`.
async fn generate(
    tx: &mut PgConnection,
    user: &str,
    tz: &str,
    key: &str,
    preview: bool,
) -> Result<Vec<Value>> {
    let clock: NaiveDateTime = sqlx::query_scalar("SELECT now() AT TIME ZONE $1")
        .bind(tz)
        .fetch_one(&mut *tx)
        .await?;
    let now = Utc::now();
    // Every mix in this transaction sees the same listening history.
    let affinities: HashMap<String, f64> = sqlx::query_as::<_, (String, f64)>(include_str!(
        "../../../backend/internal/database/repository/mixes/affinity.sql"
    ))
    .bind(user)
    .fetch_all(&mut *tx)
    .await?
    .into_iter()
    .collect();
    let mut counts = HashMap::new();
    let mut result = vec![];
    // The home shelf shows the first four valid mixes. Only discover other
    // categories if the genre candidates did not fill it.
    let mut pending = if key.is_empty() || key.starts_with("genre-") {
        genres(tx, user).await?
    } else {
        vec![]
    }
    .into_iter();
    let mut include_others = !key.starts_with("genre-");
    while !preview || result.len() < 4 {
        let Some(spec) = pending.next() else {
            if !include_others {
                break;
            }
            include_others = false;
            pending = other_specs(tx, user, tz, clock, key).await?.into_iter();
            continue;
        };
        let mix_id = spec.id();
        let count = counts.entry(spec.kind).or_insert(0usize);
        let max = match spec.kind {
            "genre" => 6,
            "artist" => 3,
            "decade" => 2,
            _ => 1,
        };
        if *count >= max || (!key.is_empty() && key != mix_id && max == 1) {
            continue;
        }
        let mut query = sqlx::query(spec.sql)
            .bind(user)
            .bind(format!("{user}|{}|{mix_id}", clock.date()));
        match spec.kind {
            "artist" | "genre" => query = query.bind(&spec.key),
            "decade" => query = query.bind(spec.key.parse::<i32>().map_err(|_| internal())?),
            "daypart" => {
                let (ids, weights) = spec.extra.as_ref().ok_or_else(internal)?;
                query = query.bind(ids).bind(weights);
            }
            _ => {}
        }
        let pool = query
            .fetch_all(&mut *tx)
            .await?
            .into_iter()
            .map(|r| Candidate::read(r, now, &affinities))
            .collect::<Result<Vec<_>>>()?;
        let picked = score::compose(&pool, spec.kind, &spec.key);
        if picked.len() < 10 {
            continue;
        }
        *count += 1;
        if !key.is_empty() && key != mix_id {
            continue;
        }
        let mut item = describe(&spec, &picked, *count);
        if !key.is_empty() {
            let ids = picked.iter().map(|t| t.id.clone()).collect();
            item["tracks"] = json!(tracks(tx, user, "", Some(ids)).await?);
        }
        result.push(item);
        if !key.is_empty() {
            break;
        }
    }
    let room = match (key.is_empty(), preview) {
        (true, false) => usize::MAX,
        (true, true) => 4 - result.len(),
        (false, _) => 1 - result.len(),
    };
    result.extend(extra::mixes(tx, user, clock, &affinities, key, room).await?);
    let covers: Vec<_> = result
        .iter()
        .flat_map(|m| {
            m["cover_release_ids"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
        })
        .collect();
    if !covers.is_empty() {
        let hashes: HashMap<String, String> = sqlx::query_as(
            "SELECT entity_id,hash FROM library_covers WHERE kind='releases' AND entity_id=ANY($1)",
        )
        .bind(covers)
        .fetch_all(&mut *tx)
        .await?
        .into_iter()
        .collect();
        for m in &mut result {
            let values = m["cover_release_ids"]
                .as_array()
                .ok_or_else(internal)?
                .iter()
                .map(|id| {
                    hashes
                        .get(id.as_str().unwrap_or_default())
                        .cloned()
                        .unwrap_or_default()
                })
                .collect::<Vec<_>>();
            m["cover_hashes"] = json!(values);
        }
    }
    Ok(result)
}
