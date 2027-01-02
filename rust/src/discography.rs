//! Stable recording groups across releases and historical catalogue keys.
use crate::matcher::{Recording, analyze, artist, isrc, versions};
use std::collections::{HashMap, HashSet};

#[derive(Default, serde::Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct Identity {
    pub keys: Vec<String>,
    pub live: bool,
    pub legacy_live_keys: Vec<String>,
    pub older_scheme_keys: Vec<String>,
    pub older_scheme_live_keys: Vec<String>,
    pub release_provider: String,
    #[serde(rename = "ReleaseSourceID")]
    pub release_source_id: String,
}
fn primary(t: &Recording) -> String {
    artist(
        t.artists
            .iter()
            .map(|s| s.trim())
            .find(|s| !s.is_empty())
            .unwrap_or("Unknown Artist"),
    )
}
fn bucket(base: &str, bits: u32) -> String {
    format!("{base}\x1f{}", versions(bits))
}
pub fn identity(t: &Recording) -> Identity {
    let current = analyze(&t.title, false);
    let bits = current.versions | u32::from(t.release_type == "live");
    let name = primary(t);
    let key = |base: &str, v| format!("{name}\x1f{}", bucket(base, v));
    let mut id = Identity {
        keys: vec![key(&current.base, bits)],
        live: bits & 1 != 0,
        ..Default::default()
    };
    if !t.source_provider.trim().is_empty() && !t.release_id.trim().is_empty() {
        id.release_provider = t.source_provider.trim().to_owned();
        id.release_source_id = t.release_id.trim().to_owned();
    }
    let release_live = bits != current.versions;
    if release_live {
        id.legacy_live_keys
            .push(key(&current.base, current.versions))
    }
    let legacy = analyze(&t.title, true);
    let old = key(&legacy.base, legacy.versions);
    if old != id.keys[0] && !id.legacy_live_keys.contains(&old) {
        if release_live {
            id.older_scheme_live_keys.push(old)
        } else {
            id.older_scheme_keys.push(old)
        }
    }
    id
}
pub struct Group<'a> {
    pub track: &'a Recording,
    pub key: String,
    pub reason: &'static str,
    pub duplicates: Vec<&'a Recording>,
}
fn prefer(a: &Recording, b: &Recording) -> bool {
    let rank = |t: &Recording| {
        ["album", "ep", "single", "live", "compilation", "remix"]
            .iter()
            .position(|v| *v == t.release_type)
            .unwrap_or(6)
    };
    if rank(a) != rank(b) {
        return rank(a) < rank(b);
    }
    if a.year > 0 && b.year >= 0 && a.year != b.year {
        return b.year == 0 || a.year < b.year;
    }
    let known = |t: &Recording| isrc(&t.isrc).is_some();
    if known(a) != known(b) {
        return known(a);
    }
    for (x, y) in [
        (a.disc_number, b.disc_number),
        (a.track_number, b.track_number),
    ] {
        if x > 0 && y > 0 && x != y {
            return x < y;
        }
    }
    false
}
struct Components(Vec<usize>);
impl Components {
    fn root(&mut self, mut i: usize) -> usize {
        while self.0[i] != i {
            self.0[i] = self.0[self.0[i]];
            i = self.0[i]
        }
        i
    }
    fn join(&mut self, i: usize, j: usize) {
        let a = self.root(i);
        let b = self.root(j);
        self.0[a] = b;
    }
}
pub fn deduplicate(tracks: &[Recording], tolerance_ms: i64) -> Vec<Group<'_>> {
    let tolerance = if tolerance_ms > 0 {
        tolerance_ms as u64
    } else {
        4000
    };
    let mut components = Components((0..tracks.len()).collect());
    let mut seen = HashMap::new();
    let mut reasons = vec![None; tracks.len()];
    let mut buckets: HashMap<String, Vec<usize>> = HashMap::new();
    let mut keys = Vec::new();
    let mut names: Vec<HashSet<String>> = Vec::new();
    let codes: Vec<_> = tracks.iter().map(|t| isrc(&t.isrc)).collect();
    for (i, t) in tracks.iter().enumerate() {
        let source = (!t.source_provider.is_empty() && !t.source_id.is_empty())
            .then(|| format!("{}:{}", t.source_provider, t.source_id));
        let id = (!t.id.trim().is_empty()).then(|| t.id.trim().to_owned());
        for (kind, key) in [id, source, codes[i].clone()].into_iter().enumerate() {
            if let Some(key) = key
                && let Some(prev) = seen.insert((kind, key), i)
            {
                components.join(i, prev);
                reasons[i].get_or_insert(if kind == 2 { "isrc" } else { "track_id" });
            }
        }
        let info = analyze(&t.title, false);
        let bucket = bucket(
            &info.base,
            info.versions | u32::from(t.release_type == "live"),
        );
        keys.push(format!("{}\x1f{bucket}", primary(t)));
        names.push(
            t.artists
                .iter()
                .chain(info.featured.iter())
                .map(|a| artist(a))
                .filter(|n| !n.is_empty())
                .collect(),
        );
        let reps = buckets.entry(bucket).or_default();
        if let Some(&j) = reps.iter().find(|&&j| {
            let d = tracks[j].duration_ms;
            (codes[i].is_none() || codes[j].is_none() || codes[i] == codes[j])
                && (d <= 0 || t.duration_ms <= 0 || d.abs_diff(t.duration_ms) <= tolerance)
                && (names[i].is_empty() || names[j].is_empty() || !names[i].is_disjoint(&names[j]))
        }) {
            components.join(i, j)
        } else {
            reps.push(i)
        }
    }
    let mut indices = HashMap::new();
    let mut groups: Vec<Vec<usize>> = Vec::new();
    for i in 0..tracks.len() {
        let n = *indices.entry(components.root(i)).or_insert_with(|| {
            groups.push(Vec::new());
            groups.len() - 1
        });
        groups[n].push(i);
    }
    groups
        .into_iter()
        .map(|members| {
            let best = members
                .iter()
                .copied()
                .reduce(|a, b| if prefer(&tracks[b], &tracks[a]) { b } else { a })
                .unwrap();
            let reason = if members.len() == 1 {
                "unique"
            } else {
                members
                    .iter()
                    .find_map(|&i| reasons[i])
                    .unwrap_or("metadata")
            };
            Group {
                track: &tracks[best],
                key: std::mem::take(&mut keys[best]),
                reason,
                duplicates: members
                    .into_iter()
                    .filter(|&i| i != best)
                    .map(|i| &tracks[i])
                    .collect(),
            }
        })
        .collect()
}

#[derive(Debug, PartialEq, Eq)]
pub enum KeyVerdict {
    Current,
    Rewrite(String),
    NotDerivable,
}
pub fn reread(t: &Recording, stored: &str) -> KeyVerdict {
    let name = primary(t);
    let key = |base: &str, bits| format!("{name}\x1f{}", bucket(base, bits));
    let titles =
        std::iter::once(t.title.as_str()).chain((t.title == "Unknown Title").then_some(""));
    for title in titles.clone() {
        let current = analyze(title, false);
        if [current.versions, current.versions | 1]
            .iter()
            .any(|&v| stored == key(&current.base, v))
        {
            return KeyVerdict::Current;
        }
    }
    for title in titles {
        let old = analyze(title, true);
        if stored == key(&old.base, old.versions) {
            let current = analyze(title, false);
            return KeyVerdict::Rewrite(key(&current.base, current.versions));
        }
    }
    KeyVerdict::NotDerivable
}
#[derive(Clone, Default, serde::Deserialize)]
#[serde(default)]
pub struct Release {
    pub title: String,
    pub album_artist: String,
    #[serde(deserialize_with = "nullable_list")]
    pub artists: Vec<String>,
    pub artist_ids: Vec<String>,
    pub year: i32,
    pub release_type: String,
}
pub(crate) fn nullable_list<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> Result<Vec<String>, D::Error> {
    use serde::Deserialize;
    Ok(Option::<Vec<String>>::deserialize(d)?.unwrap_or_default())
}
#[derive(PartialEq, Debug)]
pub enum Ownership {
    Unknown,
    Own,
    Appearance,
}
impl Release {
    pub fn ownership(&self, id: &str, name: &str) -> Ownership {
        let id = id.trim();
        if !id.is_empty() && !self.artist_ids.is_empty() {
            return if self.artist_ids.iter().any(|s| s.trim() == id) {
                Ownership::Own
            } else {
                Ownership::Appearance
            };
        }
        let wanted = artist(name);
        if wanted.is_empty() {
            return Ownership::Unknown;
        }
        let album = self.album_artist.trim();
        let mut names: Vec<_> = self.artists.iter().map(String::as_str).collect();
        if !album.is_empty() && album != "Unknown Artist" {
            names.push(album);
            names.extend(crate::layout::split_credit(album))
        }
        let mut result = Ownership::Unknown;
        for s in names {
            let norm = artist(s);
            if norm.is_empty() || s == "Unknown Artist" {
                continue;
            }
            if norm == wanted {
                return Ownership::Own;
            }
            result = Ownership::Appearance;
        }
        result
    }
    fn listing(&self, tracks: &[Recording]) -> Vec<(i32, i32, String, Option<String>)> {
        use crate::layout::{Scheme, TrackPath};
        let mut ordered: Vec<_> = tracks.iter().collect();
        ordered.sort_by_key(|t| (t.disc_number.max(1), t.track_number, &t.title));
        let artist = if self.album_artist.trim().is_empty() {
            self.artists
                .iter()
                .map(|s| s.trim())
                .find(|s| !s.is_empty())
                .unwrap_or_default()
        } else {
            &self.album_artist
        };
        ordered
            .into_iter()
            .map(|t| {
                let path = Scheme::Fullwidth.relative(
                    &TrackPath {
                        artist,
                        album: &self.title,
                        kind: &self.release_type,
                        year: self.year,
                        title: &t.title,
                        disc: t.disc_number,
                        discs: t.disc_total,
                        number: t.track_number,
                    },
                    "",
                );
                (t.disc_number.max(1), t.track_number, path, isrc(&t.isrc))
            })
            .collect()
    }
}
pub fn distinct_releases(items: Vec<(Release, Vec<Recording>)>) -> Vec<(Release, Vec<Recording>)> {
    let mut listings: HashMap<_, Vec<Vec<Option<String>>>> = HashMap::new();
    items
        .into_iter()
        .filter(|(r, ts)| {
            if ts.is_empty() {
                return true;
            }
            let (paths, codes): (Vec<_>, Vec<_>) = r
                .listing(ts)
                .into_iter()
                .map(|(d, n, p, c)| ((d, n, p), c))
                .unzip();
            let bucket = listings.entry((r.release_type.clone(), paths)).or_default();
            if bucket.iter().any(|prior| {
                prior
                    .iter()
                    .zip(&codes)
                    .all(|(a, b)| a.is_none() || b.is_none() || a == b)
            }) {
                return false;
            }
            bucket.push(codes);
            true
        })
        .collect()
}
pub fn sort_groups(groups: &mut [Group<'_>]) {
    groups.sort_by_key(|g| {
        let t = g.track;
        (t.year, &t.album, t.disc_number, t.track_number, &t.title)
    })
}
