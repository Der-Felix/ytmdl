//! Catalogue rows of one placed file. Every function runs in the caller's
//! transaction and uses the advisory lock keys of the original worker.
use super::{Audio, Release, Result, Source, Track};
use serde_json::json;
use sqlx::PgConnection;
use ytmdl_server::{
    discography::identity,
    matcher::{artist as normalize, isrc},
};

pub(super) fn new_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}
fn number(value: i64) -> Result<i32> {
    i32::try_from(value).map_err(|_| super::invalid())
}

/// By id, then ISRC, then identity key and runtime.
pub(super) async fn find(
    conn: &mut PgConnection,
    t: &Track,
    tolerance_ms: i32,
) -> Result<Option<String>> {
    let t = &t.recording;
    let known = sqlx::query_scalar(
        "SELECT id FROM tracks WHERE id=$1 OR ($2<>'' AND isrc=$2) ORDER BY id=$1 DESC LIMIT 1",
    )
    .bind(&t.id)
    .bind(isrc(&t.isrc).unwrap_or_default())
    .fetch_optional(&mut *conn)
    .await?;
    if known.is_some() {
        return Ok(known);
    }
    let key = identity(t);
    Ok(sqlx::query_scalar(include_str!("find.sql"))
        .bind(key.keys)
        .bind(key.legacy_live_keys)
        .bind(key.older_scheme_keys)
        .bind(key.older_scheme_live_keys)
        .bind(key.live)
        .bind(key.release_provider)
        .bind(key.release_source_id)
        .bind(t.duration_ms)
        .bind(tolerance_ms)
        .fetch_optional(conn)
        .await?)
}

/// Releases carry no provider artist id here, so the source is always the
/// synthetic key derived from the name.
async fn artist(conn: &mut PgConnection, r: &Release, canonical: &str) -> Result<String> {
    let name = r.artist.as_str();
    let source = format!("artist:{}", normalize(name));
    let link = async |conn: &mut PgConnection, id: &str, primary: bool| {
        sqlx::query("INSERT INTO artist_sources(id,artist_id,provider,source_kind,source_id,is_primary,created_at,updated_at)
 VALUES($1,$2,$3,'legacy_synthetic',$4,$5,now(),now()) ON CONFLICT(provider,source_id) DO UPDATE SET updated_at=excluded.updated_at")
            .bind(new_id()).bind(id).bind(&r.provider).bind(&source).bind(primary)
            .execute(conn).await
    };
    if !canonical.is_empty()
        && let Some(id) = sqlx::query_scalar::<_, String>("SELECT id FROM artists WHERE id=$1")
            .bind(canonical)
            .fetch_optional(&mut *conn)
            .await?
    {
        link(conn, &id, false).await?;
        return Ok(id);
    }
    let known = sqlx::query_scalar::<_, String>(
        "SELECT id FROM (SELECT artist_id AS id,0 AS rank FROM artist_sources WHERE provider=$1 AND source_id=$2
 UNION ALL SELECT id,1 FROM artists WHERE provider=$1 AND source_id=$2) a ORDER BY rank LIMIT 1",
    )
    .bind(&r.provider)
    .bind(&source)
    .fetch_optional(&mut *conn)
    .await?;
    if let Some(id) = known {
        sqlx::query("UPDATE artists SET name=$2,sort_key=$3,updated_at=now() WHERE id=$1 AND name<>$2 AND $2<>'Unknown Artist'")
            .bind(&id).bind(name).bind(normalize(name)).execute(&mut *conn).await?;
        link(conn, &id, true).await?;
        return Ok(id);
    }
    let subscribed = sqlx::query_as::<_, (String, String)>(
        "SELECT s.artist_id,x.artist_image_url FROM artist_subscriptions x
 JOIN artist_sources s ON s.provider=x.provider AND s.source_id=x.artist_source_id
 WHERE x.provider=$1 AND lower(x.artist_name)=lower($2) ORDER BY x.id LIMIT 1",
    )
    .bind(&r.provider)
    .bind(name)
    .fetch_optional(&mut *conn)
    .await?;
    if let Some((id, image)) = subscribed {
        link(conn, &id, false).await?;
        sqlx::query("UPDATE artists SET image_url=$2,updated_at=now() WHERE id=$1 AND image_url='' AND $2<>''")
            .bind(&id).bind(image).execute(conn).await?;
        return Ok(id);
    }
    let id = if canonical.is_empty() {
        new_id()
    } else {
        canonical.to_owned()
    };
    sqlx::query("INSERT INTO artists(id,name,sort_key,provider,source_id,created_at,updated_at) VALUES($1,$2,$3,$4,$5,now(),now())")
        .bind(&id).bind(name).bind(normalize(name)).bind(&r.provider).bind(&source)
        .execute(&mut *conn).await?;
    link(conn, &id, true).await?;
    Ok(id)
}

/// Artist and release ids. Both are absent without a provider identity.
pub(super) async fn release(
    conn: &mut PgConnection,
    r: &Release,
    canonical: &str,
) -> Result<(Option<String>, Option<String>)> {
    if r.source_id.is_empty() {
        return Ok((None, None));
    }
    let artist = if r.provider.is_empty() {
        None
    } else {
        Some(artist(conn, r, canonical.trim()).await?)
    };
    let id = sqlx::query_scalar(
        "INSERT INTO releases(id,artist_id,title,artists_json,album_artist,release_type,year,track_count,cover_url,provider,source_id,created_at,updated_at)
 VALUES($1,$2,$3,$4::text::jsonb,$5,CASE WHEN $6 IN('album','single','ep','live','compilation','remix') THEN $6 ELSE 'album' END,$7,$8,$9,$10,$11,now(),now())
 ON CONFLICT(provider,source_id) DO UPDATE SET artist_id=coalesce(excluded.artist_id,releases.artist_id),title=excluded.title,
 artists_json=excluded.artists_json,album_artist=excluded.album_artist,release_type=excluded.release_type,year=excluded.year,
 release_date=excluded.release_date,track_count=excluded.track_count,cover_url=excluded.cover_url,source_url=excluded.source_url,
 compilation=excluded.compilation,updated_at=excluded.updated_at RETURNING id",
    )
    .bind(new_id()).bind(&artist).bind(&r.title).bind(json!([r.artist]).to_string()).bind(&r.artist)
    .bind(&r.kind).bind(r.year).bind(r.track_count).bind(&r.cover_url).bind(&r.provider).bind(&r.source_id)
    .fetch_one(conn).await?;
    Ok((artist, Some(id)))
}

/// The lyrics columns are written separately, once the sidecar is in place.
pub(super) async fn track(
    conn: &mut PgConnection,
    t: &Track,
    release: Option<&str>,
    artist: Option<&str>,
    tolerance_ms: i32,
) -> Result<String> {
    let r = &t.recording;
    let code = isrc(&r.isrc).unwrap_or_default();
    let key = identity(r).keys.remove(0);
    for (kind, value) in [("id", &r.id), ("isrc", &code), ("identity", &key)] {
        if !value.is_empty() {
            sqlx::query("SELECT pg_advisory_xact_lock(hashtext($1))")
                .bind(format!("{kind}:{value}"))
                .execute(&mut *conn)
                .await?;
        }
    }
    let known = find(conn, t, tolerance_ms).await?;
    let id = known.clone().unwrap_or_else(|| {
        if r.id.is_empty() {
            new_id()
        } else {
            r.id.clone()
        }
    });
    if known.is_none() {
        sqlx::query("INSERT INTO tracks(id,title,identity_key,identity_scheme,created_at,updated_at) VALUES($1,'',$2,2,now(),now())")
            .bind(&id).bind(key).execute(&mut *conn).await?;
    }
    // The home release stays. Later releases become placements.
    sqlx::query(
        "UPDATE tracks SET release_id=coalesce(release_id,$2),artist_id=coalesce(artist_id,$3),title=$4,artists_json=$5::text::jsonb,
 album=$6,album_artist=$7,track_number=$8,track_total=$9,disc_number=$10,disc_total=$11,duration_ms=$12,year=$13,
 isrc=CASE WHEN $14<>'' THEN $14 ELSE isrc END,cover_url=$15,compilation=$16,updated_at=now() WHERE id=$1",
    )
    .bind(&id).bind(release).bind(artist).bind(t.title()).bind(json!(r.artists).to_string())
    .bind(&r.album).bind(t.album_artist()).bind(r.track_number).bind(t.track_total).bind(r.disc_number)
    .bind(r.disc_total).bind(number(r.duration_ms)?).bind(r.year).bind(code).bind(&t.cover_url).bind(t.compilation)
    .execute(conn).await?;
    Ok(id)
}

pub(super) async fn source(
    conn: &mut PgConnection,
    track: &str,
    kind: &str,
    s: &Source,
) -> Result<()> {
    if s.provider.is_empty() || s.id.is_empty() {
        return Ok(());
    }
    sqlx::query(
        "INSERT INTO track_sources(id,track_id,provider,kind,source_id,source_url,created_at) VALUES($1,$2,$3,$4,$5,$6,now())
 ON CONFLICT(track_id,provider,kind,source_id) DO UPDATE SET source_url=excluded.source_url",
    )
    .bind(new_id()).bind(track).bind(&s.provider).bind(kind).bind(&s.id).bind(&s.url)
    .execute(conn).await?;
    Ok(())
}

pub(super) async fn file(
    conn: &mut PgConnection,
    track: &str,
    path: &str,
    size: u64,
    a: &Audio,
    s: &Source,
) -> Result<String> {
    sqlx::query_scalar(
        "INSERT INTO files(id,track_id,path,size_bytes,codec,container,bitrate_kbps,sample_rate,channels,duration_ms,source_provider,source_id,source_url,created_at,updated_at)
 VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,now(),now())
 ON CONFLICT(path) DO UPDATE SET track_id=excluded.track_id,size_bytes=excluded.size_bytes,codec=excluded.codec,container=excluded.container,
 bitrate_kbps=excluded.bitrate_kbps,sample_rate=excluded.sample_rate,channels=excluded.channels,duration_ms=excluded.duration_ms,
 source_provider=excluded.source_provider,source_id=excluded.source_id,source_url=excluded.source_url,updated_at=excluded.updated_at
 WHERE files.track_id IS NULL OR files.track_id=excluded.track_id RETURNING id",
    )
    .bind(new_id()).bind(track).bind(path).bind(size as i64).bind(&a.codec).bind(&a.container).bind(a.bitrate_kbps)
    .bind(a.sample_rate).bind(a.channels).bind(number(a.duration_ms)?).bind(&s.provider).bind(&s.id).bind(&s.url)
    .fetch_optional(conn).await?
    .ok_or_else(super::occupied)
}

pub(super) struct Row<'a> {
    pub track: &'a str,
    pub release: &'a str,
    pub path: &'a str,
    pub size: u64,
    pub sha: &'a str,
    pub source_file: &'a str,
}
pub(super) async fn placement(conn: &mut PgConnection, t: &Track, row: &Row<'_>) -> Result<()> {
    sqlx::query(
        "INSERT INTO track_placements(id,track_id,release_id,path,size_bytes,sha256,disc_number,track_number,title,source_file_id,created_at,updated_at)
 VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,now(),now())
 ON CONFLICT(track_id,release_id,disc_number,track_number) DO UPDATE SET path=excluded.path,size_bytes=excluded.size_bytes,
 sha256=excluded.sha256,title=excluded.title,source_file_id=excluded.source_file_id,updated_at=excluded.updated_at",
    )
    .bind(new_id()).bind(row.track).bind(row.release).bind(row.path).bind(row.size as i64).bind(row.sha)
    .bind(t.recording.disc_number).bind(t.recording.track_number).bind(t.title()).bind(row.source_file)
    .execute(conn).await
    .map_err(|e| match e.as_database_error() {
        Some(db) if db.is_unique_violation() => super::occupied(),
        _ => e.into(),
    })?;
    Ok(())
}
