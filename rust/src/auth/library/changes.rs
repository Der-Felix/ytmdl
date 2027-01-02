//! Cursor protocol shared with the Go catalogue during rolling migration.
use super::*;
use axum::{
    body::{Body, to_bytes},
    http::{header, request::Parts},
};
use std::{collections::BTreeSet, io::Write};

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Position {
    s: String,
    m: i64,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    f: bool,
    x: i64,
    #[serde(skip_serializing_if = "zero")]
    k: i16,
    #[serde(skip_serializing_if = "String::is_empty")]
    i: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    r: String,
}
fn zero(n: &i16) -> bool {
    *n == 0
}

const ARTISTS: &str = "SELECT a.id,a.created_at,a.genres_json::text AS names,
    jsonb_strip_nulls(jsonb_build_object('id',a.id,'name',a.name,'sort_key',i.sort_key,
        'cover_hash',nullif(c.hash,'')))::text AS data
    FROM artists a JOIN artist_index i ON i.artist_id=a.id
    LEFT JOIN library_covers c ON c.kind='artists' AND c.entity_id=a.id WHERE ";
const RELEASES:&str="SELECT r.id,r.created_at,
    jsonb_strip_nulls(jsonb_build_object('id',r.id,'artist_id',nullif(r.artist_id,''),'title',r.title,
        'album_artist',r.album_artist,'release_type',r.release_type,'year',nullif(r.year,0),
        'title_key',i.title_key,'artist_key',i.artist_key,'cover_hash',nullif(c.hash,'')))::text AS data
    FROM releases r JOIN release_index i ON i.release_id=r.id
    LEFT JOIN library_covers c ON c.kind='releases' AND c.entity_id=r.id WHERE ";
const TRACKS:&str="SELECT t.id,t.created_at,coalesce(o.artists_json,t.artists_json)::text AS names,
    jsonb_strip_nulls(jsonb_build_object('id',t.id,'release_id',nullif(t.release_id,''),'artist_id',nullif(t.artist_id,''),
        'title',t.title,'album',nullif(coalesce(o.album,t.album),''),'album_artist',nullif(coalesce(o.album_artist,t.album_artist),''),
        'disc_number',nullif(t.disc_number,0),'track_number',nullif(t.track_number,0),'duration_ms',t.duration_ms,
        'year',nullif(coalesce(o.year,t.year),0),'lyrics_state',t.lyrics_state,'codec',nullif(f.codec,''),
        'size_bytes',nullif(f.size_bytes,0),'title_key',i.title_key,'album_key',nullif(i.album_key,''),'artist_key',nullif(i.artist_key,'')))::text AS data
    FROM tracks t JOIN track_index i ON i.track_id=t.id LEFT JOIN track_overrides o ON o.track_id=t.id
    LEFT JOIN LATERAL (SELECT codec,size_bytes FROM files WHERE track_id=t.id
        ORDER BY CASE WHEN t.duration_ms<=0 THEN 0 WHEN duration_ms<=0 THEN 1
        WHEN abs(duration_ms::bigint-t.duration_ms::bigint)<=15000 THEN 0 ELSE 2 END,path LIMIT 1) f ON true WHERE ";

async fn read(
    conn: &mut PgConnection,
    kind: i16,
    copy: Option<(&Position, i64)>,
    ids: &mut BTreeSet<String>,
) -> Result<Vec<Value>> {
    let (select, key) = match kind {
        1 => (ARTISTS, "a.id"),
        2 => (RELEASES, "r.id"),
        3 | 4 => (TRACKS, "t.id"),
        _ => return Err(invalid()),
    };
    let mut query = Sql::new(select);
    if let Some((pos, remaining)) = copy {
        if kind == 3 {
            query
                .push("(i.release_id,i.track_id) > (")
                .push_bind(pos.r.clone())
                .push(",")
                .push_bind(pos.i.clone())
                .push(") ORDER BY i.release_id,i.track_id");
        } else {
            if kind == 4 {
                query.push("i.release_id IS NULL AND ");
            }
            query
                .push(key)
                .push(" > ")
                .push_bind(pos.i.clone())
                .push(" ORDER BY ")
                .push(key);
        }
        query.push(" LIMIT ").push_bind(remaining);
    } else {
        query
            .push(key)
            .push(" = ANY(")
            .push_bind(ids.iter().cloned().collect::<Vec<_>>())
            .push(") ORDER BY ")
            .push(key);
    }
    let rows = query.build().fetch_all(conn).await?;
    let mut entries = Vec::with_capacity(rows.len());
    for row in rows {
        ids.remove(row.try_get::<&str, _>("id")?);
        let mut item: Value = serde_json::from_str(row.try_get("data")?).map_err(|_| internal())?;
        item["created_at"] = json!(timestamp(row.try_get("created_at")?));
        if kind != 2
            && let Ok(names) = serde_json::from_str::<Vec<String>>(row.try_get("names")?)
        {
            if kind == 1 {
                if !names.is_empty() {
                    item["genres"] = json!(names);
                }
            } else if names.len() != 1
                || names[0] != item["album_artist"].as_str().unwrap_or_default()
            {
                item["artists"] = json!(names);
            }
        }
        entries.push(item);
    }
    Ok(entries)
}

#[derive(Default, Serialize)]
struct Page {
    artists: Vec<Value>,
    releases: Vec<Value>,
    tracks: Vec<Value>,
    deleted: Deleted,
}
#[derive(Default, Serialize)]
struct Deleted {
    artists: BTreeSet<String>,
    releases: BTreeSet<String>,
    tracks: BTreeSet<String>,
}
impl Page {
    async fn copy(
        &mut self,
        conn: &mut PgConnection,
        pos: &mut Position,
        mut remaining: i64,
    ) -> Result<()> {
        while remaining > 0 {
            if !(1..=4).contains(&pos.k) {
                *pos = Position {
                    x: pos.x,
                    ..Default::default()
                };
                break;
            }
            let rows = read(conn, pos.k, Some((pos, remaining)), &mut BTreeSet::new()).await?;
            let n = rows.len() as i64;
            if let Some(last) = rows.last() {
                pos.i = last["id"].as_str().ok_or_else(internal)?.into();
                if pos.k == 3 {
                    pos.r = last["release_id"].as_str().ok_or_else(internal)?.into();
                }
            }
            match pos.k {
                1 => self.artists = rows,
                2 => self.releases = rows,
                _ => self.tracks.extend(rows),
            }
            if n < remaining {
                pos.k += 1;
                pos.r.clear();
                pos.i.clear();
            }
            remaining -= n;
        }
        Ok(())
    }
    async fn delta(
        &mut self,
        conn: &mut PgConnection,
        pos: &mut Position,
        horizon: i64,
        limit: i64,
    ) -> Result<bool> {
        let rows: Vec<(i64, i16, String)> = sqlx::query_as(
            "SELECT xid,kind,id FROM library_changes
            WHERE (xid,kind,id)>($1,$2,$3) AND xid<$4 ORDER BY xid,kind,id LIMIT $5",
        )
        .bind(pos.x)
        .bind(pos.k)
        .bind(&pos.i)
        .bind(horizon)
        .bind(limit + 1)
        .fetch_all(&mut *conn)
        .await?;
        let more = rows.len() > limit as usize;
        for (x, k, i) in rows.into_iter().take(limit as usize) {
            let set = match k {
                1 => &mut self.deleted.artists,
                2 => &mut self.deleted.releases,
                3 => &mut self.deleted.tracks,
                _ => return Err(internal()),
            };
            set.insert(i.clone());
            pos.x = x;
            pos.k = k;
            pos.i = i;
        }
        if !more {
            *pos = Position {
                x: pos.x.max(horizon),
                ..Default::default()
            };
        }
        for (k, ids, items) in [
            (1, &mut self.deleted.artists, &mut self.artists),
            (2, &mut self.deleted.releases, &mut self.releases),
            (3, &mut self.deleted.tracks, &mut self.tracks),
        ] {
            if !ids.is_empty() {
                *items = read(conn, k, None, ids).await?;
            }
        }
        Ok(more)
    }
}
pub(super) async fn handle(db: &PgPool, parts: &Parts, id: &RequestId) -> Result<Response> {
    let p = Params::parse(&parts.uri);
    let limit = p.number("limit", 2000, 1)?.min(5000);
    p.number("offset", 0, 0)?;
    let mut tx = db.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
        .execute(&mut *tx)
        .await?;
    let (horizon,purged,mark,start):(i64,i64,i64,String)=sqlx::query_as("SELECT pg_snapshot_xmin(pg_current_snapshot())::text::bigint+xid_offset,purged_before,mark,
        (SELECT token FROM library_sync_starts ORDER BY id DESC LIMIT 1) FROM library_sync_state").fetch_one(&mut *tx).await?;
    let mut pos = if p.get("cursor").is_empty() {
        Position {
            f: true,
            x: horizon,
            k: 1,
            ..Default::default()
        }
    } else {
        let raw = BASE64URL_NOPAD
            .decode(p.get("cursor").as_bytes())
            .map_err(|_| invalid())?;
        let cursor: Position = serde_json::from_slice(&raw).map_err(|_| invalid())?;
        if cursor.s.is_empty() || cursor.x < 0 || !(0..=5).contains(&cursor.k) {
            return Err(invalid());
        }
        let known:Option<i64>=sqlx::query_scalar("SELECT coalesce((SELECT n.mark FROM library_sync_starts n WHERE n.id>s.id ORDER BY n.id LIMIT 1),$2)
            FROM library_sync_starts s WHERE s.token=$1").bind(&cursor.s).bind(mark).fetch_optional(&mut *tx).await?;
        if known.is_none_or(|m| cursor.m > m) || cursor.x < purged {
            return Err(AppError::new(
                Code::SyncCursorExpired,
                "Bitte die Bibliothek neu laden.",
            ));
        }
        cursor
    };
    let full = pos.f;
    let mut data = Page::default();
    let more = if full {
        data.copy(&mut tx, &mut pos, limit).await?;
        true
    } else {
        data.delta(&mut tx, &mut pos, horizon, limit).await?
    };
    tx.commit().await?;
    pos.s = start;
    pos.m = sqlx::query_scalar(
        "UPDATE library_sync_state SET mark=mark+1,horizon=greatest(horizon,$1) RETURNING mark",
    )
    .bind(horizon)
    .fetch_one(db)
    .await?;
    let cursor = BASE64URL_NOPAD.encode(&serde_json::to_vec(&pos).map_err(|_| internal())?);
    let mut response = id.with_meta(data, json!({"cursor":cursor,"has_more":more,"full":full}));
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        header::HeaderValue::from_static("no-store"),
    );
    response.headers_mut().append(
        header::VARY,
        header::HeaderValue::from_static("Accept-Encoding"),
    );
    let gzip = parts
        .headers
        .get(header::ACCEPT_ENCODING)
        .and_then(|h| h.to_str().ok())
        .is_some_and(|s| {
            s.split(',').any(|v| {
                let mut iter = v.split(';');
                iter.next()
                    .is_some_and(|t| t.trim().eq_ignore_ascii_case("gzip"))
                    && iter.all(|a| {
                        a.trim()
                            .strip_prefix("q=")
                            .is_none_or(|q| q.parse::<f32>().is_ok_and(|w| w > 0.0))
                    })
            })
        });
    if gzip {
        let (mut parts, body) = response.into_parts();
        let bytes = to_bytes(body, usize::MAX).await.map_err(|_| internal())?;
        let compressed = tokio::task::spawn_blocking(move || {
            let mut writer = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
            writer.write_all(&bytes)?;
            writer.finish()
        })
        .await
        .map_err(|_| internal())?
        .map_err(|_| internal())?;
        parts.headers.remove(header::CONTENT_LENGTH);
        parts.headers.insert(
            header::CONTENT_ENCODING,
            header::HeaderValue::from_static("gzip"),
        );
        return Ok(Response::from_parts(parts, Body::from(compressed)));
    }
    Ok(response)
}
