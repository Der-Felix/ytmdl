//! German labels and orderings, free of the DOM.
use serde_json::Value;
use std::cmp::Ordering;

pub fn s<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().unwrap_or_default()
}
pub fn n(value: &Value, key: &str) -> i64 {
    value[key].as_i64().unwrap_or_default()
}
pub fn list(value: &Value) -> Vec<Value> {
    value.as_array().cloned().unwrap_or_default()
}
pub fn tracks_of(detail: &Value) -> Vec<Value> {
    list(&detail["tracks"])
}

/// "3:41", "1:02:07", or a dash without a duration.
pub fn duration(ms: i64) -> String {
    if ms <= 0 {
        return "—".into();
    }
    let total = (ms + 500) / 1000;
    let (h, m, s) = (total / 3600, total % 3600 / 60, total % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

/// The track's artists, or the album artist.
pub fn artists(track: &Value) -> String {
    let names: Vec<&str> = track["artists"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|a| a.as_str().map(str::trim))
        .filter(|a| !a.is_empty())
        .collect();
    if names.is_empty() {
        s(track, "album_artist").into()
    } else {
        names.join(" · ")
    }
}

/// "vor 5 Minuten" for an age in seconds.
pub fn ago(seconds: f64) -> String {
    let steps = [
        (60.0, 1.0, "", ""),
        (3600.0, 60.0, "Minute", "Minuten"),
        (86400.0, 3600.0, "Stunde", "Stunden"),
        (2_592_000.0, 86400.0, "Tag", "Tagen"),
        (31_536_000.0, 2_592_000.0, "Monat", "Monaten"),
        (f64::INFINITY, 31_536_000.0, "Jahr", "Jahren"),
    ];
    let (_, divisor, one, many) = steps
        .into_iter()
        .find(|step| seconds < step.0)
        .unwrap_or(steps[5]);
    if one.is_empty() {
        return "gerade eben".into();
    }
    match ((seconds / divisor).round() as i64, one) {
        (1, "Tag") => "gestern".into(),
        (1, _) => format!("vor 1 {one}"),
        (count, _) => format!("vor {count} {many}"),
    }
}

/// The small line above a mix title.
pub fn mix_label(mix: &Value) -> &str {
    match s(mix, "kind") {
        "genre" if s(mix, "genre").is_empty() => "Genre-Mix",
        "genre" => s(mix, "genre"),
        "on_repeat" => "Meistgehört",
        "rediscover" => "Aus deinem Verlauf",
        "unheard" => "Entdecken",
        "new" => "Neuzugänge",
        "daily" => "Jeden Tag neu",
        "weekly" => "Jeden Montag neu",
        "releases" => "Neue Musik",
        "mood" => "Stimmung",
        "language" => "Sprache",
        _ => "Mix",
    }
}

pub const MIX_GROUPS: [(&str, &str); 4] = [
    ("made_for_you", "Für dich gemacht"),
    ("discover", "Entdecken"),
    ("rewind", "Rückblick"),
    ("more", "Weitere Mixe"),
];

/// The server's group wins; older servers only send a kind, and a kind this
/// version does not know stays visible under "Weitere Mixe".
pub fn mix_group(mix: &Value) -> &'static str {
    if let Some((group, _)) = MIX_GROUPS[..3].iter().find(|(g, _)| *g == s(mix, "group")) {
        return group;
    }
    match s(mix, "kind") {
        "genre" | "on_repeat" | "artist" | "favorites" | "daypart" => "made_for_you",
        "rediscover" | "unheard" | "new" => "discover",
        "forgotten_favorites" | "decade" => "rewind",
        _ => "more",
    }
}

/// The mix of the day and the genre mixes first, otherwise in the server's order.
pub fn mix_order(mut mixes: Vec<Value>) -> Vec<Value> {
    mixes.sort_by_key(|m| match s(m, "kind") {
        "daily" => 0,
        "genre" => 1,
        _ => 2,
    });
    mixes
}

/// Disc by disc, then by track number.
pub fn release_order(mut tracks: Vec<Value>) -> Vec<Value> {
    tracks.sort_by_key(|t| (n(t, "disc_number").max(1), n(t, "track_number")));
    tracks
}

/// A radio opens with its seed, which the answer may or may not contain.
pub fn station(seed: &Value, found: Value) -> Vec<Value> {
    let mut tracks = vec![seed.clone()];
    tracks.extend(list(&found).into_iter().filter(|t| t["id"] != seed["id"]));
    tracks
}

/// Orders by a column; an empty field keeps the mix's own order.
pub fn sorted(mut tracks: Vec<Value>, field: &str, descending: bool) -> Vec<Value> {
    let text = |a: &Value, b: &Value, of: fn(&Value) -> String| {
        of(a).to_lowercase().cmp(&of(b).to_lowercase())
    };
    let compare = |a: &Value, b: &Value| match field {
        "title" => text(a, b, |t| s(t, "title").into()),
        "artist" => text(a, b, artists),
        "album" => text(a, b, |t| s(t, "album").into()),
        "duration" => n(a, "duration_ms").cmp(&n(b, "duration_ms")),
        "track_number" => n(a, "track_number").cmp(&n(b, "track_number")),
        _ => Ordering::Equal,
    };
    tracks.sort_by(|a, b| {
        let order = compare(a, b);
        if descending { order.reverse() } else { order }
    });
    tracks
}

/// The server allows 128 bytes; umlauts count twice.
pub fn name_error(name: &str) -> &'static str {
    match name.trim().len() {
        0 => "Bitte gib der Playlist einen Namen.",
        129.. => "Der Name ist zu lang.",
        _ => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn ids(tracks: &[Value]) -> Vec<&str> {
        tracks.iter().map(|t| s(t, "id")).collect()
    }

    #[test]
    fn labels() {
        assert_eq!(duration(0), "—");
        assert_eq!(duration(221_400), "3:41");
        assert_eq!(duration(3_727_000), "1:02:07");
        assert_eq!(ago(20.0), "gerade eben");
        assert_eq!(ago(61.0), "vor 1 Minute");
        assert_eq!(ago(86_400.0), "gestern");
        assert_eq!(ago(3.0 * 86_400.0), "vor 3 Tagen");
        assert_eq!(ago(800.0 * 86_400.0), "vor 2 Jahren");
        assert_eq!(artists(&json!({"artists":["A"," ","B"]})), "A · B");
        assert_eq!(artists(&json!({"artists":null,"album_artist":"C"})), "C");
        assert_eq!(mix_label(&json!({"kind":"genre","genre":"Rock"})), "Rock");
        assert_eq!(mix_label(&json!({"kind":"genre"})), "Genre-Mix");
        assert_eq!(name_error("  "), "Bitte gib der Playlist einen Namen.");
        assert_eq!(name_error(&"ä".repeat(65)), "Der Name ist zu lang.");
        assert_eq!(name_error(&"ä".repeat(64)), "");
    }

    #[test]
    fn groups_keep_unknown_mixes_visible() {
        assert_eq!(mix_group(&json!({"kind":"new","group":"rewind"})), "rewind");
        assert_eq!(
            mix_group(&json!({"kind":"new","group":"later"})),
            "discover"
        );
        assert_eq!(mix_group(&json!({"kind":"daypart"})), "made_for_you");
        assert_eq!(mix_group(&json!({"kind":"future"})), "more");
        let mixes = mix_order(vec![
            json!({"id":"a","kind":"new"}),
            json!({"id":"b","kind":"genre"}),
            json!({"id":"c","kind":"genre"}),
            json!({"id":"d","kind":"daily"}),
        ]);
        assert_eq!(ids(&mixes), ["d", "b", "c", "a"]);
    }

    #[test]
    fn orders_tracks() {
        let tracks = vec![
            json!({"id":"a","title":"beta","track_number":2,"disc_number":2}),
            json!({"id":"b","title":"Alpha","track_number":3}),
            json!({"id":"c","title":"Gamma","track_number":1,"disc_number":2}),
        ];
        assert_eq!(ids(&sorted(tracks.clone(), "", true)), ["a", "b", "c"]);
        assert_eq!(
            ids(&sorted(tracks.clone(), "title", false)),
            ["b", "a", "c"]
        );
        assert_eq!(ids(&sorted(tracks.clone(), "title", true)), ["c", "a", "b"]);
        assert_eq!(ids(&release_order(tracks.clone())), ["b", "c", "a"]);
        assert_eq!(ids(&station(&tracks[1], json!(tracks))), ["b", "a", "c"]);
        assert_eq!(station(&tracks[0], Value::Null).len(), 1);
    }
}
