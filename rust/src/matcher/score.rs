use super::{Title, analyze, artist};
use regex::Regex;
use serde::Deserialize;
use std::{collections::HashSet, sync::LazyLock};

#[derive(Default, Clone, Debug, Deserialize)]
#[serde(default)]
pub struct Recording {
    pub id: String,
    pub source_id: String,
    pub source_provider: String,
    pub release_id: String,
    pub year: i32,
    pub disc_number: i32,
    pub track_number: i32,
    pub disc_total: i32,
    pub title: String,
    #[serde(deserialize_with = "crate::discography::nullable_list")]
    pub artists: Vec<String>,
    pub album: String,
    pub album_artist: String,
    pub release_type: String,
    pub duration_ms: i64,
    pub isrc: String,
    pub uploader: String,
    pub is_music_service: bool,
}
#[derive(Default, Debug)]
pub struct Score {
    pub value: f64,
    pub duration_mismatch: bool,
    pub primary_artist_unconfirmed: bool,
    pub isrc_match: bool,
    pub isrc_mismatch: bool,
    pub wanted_versions: u32,
    pub offered_versions: u32,
    pub version_penalty: f64,
    pub title: f64,
    pub artist: f64,
    pub duration: f64,
    pub album: f64,
    pub base: f64,
}
fn edit(a: &str, b: &str) -> f64 {
    if a == b {
        return 1.0;
    }
    let b: Vec<_> = b.chars().collect();
    let mut row: Vec<_> = (0..=b.len()).collect();
    let mut size = 0;
    for (i, c) in a.chars().enumerate() {
        let mut previous = i;
        size = i + 1;
        row[0] = size;
        for (j, &other) in b.iter().enumerate() {
            let v = (1 + row[j].min(row[j + 1])).min(previous + usize::from(c != other));
            previous = row[j + 1];
            row[j + 1] = v;
        }
    }
    1.0 - row[b.len()] as f64 / size.max(b.len()) as f64
}
fn average(a: &[&str], b: &[&str]) -> f64 {
    if a.is_empty() {
        return 0.0;
    }
    a.iter()
        .map(|x| b.iter().map(|y| edit(x, y)).fold(0.0, f64::max))
        .sum::<f64>()
        / a.len() as f64
}
pub fn similarity(a: &str, b: &str) -> f64 {
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    if a == b {
        return 1.0;
    }
    let left: Vec<_> = a.split_whitespace().collect();
    let right: Vec<_> = b.split_whitespace().collect();
    0.6 * edit(a, b) + 0.4 * (average(&left, &right) + average(&right, &left)) / 2.0
}
fn compare_titles(a: &Title, b: &Title) -> f64 {
    if a.base.is_empty() && b.base.is_empty() {
        return f64::from(!a.symbol.is_empty() && a.symbol == b.symbol);
    }
    similarity(&a.base, &b.base)
}
fn channel(s: &str) -> String {
    let lower = s.to_lowercase();
    for suffix in [" - topic", "vevo", " official", "officialchannel"] {
        if let Some(name) = lower.strip_suffix(suffix) {
            return name.trim().to_owned();
        }
    }
    lower
}
fn primary(t: &Recording, c: &Recording) -> bool {
    let key = artist(&t.album_artist);
    if matches!(
        key.as_str(),
        "" | "various artists"
            | "various"
            | "va"
            | "v a"
            | "verschiedene interpreten"
            | "diverse interpreten"
    ) {
        return true;
    }
    let contains = |s: &str| format!(" {} ", artist(s)).contains(&format!(" {key} "));
    if !t.artists.iter().any(|v| contains(v)) {
        return true;
    }
    c.artists
        .iter()
        .chain(std::iter::once(&channel(&c.uploader)))
        .any(|v| contains(v) || similarity(&key, &artist(v)) >= 0.8)
        || contains(&c.title)
}
fn credits(t: &Recording, c: &Recording) -> f64 {
    let mut original: Vec<_> = t
        .artists
        .iter()
        .map(|v| artist(v))
        .filter(|v| !v.is_empty())
        .collect();
    let mut offered: Vec<_> = c
        .artists
        .iter()
        .map(|v| artist(v))
        .filter(|v| !v.is_empty())
        .collect();
    if c.artists.iter().all(|v| v.trim().is_empty()) {
        let uploader = artist(&channel(&c.uploader));
        if !uploader.is_empty() {
            offered.push(uploader)
        }
    }
    if original.is_empty() || offered.is_empty() {
        return 0.0;
    }
    let best = |s: &String| offered.iter().map(|v| similarity(s, v)).fold(0.0, f64::max);
    let primary = best(&original[0]);
    let mut coverage = original.iter().map(best).sum::<f64>() / original.len() as f64;
    if primary > coverage {
        coverage = (coverage + primary) / 2.0
    }
    original.sort();
    offered.sort();
    coverage.max(similarity(&original.join(" "), &offered.join(" ")))
}
pub fn isrc(raw: &str) -> Option<String> {
    let value: String = raw.chars().filter(char::is_ascii_alphanumeric).collect();
    (value.len() == 12).then(|| value.to_ascii_uppercase())
}
pub fn score(t: &Recording, c: &Recording, tolerance_ms: i64) -> Score {
    static LIVE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)\blive (at|in|from|on|aus|im)\b|\blive album\b|\bunplugged\b").unwrap()
    });
    let want = analyze(&t.title, false);
    let have = analyze(&c.title, false);
    let live = t.release_type == "live";
    let album = c.album.trim();
    let offered_live = !album.is_empty()
        && if album.to_lowercase() == t.album.trim().to_lowercase() {
            live
        } else {
            analyze(album, false).versions & 1 != 0 || LIVE.is_match(album)
        };
    let mut bd = Score {
        wanted_versions: want.versions | u32::from(live),
        offered_versions: have.versions | u32::from(offered_live),
        ..Default::default()
    };
    let diff = t.duration_ms.abs_diff(c.duration_ms);
    let duration = t.duration_ms > 0 && c.duration_ms > 0;
    if duration && diff > 15000 {
        bd.duration_mismatch = true;
        return bd;
    }
    if let (Some(a), Some(b)) = (isrc(&t.isrc), isrc(&c.isrc)) {
        if a == b {
            return Score {
                value: 100.0,
                base: 100.0,
                title: 1.0,
                artist: 1.0,
                duration: 1.0,
                album: 1.0,
                isrc_match: true,
                ..bd
            };
        }
        bd.isrc_mismatch = true;
    }
    if !primary(t, c) {
        bd.primary_artist_unconfirmed = true;
        return bd;
    }
    bd.title = compare_titles(&want, &have);
    bd.artist = credits(t, c);
    let mut total = 0.4 * bd.title + 0.3 * bd.artist;
    let mut weights = 0.4 + 0.3;
    if duration {
        let tolerance = if tolerance_ms > 0 {
            tolerance_ms as u64
        } else {
            4000
        };
        bd.duration = (1.0 - diff.saturating_sub(tolerance) as f64 / 20000.0).clamp(0.0, 1.0);
        total += 0.2 * bd.duration;
        weights += 0.2;
    }
    if !album.is_empty() && !t.album.trim().is_empty() {
        let (a, b) = (analyze(&t.album, false), analyze(&c.album, false));
        if a.base.is_empty() == b.base.is_empty() {
            bd.album = compare_titles(&a, &b);
            total += 0.1 * bd.album;
            weights += 0.1;
        }
    }
    bd.base = 100.0 * total / weights;
    let changes = (bd.wanted_versions ^ bd.offered_versions).count_ones();
    if changes > 0 {
        bd.version_penalty = 35.0 + 15.0 * f64::from(changes - 1)
    }
    bd.value = ((bd.base - bd.version_penalty) * if bd.isrc_mismatch { 0.5 } else { 1.0 })
        .clamp(0.0, 100.0);
    bd
}
pub fn rank<'a>(
    target: &Recording,
    rows: &'a [Recording],
    tolerance: i64,
    minimum: f64,
    limit: usize,
) -> Vec<(&'a Recording, Score)> {
    let mut ranked: Vec<_> = rows
        .iter()
        .map(|r| (r, score(target, r, tolerance)))
        .collect();
    ranked.sort_by(|(a, x), (b, y)| {
        y.value
            .total_cmp(&x.value)
            .then_with(|| b.is_music_service.cmp(&a.is_music_service))
            .then_with(|| a.id.cmp(&b.id))
    });
    let mut seen = HashSet::new();
    let threshold = if minimum > 0.0 && minimum <= 100.0 {
        minimum
    } else {
        70.0
    };
    ranked.retain(|(c, bd)| {
        bd.value >= threshold && (c.id.trim().is_empty() || seen.insert(c.id.trim()))
    });
    if limit > 0 {
        ranked.truncate(limit)
    }
    ranked
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ranking_requires_duration_and_artist_and_deduplicates_ids() {
        let make = |id: &str, music: bool| Recording {
            id: id.into(),
            artists: vec!["Fixture".into()],
            album_artist: "Fixture".into(),
            duration_ms: 100000,
            title: "Example".into(),
            is_music_service: music,
            ..Default::default()
        };
        let target = make("", false);
        let mut rows = vec![
            make("b", false),
            make("a", false),
            make("b", true),
            make("x", true),
            make("y", true),
        ];
        rows[3].duration_ms = 115001;
        rows[4].artists = vec!["Other".into()];
        let order = rank(&target, &rows, 4000, 70.0, 0);
        assert_eq!(order.len(), 2);
        assert_eq!(order[0].0.id, "b");
        assert!(order[0].0.is_music_service);
        assert_eq!(order[1].0.id, "a");
        assert_eq!(rank(&target, &rows, 4000, 70.0, 1).len(), 1);
    }
}
