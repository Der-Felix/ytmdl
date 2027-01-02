use super::*;

pub(super) fn parse(path: &str) -> Option<(Kind, &str)> {
    let (parent, key) = path.rsplit_once('/')?;
    if key.is_empty() || parent.contains("/index/") {
        return None;
    }
    Some((Kind::parse(parent)?, key))
}

fn strip(item: &mut Value, fields: &[&str]) -> Result<()> {
    let object = item.as_object_mut().ok_or_else(internal)?;
    for key in fields {
        object.remove(*key);
    }
    Ok(())
}

async fn basic(conn: &mut PgConnection, user: &str, kind: Kind, key: &str) -> Result<Value> {
    let mut entity = entities(conn, user, kind, vec![key.to_string()])
        .await?
        .pop()
        .ok_or_else(|| {
            let (code, label) = match kind {
                Kind::Artist => (Code::ArtistNotFound, "Artist"),
                Kind::Release => (Code::ReleaseNotFound, "Release"),
                Kind::Track => (Code::TrackNotFound, "Track"),
            };
            AppError::new(code, format!("{label} {key:?} is not in the library."))
        })?;
    strip(
        &mut entity,
        &[
            "created_at",
            "total_size_bytes",
            "track_count_in_library",
            "release_count",
        ],
    )?;
    if kind == Kind::Artist {
        strip(&mut entity, &["track_count"])?
    }
    Ok(entity)
}

async fn sources(conn: &mut PgConnection, artist: &mut Value, key: &str) -> Result<()> {
    let rows=sqlx::query("SELECT id,artist_id,provider,source_kind,source_id,source_url,is_primary,created_at,updated_at
        FROM artist_sources WHERE artist_id=$1 ORDER BY is_primary DESC,created_at").bind(key).fetch_all(conn).await?;
    let mut out = Vec::new();
    for row in rows {
        let mut item = json!({"created_at":timestamp(row.try_get("created_at")?),"updated_at":timestamp(row.try_get("updated_at")?),
            "is_primary":row.try_get::<bool,_>("is_primary")?});
        for key in [
            "id",
            "artist_id",
            "provider",
            "source_kind",
            "source_id",
            "source_url",
        ] {
            item[key] = json!(row.try_get::<&str, _>(key)?);
        }
        out.push(item)
    }
    if !out.is_empty() {
        artist["sources"] = Value::Array(out)
    }
    Ok(())
}

async fn artist(conn: &mut PgConnection, user: &str, key: &str) -> Result<Value> {
    let mut artist = basic(conn, user, Kind::Artist, key).await?;
    sources(conn, &mut artist, key).await?;
    let ids = sqlx::query_scalar(
        "SELECT release_id FROM release_index i WHERE artist_id=$1
        AND EXISTS(SELECT 1 FROM track_index t WHERE t.release_id=i.release_id)
        ORDER BY year DESC,title_key DESC,release_id DESC LIMIT 120",
    )
    .bind(key)
    .fetch_all(&mut *conn)
    .await?;
    let releases = entities(conn, user, Kind::Release, ids).await?;
    let ids=sqlx::query_scalar("SELECT track_id FROM track_index WHERE artist_id=$1 ORDER BY created_at DESC,track_id DESC LIMIT 100")
        .bind(key).fetch_all(&mut *conn).await?;
    let tracks = entities(conn, user, Kind::Track, ids).await?;
    let bytes: i64 = releases
        .iter()
        .filter_map(|r| r["total_size_bytes"].as_i64())
        .sum();
    // Prefer a linked source, then the original provider ID. Never resolve ambiguous names.
    let sub=sqlx::query_as::<_,(String,String)>("WITH a AS (SELECT * FROM artists WHERE id=$1), matches AS (
        SELECT s.id,s.artist_image_url,1 AS priority FROM artist_subscriptions s JOIN artist_sources src
        ON src.provider=s.provider AND src.source_id=s.artist_source_id WHERE src.artist_id=$1
        UNION ALL SELECT s.id,s.artist_image_url,2 FROM artist_subscriptions s,a
        WHERE s.provider=a.provider AND s.artist_source_id=a.source_id
        UNION ALL SELECT s.id,s.artist_image_url,3 FROM artist_subscriptions s,a
        WHERE s.provider=a.provider AND lower(s.artist_name)=lower(a.name)
        AND 1=(SELECT count(*) FROM artist_subscriptions WHERE provider=a.provider AND lower(artist_name)=lower(a.name))
        AND 1=(SELECT count(*) FROM artists WHERE provider=a.provider AND lower(name)=lower(a.name)))
        SELECT id,artist_image_url FROM matches ORDER BY priority,id LIMIT 1").bind(key).fetch_optional(conn).await?;
    let mut out = json!({"releases":releases,"tracks":tracks,"release_count":releases.len(),"track_count":tracks.len(),
        "total_size_bytes":bytes,"subscribed":sub.is_some()});
    if let Some((id, image)) = sub {
        out["subscription_id"] = json!(id);
        if artist.get("image_url").is_none() && !image.trim().is_empty() {
            artist["image_url"] = json!(image.trim())
        }
    }
    out["artist"] = artist;
    Ok(out)
}

async fn release(conn: &mut PgConnection, user: &str, key: &str) -> Result<Value> {
    let release = basic(conn, user, Kind::Release, key).await?;
    let ids=sqlx::query_scalar("SELECT track_id FROM track_index WHERE release_id=$1 ORDER BY disc_number,track_number,title_key,track_id LIMIT 100")
        .bind(key).fetch_all(&mut *conn).await?;
    let tracks = entities(conn, user, Kind::Track, ids).await?;
    let bytes: i64 = tracks
        .iter()
        .filter_map(|r| r["file_size_bytes"].as_i64())
        .sum();
    let mut out = json!({"release":release,"tracks":tracks,"total_size_bytes":bytes});
    if let Some(artist) = sqlx::query_scalar::<_, String>(
        "SELECT artist_id FROM releases WHERE id=$1 AND artist_id IS NOT NULL",
    )
    .bind(key)
    .fetch_optional(&mut *conn)
    .await?
    {
        let mut a = basic(conn, user, Kind::Artist, &artist).await?;
        strip(&mut a, &["genres", "cover_hash"])?;
        out["artist"] = a;
    }
    Ok(out)
}

async fn track(conn: &mut PgConnection, user: &str, key: &str) -> Result<Value> {
    let mut t = basic(conn, user, Kind::Track, key).await?;
    let mut out = json!({});
    if let Some(artist) = t["artist_id"].as_str() {
        let mut a = basic(conn, user, Kind::Artist, artist).await?;
        strip(&mut a, &["cover_hash", "image_url"])?;
        let image: String = sqlx::query_scalar("SELECT image_url FROM artists WHERE id=$1")
            .bind(artist)
            .fetch_one(&mut *conn)
            .await?;
        if !image.is_empty() {
            a["image_url"] = json!(image)
        }
        sources(conn, &mut a, artist).await?;
        out["artist"] = a;
    }
    if let Some(key) = t["release_id"].as_str() {
        let mut r = basic(conn, user, Kind::Release, key).await?;
        strip(&mut r, &["cover_hash"])?;
        t["release_type"] = r["release_type"].clone();
        out["release"] = r;
    }
    if let Some(path) = t["file_path"].as_str() {
        let row=sqlx::query("SELECT jsonb_strip_nulls(jsonb_build_object('id',id,'track_id',track_id,'path',path,
            'size_bytes',size_bytes,'codec',codec,'container',container,'bitrate_kbps',bitrate_kbps,'sample_rate',sample_rate,
            'channels',channels,'duration_ms',duration_ms,'source_provider',NULLIF(source_provider,''),
            'source_id',NULLIF(source_id,''),'source_url',NULLIF(source_url,'')))::text,created_at,updated_at
            FROM files WHERE track_id=$1 AND path=$2").bind(key).bind(path).fetch_one(conn).await?;
        let mut file: Value = serde_json::from_str(row.try_get(0)?).map_err(|_| internal())?;
        file["created_at"] = json!(timestamp(row.try_get(1)?));
        file["updated_at"] = json!(timestamp(row.try_get(2)?));
        out["file"] = file;
        if let Some(ext) = match t["lyrics_state"].as_str() {
            Some("available_synced") => Some("lrc"),
            Some("available_plain") => Some("txt"),
            _ => None,
        } {
            out["lyrics_path"] = json!(std::path::Path::new(path).with_extension(ext))
        }
    }
    strip(
        &mut t,
        &[
            "artist_id",
            "file_path",
            "file_size_bytes",
            "codec",
            "bitrate_kbps",
            "cover_hash",
        ],
    )?;
    out["track"] = t;
    Ok(out)
}

pub(super) async fn read(
    conn: &mut PgConnection,
    user: &str,
    kind: Kind,
    key: &str,
) -> Result<Value> {
    match kind {
        Kind::Artist => artist(conn, user, key).await,
        Kind::Release => release(conn, user, key).await,
        Kind::Track => track(conn, user, key).await,
    }
}
