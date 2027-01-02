mod client;
pub(crate) mod genres;
use super::Result;
use axum::{http::Uri, response::Response};
pub(super) use client::Deezer;
use client::unavailable;
use regex::Regex;
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    sync::LazyLock,
};
use ytmdl_server::{
    apperr::{AppError, Code},
    layout::album_artist,
    response::{Meta, RequestId},
};

fn invalid() -> AppError {
    AppError::new(Code::InvalidRequest, "Ungültige Kataloganfrage.")
}
fn query(uri: &Uri, name: &str) -> String {
    url::form_urlencoded::parse(uri.query().unwrap_or_default().as_bytes())
        .find(|(k, _)| k == name)
        .map(|(_, v)| v.trim().to_owned())
        .unwrap_or_default()
}
pub(super) fn matches(uri: &Uri) -> bool {
    let Some(path) = uri.path().strip_prefix("/api/v1/") else {
        return false;
    };
    matches!(
        path.split('/').collect::<Vec<_>>().as_slice(),
        ["search", "artists"] | ["artists", _] | ["artists", _, "discography"] | ["releases", _]
    ) && query(uri, "provider") == "deezer"
}
fn filters(uri: &Uri) -> Result<HashSet<&'static str>> {
    let mut active = HashSet::new();
    let mut supplied = false;
    for (field, kind) in [
        ("albums", "album"),
        ("singles", "single"),
        ("eps", "ep"),
        ("live", "live"),
        ("compilations", "compilation"),
        ("remixes", "remix"),
    ] {
        match query(uri, field).as_str() {
            "" => continue,
            "1" | "t" | "T" | "true" | "True" | "TRUE" => {
                active.insert(kind);
            }
            "0" | "f" | "F" | "false" | "False" | "FALSE" => {}
            _ => return Err(invalid()),
        }
        supplied = true;
    }
    if !supplied {
        active.extend(["album", "single", "ep"])
    }
    Ok(active)
}
fn text<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or_default().trim()
}
fn num(v: &Value, k: &str) -> i64 {
    v[k].as_i64().unwrap_or_default()
}
fn entities(v: &Value) -> Result<&Vec<Value>> {
    v["data"].as_array().ok_or_else(unavailable)
}
fn base(v: &Value, kind: &str) -> Result<Value> {
    let id = num(v, "id");
    if id <= 0 {
        return Err(unavailable());
    }
    let mut link = text(v, "link").to_owned();
    if link.is_empty() {
        link = format!("https://www.deezer.com/{kind}/{id}")
    }
    let mut result = json!({"id":id.to_string(),"source_id":id.to_string(),"source_url":link,"provider":"deezer"});
    if kind != "track" {
        let (prefix, field) = if kind == "artist" {
            ("picture", "image_url")
        } else {
            ("cover", "cover_url")
        };
        let image = ["xl", "big", "medium", "small"]
            .into_iter()
            .map(|size| text(v, &format!("{prefix}_{size}")))
            .find(|s| !s.is_empty() && !s.ends_with("/image") && !s.contains("images/artist//"))
            .unwrap_or_else(|| text(v, &format!("{prefix}_xl")));
        if !image.is_empty() {
            result[field] = json!(image)
        }
    }
    Ok(result)
}
fn artist(v: &Value) -> Result<Value> {
    let mut out = base(v, "artist")?;
    out["name"] = json!(text(v, "name"));
    if num(v, "nb_fan") != 0 {
        out["fans"] = v["nb_fan"].clone()
    }
    Ok(out)
}
fn credits(v: &Value) -> Vec<String> {
    let mut seen = HashSet::new();
    let people = v["contributors"]
        .as_array()
        .filter(|a| !a.is_empty())
        .map(Vec::as_slice)
        .unwrap_or_else(|| std::slice::from_ref(&v["artist"]));
    people
        .iter()
        .map(|a| text(a, "name"))
        .filter(|name| !name.is_empty() && seen.insert(name.to_lowercase()))
        .map(str::to_owned)
        .collect()
}
static LIVE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)([(\[]\s*live\b|\blive (at|in|from|on|aus|im|album)\b|\bunplugged\b|\bin concert\b|\s[-–—]\s*live\b|\blive (19|20)\d{2}\b|^\s*live\s*$)").unwrap()
});
fn kind(v: &Value) -> &'static str {
    static REMIX: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\bremix(es|ed)?\b").unwrap());
    static EP: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\bep\b").unwrap());
    let title = text(v, "title");
    match text(v, "record_type").to_ascii_lowercase().as_str() {
        "compile" | "compilation" => "compilation",
        _ if LIVE.is_match(title) => "live",
        _ if REMIX.is_match(title) => "remix",
        "ep" => "ep",
        "single" if num(v, "nb_tracks") >= 4 => "ep",
        "single" => "single",
        _ if EP.is_match(title) => "ep",
        _ => "album",
    }
}
fn year(v: &Value) -> u32 {
    text(v, "release_date")
        .split('-')
        .next()
        .filter(|s| s.len() == 4)
        .and_then(|s| s.parse().ok())
        .unwrap_or(0)
}
fn release(v: &Value) -> Result<Value> {
    let mut out = base(v, "album")?;
    let names = credits(v);
    let primary = &v["artist"];
    let credit = text(primary, "name");
    out["title"] = json!(text(v, "title"));
    out["artists"] = json!((!names.is_empty()).then_some(&names));
    out["album_artist"] = json!(album_artist(credit, &names));
    out["year"] = json!(year(v));
    out["release_type"] = json!(kind(v));
    out["track_count"] = json!(num(v, "nb_tracks"));
    if num(primary, "id") > 0 {
        let mut ids = vec![num(primary, "id").to_string()];
        let parts = ytmdl_server::layout::split_credit(credit);
        if parts.len() > 1 {
            for c in v["contributors"].as_array().into_iter().flatten() {
                let id = num(c, "id");
                if id > 0
                    && id != num(primary, "id")
                    && text(c, "role").eq_ignore_ascii_case("main")
                    && parts
                        .iter()
                        .any(|p| p.to_lowercase() == text(c, "name").to_lowercase())
                {
                    ids.push(id.to_string())
                }
            }
        }
        out["artist_ids"] = json!(ids);
    }
    Ok(out)
}
fn release_tracks(mut album: Value, rows: Vec<Value>) -> Result<Value> {
    let mut discs = HashMap::<i64, (i64, i64)>::new();
    let mut artists = HashSet::new();
    let mut live = 0;
    for row in &rows {
        let entry = discs.entry(num(row, "disk_number").max(1)).or_default();
        entry.0 += 1;
        entry.1 = entry.1.max(num(row, "track_position"));
        if let Some(first) = credits(row).first() {
            artists.insert(first.to_lowercase());
        }
        if ytmdl_server::matcher::analyze(text(row, "title"), false).versions & 1 != 0 {
            live += 1
        }
    }
    let count = discs.keys().max().copied().unwrap_or(1);
    if album["release_type"] == "album" && live >= 3 && live * 4 >= rows.len() * 3 {
        album["release_type"] = json!("live")
    }
    use super::providers::various;
    if various(text(&album, "album_artist"))
        || album["artists"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .any(various)
        || (album["release_type"] == "compilation" && artists.len() >= 2)
    {
        album["compilation"] = json!(true);
        album["album_artist"] = json!("Various Artists");
    }
    let mut tracks = Vec::new();
    for row in rows {
        let mut t = base(&row, "track")?;
        t.as_object_mut()
            .ok_or_else(unavailable)?
            .remove("provider");
        t["source_provider"] = json!("deezer");
        t["title"] = json!(text(&row, "title"));
        let names = ytmdl_server::layout::normalize_credits(&credits(&row));
        t["artists"] = if names.is_empty() {
            album["artists"].clone()
        } else {
            json!(names)
        };
        t["album"] = album["title"].clone();
        t["release_id"] = album["id"].clone();
        for field in [
            "album_artist",
            "release_type",
            "year",
            "cover_url",
            "compilation",
        ] {
            if !album[field].is_null() {
                t[field] = album[field].clone()
            }
        }
        if t["year"] == 0 {
            t["year"] = json!(year(&row))
        }
        let isrc = text(&row, "isrc").replace([' ', '-'], "").to_uppercase();
        if !isrc.is_empty() {
            t["isrc"] = json!(isrc)
        }
        let disc = num(&row, "disk_number").max(1);
        let (n, max) = discs[&disc];
        t["disc_number"] = json!(disc);
        t["disc_total"] = json!(count);
        t["track_number"] = json!(num(&row, "track_position").max(1));
        t["track_total"] = json!(n.max(max));
        t["duration_ms"] = json!(
            num(&row, "duration")
                .checked_mul(1000)
                .ok_or_else(unavailable)?
        );
        tracks.push(t);
    }
    Ok(json!({"release":album,"tracks":(!tracks.is_empty()).then_some(tracks)}))
}
pub(super) async fn handle(client: &Deezer, uri: &Uri, id: &RequestId) -> Result<Response> {
    let list = |values: Vec<Value>| {
        let count = values.len();
        id.list(
            values,
            Meta {
                count,
                total: 0,
                limit: 0,
                offset: 0,
            },
        )
    };
    let path = uri.path().trim_start_matches("/api/v1/");
    if path == "search/artists" {
        let q = query(uri, "q");
        if q.is_empty() {
            return Err(invalid());
        }
        return Ok(list(search(client, &q).await?));
    }
    let key = path.split('/').nth(1).ok_or_else(invalid)?;
    if key.len() > 32 || !key.bytes().all(|b| b.is_ascii_digit()) || key.parse::<i64>().is_err() {
        return Err(invalid());
    }
    if path.ends_with("/discography") {
        let filter = filters(uri)?;
        let rows = albums(client, key).await?;
        let mut seen = HashSet::new();
        let mut values = Vec::new();
        for item in rows {
            if seen.insert(num(&item, "id")) && (filter.is_empty() || filter.contains(kind(&item)))
            {
                values.push(release(&item)?)
            }
        }
        return Ok(list(values));
    }
    if path.starts_with("artists/") {
        let data = client
            .one(&format!("/artist/{key}"), Code::ArtistNotFound)
            .await?;
        return Ok(id.ok(artist(&data)?));
    }
    Ok(id.ok(album_tracks(client, key).await?))
}
pub(super) async fn cover(client: &Deezer, key: &str) -> Result<String> {
    if key.is_empty() || !key.bytes().all(|c| c.is_ascii_digit()) {
        return Err(invalid());
    }
    let raw = client
        .one(&format!("/album/{key}"), Code::ReleaseNotFound)
        .await?;
    if num(&raw, "id").to_string() != key {
        return Err(unavailable());
    }
    let data = base(&raw, "album")?;
    data["cover_url"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .map(str::to_owned)
        .ok_or_else(unavailable)
}
pub(super) async fn album_tracks(client: &Deezer, key: &str) -> Result<Value> {
    if key.is_empty() || !key.bytes().all(|c| c.is_ascii_digit()) {
        return Err(invalid());
    }
    let raw = client
        .one(&format!("/album/{key}"), Code::ReleaseNotFound)
        .await?;
    let mut album = release(&raw)?;
    let names = ytmdl_server::layout::normalize_credits(&credits(&raw));
    album["artists"] = json!((!names.is_empty()).then_some(names));
    let tracks = client
        .pages(
            &format!("/album/{key}/tracks?limit=50"),
            Code::ReleaseNotFound,
        )
        .await?;
    if num(&raw, "id").to_string() != key {
        return Err(unavailable());
    }
    release_tracks(album, tracks)
}

pub(super) async fn search(client: &Deezer, q: &str) -> Result<Vec<Value>> {
    let query = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("q", q)
        .finish();
    let data = client
        .one(&format!("/search/artist?{query}"), Code::ProviderNotFound)
        .await?;
    entities(&data)?.iter().map(artist).collect()
}

pub(super) async fn albums(client: &Deezer, key: &str) -> Result<Vec<Value>> {
    if key.is_empty() || key.len() > 32 || !key.bytes().all(|c| c.is_ascii_digit()) {
        return Err(invalid());
    }
    client
        .pages(
            &format!("/artist/{key}/albums?limit=50"),
            Code::ArtistNotFound,
        )
        .await
}
pub(super) async fn discography(client: &Deezer, key: &str) -> Result<(String, Vec<Value>)> {
    let rows = albums(client, key).await?;
    let detail = client
        .one(&format!("/artist/{key}"), Code::ArtistNotFound)
        .await?;
    if num(&detail, "id").to_string() != key {
        return Err(unavailable());
    }
    let mut seen = HashSet::new();
    Ok((
        text(&detail, "name").into(),
        rows.into_iter()
            .filter(|row| seen.insert(num(row, "id")))
            .map(|row| release(&row))
            .collect::<Result<Vec<_>>>()?,
    ))
}

pub(super) async fn track_album(client: &Deezer, id: &str) -> Result<String> {
    if id.is_empty() || !id.bytes().all(|c| c.is_ascii_digit()) {
        return Err(invalid());
    }
    let track = client
        .one(&format!("/track/{id}"), Code::TrackNotFound)
        .await?;
    let album = num(&track["album"], "id");
    if num(&track, "id").to_string() != id || album <= 0 {
        return Err(unavailable());
    }
    Ok(album.to_string())
}
