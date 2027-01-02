//! Formatting, labels and input recognition for the download area.

use js_sys::{Date, Intl, Object, Reflect};
use serde_json::Value;
use wasm_bindgen::JsValue;

pub fn s<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or("")
}
pub fn n(v: &Value, key: &str) -> i64 {
    v[key].as_i64().unwrap_or(0)
}
pub fn on(v: &Value, key: &str) -> bool {
    v[key].as_bool().unwrap_or(false)
}
pub fn list(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}
pub fn or<'a>(text: &'a str, fallback: &'a str) -> &'a str {
    if text.is_empty() { fallback } else { text }
}

/// "1.234" with German grouping.
pub fn num(value: i64) -> String {
    let digits = value.unsigned_abs().to_string();
    let mut out = String::from(if value < 0 { "-" } else { "" });
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push('.');
        }
        out.push(c);
    }
    out
}

pub fn plural(count: i64, one: &str, many: &str) -> String {
    format!("{} {}", num(count), if count == 1 { one } else { many })
}

/// "3:41", or a dash when the provider delivered no duration.
pub fn duration(ms: i64) -> String {
    if ms <= 0 {
        return "—".into();
    }
    let total = (ms + 500) / 1000;
    let (h, m, sec) = (total / 3600, total % 3600 / 60, total % 60);
    if h > 0 {
        format!("{h}:{m:02}:{sec:02}")
    } else {
        format!("{m}:{sec:02}")
    }
}

pub fn artists(v: &Value) -> String {
    let names: Vec<_> = list(v)
        .iter()
        .filter_map(|a| a.as_str().map(str::trim).filter(|a| !a.is_empty()))
        .collect();
    if names.is_empty() {
        "Unbekannter Künstler".into()
    } else {
        names.join(" · ")
    }
}

fn date(iso: &str) -> Option<Date> {
    let date = Date::new(&JsValue::from_str(iso));
    (!iso.is_empty() && !date.get_time().is_nan()).then_some(date)
}

/// "vor 5 Minuten", or nothing for a missing timestamp.
pub fn relative(iso: &str) -> String {
    let Some(at) = date(iso) else {
        return String::new();
    };
    let seconds = ((at.get_time() - Date::now()) / 1000.0).round();
    let (divisor, unit) = match seconds.abs() {
        x if x < 60.0 => (1.0, "second"),
        x if x < 3600.0 => (60.0, "minute"),
        x if x < 86_400.0 => (3600.0, "hour"),
        x if x < 2_592_000.0 => (86_400.0, "day"),
        x if x < 31_536_000.0 => (2_592_000.0, "month"),
        _ => (31_536_000.0, "year"),
    };
    let options = Object::new();
    let _ = Reflect::set(&options, &"numeric".into(), &"auto".into());
    Intl::RelativeTimeFormat::new(&js_sys::Array::of1(&"de-DE".into()), &options)
        .format((seconds / divisor).round(), unit)
        .into()
}

/// Local clock time, and "TT.MM." in front of it when it is not today.
fn clock(iso: &str) -> Option<(Option<String>, String)> {
    let at = date(iso)?;
    let now = Date::new_0();
    let today = at.get_date() == now.get_date()
        && at.get_month() == now.get_month()
        && at.get_full_year() == now.get_full_year();
    Some((
        (!today).then(|| format!("{:02}.{:02}.", at.get_date(), at.get_month() + 1)),
        format!("{:02}:{:02}", at.get_hours(), at.get_minutes()),
    ))
}

pub fn continuation(iso: &str) -> String {
    match clock(iso) {
        None => "Automatische Wiederholung geplant".into(),
        Some((None, time)) => format!("Automatische Fortsetzung ab {time}"),
        Some((Some(day), time)) => format!("Automatische Fortsetzung ab {day}, {time}"),
    }
}

fn long_date(at: &Date) -> String {
    const MONTHS: [&str; 12] = [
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
        "{}. {} {}",
        at.get_utc_date(),
        MONTHS[at.get_utc_month() as usize % 12],
        at.get_utc_full_year()
    )
}

/// Headline, source line and whether the date still lies ahead. A checked
/// announcement is context, never a promise that a source exists.
pub fn announcement(v: &Value) -> Option<(String, String, bool)> {
    let (day, source) = (s(v, "date"), s(v, "source").trim());
    let at = date(&format!("{day}T00:00:00Z"))?;
    let checked = date(s(v, "checked_at"))?;
    if source.is_empty() || day.len() != 10 || !String::from(at.to_iso_string()).starts_with(day) {
        return None;
    }
    let upcoming = day > &String::from(Date::new_0().to_iso_string())[..10];
    let source: String = source.chars().take(120).collect();
    Some((
        format!(
            "{}: {}",
            if upcoming {
                "Veröffentlichung angekündigt"
            } else {
                "Angekündigter Termin erreicht"
            },
            long_date(&at)
        ),
        format!("Quelle: {source} · Geprüft am {}.", long_date(&checked)),
        upcoming,
    ))
}

pub fn release_type(kind: &str) -> (&'static str, &'static str) {
    match kind {
        "single" => ("Single", "Singles"),
        "ep" => ("EP", "EPs"),
        "live" => ("Live", "Live"),
        "compilation" => ("Kompilation", "Kompilationen"),
        "remix" => ("Remix", "Remixe"),
        _ => ("Album", "Alben"),
    }
}

pub fn provider_label(provider: &str) -> &str {
    match provider {
        "ytmusic" => "YouTube Music",
        "youtube" => "YouTube",
        "spotify" => "Spotify",
        "deezer" => "Deezer",
        "musicbrainz" => "MusicBrainz",
        other => other,
    }
}

/* ------------------------------------------------------------------- jobs */

pub const PRIORITIES: [(&str, &str); 4] = [
    ("very_high", "Sehr hoch"),
    ("high", "Hoch"),
    ("normal", "Normal"),
    ("low", "Niedrig"),
];

/// True when the wait is caused by the provider session, not by the track.
pub fn waits_for_provider(v: &Value) -> bool {
    s(v, "status") == "retry_wait" && s(v, "error_code") == "SESSION_UNAVAILABLE"
}

pub fn job_status(job: &Value) -> &str {
    if waits_for_provider(job) {
        return "Wartet auf Provider";
    }
    match s(job, "status") {
        "queued" => "Wartet",
        "resolving_artist" => "Künstler wird aufgelöst",
        "resolving_releases" => "Alben werden aufgelöst",
        "resolving_tracks" => "Titel werden aufgelöst",
        "deduplicating" => "Duplikate werden entfernt",
        "matching" => "Quellen werden gesucht",
        "downloading" => "Wird heruntergeladen",
        "tagging" => "Tags werden geschrieben",
        "finalizing" => "Wird finalisiert",
        "retry_wait" => "Wartet auf Wiederholung",
        "waiting_for_storage" => "Wartet auf Speicher",
        "waiting_for_space" => "Wartet auf Speicherplatz",
        "completed" => "Abgeschlossen",
        "failed" => "Fehlgeschlagen",
        "cancelled" => "Abgebrochen",
        other => other,
    }
}

pub fn item_status(status: &str) -> &str {
    match status {
        "pending" => "Ausstehend",
        "matching" => "Quellensuche",
        "downloading" => "Download",
        "tagging" => "Tagging",
        "finalizing" => "Finalisierung",
        "retry_wait" => "Wiederholung geplant",
        "waiting_for_storage" => "Wartet auf Speicher",
        "waiting_for_space" => "Wartet auf Speicherplatz",
        "completed" => "Abgeschlossen",
        "failed" => "Fehlgeschlagen",
        "skipped" => "Übersprungen",
        "cancelled" => "Abgebrochen",
        other => other,
    }
}

pub fn is_waiting(status: &str) -> bool {
    matches!(
        status,
        "retry_wait" | "waiting_for_storage" | "waiting_for_space"
    )
}

pub fn is_done(job: &Value) -> bool {
    matches!(s(job, "status"), "completed" | "failed" | "cancelled")
}

/// Whether a job belongs in a tab. Completed with failures stays "done".
pub fn in_view(job: &Value, view: &str) -> bool {
    match view {
        "paused" => on(job, "paused") && !is_done(job),
        "queued" | "failed" => s(job, "status") == view,
        "done" => is_done(job) && s(job, "status") != "failed",
        "active" => !is_done(job) && s(job, "status") != "queued",
        _ => true,
    }
}

pub fn processed(job: &Value) -> i64 {
    n(job, "completed") + n(job, "failed") + n(job, "skipped")
}

/// Progress in percent, or nothing while the total is still unknown.
pub fn percent(job: &Value) -> Option<i64> {
    let total = n(job, "total");
    (total > 0).then(|| ((processed(job) * 200 + total) / (total * 2)).min(100))
}

/// Applies one event to a job. Events carry only what changed, so everything
/// they do not mention keeps its value.
pub fn patch_job(job: &mut Value, event: &Value) -> bool {
    let before = job.clone();
    for key in ["status", "label", "priority"] {
        if !s(event, key).is_empty() {
            job[key] = event[key].clone();
        }
    }
    if event["paused"].is_boolean() {
        job["paused"] = event["paused"].clone();
    }
    let kind = s(event, "type");
    if event["summary"].is_object() {
        for key in ["total", "completed", "failed", "skipped"] {
            job[key] = event["summary"][key].clone();
        }
    } else if kind == "job.progress" && event["total"].is_number() {
        job["total"] = event["total"].clone();
    }
    if matches!(kind, "job.failed" | "job.status") {
        for key in ["error_code", "error_message"] {
            if let Some(value) = event.get(key) {
                job[key] = value.clone();
            }
        }
    }
    *job != before
}

/* --------------------------------------------------------- provider pauses */

fn pause_name(pause: &Value) -> &str {
    match s(pause, "provider") {
        "soundcloud" => "SoundCloud",
        other => provider_label(other),
    }
}

fn no_audio(pause: &Value) -> bool {
    matches!(
        s(pause, "reason_code"),
        "EXTRACTION_FAILING" | "TOOL_EXTRACTION_BROKEN"
    )
}

fn resumes(pause: &Value) -> Option<String> {
    if s(pause, "phase") != "paused" {
        return None;
    }
    clock(s(pause, "resumes_at")).map(|(day, time)| match day {
        Some(day) => format!("{day} {time}"),
        None => time,
    })
}

/// The pause notice with the resume time in local time. Reasons this client
/// does not know keep the server's own sentence.
pub fn pause_message(pause: &Value) -> String {
    let name = pause_name(pause);
    let reason = match s(pause, "reason_code") {
        "SESSION_BOT_CHALLENGE" => format!("{name} verlangt eine Bot-Prüfung."),
        "SESSION_AUTH_FAILED" => format!("{name} verlangt eine Anmeldung."),
        "SESSION_RATE_LIMITED" | "PROVIDER_RATE_LIMITED" => {
            format!("{name} begrenzt gerade die Anfragen.")
        }
        "SESSION_UNAVAILABLE" => format!("{name} nimmt gerade keine Anfragen an."),
        _ if no_audio(pause) => {
            format!("{name} liefert keine Tonspuren (yt-dlp kann die Player-Prüfung nicht lösen).")
        }
        _ => return s(pause, "message").into(),
    };
    let (goal, hint) = if no_audio(pause) {
        (
            "wieder Tonspuren verfügbar sind",
            " Hilft meist ein Update des Servers.",
        )
    } else {
        ("die Sperre aufgehoben ist", "")
    };
    if s(pause, "phase") == "probing" {
        format!("{reason} YTMDL prüft gerade an einem einzelnen Titel, ob {goal}.")
    } else if let Some(until) = resumes(pause) {
        format!("{reason} Downloads pausieren bis {until}, dann wird erneut geprüft.{hint}")
    } else {
        format!("{reason} YTMDL prüft am nächsten Titel, ob {goal}.{hint}")
    }
}

pub fn pause_eta(pause: &Value) -> String {
    let name = pause_name(pause);
    match (resumes(pause), no_audio(pause)) {
        (Some(until), true) => format!("Keine Tonspuren, pausiert bis {until}"),
        (Some(until), false) => format!("{name} pausiert bis {until}"),
        (None, true) => "Tonspuren werden erneut geprüft".into(),
        (None, false) => format!("{name} wird erneut geprüft"),
    }
}

/* ------------------------------------------------------------------ input */

/// True when the input goes to the resolver instead of the search. When in
/// doubt it is a query: that merely finds nothing.
pub fn looks_like_address(input: &str) -> bool {
    const HOSTS: [&str; 5] = [
        "youtube.com",
        "youtu.be",
        "open.spotify.com",
        "play.spotify.com",
        "deezer.com",
    ];
    let text = input.trim();
    let id = |id: &str, ok: fn(&char) -> bool| !id.is_empty() && id.chars().all(|c| ok(&c));
    if let Some((provider, rest)) = text.split_once(':')
        && let Some((kind, key)) = rest.split_once(':')
        && matches!(kind, "artist" | "album" | "track")
        && (provider == "spotify" && key.len() == 22 && id(key, char::is_ascii_alphanumeric)
            || provider == "deezer" && key.len() <= 32 && id(key, char::is_ascii_digit))
    {
        return true;
    }
    if let Some(key) = ["UC", "MPLA", "MPRE", "OLAK"]
        .iter()
        .find_map(|p| text.strip_prefix(p))
        && (2..=124).contains(&key.len())
        && id(key, |c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
    {
        return true;
    }
    let address = if text.contains("://") {
        text.into()
    } else {
        format!("https://{text}")
    };
    let Ok(url) = url::Url::parse(&address) else {
        return false;
    };
    matches!(url.scheme(), "http" | "https")
        && url.host_str().is_some_and(|host| {
            HOSTS.iter().any(|known| {
                host.strip_suffix(known)
                    .is_some_and(|sub| sub.is_empty() || sub.ends_with('.'))
            })
        })
}

/// Synced lyrics as (seconds, "mm:ss", text), sorted; empty when none are timed.
pub fn parse_lrc(raw: &str) -> Vec<(f64, String, String)> {
    let mut lines = Vec::new();
    for line in raw.lines() {
        let mut rest = line.trim();
        let mut stamps = Vec::new();
        while let Some((tag, after)) = rest.strip_prefix('[').and_then(|r| r.split_once(']')) {
            let Some((minutes, seconds)) = tag.split_once(':') else {
                break;
            };
            let (Ok(m), Ok(sec)) = (minutes.parse::<u32>(), seconds.parse::<f64>()) else {
                break;
            };
            stamps.push((
                f64::from(m) * 60.0 + sec,
                format!("{m:02}:{:02}", sec as u32),
            ));
            rest = after.trim_start();
        }
        lines.extend(
            stamps
                .into_iter()
                .map(|(at, label)| (at, label, rest.to_owned())),
        );
    }
    lines.sort_by(|a, b| a.0.total_cmp(&b.0));
    lines
}

/// The page buttons to show; None is a gap.
pub fn page_numbers(page: i64, pages: i64) -> Vec<Option<i64>> {
    if pages <= 7 {
        return (1..=pages).map(Some).collect();
    }
    let mut out = vec![Some(1)];
    if page > 3 {
        out.push(None);
    }
    out.extend(((page - 1).max(2)..=(page + 1).min(pages - 1)).map(Some));
    if page < pages - 2 {
        out.push(None);
    }
    out.push(Some(pages));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn formats() {
        assert_eq!(num(0), "0");
        assert_eq!(num(1234567), "1.234.567");
        assert_eq!(num(-1234), "-1.234");
        assert_eq!(plural(1, "Titel", "Titel"), "1 Titel");
        assert_eq!(duration(221_000), "3:41");
        assert_eq!(duration(3_661_000), "1:01:01");
        assert_eq!(duration(0), "—");
        assert_eq!(artists(&json!([" A ", "", "B"])), "A · B");
        assert_eq!(artists(&Value::Null), "Unbekannter Künstler");
    }

    #[test]
    fn recognises_addresses() {
        for yes in [
            "https://music.youtube.com/channel/UCabc",
            "youtube.com/@artist",
            "youtu.be/abc",
            "https://www.deezer.com/artist/1",
            "open.spotify.com/album/1",
            "spotify:artist:0123456789abcdefghijAB",
            "deezer:album:42",
            "UCabcdef_-1",
        ] {
            assert!(looks_like_address(yes), "{yes}");
        }
        for no in [
            "",
            "Daft Punk",
            "UC",
            "deezer:artist:x",
            "spotify:artist:short",
            "example.com",
            "notyoutube.com",
            "youtube.com.evil.test",
            "ftp://youtube.com/a",
            "a.b song",
        ] {
            assert!(!looks_like_address(no), "{no}");
        }
    }

    #[test]
    fn progress_and_views() {
        let job = json!({"status":"completed","total":3,"completed":1,"failed":1,"skipped":0});
        assert_eq!(percent(&job), Some(67));
        assert_eq!(percent(&json!({"total":0})), None);
        assert!(in_view(&job, "done") && !in_view(&job, "failed"));
        let paused = json!({"status":"queued","paused":true});
        assert!(in_view(&paused, "paused") && in_view(&paused, "queued"));
        assert!(!in_view(
            &json!({"status":"cancelled","paused":true}),
            "paused"
        ));
        assert!(in_view(&json!({"status":"retry_wait"}), "active"));
    }

    #[test]
    fn patches_only_what_the_event_carries() {
        let mut job = json!({"id":"1","status":"queued","label":"A","total":0,"error_code":"X"});
        assert!(!patch_job(
            &mut job,
            &json!({"type":"job.item","job_id":"1"})
        ));
        assert!(patch_job(
            &mut job,
            &json!({"type":"job.status","status":"matching","error_code":null,
            "summary":{"total":4,"completed":1,"failed":0,"skipped":0}})
        ));
        assert_eq!(
            (s(&job, "status"), s(&job, "label"), n(&job, "total")),
            ("matching", "A", 4)
        );
        assert_eq!(s(&job, "error_code"), "");
    }

    #[test]
    fn parses_synced_lyrics() {
        let lines = parse_lrc("[ar:Test]\n[00:12.50][00:02.00] Zwei\n[01:05]Drei\nohne Zeit");
        let got: Vec<_> = lines.iter().map(|l| (l.1.as_str(), l.2.as_str())).collect();
        assert_eq!(
            got,
            [("00:02", "Zwei"), ("00:12", "Zwei"), ("01:05", "Drei")]
        );
        assert!(parse_lrc("nur Text").is_empty());
    }

    #[test]
    fn pages() {
        assert_eq!(page_numbers(1, 3), [Some(1), Some(2), Some(3)]);
        assert_eq!(
            page_numbers(5, 10),
            [Some(1), None, Some(4), Some(5), Some(6), None, Some(10)]
        );
        assert_eq!(page_numbers(10, 10), [Some(1), None, Some(9), Some(10)]);
    }

    #[test]
    fn pause_without_a_known_resume_time() {
        let pause =
            json!({"provider":"youtube","reason_code":"SESSION_BOT_CHALLENGE","phase":"probing"});
        assert_eq!(pause_eta(&pause), "YouTube wird erneut geprüft");
        assert!(pause_message(&pause).ends_with("ob die Sperre aufgehoben ist."));
        assert_eq!(
            pause_message(&json!({"reason_code":"NEW","message":"Vom Server"})),
            "Vom Server"
        );
    }
}
