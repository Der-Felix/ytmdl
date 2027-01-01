//! Subscription data, filters, sorting and German formatting.
use js_sys::{Array, Date, Function, Intl, JsString, Object, Reflect};
use serde::{Deserialize, Serialize};
use std::{collections::HashSet, rc::Rc};
use wasm_bindgen::{JsCast, JsValue};

#[derive(Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct Filter {
    pub albums: bool,
    pub singles: bool,
    pub eps: bool,
    pub live: bool,
    pub compilations: bool,
    pub remixes: bool,
}

#[derive(Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(default)]
pub struct Sub {
    pub id: String,
    pub provider: String,
    pub artist_source_id: String,
    pub artist_name: String,
    pub artist_image_url: Option<String>,
    pub enabled: bool,
    pub auto_download: bool,
    pub release_filter: Option<Filter>,
    pub include_appearances: Option<bool>,
    pub effective_include_appearances: Option<bool>,
    pub download_priority: Option<String>,
    pub last_sync_at: Option<String>,
    pub next_sync_at: String,
    pub last_sync_status: String,
    pub last_error: Option<String>,
    pub created_at: String,
    pub syncing: bool,
    /// Position of the name in German order; equal names share it.
    #[serde(skip)]
    pub rank: usize,
}

impl Sub {
    pub fn filter_text(&self) -> String {
        let own = if self
            .effective_include_appearances
            .unwrap_or(self.include_appearances != Some(false))
        {
            ""
        } else {
            ", nur eigene Alben"
        };
        let Some(f) = self.release_filter else {
            return format!("Standard{own}");
        };
        let active: Vec<_> = [
            (f.albums, "Alben"),
            (f.singles, "Singles"),
            (f.eps, "EPs"),
            (f.live, "Live"),
            (f.compilations, "Comp."),
            (f.remixes, "Remix"),
        ]
        .into_iter()
        .filter_map(|(on, label)| on.then_some(label))
        .collect();
        if active.is_empty() {
            format!("Keine{own}")
        } else {
            active.join(", ") + own
        }
    }
}

/// Collates every name once, so that sorting only compares integers.
pub fn rank(subs: &mut [Rc<Sub>]) {
    let compare = Intl::Collator::new(&Array::of1(&"de-DE".into()), &Object::new()).compare();
    let names: Vec<JsValue> = subs
        .iter()
        .map(|s| JsValue::from_str(&s.artist_name))
        .collect();
    let order = |a: usize, b: usize| {
        compare
            .call2(&JsValue::UNDEFINED, &names[a], &names[b])
            .ok()
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0)
            .total_cmp(&0.0)
    };
    let mut sorted: Vec<usize> = (0..subs.len()).collect();
    sorted.sort_by(|a, b| order(*a, *b));
    let mut rank = 0;
    for (i, &at) in sorted.iter().enumerate() {
        if i > 0 && order(sorted[i - 1], at).is_ne() {
            rank = i;
        }
        Rc::make_mut(&mut subs[at]).rank = rank;
    }
}

#[derive(Clone, PartialEq)]
pub struct Query {
    pub search: String,
    pub status: String,
    pub enabled: String,
    pub auto: String,
    pub provider: String,
    pub sort: String,
}
impl Default for Query {
    fn default() -> Self {
        let all = || "all".to_owned();
        Self {
            search: String::new(),
            status: all(),
            enabled: all(),
            auto: all(),
            provider: all(),
            sort: "name_asc".into(),
        }
    }
}

fn millis(iso: &str) -> i64 {
    Date::parse(iso) as i64
}

pub fn view(subs: &[Rc<Sub>], q: &Query) -> Vec<Rc<Sub>> {
    let needle = q.search.trim().to_lowercase();
    let mut list: Vec<_> = subs
        .iter()
        .filter(|s| {
            (needle.is_empty()
                || s.artist_name.to_lowercase().contains(&needle)
                || s.provider.to_lowercase().contains(&needle))
                && (q.status == "all" || s.last_sync_status == q.status)
                && (q.enabled == "all" || s.enabled == (q.enabled == "enabled"))
                && (q.auto == "all" || s.auto_download == (q.auto == "on"))
                && (q.provider == "all" || s.provider == q.provider)
        })
        .cloned()
        .collect();
    let last = |s: &Rc<Sub>| s.last_sync_at.as_deref().map_or(0, millis);
    match q.sort.as_str() {
        "name_desc" => list.sort_by_key(|s| std::cmp::Reverse(s.rank)),
        "last_sync_desc" => list.sort_by_cached_key(|s| -last(s)),
        "last_sync_asc" => list.sort_by_cached_key(last),
        "next_sync_asc" => list.sort_by_cached_key(|s| millis(&s.next_sync_at)),
        "created_desc" => list.sort_by_cached_key(|s| -millis(&s.created_at)),
        "status" => list.sort_by(|a, b| a.last_sync_status.cmp(&b.last_sync_status)),
        _ => list.sort_by_key(|s| s.rank),
    }
    list
}

// shortcut: every row is exactly this high (see .sub-row in the CSS); measure rows if they ever grow.
pub const ROW: f64 = 60.0;
const OVERSCAN: f64 = 10.0;

/// The rows to render for a list starting at `top` in a viewport of `height`.
pub fn window(top: f64, height: f64) -> (usize, usize) {
    (
        ((-top / ROW).floor() - OVERSCAN) as usize,
        (((height - top) / ROW).ceil() + OVERSCAN) as usize,
    )
}

/// Fits the window to a list that may have shrunk since it was measured.
pub fn clamp((first, last): (usize, usize), len: usize) -> (usize, usize) {
    let end = last.min(len);
    (first.min(end.saturating_sub(last - first)), end)
}

pub fn number(n: usize) -> String {
    js_sys::Number::from(n as f64)
        .to_locale_string("de-DE")
        .into()
}
pub fn artists(n: usize) -> String {
    format!("{} Künstler", number(n))
}

thread_local! {
    static DATE: Function = {
        let options = Object::new();
        let _ = Reflect::set(&options, &"dateStyle".into(), &"long".into());
        let _ = Reflect::set(&options, &"timeStyle".into(), &"short".into());
        Intl::DateTimeFormat::new(&Array::of1(&"de-DE".into()), &options).format()
    };
    static RELATIVE: Intl::RelativeTimeFormat = {
        let options = Object::new();
        let _ = Reflect::set(&options, &"numeric".into(), &"auto".into());
        Intl::RelativeTimeFormat::new(&Array::of1(&"de-DE".into()), &options)
    };
}

pub fn date_time(iso: &str) -> String {
    let ms = Date::parse(iso);
    if ms.is_nan() {
        return String::new();
    }
    DATE.with(|f| f.call1(&JsValue::UNDEFINED, &ms.into()))
        .ok()
        .and_then(|v| v.as_string())
        .unwrap_or_default()
}

pub fn relative(iso: &str) -> String {
    let ms = Date::parse(iso);
    if ms.is_nan() {
        return String::new();
    }
    let round = |n: f64| (n + 0.5).floor();
    let seconds = round((ms - Date::now()) / 1000.0);
    let (divisor, unit) = match seconds.abs() {
        s if s < 60.0 => (1.0, "second"),
        s if s < 3600.0 => (60.0, "minute"),
        s if s < 86400.0 => (3600.0, "hour"),
        s if s < 2592000.0 => (86400.0, "day"),
        s if s < 31536000.0 => (2592000.0, "month"),
        _ => (31536000.0, "year"),
    };
    RELATIVE
        .with(|f| f.format(round(seconds / divisor), unit))
        .into()
}

pub fn now_iso() -> String {
    Date::new_0().to_iso_string().into()
}

/// Offers `data` as a file download.
pub fn download(data: &serde_json::Value, name: &str) -> Result<(), String> {
    let run = || -> Result<(), JsValue> {
        let text = serde_json::to_string_pretty(data).map_err(|e| e.to_string())?;
        let options = web_sys::BlobPropertyBag::new();
        options.set_type("application/json");
        let blob = web_sys::Blob::new_with_str_sequence_and_options(
            &Array::of1(&JsString::from(text)),
            &options,
        )?;
        let url = web_sys::Url::create_object_url_with_blob(&blob)?;
        let document = web_sys::window()
            .and_then(|w| w.document())
            .ok_or("document")?;
        let link: web_sys::HtmlAnchorElement = document.create_element("a")?.unchecked_into();
        link.set_href(&url);
        link.set_download(name);
        link.click();
        web_sys::Url::revoke_object_url(&url)
    };
    run().map_err(|_| "Die Datei konnte nicht gespeichert werden.".into())
}

/* ------------------------------------------------------------ AI answers */

pub const SUGGESTIONS: usize = 30;
pub const MAX_PASTED: usize = 200;

/// `names` come sorted by rank.
pub fn prompt<'a>(names: impl Iterator<Item = &'a str>, wish: &str) -> String {
    let mut seen = HashSet::new();
    let names: Vec<_> = names
        .map(str::trim)
        .filter(|n| !n.is_empty() && seen.insert(*n))
        .collect();
    let wish = match wish.trim() {
        "" => String::new(),
        wish => format!("Mein Wunsch dazu: {wish}\n"),
    };
    format!(
        "Ich sammle Musik und habe diese {} Künstler abonniert.
Schlag mir {SUGGESTIONS} weitere Künstler vor, die zu diesem Geschmack passen.
{wish}
So soll deine Antwort aussehen:
- Nur Künstlernamen, ein Name pro Zeile.
- Keine Künstler, die schon in meiner Liste stehen.
- Keine Nummern, Überschriften, Erklärungen oder Genres.
- Schreib die Namen so, wie sie bei Deezer oder Spotify stehen.

Meine Künstler:
{}",
        names.len(),
        names.join("\n")
    )
}

fn strip_bullet(line: &str) -> &str {
    let rest = line.trim_start_matches(['-', '*', '•', '·', '–', '—', '>']);
    if rest.len() < line.len() {
        return rest.trim_start();
    }
    let open = line.strip_prefix('(');
    let body = open.unwrap_or(line);
    let digits = body.bytes().take_while(u8::is_ascii_digit).count();
    if !(1..=3).contains(&digits) {
        return line;
    }
    let rest = &body[digits..];
    let end = if open.is_some() {
        rest.strip_prefix(')')
    } else {
        rest.trim_start().strip_prefix(['.', ')', ':'])
    };
    end.map_or(line, str::trim_start)
}

/// Cuts "Name – passt wegen …" and "Name: Indie-Pop" after the name.
fn strip_explanation(name: &str) -> &str {
    let cut = name.char_indices().find(|&(i, c)| {
        let spaced = |s: &str| s.starts_with(char::is_whitespace);
        let after = &name[i + c.len_utf8()..];
        match c {
            ':' => spaced(after),
            '–' | '—' | '-' => spaced(after) && name[..i].ends_with(char::is_whitespace),
            _ => false,
        }
    });
    cut.map_or(name, |(i, _)| name[..i].trim_end())
}

/// Removes a trailing note in brackets: "Name (Deutschrap)".
fn strip_note(name: &str) -> &str {
    let name = name.trim_end();
    let Some(inner) = name.strip_suffix([')', ']']) else {
        return name;
    };
    let start = inner.rfind([')', ']']).map_or(0, |i| i + 1);
    inner[start..]
        .find(['(', '['])
        .map_or(name, |i| inner[..start + i].trim_end())
}

/// The artist names in an assistant's answer, without numbering, bullets,
/// emphasis, headings, explanations and surrounding sentences.
pub fn parse_names(text: &str) -> Vec<String> {
    let mut blocks: Vec<Vec<&str>> = vec![vec![]];
    for line in text.lines().map(str::trim) {
        if line.is_empty() {
            blocks.push(vec![]);
        } else if let Some(block) = blocks.last_mut() {
            block.push(line);
        }
    }
    // A single line next to a real list is an opening or closing sentence.
    if blocks.iter().any(|b| b.len() >= 3) {
        blocks.retain(|b| b.len() > 1);
    }
    let mut lines = blocks.concat();
    // Longer answers keep commas, which belong to names like "Earth, Wind & Fire".
    if lines.len() < 3 {
        lines = lines.iter().flat_map(|l| l.split([',', ';'])).collect();
    }
    let mut seen = HashSet::new();
    lines
        .into_iter()
        .filter(|raw| !raw.starts_with('#') && !raw.ends_with(':'))
        .filter_map(|raw| {
            let plain = strip_bullet(raw.trim()).replace("**", "").replace("__", "");
            let plain = plain.replace('`', "");
            let name = strip_note(strip_explanation(&plain))
                .trim_matches(|c| "\"'„“”‚‘’«»".contains(c))
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            (!name.is_empty()
                && name.chars().count() <= 80
                && name.split(' ').count() <= 6
                && seen.insert(name.to_lowercase()))
            .then_some(name)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_cover_the_viewport_and_fit_short_lists() {
        assert_eq!(window(0.0, 900.0), (0, 25));
        assert_eq!(window(-6000.0, 900.0), (90, 125));
        assert_eq!(window(5000.0, 900.0), (0, 0));
        assert_eq!(clamp((90, 125), 1000), (90, 125));
        assert_eq!(clamp((990, 1025), 1000), (965, 1000));
        assert_eq!(clamp((990, 1025), 3), (0, 3));
        assert_eq!(clamp((0, 25), 0), (0, 0));
    }

    #[test]
    fn view_filters_and_sorts() {
        let sub = |name: &str, rank, enabled, status: &str| {
            Rc::new(Sub {
                artist_name: name.into(),
                provider: "deezer".into(),
                rank,
                enabled,
                last_sync_status: status.into(),
                ..Default::default()
            })
        };
        let subs = [
            sub("Zeta", 2, true, "failed"),
            sub("Ärzte", 0, false, "success"),
            sub("beta", 1, true, "success"),
        ];
        let names = |q: Query| -> Vec<String> {
            view(&subs, &q)
                .iter()
                .map(|s| s.artist_name.clone())
                .collect()
        };
        let q = Query::default;
        assert_eq!(names(q()), ["Ärzte", "beta", "Zeta"]);
        assert_eq!(
            names(Query {
                sort: "name_desc".into(),
                ..q()
            }),
            ["Zeta", "beta", "Ärzte"]
        );
        assert_eq!(
            names(Query {
                search: " ÄRZ ".into(),
                ..q()
            }),
            ["Ärzte"]
        );
        assert_eq!(
            names(Query {
                enabled: "enabled".into(),
                status: "success".into(),
                ..q()
            }),
            ["beta"]
        );
    }

    #[test]
    fn prompt_lists_artists_once_with_the_wish() {
        let text = prompt(["ABBA", " Ärzte ", "ABBA"].into_iter(), "  mehr Rap  ");
        assert!(text.contains("diese 2 Künstler"));
        assert!(text.contains("passen.\nMein Wunsch dazu: mehr Rap\n\nSo soll"));
        assert!(text.ends_with("Meine Künstler:\nABBA\nÄrzte"));
        assert!(prompt(["ABBA"].into_iter(), " ").contains("passen.\n\nSo soll"));
    }

    // The cases of frontend/src/lib/ai-fill.test.ts.
    #[test]
    fn names_are_read_from_answers() {
        for (answer, names) in [
            (
                "Kraftklub\nAnnenMayKantereit\n\nBilderbuch\n",
                &["Kraftklub", "AnnenMayKantereit", "Bilderbuch"][..],
            ),
            (
                "Gern! Hier kommen Vorschläge\n\n1. Casper\n2. Kummer\n3. Ok Kid\n\nViel Spaß beim Reinhören!",
                &["Casper", "Kummer", "Ok Kid"],
            ),
            (
                "Deutschrap:\nCasper\nKummer\n\nIndie:\nKraftklub\nBilderbuch",
                &["Casper", "Kummer", "Kraftklub", "Bilderbuch"],
            ),
            (
                "Run-D.M.C.\nEarth, Wind & Fire\nAC/DC",
                &["Run-D.M.C.", "Earth, Wind & Fire", "AC/DC"],
            ),
            (
                "Casper, Marteria; Kummer",
                &["Casper", "Marteria", "Kummer"],
            ),
            (
                "Casper\ncasper\nIch hoffe, diese Vorschläge gefallen dir und passen zu deiner Sammlung.\nKummer",
                &["Casper", "Kummer"],
            ),
            (
                "Hier sind ein paar Vorschläge:\n## Deutschrap\n1. **Casper** – rauer Indie-Rap\n2) \"Marteria\"\n(3) Kummer (Solo)\n- Haftbefehl: Straßenrap\n• `Ok  Kid`",
                &["Casper", "Marteria", "Kummer", "Haftbefehl", "Ok Kid"],
            ),
        ] {
            assert_eq!(parse_names(answer), names, "{answer}");
        }
    }
}
