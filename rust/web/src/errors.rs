//! German texts for failed requests, and the full error page. Callers keep working with
//! plain messages; a raw answer, English server text or a path never reaches the page.
use gloo_events::EventListener;
use yew::prelude::*;

/// Same source as the startup fallback in `index.html`.
const ART: &str = include_str!("../error.svg");

/// `status` is 0 when no answer arrived.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Failure {
    pub status: u16,
    pub code: String,
    pub message: String,
    pub request_id: String,
}

impl Failure {
    pub fn new(status: u16, code: &str) -> Self {
        Self {
            status,
            code: code.into(),
            ..Default::default()
        }
    }
    /// From an answer that may be JSON, or a proxy's HTML (then `data` is `Null`).
    pub fn answer(status: u16, data: &serde_json::Value) -> Self {
        let text = |key: &str| data["error"][key].as_str().unwrap_or_default().to_owned();
        Self {
            status,
            code: text("code"),
            message: text("message"),
            request_id: text("request_id"),
        }
    }
    pub fn text(&self) -> String {
        let own = self.message.as_str();
        let own = own
            .strip_prefix(self.code.as_str())
            .and_then(|rest| rest.strip_prefix(": "))
            .unwrap_or(own);
        if presentable(own) {
            own.into()
        } else {
            self.explain().1.into()
        }
    }
    /// Title and explanation with the next step.
    pub fn explain(&self) -> (&'static str, &'static str) {
        match self.code.as_str() {
            "OFFLINE" => (
                "Du bist offline",
                "Dein Gerät hat keine Verbindung. Gespeicherte Musik kannst du weiter hören.",
            ),
            "UNREACHABLE" => (
                "Server nicht erreichbar",
                "Der YTMDL-Server antwortet nicht. Prüfe deine Verbindung oder versuche es gleich noch einmal.",
            ),
            "BAD_ANSWER" => (
                "Unerwartete Antwort",
                "Die Antwort kam nicht von YTMDL. Ein vorgeschalteter Proxy oder ein WLAN-Anmeldefenster kann die Ursache sein.",
            ),
            "CSRF_INVALID" => (
                "Sitzung abgelaufen",
                "Die Anfrage passt nicht mehr zu deiner Sitzung. Lade die Seite neu und versuche es noch einmal.",
            ),
            "INVALID_CREDENTIALS" => (
                "Anmeldung fehlgeschlagen",
                "Benutzername oder Passwort ist falsch.",
            ),
            "SETUP_TOKEN_INVALID" => (
                "Einrichtungstoken ungültig",
                "Das Einrichtungstoken stimmt nicht. Prüfe es auf dem Server und gib es noch einmal ein.",
            ),
            "PROVIDER_UNAVAILABLE" => (
                "Musikquelle nicht erreichbar",
                "Die Musikquelle hat nicht brauchbar geantwortet. Versuche es später noch einmal.",
            ),
            "PROVIDER_RATE_LIMITED" | "SESSION_RATE_LIMITED" => (
                "Musikquelle macht Pause",
                "Die Musikquelle begrenzt gerade die Anfragen. Warte etwas, wiederholte Versuche verkürzen die Pause nicht.",
            ),
            "SESSION_UNAVAILABLE" => (
                "Keine Musikquelle frei",
                "Gerade ist keine Mediensitzung verfügbar. Versuche es später noch einmal.",
            ),
            "SESSION_AUTH_FAILED" | "SESSION_BOT_CHALLENGE" => (
                "Medienquelle verlangt Anmeldung",
                "Die hinterlegten Cookies werden nicht mehr akzeptiert. Die Serververwaltung kann sie unter Medienquellen erneuern.",
            ),
            "SESSION_IN_USE" => (
                "Mediensitzung in Benutzung",
                "Die Mediensitzung wird gerade verwendet. Warte, bis die laufenden Aufträge fertig sind.",
            ),
            "TOOL_UNAVAILABLE" | "TOOL_EXTRACTION_BROKEN" | "EXTRACTION_FAILING" => (
                "Download-Werkzeug gestört",
                "Ein Programm für Downloads fehlt auf dem Server oder funktioniert nicht. Die Serververwaltung sollte es prüfen oder aktualisieren.",
            ),
            "DOWNLOAD_FAILED" | "INVALID_AUDIO" | "TAGGING_FAILED" | "MEDIA_VERIFY_FAILED" => (
                "Download fehlgeschlagen",
                "Die Audiodatei konnte nicht vollständig geladen oder gespeichert werden. Versuche es später noch einmal.",
            ),
            "MEDIA_UNAVAILABLE"
            | "MEDIA_AGE_RESTRICTED"
            | "MEDIA_PREMIUM_REQUIRED"
            | "UNSUPPORTED_MEDIA_FORMAT"
            | "TRANSFER_BUDGET_EXCEEDED" => (
                "Aufnahme nicht verfügbar",
                "Diese Aufnahme kann bei der Musikquelle nicht geladen werden. Versuche eine andere Fassung.",
            ),
            "MATCH_FAILED" => (
                "Kein passender Titel",
                "Es wurde keine Aufnahme gefunden, die sicher zum Titel passt.",
            ),
            "STORAGE_UNAVAILABLE" | "STORAGE_GUARD_MISMATCH" | "STORAGE_READ_ONLY" => (
                "Bibliothek nicht erreichbar",
                "Der Speicher der Musikbibliothek ist nicht verfügbar oder schreibgeschützt. Die Serververwaltung sollte ihn prüfen.",
            ),
            "SHUTTING_DOWN" => (
                "Server startet neu",
                "Der Server wird gerade neu gestartet. Versuche es in einem Moment noch einmal.",
            ),
            "SYNC_CURSOR_EXPIRED" => (
                "Ansicht veraltet",
                "Der Bestand hat sich inzwischen geändert. Lade die Ansicht neu.",
            ),
            "STALE_REPAIR" => (
                "Prüfergebnis veraltet",
                "Der Bestand hat sich seit der Prüfung geändert. Starte die Prüfung neu.",
            ),
            "ALREADY_EXISTS" => (
                "Schon vorhanden",
                "Diesen Eintrag gibt es bereits, oder die Aktion läuft schon.",
            ),
            "JOB_LIMIT_REACHED" => (
                "Warteschlange ist voll",
                "Es warten schon zu viele Aufträge. Warte, bis einige fertig sind.",
            ),
            "LAST_ADMIN" => (
                "Letztes Administratorkonto",
                "Mindestens ein aktives Administratorkonto muss bestehen bleiben.",
            ),
            _ => by_status(self.status),
        }
    }
}

/// Lets `?` hand the text to the callers of `crate::api`.
impl From<Failure> for String {
    fn from(failure: Failure) -> Self {
        failure.text()
    }
}

fn by_status(status: u16) -> (&'static str, &'static str) {
    match status {
        400 => (
            "Ungültige Anfrage",
            "Der Server konnte mit diesen Angaben nichts anfangen. Prüfe deine Eingabe.",
        ),
        401 => (
            "Bitte melde dich an",
            "Deine Anmeldung fehlt oder ist abgelaufen.",
        ),
        403 => (
            "Kein Zugriff",
            "Dein Konto darf das nicht. Wende dich an die Serververwaltung, wenn du die Berechtigung brauchst.",
        ),
        404 => (
            "Nicht gefunden",
            "Diesen Eintrag gibt es nicht oder nicht mehr.",
        ),
        405 => (
            "Aktion nicht möglich",
            "Der Server unterstützt diese Aktion hier nicht. Lade die Seite neu, vielleicht ist sie veraltet.",
        ),
        408 => (
            "Zeit abgelaufen",
            "Die Anfrage kam nicht rechtzeitig beim Server an. Prüfe deine Verbindung und versuche es noch einmal.",
        ),
        409 => (
            "Zwischenzeitlich geändert",
            "Die Aktion passt nicht mehr zum aktuellen Stand. Lade die Ansicht neu und versuche es noch einmal.",
        ),
        410 => (
            "Nicht mehr verfügbar",
            "Dieser Inhalt wurde entfernt oder ist abgelaufen.",
        ),
        413 => (
            "Datei ist zu groß",
            "Die Datei überschreitet das Limit des Servers oder eines vorgeschalteten Proxys. Wähle eine kleinere.",
        ),
        415 => (
            "Dateityp nicht unterstützt",
            "Dieses Format kann der Server hier nicht verarbeiten. Wähle eine andere Datei.",
        ),
        422 => (
            "Nicht verarbeitbar",
            "Die Angaben sind lesbar, lassen sich so aber nicht verarbeiten.",
        ),
        429 => (
            "Zu viele Anfragen",
            "Das ging etwas zu schnell. Warte einen Moment und versuche es dann noch einmal.",
        ),
        500 => (
            "Fehler auf dem Server",
            "Der Server oder seine Datenbank konnte die Anfrage nicht verarbeiten. Versuche es später noch einmal.",
        ),
        502 => (
            "Server antwortet nicht richtig",
            "Zwischen dir und YTMDL ist eine Verbindung unterbrochen. Vielleicht startet der Server gerade neu.",
        ),
        503 => (
            "Gerade nicht verfügbar",
            "YTMDL ist überlastet, wird gewartet oder startet neu. Versuche es in einem Moment noch einmal.",
        ),
        504 => (
            "Antwort dauert zu lange",
            "Der Server oder eine Musikquelle hat nicht rechtzeitig geantwortet. Versuche es noch einmal.",
        ),
        507 => (
            "Speicher ist voll",
            "Auf dem Server ist nicht genug Platz frei. Die Serververwaltung muss Speicher freigeben.",
        ),
        _ => (
            "Das hat nicht geklappt",
            "Es ist ein unerwarteter Fehler aufgetreten. Versuche es später noch einmal.",
        ),
    }
}

/// Validation messages are written in German for the page. Anything else, such as English
/// diagnostics, markup, addresses or paths, is replaced by our own text.
/// shortcut: detects German by umlauts and common words, until the API marks display texts.
fn presentable(text: &str) -> bool {
    const WORDS: [&str; 15] = [
        "bitte",
        "das",
        "der",
        "ein",
        "eine",
        "erforderlich",
        "ist",
        "kein",
        "keine",
        "nicht",
        "nur",
        "oder",
        "und",
        "wurde",
        "zu",
    ];
    text.len() <= 240
        && !text.contains(['/', '\\', '{', '<', '=', '@', '"', '\n'])
        && (text.contains(['ä', 'ö', 'ü', 'ß', 'Ä', 'Ö', 'Ü'])
            || text
                .split(|c: char| !c.is_alphabetic())
                .any(|word| WORDS.contains(&word.to_lowercase().as_str())))
}

/// `/error/503` and the like, for a reverse proxy to point at.
pub fn route(path: &str) -> Option<Failure> {
    let status = path.strip_prefix("/error/")?.parse().ok();
    Some(Failure::new(
        status.filter(|s| (400..600).contains(s)).unwrap_or(404),
        "",
    ))
}
pub fn missing_page() -> Failure {
    Failure::new(404, "PAGE_NOT_FOUND")
}

/// The symbol on the record's label.
fn symbol(failure: &Failure) -> &'static str {
    match (failure.code.as_str(), failure.status) {
        ("OFFLINE" | "UNREACHABLE", _) | (_, 502) => {
            "M3 3 21 21M2 9a15 15 0 0 1 5-3M11 5a15 15 0 0 1 11 4M6 13a9 9 0 0 1 4-2M15 12l3 1M12 19h.01"
        }
        (_, 401 | 403) => "M6 11h12v9H6ZM8 11V8a4 4 0 0 1 8 0v3",
        (_, 404 | 410) => "M9 9a3 3 0 1 1 4 3q-1 .5-1 2M12 19h.01",
        (_, 408 | 429 | 503 | 504) => "M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18M12 7v5l3 2",
        (_, 413 | 507) => "M4 14h16v6H4ZM4 14l3-9h10l3 9M16 17h.01",
        _ => "M12 4v10M12 19h.01",
    }
}

#[derive(Properties, PartialEq)]
pub struct Props {
    pub failure: Failure,
    /// Offers another attempt, which also starts by itself once the device is online again.
    #[prop_or_default]
    pub retry: Option<Callback<()>>,
}

#[component(Fault)]
pub fn fault(props: &Props) -> Html {
    let Props { failure, retry } = props;
    let heading = use_node_ref();
    use_effect_with(failure.clone(), {
        let heading = heading.clone();
        // Moves keyboard and screen reader to what replaced the previous view.
        move |_| {
            if let Some(heading) = heading.cast::<web_sys::HtmlElement>() {
                let _ = heading.focus();
            }
        }
    });
    use_effect_with(retry.clone(), |retry| {
        let listener = retry
            .clone()
            .map(|retry| EventListener::new(&crate::window(), "online", move |_| retry.emit(())));
        move || drop(listener)
    });
    let (title, text) = if failure.code == "PAGE_NOT_FOUND" {
        (
            "Seite nicht gefunden",
            "Unter dieser Adresse spielt keine Musik. Vielleicht ist der Link veraltet oder enthält einen Tippfehler.".to_owned(),
        )
    } else {
        (failure.explain().0, failure.text())
    };
    let safe = |value: &str| {
        (1..=128).contains(&value.len())
            && value
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"_-".contains(&c))
    };
    let (code, id) = (safe(&failure.code), safe(&failure.request_id));
    let back = |_: MouseEvent| {
        if let Ok(history) = crate::window().history() {
            let _ = history.back();
        }
    };
    let can_go_back = crate::window()
        .history()
        .and_then(|history| history.length())
        .is_ok_and(|length| length > 1);
    html! {
        <section class="fault">
            <div class="fault-figure">
                {Html::from_html_unchecked(ART.into())}
                <svg class="fault-symbol" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d={symbol(failure)}/></svg>
            </div>
            if failure.status >= 400 { <p class="fault-kicker">{format!("Fehler {}", failure.status)}</p> }
            <h1 ref={heading} tabindex="-1">{title}</h1>
            <p>{text}</p>
            <div class="fault-actions">
                if let Some(retry) = retry {
                    <button type="button" class="primary" onclick={retry.reform(|_| ())}>{"Erneut versuchen"}</button>
                    <a href="/offline">{"Offline gespeicherte Musik"}</a>
                } else {
                    if failure.status == 401 {
                        <a class="primary" href="/login">{"Anmelden"}</a>
                    } else {
                        <a class="primary" href="/">{"Zur Startseite"}</a>
                    }
                    if can_go_back { <button type="button" onclick={back}>{"Zurück"}</button> }
                }
            </div>
            if code || id {
                <details>
                    <summary>{"Technische Details"}</summary>
                    <dl>
                        if code { <dt>{"Fehlercode"}</dt><dd>{&failure.code}</dd> }
                        if id { <dt>{"Anfrage-ID"}</dt><dd>{&failure.request_id}</dd> }
                    </dl>
                </details>
            }
        </section>
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn text(status: u16, code: &str, message: &str) -> String {
        Failure::answer(status, &json!({"error":{"code":code,"message":message}})).into()
    }

    #[test]
    fn every_status_has_its_own_text() {
        let known = [
            400, 401, 403, 404, 405, 408, 409, 410, 413, 415, 422, 429, 500, 502, 503, 504, 507,
        ];
        let titles: std::collections::HashSet<_> = known.iter().map(|s| by_status(*s).0).collect();
        assert_eq!(titles.len(), known.len());
        assert!(!titles.contains(by_status(418).0));
        // A proxy's HTML has no error object at all.
        let proxy = Failure::answer(502, &serde_json::Value::Null);
        assert_eq!(proxy.text(), by_status(502).1);
    }
    #[test]
    fn keeps_german_validation_and_hides_diagnostics() {
        let kept = "Das Passwort muss mindestens 8 Zeichen lang sein.";
        assert_eq!(text(400, "INVALID_REQUEST", kept), kept);
        // listen/mixes.rs recognises this one by its text.
        assert_eq!(
            text(404, "PLAYLIST_NOT_FOUND", "Mix nicht gefunden."),
            "Mix nicht gefunden."
        );
        assert_eq!(
            text(
                409,
                "STALE_REPAIR",
                "STALE_REPAIR: Datei oder Zuordnung hat sich geändert."
            ),
            "Datei oder Zuordnung hat sich geändert."
        );
        for leak in [
            "An unexpected internal error occurred.",
            "Datei /music/Künstler nicht lesbar",
            "nicht erreichbar: postgres://user:secret@db",
            "token=geheim ist ungültig",
            "{\"fehler\":\"ungültig\"}",
            "",
        ] {
            assert_eq!(
                text(500, "INTERNAL_ERROR", leak),
                by_status(500).1,
                "{leak}"
            );
        }
    }
    #[test]
    fn codes_are_more_specific_than_their_status() {
        assert_ne!(
            text(502, "STORAGE_READ_ONLY", ""),
            text(502, "SESSION_AUTH_FAILED", "")
        );
        assert_eq!(
            text(507, "STORAGE_LOW_SPACE", "No space left"),
            by_status(507).1
        );
    }
    #[test]
    fn error_addresses() {
        assert_eq!(route("/error/503").unwrap().status, 503);
        for odd in ["/error/200", "/error/x", "/error/", "/error/99999"] {
            assert_eq!(route(odd).unwrap().status, 404, "{odd}");
        }
        assert_eq!(route("/errors"), None);
    }
}
