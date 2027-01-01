//! Shared values, addresses and German formatting of the library pages.
use crate::api;
use serde_json::Value;
use std::rc::Rc;

pub type Item = Rc<Value>;

pub fn s<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or("")
}
pub fn n(v: &Value, key: &str) -> f64 {
    v[key].as_f64().unwrap_or(0.0)
}
pub fn i(v: &Value, key: &str) -> i64 {
    n(v, key) as i64
}
pub fn b(v: &Value, key: &str) -> bool {
    v[key].as_bool().unwrap_or(false)
}
/// Lists may be null in an answer; that is an empty list.
pub fn arr<'a>(v: &'a Value, key: &str) -> &'a [Value] {
    v[key].as_array().map_or(&[], Vec::as_slice)
}
pub fn take_items(v: Value) -> Vec<Item> {
    match v {
        Value::Array(rows) => rows.into_iter().map(Rc::new).collect(),
        _ => Vec::new(),
    }
}
pub fn strings(v: &Value, key: &str) -> Vec<String> {
    arr(v, key)
        .iter()
        .filter_map(Value::as_str)
        .map(|x| x.trim().to_owned())
        .filter(|x| !x.is_empty())
        .collect()
}
pub fn or<'a>(a: &'a str, b: &'a str) -> &'a str {
    if a.is_empty() { b } else { a }
}

/* ------------------------------------------------------------ addresses */

/// The parameters of an address; empty values count as missing.
#[derive(Clone, PartialEq, Default, Debug)]
pub struct Params(pub Vec<(String, String)>);

impl Params {
    pub fn of(path: &str) -> Self {
        let query = path.split_once('?').map_or("", |(_, q)| q);
        let query = query.split('#').next().unwrap_or("");
        Self(
            url::form_urlencoded::parse(query.as_bytes())
                .into_owned()
                .collect(),
        )
    }
    pub fn get(&self, key: &str) -> &str {
        self.0.iter().find(|(k, _)| k == key).map_or("", |(_, v)| v)
    }
    pub fn set(&mut self, key: &str, value: &str) {
        self.0.retain(|(k, _)| k != key);
        if !value.is_empty() {
            self.0.push((key.into(), value.into()));
        }
    }
    pub fn with(mut self, key: &str, value: &str) -> Self {
        self.set(key, value);
        self
    }
    pub fn to(&self, path: &str) -> String {
        if self.0.is_empty() {
            return path.into();
        }
        let query = url::form_urlencoded::Serializer::new(String::new())
            .extend_pairs(&self.0)
            .finish();
        format!("{path}?{query}")
    }
}

pub fn artist_href(id: &str) -> String {
    format!("/library/artists/{}", api::encode(id))
}
pub fn release_href(id: &str) -> String {
    format!("/library/releases/{}", api::encode(id))
}
pub fn artwork(kind: &str, id: &str) -> String {
    format!("/api/v1/library/{kind}/{}/artwork", api::encode(id))
}
/// A small local cover; with its hash the browser keeps it for good.
pub fn cover(kind: &str, id: &str, size: u32, hash: &str) -> String {
    let address = format!("/api/v1/library/{kind}/{}/cover/{size}", api::encode(id));
    if hash.is_empty() {
        address
    } else {
        format!("{address}?v={}", api::encode(hash))
    }
}
pub fn track_cover(track: &Value) -> String {
    match s(track, "release_id") {
        "" => artwork("tracks", s(track, "id")),
        release => cover("releases", release, 128, s(track, "cover_hash")),
    }
}

/* --------------------------------------------------------------- filters */

fn sorts(view: &str) -> &'static [&'static str] {
    match view {
        "artists" => &["name", "recent", "release_count"],
        "releases" => &["recent", "year", "title", "artist"],
        "tracks" => &[
            "relevance",
            "recent",
            "title",
            "artist",
            "album",
            "year",
            "duration",
            "track_number",
        ],
        _ => &[],
    }
}
/// Whether a view can be sorted this way; the server refuses any other order.
pub fn knows_sort(view: &str, sort: &str) -> bool {
    sorts(view).contains(&sort)
}
pub fn default_order(sort: &str) -> &'static str {
    if matches!(sort, "recent" | "year" | "duration" | "release_count") {
        "desc"
    } else {
        "asc"
    }
}

#[derive(Clone, PartialEq, Default, Debug)]
pub struct Filters {
    pub view: String,
    pub q: String,
    pub genre: String,
    pub genre_missing: bool,
    pub sort: String,
    pub order: String,
    pub kind: String,
    pub lyrics: String,
    pub year: String,
    pub favorite: bool,
    pub artist: String,
    pub release: String,
}

impl Filters {
    pub fn of(p: &Params) -> Self {
        let view = or(p.get("view"), "releases").to_owned();
        let known = knows_sort(&view, p.get("sort"));
        let sort = if known {
            p.get("sort")
        } else {
            match view.as_str() {
                "artists" => "name",
                "tracks" if !p.get("q").is_empty() => "relevance",
                _ => "recent",
            }
        };
        let order = if known || p.get("sort").is_empty() {
            p.get("order")
        } else {
            ""
        };
        let order = if matches!(order, "asc" | "desc") {
            order
        } else {
            default_order(sort)
        };
        Self {
            q: p.get("q").into(),
            genre: p.get("genre").into(),
            genre_missing: p.get("genre_missing") == "true",
            sort: sort.into(),
            order: order.into(),
            kind: p.get("type").into(),
            lyrics: p.get("lyrics").into(),
            year: p
                .get("year")
                .parse::<i32>()
                .map(|y| y.to_string())
                .unwrap_or_default(),
            favorite: matches!(p.get("favorite"), "true" | "1"),
            artist: p.get("artist").into(),
            release: p.get("release").into(),
            view,
        }
    }
    /// The filters the visible list uses; its order does not count.
    pub fn active(&self) -> usize {
        let tracks = self.view == "tracks";
        let artists = self.view == "artists";
        [
            !self.q.is_empty(),
            !self.genre.is_empty() || self.genre_missing,
            !artists && !self.year.is_empty(),
            !artists && !self.artist.is_empty(),
            self.view == "releases" && !self.kind.is_empty(),
            tracks && !self.lyrics.is_empty(),
            tracks && self.favorite,
            tracks && !self.release.is_empty(),
        ]
        .into_iter()
        .filter(|x| *x)
        .count()
    }
    /// The list's filters and order in the server's parameter names.
    pub fn query(&self) -> Params {
        let yes = |on: bool| if on { "true" } else { "" };
        let mut p = Params::default()
            .with("genre", &self.genre)
            .with("genre_missing", yes(self.genre_missing))
            .with("q", &self.q)
            .with("sort", &self.sort)
            .with("order", &self.order);
        if self.view != "artists" {
            p = p.with("artist_id", &self.artist).with("year", &self.year);
        }
        match self.view.as_str() {
            // Releases without a local track have nothing to play; they are left out.
            "releases" => p
                .with("release_type", &self.kind)
                .with("in_library", "true"),
            "tracks" => p
                .with("release_id", &self.release)
                .with("lyrics_state", &self.lyrics)
                .with("favorite", yes(self.favorite)),
            _ => p,
        }
    }
}

/// The key of the list an address shows: its view, filters and order.
pub fn list_key(p: &Params) -> String {
    let mut rest: Vec<_> =
        p.0.iter()
            .filter(|(k, v)| !matches!(k.as_str(), "track" | "page" | "view") && !v.is_empty())
            .cloned()
            .collect();
    rest.sort();
    Params(rest).to(or(p.get("view"), "releases"))
}

/* ---------------------------------------------------------------- text */

pub fn number(value: f64) -> String {
    let digits = format!("{:.0}", value.abs());
    let mut out = String::new();
    for (at, c) in digits.chars().enumerate() {
        if at > 0 && (digits.len() - at).is_multiple_of(3) {
            out.push('.');
        }
        out.push(c);
    }
    if value < 0.0 { format!("-{out}") } else { out }
}
pub fn count(value: f64, one: &str, many: &str) -> String {
    format!(
        "{} {}",
        number(value),
        if value == 1.0 { one } else { many }
    )
}
pub fn albums(value: f64) -> String {
    count(value, "Album", "Alben")
}
pub fn titles(value: f64) -> String {
    count(value, "Titel", "Titel")
}
pub fn bytes(value: f64) -> String {
    if !value.is_finite() || value <= 0.0 {
        return "0 B".into();
    }
    let units = ["B", "kB", "MB", "GB", "TB"];
    let mut at = 0;
    let mut value = value;
    while value >= 1000.0 && at + 1 < units.len() {
        value /= 1000.0;
        at += 1;
    }
    if at == 0 || value >= 100.0 {
        format!("{} {}", number(value), units[at])
    } else {
        format!("{} {}", format!("{value:.1}").replace('.', ","), units[at])
    }
}
pub fn duration(ms: f64) -> String {
    if !ms.is_finite() || ms <= 0.0 {
        return "—".into();
    }
    let total = (ms / 1000.0).round() as u64;
    let (h, m, sec) = (total / 3600, total % 3600 / 60, total % 60);
    if h > 0 {
        format!("{h}:{m:02}:{sec:02}")
    } else {
        format!("{m}:{sec:02}")
    }
}
pub fn artists(track: &Value) -> String {
    let names = strings(track, "artists");
    if names.is_empty() {
        s(track, "album_artist").to_owned()
    } else {
        names.join(" · ")
    }
}
pub fn type_label(kind: &str) -> String {
    match kind.to_lowercase().as_str() {
        "ep" => "EP".into(),
        other => {
            let mut chars = other.chars();
            chars
                .next()
                .map(|c| c.to_uppercase().chain(chars).collect())
                .unwrap_or_default()
        }
    }
}
pub fn codec(track: &Value) -> String {
    let rate = n(track, "bitrate_kbps");
    let codec = s(track, "codec").to_uppercase();
    if rate > 0.0 {
        format!("{codec} {rate:.0}k")
    } else {
        codec
    }
}
/// Names compare without case and accents.
pub fn fold(text: &str) -> String {
    text.chars()
        .flat_map(char::to_lowercase)
        .map(|c| match c {
            'ä' | 'á' | 'à' | 'â' | 'ã' | 'å' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'í' | 'ì' | 'î' | 'ï' => 'i',
            'ö' | 'ó' | 'ò' | 'ô' | 'õ' | 'ø' => 'o',
            'ü' | 'ú' | 'ù' | 'û' => 'u',
            'ß' => 's',
            'ç' => 'c',
            'ñ' => 'n',
            other => other,
        })
        .collect()
}

/// "1. Januar 2027 um 14:12", or nothing for a missing time.
pub fn date_time(iso: &str) -> String {
    let date = js_sys::Date::new(&iso.into());
    if iso.is_empty() || date.get_time().is_nan() {
        return String::new();
    }
    let months = [
        "Januar",
        "Februar",
        "März",
        "April",
        "Mai",
        "Juni",
        "Juli",
        "August",
        "September",
        "Oktober",
        "November",
        "Dezember",
    ];
    format!(
        "{}. {} {}, {}",
        date.get_date(),
        months[date.get_month() as usize % 12],
        date.get_full_year(),
        time(iso)
    )
}
pub fn time(iso: &str) -> String {
    let date = js_sys::Date::new(&iso.into());
    format!("{:02}:{:02}", date.get_hours(), date.get_minutes())
}
pub fn relative(iso: &str) -> String {
    let ago = (js_sys::Date::now() - js_sys::Date::parse(iso)) / 1000.0;
    if ago.is_nan() {
        String::new()
    } else {
        ago_text(ago.max(0.0))
    }
}
fn ago_text(seconds: f64) -> String {
    let steps = [
        (60.0, 1.0, "Sekunde", "Sekunden"),
        (3600.0, 60.0, "Minute", "Minuten"),
        (86400.0, 3600.0, "Stunde", "Stunden"),
        (2_592_000.0, 86400.0, "Tag", "Tagen"),
        (31_536_000.0, 2_592_000.0, "Monat", "Monaten"),
        (f64::INFINITY, 31_536_000.0, "Jahr", "Jahren"),
    ];
    for (limit, unit, one, many) in steps {
        if seconds < limit {
            return format!("vor {}", count((seconds / unit).round(), one, many));
        }
    }
    String::new()
}

/// Synchronised lyrics as (mm:ss, text), in the order they are sung.
pub fn parse_lrc(raw: &str) -> Vec<(String, String)> {
    let mut out: Vec<(f64, String, String)> = Vec::new();
    for line in raw.lines() {
        let mut rest = line.trim();
        let mut stamps = Vec::new();
        while let Some((stamp, tail)) = rest.strip_prefix('[').and_then(|r| r.split_once(']')) {
            let Some((min, sec)) = stamp.split_once(':') else {
                break;
            };
            let (Ok(min), Ok(sec)) = (min.parse::<u32>(), sec.parse::<f64>()) else {
                break;
            };
            stamps.push((
                f64::from(min) * 60.0 + sec,
                format!("{min:02}:{:02}", sec as u32),
            ));
            rest = tail.trim_start();
        }
        for (at, label) in stamps {
            out.push((at, label, rest.trim().to_owned()));
        }
    }
    out.sort_by(|a, b| a.0.total_cmp(&b.0));
    out.into_iter()
        .map(|(_, label, text)| (label, text))
        .collect()
}

/// Play the tracks from `index` on.
pub fn play(tracks: &[Item], index: usize) {
    if !tracks.is_empty() {
        crate::player::play(
            tracks.iter().map(|t| (**t).clone()).collect(),
            index.min(tracks.len() - 1),
        );
    }
}
/// Starts at a title, or goes on with it when it is the current one.
pub fn start(tracks: &[Item], index: usize) {
    let now = crate::player::snapshot();
    let Some(track) = tracks.get(index) else {
        return;
    };
    if s(track, "id").is_empty() || s(&now, "track_id") != s(track, "id") {
        play(tracks, index);
    } else if !b(&now, "playing") {
        crate::player::toggle();
    }
}
pub fn enqueue(tracks: &[Item]) {
    if !tracks.is_empty() {
        crate::player::enqueue(tracks.iter().map(|t| (**t).clone()).collect());
    }
}
pub fn play_shuffled(tracks: &[Item]) {
    crate::player::play_shuffled(tracks.iter().map(|t| (**t).clone()).collect());
}
pub fn nonce() -> String {
    format!(
        "{:.0}-{:.0}",
        js_sys::Date::now(),
        js_sys::Math::random() * 1e9
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_german() {
        assert_eq!(number(1234567.0), "1.234.567");
        assert_eq!(number(999.0), "999");
        assert_eq!(bytes(1_400_000_000.0), "1,4 GB");
        assert_eq!(bytes(123_400_000.0), "123 MB");
        assert_eq!(bytes(0.0), "0 B");
        assert_eq!(duration(221_000.0), "3:41");
        assert_eq!(duration(3_661_000.0), "1:01:01");
        assert_eq!(duration(0.0), "—");
        assert_eq!(albums(1.0), "1 Album");
        assert_eq!(type_label("ep"), "EP");
        assert_eq!(type_label("compilation"), "Compilation");
        assert_eq!(ago_text(300.0), "vor 5 Minuten");
        assert_eq!(ago_text(3600.0), "vor 1 Stunde");
    }

    #[test]
    fn reads_addresses() {
        let p = Params::of("/library?view=tracks&q=a%26b+c&sort=name&order=desc&track=7&page=3");
        let f = Filters::of(&p);
        // A sort of another list counts as none, and its order goes with it.
        assert_eq!(
            (f.q.as_str(), f.sort.as_str(), f.order.as_str()),
            ("a&b c", "relevance", "asc")
        );
        assert_eq!(list_key(&p), "tracks?order=desc&q=a%26b+c&sort=name");
        assert_eq!(list_key(&Params::of("/library")), "releases");
        assert_eq!(
            p.with("q", "").with("page", "").to("/library"),
            "/library?view=tracks&sort=name&order=desc&track=7"
        );
    }

    #[test]
    fn sends_only_the_filters_of_the_view() {
        let all = "/library?genre=Pop&type=ep&year=2020&lyrics=instrumental&favorite=1&artist=a&release=r&view=";
        let of = |view: &str| Filters::of(&Params::of(&format!("{all}{view}")));
        assert_eq!(
            of("artists").query().to(""),
            "?genre=Pop&sort=name&order=asc"
        );
        assert_eq!(
            of("releases").query().to(""),
            "?genre=Pop&sort=recent&order=desc&artist_id=a&year=2020&release_type=ep&in_library=true"
        );
        assert_eq!(of("tracks").query().get("favorite"), "true");
        assert_eq!(
            (
                of("artists").active(),
                of("releases").active(),
                of("tracks").active()
            ),
            (1, 4, 6)
        );
    }

    #[test]
    fn parses_lyrics() {
        let lines = parse_lrc("[ar:X]\n[00:12.50][01:02]Hallo\n[00:01.00] Erste\nohne Zeit");
        let want = [("00:01", "Erste"), ("00:12", "Hallo"), ("01:02", "Hallo")];
        assert_eq!(lines, want.map(|(a, b)| (a.to_owned(), b.to_owned())));
    }
}
