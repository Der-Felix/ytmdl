//! Preserve the provider's original track document (including its track total,
//! source link, artwork and compilation flag) through recording deduplication.
use super::super::{
    Auth, Result, deezer, internal, providers,
    subscriptions::{Filter, sync::allowed},
};
use crate::dispatch::{Plan, PlannedTrack, ResolveRun, Status};
use serde_json::Value;
use std::collections::HashMap;
use ytmdl_server::{
    apperr::{AppError, Code},
    discography::{Release, deduplicate, distinct_releases, sort_groups},
    matcher::Recording,
};

fn text<'a>(row: &'a Value, k: &str) -> &'a str {
    row[k].as_str().unwrap_or("").trim()
}
fn missing() -> AppError {
    AppError::new(
        Code::TrackNotFound,
        "Keine passende Aufnahme im Katalog gefunden.",
    )
}
fn unavailable() -> AppError {
    AppError::new(
        Code::ProviderUnavailable,
        "Der Katalogeintrag ist unvollständig.",
    )
}
fn label(row: &Value) -> String {
    let artist = row["artists"][0]
        .as_str()
        .unwrap_or_else(|| text(row, "album_artist"));
    format!("{} - {}", artist, text(row, "title"))
}
fn planned(track: Value) -> Result<PlannedTrack> {
    if text(&track, "title").is_empty() || text(&track, "source_id").is_empty() {
        return Err(unavailable());
    }
    Ok(PlannedTrack {
        label: label(&track),
        track,
    })
}
fn groups(albums: Vec<Value>, tolerance: i64) -> Result<Vec<PlannedTrack>> {
    let mut documents = HashMap::new();
    let mut releases = Vec::new();
    for mut album in albums {
        let release: Release =
            serde_json::from_value(album["release"].take()).map_err(|_| unavailable())?;
        let mut tracks = Vec::new();
        for mut row in album["tracks"]
            .as_array_mut()
            .into_iter()
            .flatten()
            .map(Value::take)
        {
            let t: Recording = serde_json::from_value(row.clone()).map_err(|_| unavailable())?;
            if t.source_id.is_empty() || t.release_id.is_empty() {
                return Err(unavailable());
            }
            let key = (
                t.release_id.clone(),
                t.source_id.clone(),
                t.disc_number,
                t.track_number,
            );
            if documents.insert(key, row.take()).is_some() {
                return Err(unavailable());
            }
            tracks.push(t);
        }
        releases.push((release, tracks))
    }
    let tracks = distinct_releases(releases)
        .into_iter()
        .flat_map(|(_, ts)| ts)
        .collect::<Vec<_>>();
    let mut groups = deduplicate(&tracks, tolerance);
    sort_groups(&mut groups);
    groups
        .into_iter()
        .map(|g| {
            let t = g.track;
            let key = (
                t.release_id.clone(),
                t.source_id.clone(),
                t.disc_number,
                t.track_number,
            );
            planned(documents.remove(&key).ok_or_else(internal)?)
        })
        .collect()
}
async fn release(auth: &Auth, provider: &str, id: &str) -> Result<Value> {
    let result = if provider == "deezer" {
        deezer::album_tracks(auth.deezer.as_ref().ok_or_else(unavailable)?, id).await?
    } else {
        providers::worker::album(auth, provider, id).await?
    };
    if text(&result["release"], "source_id") != id
        || text(&result["release"], "provider") != provider
    {
        return Err(unavailable());
    }
    Ok(result)
}
pub(super) async fn resolve(auth: &Auth, run: ResolveRun, tolerance: i64) -> Result<Plan> {
    let job = &run.job;
    let target = job.target_id.trim();
    let provider = job.metadata_provider.as_str();
    if target.is_empty() {
        return Err(missing());
    }
    let mut plan = Plan::default();
    let mut albums = Vec::new();
    match job.kind.as_str() {
        "artist" => {
            run.progress(Status::ResolvingArtist, 0, 0).await?;
            let (artist, listing) = if provider == "deezer" {
                deezer::discography(auth.deezer.as_ref().ok_or_else(unavailable)?, target).await?
            } else {
                providers::worker::discography(auth, provider, target).await?
            };
            if !artist.is_empty()
                && (job.label.is_empty() || job.label == format!("artist {target}"))
            {
                plan.label = Some(artist)
            }
            let filter = serde_json::from_value::<Filter>(job.options["release_filter"].clone())
                .ok()
                .filter(|v| v != &Filter::default())
                .unwrap_or_else(Filter::primary);
            run.progress(Status::ResolvingReleases, 0, listing.len())
                .await?;
            let mut seen = std::collections::HashSet::new();
            let mut failure = None;
            for (i, item) in listing.iter().enumerate() {
                let key = text(item, "source_id");
                if key.is_empty()
                    || !allowed(&filter, text(item, "release_type"))
                    || !seen.insert(key)
                {
                    continue;
                }
                run.progress(Status::ResolvingTracks, i, listing.len())
                    .await?;
                match release(auth, provider, key).await {
                    Ok(data) if allowed(&filter, text(&data["release"], "release_type")) => {
                        albums.push(data)
                    }
                    Ok(_) => {}
                    Err(e) if e.code == Code::ProviderRateLimited => return Err(e),
                    Err(e) => failure = Some(e),
                }
            }
            if albums.is_empty()
                && let Some(error) = failure
            {
                return Err(error);
            }
        }
        "release" => {
            run.progress(Status::ResolvingReleases, 0, 1).await?;
            let data = release(auth, provider, target).await?;
            plan.label = Some(text(&data["release"], "title").to_owned());
            albums.push(data);
        }
        "track" => {
            run.progress(Status::ResolvingTracks, 0, 1).await?;
            let key = text(&job.options, "release_id");
            let album = if key.is_empty() {
                if provider == "deezer" {
                    deezer::track_album(auth.deezer.as_ref().ok_or_else(unavailable)?, target)
                        .await?
                } else {
                    providers::worker::track_album(auth, provider, target).await?
                }
            } else {
                key.to_owned()
            };
            let data = release(auth, provider, &album).await?;
            let mut matches = data["tracks"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|t| text(t, "source_id") == target || text(t, "id") == target);
            let row = matches.next().ok_or_else(missing)?;
            if matches.next().is_some() {
                return Err(unavailable());
            }
            let track = planned(row.clone())?;
            plan.label = Some(track.label.clone());
            plan.tracks.push(track);
            return Ok(plan);
        }
        _ => {
            return Err(AppError::new(
                Code::InvalidRequest,
                "Unbekannter Auftragstyp.",
            ));
        }
    }
    run.progress(Status::Deduplicating, 0, albums.len()).await?;
    plan.tracks = groups(albums, tolerance)?;
    if plan.tracks.is_empty() {
        return Err(missing());
    }
    Ok(plan)
}
