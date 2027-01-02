//! German explanations for stable error codes; server text is never shown as the cause.

pub struct Problem {
    pub title: &'static str,
    pub explanation: &'static str,
    pub next_step: &'static str,
    pub retryable: bool,
}

const fn problem(
    title: &'static str,
    explanation: &'static str,
    next_step: &'static str,
) -> Problem {
    Problem {
        title,
        explanation,
        next_step,
        retryable: false,
    }
}
const fn retry(title: &'static str, explanation: &'static str, next_step: &'static str) -> Problem {
    Problem {
        title,
        explanation,
        next_step,
        retryable: true,
    }
}

pub fn waiting(code: &str) -> bool {
    matches!(
        code,
        "PROVIDER_RATE_LIMITED"
            | "RATE_LIMITED"
            | "SESSION_UNAVAILABLE"
            | "SESSION_RATE_LIMITED"
            | "SESSION_BOT_CHALLENGE"
            | "SESSION_IN_USE"
    )
}

/// `status` is `None` for a code that did not come from a response, and 0 for a lost connection.
pub fn explain(code: &str, status: Option<u16>) -> Problem {
    if status == Some(0) {
        return retry(
            "Verbindung zum Server unterbrochen",
            "Die Anwendung erreicht den YTMDL-Server gerade nicht.",
            "Prüfe deine Verbindung und lade die Ansicht erneut.",
        );
    }
    if let Some(found) = by_code(code) {
        return found;
    }
    match status {
        Some(401) => return by_code("UNAUTHENTICATED").unwrap(),
        Some(403) => return by_code("FORBIDDEN").unwrap(),
        Some(404) => return by_code("FILE_NOT_FOUND").unwrap(),
        Some(413) => {
            return problem(
                "Datei ist zu groß",
                "Die Anfrage überschreitet das Upload-Limit des Servers oder eines vorgeschalteten Proxys.",
                "Cookie-Dateien dürfen bis zu 25 MiB groß sein. Bei kleineren Dateien sollte die Serververwaltung die Proxy-Limits prüfen.",
            );
        }
        Some(429) => return by_code("RATE_LIMITED").unwrap(),
        _ => {}
    }
    if code == "INTERNAL_ERROR" {
        return retry(
            "Unerwarteter Fehler",
            "Bei der Verarbeitung ist ein unerwarteter Fehler aufgetreten. Die genaue Ursache ist noch nicht bekannt.",
            "Aktualisiere die Ansicht. Bleibt das Problem bestehen, gib Fehlercode und Anfrage-ID an die Serververwaltung weiter.",
        );
    }
    Problem {
        title: "Aktion konnte nicht abgeschlossen werden",
        explanation: "Die genaue Ursache ist noch nicht bekannt.",
        next_step: "Aktualisiere die Ansicht. Bleibt das Problem bestehen, gib Fehlercode und Anfrage-ID an die Serververwaltung weiter.",
        retryable: status.is_none_or(|status| status >= 500),
    }
}

fn by_code(code: &str) -> Option<Problem> {
    Some(match code {
        "PROVIDER_UNAVAILABLE" => retry(
            "Musikquelle nicht erreichbar",
            "Die angefragte Musikquelle hat keine nutzbare Antwort geliefert. Ob die Ursache beim Anbieter, der Verbindung oder dem Proxy liegt, ist noch nicht bekannt.",
            "Versuche es später erneut. Bleibt das Problem bestehen, sollte die Serververwaltung die Verbindung und den Proxy prüfen.",
        ),
        "PROVIDER_RATE_LIMITED" | "SESSION_RATE_LIMITED" => problem(
            "Der Anbieter begrenzt die Anfragen",
            "Die Musikquelle hat eine vorübergehende Begrenzung gemeldet.",
            "Warte die angezeigte Pause ab. Wiederholte Anfragen verkürzen die Wartezeit nicht.",
        ),
        "RATE_LIMITED" => problem(
            "Zu viele Anfragen",
            "Der Server begrenzt momentan die Anfragen.",
            "Warte kurz, bevor du erneut anfragst.",
        ),
        "SESSION_UNAVAILABLE" => problem(
            "Wartet auf eine verfügbare Musikquelle",
            "Derzeit ist keine nutzbare Mediensitzung verfügbar.",
            "Warte auf die Freigabe der Musikquelle. Die Serververwaltung kann den Zustand unter „Medienquellen“ prüfen.",
        ),
        "SESSION_BOT_CHALLENGE" => problem(
            "Die Musikquelle verlangt eine Browser-Prüfung",
            "Der Anbieter hat diese Mediensitzung vorübergehend gesperrt.",
            "Die Serververwaltung sollte die Sitzung im Browser prüfen. Neue Cookies heben eine laufende Schutzpause nicht auf.",
        ),
        "SESSION_AUTH_FAILED" => problem(
            "Anmeldung bei der Musikquelle ungültig",
            "Die gespeicherten Cookies werden vom Anbieter nicht mehr akzeptiert.",
            "Die Serververwaltung kann unter „Medienquellen“ neue Cookies aus einer gültigen Browser-Sitzung hochladen.",
        ),
        "SESSION_NOT_CONFIGURED" => problem(
            "Mediensitzung fehlt",
            "Für diese Musikquelle ist keine passende Mediensitzung eingerichtet.",
            "Die Serververwaltung kann unter „Medienquellen“ eine Sitzung einrichten.",
        ),
        "SESSION_IN_USE" => problem(
            "Mediensitzung wird gerade verwendet",
            "Ein laufender Download verwendet diese Sitzung.",
            "Warte, bis der Download beendet ist, bevor du die Sitzung änderst.",
        ),
        "NETWORK_TIMEOUT" => retry(
            "Verbindung hat zu lange gedauert",
            "Die Gegenstelle hat nicht rechtzeitig geantwortet.",
            "Versuche es später erneut. Bleibt der Fehler bestehen, sollte die Serververwaltung die Verbindung prüfen.",
        ),
        "INVALID_AUDIO" => retry(
            "Audiodatei konnte nicht geprüft werden",
            "Die Datei hat die Audioprüfung nicht bestanden.",
            "Ein erneuter Versuch kann helfen.",
        ),
        "TAGGING_FAILED" => problem(
            "Metadaten konnten nicht geschrieben werden",
            "Die Verarbeitung der Audio-Metadaten ist fehlgeschlagen.",
            "Die Serververwaltung sollte die Dateiverarbeitung prüfen.",
        ),
        "STORAGE_UNAVAILABLE" => problem(
            "Bibliotheksspeicher nicht erreichbar",
            "YTMDL kann den eingebundenen Bibliotheksspeicher gerade nicht verwenden.",
            "Prüfe die Speicherverbindung. Wartende Downloads werden fortgesetzt, sobald der Speicher wieder bereit ist.",
        ),
        "STORAGE_GUARD_MISMATCH" => problem(
            "Der Speicher stimmt nicht mit der Konfiguration überein",
            "Die Speicherprüfung hat eine andere Speicheridentität erkannt.",
            "Die Serververwaltung muss die Einbindung und Speicheridentität prüfen. Die Schutzprüfung sollte aktiv bleiben.",
        ),
        "STORAGE_READ_ONLY" => problem(
            "Bibliotheksspeicher ist schreibgeschützt",
            "Auf den eingebundenen Speicher können keine Dateien geschrieben werden.",
            "Die Serververwaltung sollte Einbindung und Schreibrechte prüfen.",
        ),
        "STORAGE_LOW_SPACE" => problem(
            "Zu wenig Platz in der Bibliothek",
            "Die eingestellte Speicherreserve ist unterschritten.",
            "Schaffe Platz auf dem Bibliotheksspeicher. Wartende Downloads können danach fortgesetzt werden.",
        ),
        "STAGING_LOW_SPACE" => problem(
            "Zu wenig Platz für Zwischendateien",
            "Der Speicher für laufende Übertragungen hat zu wenig freien Platz.",
            "Die Serververwaltung sollte den freien Speicher im Datenverzeichnis prüfen.",
        ),
        "PATH_CONFLICT" => problem(
            "Zielname ist bereits belegt",
            "Der Titel kann wegen eines Konflikts am vorgesehenen Ziel nicht abgelegt werden.",
            "Die Serververwaltung sollte die betroffenen Bibliothekseinträge prüfen. Bestehende Dateien nicht ungeprüft löschen.",
        ),
        "TOOL_UNAVAILABLE" => problem(
            "Benötigtes Server-Werkzeug fehlt",
            "Ein Werkzeug für Download oder Audioverarbeitung ist nicht verfügbar.",
            "Die Serververwaltung sollte Installation und Werkzeugstatus prüfen.",
        ),
        "SHUTTING_DOWN" => retry(
            "Server wird neu gestartet",
            "Der Server nimmt während des Herunterfahrens keine neue Arbeit an.",
            "Warte, bis der Server wieder erreichbar ist. Laufende Arbeit wird beim Start wieder aufgenommen.",
        ),
        "UNAUTHENTICATED" => problem(
            "Anmeldung erforderlich",
            "Deine Anmeldung ist nicht mehr gültig oder fehlt.",
            "Melde dich erneut an und öffne die Ansicht noch einmal.",
        ),
        "CSRF_INVALID" => problem(
            "Sicherheitsprüfung der Sitzung fehlgeschlagen",
            "Die Anfrage konnte deiner aktuellen Sitzung nicht sicher zugeordnet werden.",
            "Lade die Seite neu. Falls das nicht hilft, melde dich erneut an.",
        ),
        "FORBIDDEN" => problem(
            "Keine Berechtigung für diese Aktion",
            "Dein Benutzerkonto darf diese Aktion nicht ausführen.",
            "Wende dich an die Serververwaltung, wenn du diese Berechtigung benötigst.",
        ),
        "INVALID_REQUEST" => problem(
            "Eingabe konnte nicht verarbeitet werden",
            "Der Server hat die Anfrage als ungültig abgelehnt.",
            "Prüfe die eingegebenen Werte und die Hinweise an den Eingabefeldern.",
        ),
        "UNSUPPORTED_MEDIA_TYPE" => problem(
            "Dateityp nicht unterstützt",
            "Diese Datei kann für die gewählte Aktion nicht verwendet werden.",
            "Verwende den im Upload beschriebenen Dateityp.",
        ),
        "ALREADY_EXISTS" => problem(
            "Eintrag ist bereits vorhanden",
            "Ein entsprechender Eintrag existiert bereits.",
            "Aktualisiere die Ansicht und verwende den vorhandenen Eintrag.",
        ),
        "STALE_REPAIR" => problem(
            "Prüfergebnis ist nicht mehr aktuell",
            "Der Bibliotheksbestand hat sich seit der Vorschau verändert.",
            "Erstelle eine neue Vorschau, bevor du die Reparatur bestätigst.",
        ),
        "PROVIDER_NOT_FOUND" | "ARTIST_NOT_FOUND" | "RELEASE_NOT_FOUND" | "SESSION_NOT_FOUND"
        | "FILE_NOT_FOUND" => problem(
            "Eintrag nicht gefunden",
            "Der angefragte Eintrag ist nicht verfügbar.",
            "Aktualisiere die Ansicht und wähle den Eintrag erneut aus.",
        ),
        _ => return None,
    })
}
