use super::*;
use chrono::{DateTime, Utc};
use sqlx::Row;
use sqlx::postgres::PgRow;
use std::collections::{HashMap, HashSet};

pub(super) struct Candidate {
    pub id: String,
    pub release: String,
    artist: String,
    title: String,
    plays: i64,
    skips: i64,
    days: f64,
    favorite: bool,
    penalty: f64,
    affinity: f64,
    weight: f64,
    shuffle: String,
}
impl Candidate {
    pub(super) fn read(
        row: PgRow,
        now: DateTime<Utc>,
        affinities: &HashMap<String, f64>,
    ) -> Result<Self> {
        let age = |i: usize| -> Result<Option<f64>> {
            Ok(row
                .try_get::<Option<DateTime<Utc>>, _>(i)?
                .map(|t| (now - t).num_milliseconds() as f64 / 86400000.0))
        };
        let days = age(5)?.unwrap_or(180.0).max(0.0);
        let skipped = age(8)?.unwrap_or(90.0);
        let skips: i64 = row.try_get(7)?;
        let penalty = if skips <= 0 || skipped >= 90.0 {
            0.0
        } else {
            3.0 * skips.min(4) as f64 + if skipped < 7.0 { 4.0 } else { 0.0 }
        };
        let artist: String = row.try_get(1)?;
        Ok(Self {
            id: row.try_get(0)?,
            affinity: affinities.get(&artist).copied().unwrap_or_default(),
            artist,
            title: row.try_get(2)?,
            release: row.try_get(3)?,
            plays: row.try_get(4)?,
            favorite: row.try_get(6)?,
            skips,
            days,
            penalty,
            weight: row.try_get(9)?,
            shuffle: row.try_get(10)?,
        })
    }
    pub(super) fn liked(&self) -> bool {
        self.favorite || self.plays >= 2 || (self.plays == 1 && self.skips == 0)
    }
    fn score(&self, kind: &str) -> f64 {
        let recent = if self.days < 1.0 { 3.0 } else { 0.0 };
        let bonus = if self.favorite { 1.0 } else { 0.0 };
        let plays = (self.plays as f64).ln_1p();
        let discovery = (2.0 * self.affinity.ln_1p()).min(6.0) + 2.0 * bonus;
        let (base, jitter) = match kind {
            "liked" => (3.0 * plays + 5.0 * bonus - recent, 4.0),
            "fresh" => (discovery, 6.0),
            "artist" => (2.0 * plays + 3.0 * bonus - recent, 4.0),
            "related" => (discovery + plays - recent, 5.0),
            "favorites" => (2.0 * self.days.ln_1p(), 3.0),
            "forgotten_favorites" => (2.0 * plays, 3.0),
            "daypart" => (3.0 * self.weight.ln_1p() + bonus - recent, 2.0),
            "rediscover" => (3.0 * plays + 3.0 * bonus, 3.0),
            "on_repeat" => (2.0 * self.weight + bonus, 1.0),
            "new" => (
                self.affinity.ln_1p() + 2.0 * bonus - self.weight / 10.0,
                3.0,
            ),
            "unheard" => (discovery, 4.0),
            // Less weight on play counts than "liked", so the days differ more.
            "daily" => (2.0 * plays + 3.0 * bonus - recent, 8.0),
            // The query ranks with the week's seed; daily jitter would reorder it.
            "weekly" => (self.weight, 0.0),
            "releases" => (self.affinity.ln_1p() + 2.0 * bonus - self.weight / 4.0, 2.0),
            _ => unreachable!(),
        };
        let unit = u64::from_str_radix(&self.shuffle[..13], 16).unwrap_or_default() as f64
            / ((1u64 << 52) as f64);
        base - self.penalty + jitter * unit
    }
}
#[derive(Default)]
struct Usage<'a> {
    ids: HashSet<&'a str>,
    recordings: HashSet<(&'a str, &'a str)>,
    counts: HashMap<&'a str, usize>,
}
impl<'a> Usage<'a> {
    fn pick(
        &mut self,
        candidates: &[&'a Candidate],
        kind: &str,
        limit: usize,
    ) -> Vec<&'a Candidate> {
        let mut ranked: Vec<_> = candidates
            .iter()
            .copied()
            .filter(|c| c.favorite || c.penalty < 10.0)
            .map(|c| (c, c.score(kind)))
            .collect();
        ranked.sort_by(|(a, x), (b, y)| {
            y.total_cmp(x)
                .then_with(|| a.shuffle.cmp(&b.shuffle))
                .then_with(|| a.id.cmp(&b.id))
        });
        let cap = if kind == "artist" { 35 } else { 3 };
        ranked
            .into_iter()
            .filter_map(|(c, _)| {
                let count = self.counts.entry(&c.artist).or_default();
                if *count >= cap
                    || self.ids.contains(c.id.as_str())
                    || !self.recordings.insert((&c.artist, &c.title))
                {
                    return None;
                }
                self.ids.insert(&c.id);
                *count += 1;
                Some(c)
            })
            .take(limit)
            .collect()
    }
}
pub(super) fn compose<'a>(pool: &'a [Candidate], kind: &str, key: &str) -> Vec<&'a Candidate> {
    let mut usage = Usage::default();
    let artist = kind == "artist";
    let (a, b, share) = match kind {
        "artist" => ("artist", "related", 20),
        "genre" | "decade" | "mood" | "language" => ("liked", "fresh", 30),
        "daily" => ("daily", "fresh", 30),
        _ => return usage.pick(&pool.iter().collect::<Vec<_>>(), kind, 50),
    };
    let (first, second): (Vec<_>, Vec<_>) = pool
        .iter()
        .filter(|c| !artist || c.artist != key || c.weight == 1.0)
        .partition(|c| if artist { c.artist == key } else { c.liked() });
    let mut left = usage.pick(&first, a, share);
    let right = usage.pick(&second, b, 50 - left.len());
    left.extend(usage.pick(&first, a, 50 - left.len() - right.len()));
    let (mut i, mut j) = (0, 0);
    let mut out = vec![];
    while i < left.len() || j < right.len() {
        let take = if artist {
            i * right.len() <= j * left.len()
        } else {
            matches!(out.len() % 5, 0 | 2 | 4)
        };
        if j == right.len() || (i < left.len() && take) {
            out.push(left[i]);
            i += 1;
        } else {
            out.push(right[j]);
            j += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn candidate(i: usize, artist: usize, plays: i64, weight: f64) -> Candidate {
        Candidate {
            id: format!("t{i}"),
            release: String::new(),
            artist: format!("a{artist}"),
            title: format!("song {i}"),
            plays,
            skips: 0,
            days: 30.0,
            favorite: false,
            penalty: 0.0,
            affinity: 0.0,
            weight,
            shuffle: format!("{:013x}", (i * 7919) % 4096),
        }
    }

    #[test]
    fn taste_mixes_blend_and_cap_artists() {
        let pool: Vec<_> = (0..200)
            .map(|i| candidate(i, i % 40, if i < 100 { 5 } else { 0 }, 0.0))
            .collect();
        for kind in ["daily", "mood", "language"] {
            let picked = compose(&pool, kind, "");
            assert_eq!(picked.len(), 50, "{kind}");
            assert_eq!(picked.iter().filter(|c| c.plays > 0).count(), 30, "{kind}");
            let mut artists = HashMap::new();
            for c in picked {
                *artists.entry(&c.artist).or_insert(0) += 1;
            }
            assert!(artists.values().all(|n| *n <= 3), "{kind}");
        }
    }

    #[test]
    fn weekly_keeps_the_rank_and_releases_prefer_new_days() {
        let mut pool: Vec<_> = (0..60).map(|i| candidate(i, i, 0, -(i as f64))).collect();
        pool[3].penalty = 10.0;
        let ids: Vec<_> = compose(&pool, "weekly", "").iter().map(|c| &c.id).collect();
        assert_eq!(ids[..4], ["t0", "t1", "t2", "t4"]);
        let pool: Vec<_> = (0..60).map(|i| candidate(i, i, 0, i as f64)).collect();
        let picked = compose(&pool, "releases", "");
        assert!(picked[0].weight < 10.0 && picked[49].weight > 40.0);
    }
}
