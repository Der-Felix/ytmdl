pub(super) mod audits;
mod changes;
pub(super) mod search;
const RANK: &str = r#"CASE WHEN starts_with(search,E'\t'||term||E'\n') THEN 1
                    WHEN starts_with(search,E'\t'||term) THEN 2
                    WHEN strpos(search,E'\v'||term||E'\n')>0 THEN 3 WHEN strpos(search,E'\v'||term)>0 THEN 4
                    WHEN strpos(search,E'\f'||term||E'\n')>0 THEN 5 WHEN strpos(search,E'\f'||term)>0 THEN 6
                    ELSE 7 END"#;
mod detail;
use super::{Result, collections::tracks, internal, store::timestamp};
use axum::{http::Uri, response::Response};
use data_encoding::BASE64URL_NOPAD;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::{PgConnection, PgPool, Postgres, QueryBuilder, Row};
use std::collections::HashMap;
use ytmdl_server::{
    apperr::{AppError, Code},
    response::{Meta, RequestId, WindowMeta},
};

type Sql = QueryBuilder<Postgres>;
fn invalid() -> AppError {
    AppError::new(
        Code::InvalidRequest,
        "Ungültige Filter, Sortierung oder Listenposition.",
    )
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Artist,
    Release,
    Track,
}
impl Kind {
    fn parse(path: &str) -> Option<Self> {
        let path = path.strip_prefix("/api/v1/library/")?;
        match path.strip_prefix("index/").unwrap_or(path) {
            "artists" => Some(Self::Artist),
            "releases" => Some(Self::Release),
            "tracks" => Some(Self::Track),
            _ => None,
        }
    }
    fn id(self) -> &'static str {
        match self {
            Self::Artist => "i.artist_id",
            Self::Release => "i.release_id",
            Self::Track => "i.track_id",
        }
    }
}
pub fn matches(path: &str) -> bool {
    matches!(
        path,
        "/api/v1/library/lyrics/backfill/preview"
            | "/api/v1/library/changes"
            | "/api/v1/library/search"
    ) || audits::matches(path)
        || Kind::parse(path).is_some()
        || detail::parse(path).is_some()
}

#[derive(Default)]
struct Params(HashMap<String, String>);
impl Params {
    fn parse(uri: &Uri) -> Self {
        let mut p = Self::default();
        for (k, v) in url::form_urlencoded::parse(uri.query().unwrap_or_default().as_bytes()) {
            p.0.entry(k.into_owned())
                .or_insert_with(|| v.trim().to_owned());
        }
        p
    }
    fn get(&self, k: &str) -> &str {
        self.0.get(k).map(String::as_str).unwrap_or_default()
    }
    fn number(&self, k: &str, fallback: i64, min: i64) -> Result<i64> {
        match self.get(k) {
            "" => Ok(fallback),
            s => s.parse().ok().filter(|n| *n >= min).ok_or_else(invalid),
        }
    }
}

#[derive(Serialize, Deserialize)]
struct Cursor {
    s: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    d: bool,
    k: Vec<String>,
}
struct List {
    kind: Kind,
    sort: String,
    desc: bool,
    keys: Vec<&'static str>,
    params: Params,
    folded: String,
}
impl List {
    async fn new(conn: &mut PgConnection, kind: Kind, p: Params) -> Result<Self> {
        use Kind::*;
        let query = p.get("q");
        let genre = p.get("genre");
        if query.len() > 200
            || genre.chars().count() > 80
            || genre.chars().any(char::is_control)
            || (!genre.is_empty() && p.get("genre_missing") == "true")
        {
            return Err(invalid());
        }
        let folded = if query.is_empty() {
            String::new()
        } else {
            sqlx::query_scalar("SELECT library_fold($1)")
                .bind(query)
                .fetch_one(conn)
                .await?
        };
        let mut sort = p.get("sort").to_ascii_lowercase();
        let fallback = if kind == Artist { "name" } else { "recent" };
        if sort.is_empty() || (kind == Track && sort == "relevance" && query.is_empty()) {
            sort = fallback.into()
        }
        let mut desc = match p.get("order").to_ascii_lowercase().as_str() {
            "" => matches!(
                sort.as_str(),
                "recent" | "year" | "duration" | "release_count"
            ),
            "desc" => true,
            "asc" => false,
            _ => return Err(invalid()),
        };
        let mut keys = match (kind, sort.as_str()) {
            (_, "recent") => vec!["i.created_at"],
            (Artist, "name") => vec!["i.sort_key"],
            (Artist, "release_count") => vec!["i.release_count", "i.sort_key"],
            (Track | Release, "title") => vec!["i.title_key"],
            (Track | Release, "artist") => vec!["i.artist_key", "i.title_key"],
            (Track | Release, "year") => vec!["i.year", "i.title_key"],
            (Track, "duration") => vec!["i.duration_ms", "i.title_key"],
            (Track, "album") => vec![
                "i.album_key",
                "i.artist_key",
                "COALESCE(i.release_id,'')",
                "i.disc_number",
                "i.track_number",
            ],
            (Track, "track_number") => vec!["i.disc_number", "i.track_number", "i.title_key"],
            (Track, "relevance") => {
                // FNV-1a is the Go cursor's query identifier.
                let hash = folded.bytes().fold(0xcbf29ce484222325u64, |h, b| {
                    (h ^ u64::from(b)).wrapping_mul(0x100000001b3)
                });
                sort = format!("relevance {desc} {hash:x}");
                let rank = if desc { "i.rank" } else { "(-i.rank)" };
                desc = true;
                vec![rank, "i.created_at"]
            }
            _ => return Err(invalid()),
        };
        keys.push(kind.id());
        Ok(Self {
            kind,
            sort,
            desc,
            keys,
            params: p,
            folded,
        })
    }
    fn by_name(&self) -> bool {
        matches!(self.sort.as_str(), "album" | "artist" | "title" | "name")
    }
    fn order(&self) -> String {
        self.keys
            .iter()
            .map(|k| format!("{k} {}", if self.desc { "DESC" } else { "ASC" }))
            .collect::<Vec<_>>()
            .join(",")
    }
    fn encode(&self, keys: Vec<String>) -> Result<String> {
        let raw = serde_json::to_string(&Cursor {
            s: self.sort.clone(),
            d: self.desc,
            k: keys,
        })
        .map_err(|_| internal())?
        .replace('&', "\\u0026")
        .replace('<', "\\u003c")
        .replace('>', "\\u003e")
        .replace('\u{2028}', "\\u2028")
        .replace('\u{2029}', "\\u2029");
        Ok(BASE64URL_NOPAD.encode(raw.as_bytes()))
    }
    fn behind(&self, q: &mut Sql, after: &str) -> Result<()> {
        if after.is_empty() {
            return Ok(());
        }
        let raw = BASE64URL_NOPAD
            .decode(after.as_bytes())
            .map_err(|_| invalid())?;
        let cursor: Cursor = serde_json::from_slice(&raw).map_err(|_| invalid())?;
        if cursor.s != self.sort || cursor.d != self.desc || cursor.k.len() != self.keys.len() {
            return Err(invalid());
        }
        q.push(" AND (")
            .push(self.keys.join(","))
            .push(if self.desc { ") < (" } else { ") > (" });
        for (i, (key, val)) in self.keys.iter().zip(cursor.k).enumerate() {
            if i != 0 {
                q.push(",");
            }
            match *key {
                "i.created_at" => {
                    let micros = val.parse::<i64>().map_err(|_| invalid())?;
                    if !(-62167219200000000..=253402300799999999).contains(&micros) {
                        return Err(invalid());
                    }
                    q.push_bind(
                        chrono::DateTime::from_timestamp_micros(micros).ok_or_else(invalid)?,
                    );
                }
                "i.release_count" | "i.year" | "i.duration_ms" | "i.disc_number"
                | "i.track_number" | "i.rank" | "(-i.rank)" => {
                    q.push_bind(val.parse::<i64>().map_err(|_| invalid())?);
                }
                _ => {
                    if val.contains('\0') {
                        return Err(invalid());
                    }
                    q.push_bind(val);
                }
            }
        }
        q.push(")");
        Ok(())
    }
    // Only constants selected by the enums above enter SQL syntax. User data is bound.
    fn source(&self, q: &mut Sql, user: &str) -> Result<()> {
        let p = &self.params;
        q.push(" FROM ");
        match self.kind {
            Kind::Artist if self.sort == "release_count" => {
                q.push("(SELECT a.*,COALESCE(n.c,0) AS release_count FROM artist_index a LEFT JOIN (SELECT artist_id,count(*) c FROM release_index GROUP BY artist_id) n USING(artist_id))");
            }
            Kind::Artist => {
                q.push("artist_index");
            }
            Kind::Release => {
                q.push("release_index");
            }
            Kind::Track if self.sort.starts_with("relevance ") => {
                q.push(r#"(SELECT t.*,"#)
                    .push(RANK)
                    .push(r#" AS rank FROM track_index t CROSS JOIN (SELECT "#)
                    .push_bind(&self.folded)
                    .push("::text AS term) terms)");
            }
            Kind::Track => {
                q.push("track_index");
            }
        }
        q.push(" i WHERE true");
        if self.kind != Kind::Artist {
            let year = p.number("year", 0, 0)?;
            if year > 9999 {
                return Err(invalid());
            }
            if year > 0 {
                q.push(" AND i.year=").push_bind(year);
            }
            if !p.get("artist_id").is_empty() {
                q.push(" AND i.artist_id=").push_bind(p.get("artist_id"));
            }
        }
        if self.kind == Kind::Track {
            if !p.get("release_id").is_empty() {
                q.push(" AND i.release_id=").push_bind(p.get("release_id"));
            }
            match p.get("lyrics_state") {
                "" => {}
                s @ ("unknown" | "available_plain" | "available_synced" | "instrumental"
                | "not_found") => {
                    q.push(" AND i.lyrics_state=").push_bind(s);
                }
                _ => return Err(invalid()),
            }
            if matches!(
                p.get("favorite").to_ascii_lowercase().as_str(),
                "true" | "1"
            ) {
                q.push(" AND i.track_id IN (SELECT track_id FROM favorite_tracks WHERE user_id=")
                    .push_bind(user)
                    .push(")");
            }
        }
        if self.kind == Kind::Release {
            match p.get("release_type") {
                "" => {}
                s @ ("album" | "single" | "ep" | "live" | "compilation" | "remix") => {
                    q.push(" AND i.release_type=").push_bind(s);
                }
                _ => return Err(invalid()),
            }
            if p.get("in_library") == "true" {
                q.push(" AND i.release_id IN (SELECT release_id FROM track_index)");
            }
        }
        if !p.get("genre").is_empty() {
            q.push(
                r#" AND EXISTS(SELECT 1 FROM artists a,jsonb_array_elements_text(a.genres_json) g
                WHERE a.id=i.artist_id AND lower(g COLLATE "pg_c_utf8")=lower("#,
            )
            .push_bind(p.get("genre"))
            .push(r#" COLLATE "pg_c_utf8"))"#);
        } else if p.get("genre_missing") == "true" {
            q.push(" AND NOT EXISTS(SELECT 1 FROM artists a WHERE a.id=i.artist_id AND a.genres_json!='[]'::jsonb)");
        }
        let text = p.get("q");
        if !text.is_empty() {
            let pattern = if self.folded.is_empty() {
                "\n\n".to_string()
            } else {
                format!(
                    "%{}%",
                    self.folded
                        .replace('\\', "\\\\")
                        .replace('%', "\\%")
                        .replace('_', "\\_")
                )
            };
            q.push(" AND (i.search LIKE ").push_bind(pattern);
            if self.kind == Kind::Track {
                let code = text
                    .to_ascii_lowercase()
                    .chars()
                    .filter(char::is_ascii_alphanumeric)
                    .collect::<String>();
                q.push(" OR (i.isrc<>'' AND i.isrc=")
                    .push_bind(if code.len() == 12 {
                        code
                    } else {
                        text.to_lowercase()
                    })
                    .push(")");
            }
            q.push(")");
        }
        Ok(())
    }
}

impl List {
    fn key_array(&self) -> String {
        let keys = self
            .keys
            .iter()
            .map(|k| {
                if *k == "i.created_at" {
                    "(extract(epoch FROM i.created_at)*1000000)::bigint::text".to_string()
                } else {
                    format!("({k})::text")
                }
            })
            .collect::<Vec<_>>()
            .join(",");
        format!("ARRAY[{keys}]")
    }
    async fn index(&self, conn: &mut PgConnection, user: &str, id: &RequestId) -> Result<Response> {
        let initial = if self.by_name() {
            format!("left({},1)", self.keys[0])
        } else {
            "''::text".into()
        };
        let mut q = Sql::new("SELECT n,initial,keys FROM (SELECT row_number() OVER w AS n,");
        q.push(&initial)
            .push(" AS initial,lead(")
            .push(&initial)
            .push(") OVER w AS following,")
            .push(self.key_array())
            .push(" AS keys");
        self.source(&mut q, user)?;
        q.push(" WINDOW w AS (ORDER BY ").push(self.order()).push(
            " ROWS UNBOUNDED PRECEDING)) records
            WHERE n%1000=0 OR following IS DISTINCT FROM initial ORDER BY n",
        );
        let mut total = 0i64;
        let mut positions = Vec::new();
        let mut letters: Vec<Value> = Vec::new();
        for row in q.build().fetch_all(conn).await? {
            let n: i64 = row.try_get(0)?;
            if n % 1000 == 0 {
                positions.push(self.encode(row.try_get(2)?)?)
            }
            if self.by_name() {
                let letter = match row.try_get::<&str, _>(1)? {
                    s if s < "a" => "#".into(),
                    s if s <= "z" => s.to_ascii_uppercase(),
                    _ => "…".into(),
                };
                if let Some(last) = letters.last_mut().filter(|v| v["letter"] == letter) {
                    last["count"] = json!(n - last["start"].as_i64().ok_or_else(internal)?)
                } else {
                    letters.push(json!({"letter":letter,"start":total,"count":n-total}))
                }
            }
            total = n;
        }
        Ok(id.ok(json!({"total":total,"positions":positions,"letters":letters,"step":1000})))
    }
    async fn page(&self, conn: &mut PgConnection, user: &str, id: &RequestId) -> Result<Response> {
        let (default, max) = if self.kind == Kind::Track {
            (50, 100)
        } else {
            (24, 120)
        };
        let p = &self.params;
        let limit = p.number("limit", default, 1)?.min(max);
        let offset = p.number("offset", 0, 0)?;
        let window = p.0.contains_key("after");
        if window && offset > 999 {
            return Err(invalid());
        }
        let mut q = Sql::new("SELECT ");
        q.push(self.kind.id()).push(",").push(self.key_array());
        self.source(&mut q, user)?;
        self.behind(&mut q, p.get("after"))?;
        q.push(" ORDER BY ")
            .push(self.order())
            .push(" LIMIT ")
            .push_bind(limit + i64::from(window))
            .push(" OFFSET ")
            .push_bind(offset);
        let mut rows = q.build().fetch_all(&mut *conn).await?;
        let limit = limit as usize;
        let more = rows.len() > limit;
        rows.truncate(limit);
        let ids = rows
            .iter()
            .map(|r| r.try_get(0))
            .collect::<sqlx::Result<Vec<String>>>()?;
        let out = entities(conn, user, self.kind, ids).await?;
        let count = out.len();
        if window {
            let next = match rows.last() {
                Some(r) => self.encode(r.try_get(1)?)?,
                None => String::new(),
            };
            Ok(id.window(
                out,
                WindowMeta {
                    count,
                    limit,
                    has_more: more,
                    next: &next,
                },
            ))
        } else {
            let mut q = Sql::new("SELECT count(*)");
            self.source(&mut q, user)?;
            let total: i64 = q.build_query_scalar().fetch_one(conn).await?;
            Ok(id.list(
                out,
                Meta {
                    count,
                    limit,
                    offset: offset as usize,
                    total: total as usize,
                },
            ))
        }
    }
}

async fn entities(
    conn: &mut PgConnection,
    user: &str,
    kind: Kind,
    ids: Vec<String>,
) -> Result<Vec<Value>> {
    if kind == Kind::Track {
        return tracks(conn, user, "", Some(ids)).await;
    }
    let query = if kind == Kind::Artist {
        sqlx::query("SELECT jsonb_strip_nulls(jsonb_build_object(
        'id',a.id,'name',a.name,'provider',a.provider,'source_id',a.source_id,'source_url',a.source_url,
        'image_url',CASE WHEN EXISTS(SELECT 1 FROM library_artwork ar WHERE ar.kind='artists' AND ar.entity_id=a.id)
            THEN '/api/v1/library/artists/'||a.id||'/artwork' ELSE NULLIF(a.image_url,'') END,
        'genres',NULLIF(a.genres_json,'[]'::jsonb),'cover_hash',c.hash,
        'release_count',(SELECT count(*) FROM releases WHERE artist_id=a.id),
        'track_count',(SELECT count(*) FROM tracks WHERE artist_id=a.id),
        'total_size_bytes',(SELECT COALESCE(sum(f.size_bytes),0) FROM track_index t JOIN files f ON f.track_id=t.track_id WHERE t.artist_id=a.id)
        ))::text,a.created_at FROM unnest($1::text[]) WITH ORDINALITY p(key,n) JOIN artists a ON a.id=p.key
        LEFT JOIN library_covers c ON c.entity_id=a.id AND c.kind='artists' ORDER BY p.n")
    } else {
        sqlx::query("SELECT jsonb_strip_nulls(jsonb_build_object(
        'id',r.id,'title',r.title,'artists',r.artists_json,'album_artist',r.album_artist,
        'release_type',r.release_type,'year',r.year,'release_date',NULLIF(r.release_date,''),
        'track_count',r.track_count,'cover_url',NULLIF(r.cover_url,''),'cover_hash',c.hash,
        'provider',r.provider,'source_id',r.source_id,'source_url',r.source_url,'compilation',NULLIF(r.compilation,false),
        'track_count_in_library',(SELECT count(*) FROM tracks WHERE release_id=r.id),
        'total_size_bytes',(SELECT COALESCE(sum(f.size_bytes),0) FROM tracks t JOIN files f ON f.track_id=t.id WHERE t.release_id=r.id)
        ))::text,r.created_at FROM unnest($1::text[]) WITH ORDINALITY p(key,n) JOIN releases r ON r.id=p.key
        LEFT JOIN library_covers c ON c.entity_id=r.id AND c.kind='releases' ORDER BY p.n")
    };
    query
        .bind(ids)
        .fetch_all(conn)
        .await?
        .into_iter()
        .map(|row| {
            let mut item: Value = serde_json::from_str(row.try_get(0)?).map_err(|_| internal())?;
            item["created_at"] = json!(timestamp(row.try_get(1)?));
            Ok(item)
        })
        .collect()
}

pub async fn handle(
    db: &PgPool,
    user: &str,
    parts: &axum::http::request::Parts,
    id: &RequestId,
) -> Result<Response> {
    let uri = &parts.uri;
    if uri.path() == "/api/v1/library/lyrics/backfill/preview" {
        let row=sqlx::query("SELECT count(*) AS tracks_scanned,
            count(*) FILTER(WHERE lyrics_state='available_synced') AS already_lrc,
            count(*) FILTER(WHERE lyrics_state='available_plain') AS already_txt,
            count(*) FILTER(WHERE lyrics_state='instrumental') AS instrumental,
            count(*) FILTER(WHERE lyrics_state IN ('not_found','unknown')) AS missing,
            count(*) FILTER(WHERE lyrics_state IN ('not_found','unknown') AND
                (lyrics_checked_at IS NULL OR lyrics_checked_at<now()-interval '336 hours')) AS eligible FROM tracks").fetch_one(db).await?;
        let mut data = json!({});
        for k in [
            "tracks_scanned",
            "already_lrc",
            "already_txt",
            "instrumental",
            "missing",
            "eligible",
        ] {
            data[k] = json!(row.try_get::<i64, _>(k)?);
        }
        return Ok(id.ok(data));
    }
    if audits::matches(uri.path()) {
        return audits::handle(db, uri, id).await;
    }
    if uri.path() == "/api/v1/library/changes" {
        return changes::handle(db, parts, id).await;
    }
    let mut tx = db.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
        .execute(&mut *tx)
        .await?;
    if uri.path() == "/api/v1/library/search" {
        let data = search::search(&mut tx, user, Params::parse(uri)).await?;
        tx.commit().await?;
        return Ok(id.ok(data));
    }
    if let Some((kind, key)) = detail::parse(uri.path()) {
        let data = detail::read(&mut tx, user, kind, key).await?;
        tx.commit().await?;
        return Ok(id.ok(data));
    }
    let kind = Kind::parse(uri.path()).ok_or_else(invalid)?;
    let list = List::new(&mut tx, kind, Params::parse(uri)).await?;
    let result = if uri.path().contains("/index/") {
        list.index(&mut tx, user, id).await?
    } else {
        list.page(&mut tx, user, id).await?
    };
    tx.commit().await?;
    Ok(result)
}

#[derive(Deserialize)]
struct Health {
    healthy: i64,
    issues: i64,
    scanned: bool,
}

pub(super) async fn stats(
    db: &PgPool,
    local: Option<(i64, i64)>,
    proxy: &super::runtime::Backend,
    ip: std::net::IpAddr,
    session: &str,
    id: &RequestId,
) -> Result<Response> {
    let snapshot = async {
        if let Some((healthy, issues)) = local {
            return Ok(Health {
                healthy,
                issues,
                scanned: true,
            });
        }
        super::runtime::snapshot::<Health>(
            proxy,
            ip,
            session,
            "/api/v1/library/runtime/scan-health",
            None,
        )
        .await
    };
    let aggregate=sqlx::query_scalar::<_,String>("SELECT jsonb_build_object(
        'total_artists',(SELECT count(*) FROM artists),'total_releases',(SELECT count(*) FROM releases),
        'total_tracks',(SELECT count(*) FROM tracks),'total_files',(SELECT count(*) FROM files),
        'total_bytes',(SELECT coalesce(sum(size_bytes),0) FROM files),
        'lyrics_coverage',coalesce((SELECT jsonb_object_agg(lyrics_state,n) FROM (SELECT lyrics_state,count(*) AS n FROM tracks GROUP BY lyrics_state) l),'{}'),
        'codec_breakdown',coalesce((SELECT jsonb_object_agg(codec,n) FROM (SELECT codec,count(*) AS n FROM files WHERE codec<>'' GROUP BY codec) c),'{}')
        )::text").fetch_one(db);
    let (health, raw) = tokio::join!(snapshot, aggregate);
    let health = health?;
    let mut data: Value = serde_json::from_str(&raw?).map_err(|_| internal())?;
    data["healthy_count"] = if health.scanned {
        json!(health.healthy)
    } else {
        data["total_files"].clone()
    };
    data["issue_count"] = json!(health.issues);
    Ok(id.ok(data))
}
