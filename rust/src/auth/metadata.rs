use super::{Result, decode};
use axum::{body::Body, http::HeaderMap, response::Response};
use serde::Deserialize;
use sqlx::PgPool;
use ytmdl_server::{
    apperr::{AppError, Code},
    response::RequestId,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Selection {
    track_ids: Vec<String>,
    patch: Patch,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Patch {
    album: Option<String>,
    album_artist: Option<String>,
    artists: Option<Vec<String>>,
    year: Option<i32>,
}

fn invalid(message: &str) -> AppError {
    AppError::new(Code::InvalidRequest, message)
}
impl Patch {
    fn clean(&mut self) -> Result<()> {
        for value in [&mut self.album, &mut self.album_artist]
            .into_iter()
            .flatten()
        {
            *value = value.trim().into();
            if value.chars().count() > 300 {
                return Err(invalid("Metadaten dürfen maximal 300 Zeichen enthalten."));
            }
        }
        if self.year.is_some_and(|year| !(0..=9999).contains(&year)) {
            return Err(invalid("Ungültiges Jahr."));
        }
        if let Some(artists) = &mut self.artists {
            if artists.len() > 20 {
                return Err(invalid("Maximal 20 Künstler."));
            }
            for name in artists {
                *name = name.trim().into();
                if name.is_empty() || name.chars().count() > 200 {
                    return Err(invalid("Ungültiger Künstlername."));
                }
            }
        }
        if self.album.is_none()
            && self.album_artist.is_none()
            && self.artists.is_none()
            && self.year.is_none()
        {
            return Err(invalid("Keine Änderungen angegeben."));
        }
        Ok(())
    }
}

pub async fn update(
    db: &PgPool,
    headers: &HeaderMap,
    body: Body,
    id: &RequestId,
) -> Result<Response> {
    let Selection {
        mut track_ids,
        mut patch,
    } = decode(headers, body).await?;
    if !(1..=100).contains(&track_ids.len()) {
        return Err(invalid("Bitte 1–100 Titel auswählen."));
    }
    patch.clean()?;
    track_ids.sort_unstable();
    track_ids.dedup();
    let mut tx = db.begin().await?;
    // Lock every target in catalog order before touching overrides, as Go does.
    let count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM (SELECT id FROM tracks WHERE id=ANY($1)
        ORDER BY id FOR NO KEY UPDATE) locked",
    )
    .bind(&track_ids)
    .fetch_one(&mut *tx)
    .await?;
    if count != track_ids.len() as i64 {
        return Err(AppError::new(
            Code::TrackNotFound,
            "Titel nicht gefunden. Keine Änderungen gespeichert.",
        ));
    }
    sqlx::query(
        "INSERT INTO track_overrides(track_id,album,album_artist,artists_json,year)
        SELECT key,$2,$3,to_jsonb($4::text[]),$5 FROM unnest($1::text[]) key
        ON CONFLICT(track_id) DO UPDATE SET album=COALESCE(excluded.album,track_overrides.album),
        album_artist=COALESCE(excluded.album_artist,track_overrides.album_artist),
        artists_json=COALESCE(excluded.artists_json,track_overrides.artists_json),
        year=COALESCE(excluded.year,track_overrides.year)",
    )
    .bind(track_ids)
    .bind(patch.album)
    .bind(patch.album_artist)
    .bind(patch.artists)
    .bind(patch.year)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(id.no_content())
}
