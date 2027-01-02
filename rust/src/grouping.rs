//! One local request per resolved catalogue. Return positions so the caller
//! keeps its complete provider records, including non-serialized fields.
use serde::{Deserialize, Serialize};
use std::io::{self, Read};
use ytmdl_server::{
    discography::{deduplicate, sort_groups},
    matcher::Recording,
};

#[derive(Deserialize)]
struct Input {
    tracks: Vec<Recording>,
    tolerance_ms: i64,
}
#[derive(Serialize)]
struct Selection {
    index: usize,
    key: String,
    reason: &'static str,
    duplicates: Vec<usize>,
}
pub fn run() -> Result<(), &'static str> {
    let input: Input = serde_json::from_reader(io::stdin().lock().take(64 * 1024 * 1024 + 1))
        .map_err(|_| "invalid catalogue")?;
    let mut groups = deduplicate(&input.tracks, input.tolerance_ms);
    sort_groups(&mut groups);
    let positions: std::collections::HashMap<_, _> = input
        .tracks
        .iter()
        .enumerate()
        .map(|(i, t)| (std::ptr::from_ref(t), i))
        .collect();
    let index = |t: &Recording| positions[&std::ptr::from_ref(t)];
    let out: Vec<_> = groups
        .into_iter()
        .map(|g| Selection {
            index: index(g.track),
            key: g.key,
            reason: g.reason,
            duplicates: g.duplicates.into_iter().map(index).collect(),
        })
        .collect();
    serde_json::to_writer(io::stdout().lock(), &out).map_err(|_| "cannot return groups")
}
