//! Generated once from frontend/src/lib/problems.ts: explanations for stored job error codes.

/// Title, explanation and next step for a stable error code.
pub fn explain(code: &str) -> [&'static str; 3] {
    match code {
        "PROVIDER_UNAVAILABLE" => [
            "Musikquelle nicht erreichbar",
            "Die angefragte Musikquelle hat keine nutzbare Antwort geliefert. Ob die Ursache beim Anbieter, der Verbindung oder dem Proxy liegt, ist noch nicht bekannt.",
            "Versuche es später erneut. Bleibt das Problem bestehen, sollte die Serververwaltung die Verbindung und den Proxy prüfen.",
        ],
        "PROVIDER_RATE_LIMITED" | "SESSION_RATE_LIMITED" => [
            "Der Anbieter begrenzt die Anfragen",
            "Die Musikquelle hat eine vorübergehende Begrenzung gemeldet.",
            "Warte die angezeigte Pause ab. Wiederholte Anfragen verkürzen die Wartezeit nicht.",
        ],
        "SESSION_UNAVAILABLE" => [
            "Wartet auf eine verfügbare Musikquelle",
            "Derzeit ist keine nutzbare Mediensitzung verfügbar.",
            "Warte auf die Freigabe der Musikquelle. Die Serververwaltung kann den Zustand unter „Medienquellen“ prüfen.",
        ],
        "SESSION_BOT_CHALLENGE" => [
            "Die Musikquelle verlangt eine Browser-Prüfung",
            "Der Anbieter hat diese Mediensitzung vorübergehend gesperrt.",
            "Die Serververwaltung sollte die Sitzung im Browser prüfen. Neue Cookies heben eine laufende Schutzpause nicht auf.",
        ],
        "SESSION_AUTH_FAILED" => [
            "Anmeldung bei der Musikquelle ungültig",
            "Die gespeicherten Cookies werden vom Anbieter nicht mehr akzeptiert.",
            "Die Serververwaltung kann unter „Medienquellen“ neue Cookies aus einer gültigen Browser-Sitzung hochladen.",
        ],
        "SESSION_NOT_CONFIGURED" => [
            "Mediensitzung fehlt",
            "Für diese Musikquelle ist keine passende Mediensitzung eingerichtet.",
            "Die Serververwaltung kann unter „Medienquellen“ eine Sitzung einrichten.",
        ],
        "MEDIA_AGE_RESTRICTED" => [
            "Altersfreigabe für diese Aufnahme fehlt",
            "Die Quelle verlangt eine Altersfreigabe, die mit den geprüften Mediensitzungen nicht verfügbar war.",
            "Prüfe in YouTube Music mit dem Konto der Mediensitzung, ob dieser Titel abspielbar ist. Eine unveränderte Wiederholung behebt die Kontobeschränkung nicht.",
        ],
        "MEDIA_PREMIUM_REQUIRED" => [
            "Premium-Zugang für diese Aufnahme erforderlich",
            "Die Quelle verlangt ein kostenpflichtiges Abo, das mit den geprüften Mediensitzungen nicht verfügbar war.",
            "Prüfe, ob das Konto der Mediensitzung ein passendes Abo hat und den Titel abspielen darf. Der Download kann eine Premium-Anforderung nicht umgehen.",
        ],
        "MEDIA_UNAVAILABLE" => [
            "Quelle derzeit nicht verfügbar",
            "Die geprüfte Aufnahme war zum Prüfzeitpunkt nicht erreichbar. Daraus lässt sich nicht ableiten, ob sie dauerhaft entfernt wurde.",
            "Ein späterer Versuch kann sinnvoll sein, wenn die Aufnahme verfügbar wird. Andere Aufnahmen müssen weiterhin zu Titel, Künstler und Version passen.",
        ],
        "TRACK_NOT_FOUND" => [
            "Keine passende Audioquelle gefunden",
            "Für diesen Titel konnte keine verfügbare und geeignete Aufnahme ermittelt werden.",
            "Prüfe Titel, Künstler und Version. Ein erneuter Versuch ist sinnvoll, wenn später eine passende Quelle verfügbar ist.",
        ],
        "MATCH_FAILED" => [
            "Aufnahme passt nicht sicher zum Titel",
            "Die gefundenen Aufnahmen erfüllen die Zuordnungskriterien nicht.",
            "Prüfe Titel, Künstler und Version. YTMDL übernimmt keinen unsicheren Treffer.",
        ],
        "DOWNLOAD_FAILED" => [
            "Titel konnte nicht heruntergeladen werden",
            "Die Übertragung wurde nicht erfolgreich beendet.",
            "Du kannst den betroffenen Titel erneut versuchen. Die genaue Ursache ist mit diesem Fehlercode allein nicht bekannt.",
        ],
        "TRACK_TIMEOUT" => [
            "Zeitlimit für diesen Titel überschritten",
            "Die Verarbeitung dieses Titels hat zu lange gedauert.",
            "Bei „Wiederholung geplant“ wartet YTMDL automatisch auf den nächsten Versuch. Ein endgültig fehlgeschlagener Titel kann erneut gestartet werden.",
        ],
        "NETWORK_TIMEOUT" => [
            "Verbindung hat zu lange gedauert",
            "Die Gegenstelle hat nicht rechtzeitig geantwortet.",
            "Versuche es später erneut. Bleibt der Fehler bestehen, sollte die Serververwaltung die Verbindung prüfen.",
        ],
        "TRANSFER_BUDGET_EXCEEDED" => [
            "Übertragungslimit erreicht",
            "Die Übertragung hat das erlaubte Größen- oder Zeitbudget überschritten.",
            "Die Serververwaltung kann die eingestellten Limits prüfen. Größere Limits garantieren keinen geeigneten Treffer.",
        ],
        "UNSUPPORTED_MEDIA_FORMAT" => [
            "Audioformat nicht unterstützt",
            "Die Quelle enthält kein für diesen Download unterstütztes Audioformat.",
            "Prüfe die Quelle. Eine unveränderte Wiederholung behebt das Formatproblem nicht.",
        ],
        "INVALID_AUDIO" => [
            "Audiodatei konnte nicht geprüft werden",
            "Die heruntergeladene Datei hat die Audioprüfung nicht bestanden.",
            "Ein erneuter Versuch kann helfen. Eine ungeprüfte Datei wird nicht als erfolgreicher Download übernommen.",
        ],
        "MEDIA_VERIFY_FAILED" => [
            "Dateiprüfung fehlgeschlagen",
            "Die Datei hat die Prüfung vor der Übernahme in die Bibliothek nicht bestanden.",
            "Versuche den Titel erneut. Bleibt der Fehler bestehen, sollte die Serververwaltung die Diagnose prüfen.",
        ],
        "TAGGING_FAILED" => [
            "Metadaten konnten nicht geschrieben werden",
            "Die Verarbeitung der Audio-Metadaten ist fehlgeschlagen.",
            "Die Serververwaltung sollte die Dateiverarbeitung prüfen, bevor der Titel erneut gestartet wird.",
        ],
        "STORAGE_UNAVAILABLE" => [
            "Bibliotheksspeicher nicht erreichbar",
            "YTMDL kann den eingebundenen Bibliotheksspeicher gerade nicht verwenden.",
            "Prüfe die Speicherverbindung. Wartende Downloads werden fortgesetzt, sobald der Speicher wieder bereit ist.",
        ],
        "STORAGE_GUARD_MISMATCH" => [
            "Der Speicher stimmt nicht mit der Konfiguration überein",
            "Die Speicherprüfung hat eine andere Speicheridentität erkannt.",
            "Die Serververwaltung muss die Einbindung und Speicheridentität prüfen. Die Schutzprüfung sollte aktiv bleiben.",
        ],
        "STORAGE_READ_ONLY" => [
            "Bibliotheksspeicher ist schreibgeschützt",
            "Auf den eingebundenen Speicher können keine Dateien geschrieben werden.",
            "Die Serververwaltung sollte Einbindung und Schreibrechte prüfen.",
        ],
        "STORAGE_LOW_SPACE" => [
            "Zu wenig Platz in der Bibliothek",
            "Die eingestellte Speicherreserve ist unterschritten.",
            "Schaffe Platz auf dem Bibliotheksspeicher. Wartende Downloads können danach fortgesetzt werden.",
        ],
        "STAGING_LOW_SPACE" => [
            "Zu wenig Platz für Zwischendateien",
            "Der Speicher für laufende Übertragungen hat zu wenig freien Platz.",
            "Die Serververwaltung sollte den freien Speicher im Datenverzeichnis prüfen.",
        ],
        "PATH_CONFLICT" => [
            "Zielname ist bereits belegt",
            "Der Titel kann wegen eines Konflikts am vorgesehenen Ziel nicht abgelegt werden.",
            "Die Serververwaltung sollte die betroffenen Bibliothekseinträge prüfen. Bestehende Dateien nicht ungeprüft löschen.",
        ],
        "TOOL_UNAVAILABLE" => [
            "Benötigtes Server-Werkzeug fehlt",
            "Ein Werkzeug für Download oder Audioverarbeitung ist nicht verfügbar.",
            "Die Serververwaltung sollte Installation und Werkzeugstatus prüfen.",
        ],
        "SHUTTING_DOWN" => [
            "Server wird neu gestartet",
            "Der Server nimmt während des Herunterfahrens keine neue Arbeit an.",
            "Warte, bis der Server wieder erreichbar ist. Laufende Arbeit wird beim Start wieder aufgenommen.",
        ],
        "INVALID_REQUEST" => [
            "Eingabe konnte nicht verarbeitet werden",
            "Der Server hat die Anfrage als ungültig abgelehnt.",
            "Prüfe die eingegebenen Werte und die Hinweise an den Eingabefeldern.",
        ],
        "ALREADY_EXISTS" => [
            "Eintrag ist bereits vorhanden",
            "Ein entsprechender Eintrag existiert bereits.",
            "Aktualisiere die Ansicht und verwende den vorhandenen Eintrag.",
        ],
        "JOB_CANCELLED" => [
            "Auftrag wurde abgebrochen",
            "Der Auftrag wurde ausdrücklich beendet.",
            "Starte bei Bedarf einen neuen Auftrag.",
        ],
        "PROVIDER_NOT_FOUND"
        | "ARTIST_NOT_FOUND"
        | "RELEASE_NOT_FOUND"
        | "JOB_NOT_FOUND"
        | "SUBSCRIPTION_NOT_FOUND"
        | "USER_NOT_FOUND"
        | "SESSION_NOT_FOUND"
        | "FILE_NOT_FOUND"
        | "PLAYLIST_NOT_FOUND" => [
            "Eintrag nicht gefunden",
            "Der angefragte Eintrag ist nicht verfügbar.",
            "Aktualisiere die Ansicht und wähle den Eintrag erneut aus.",
        ],
        "INTERNAL_ERROR" => [
            "Unerwarteter Fehler",
            "Bei der Verarbeitung ist ein unerwarteter Fehler aufgetreten. Die genaue Ursache ist noch nicht bekannt.",
            "Aktualisiere die Ansicht. Bleibt das Problem bestehen, gib Fehlercode und Anfrage-ID an die Serververwaltung weiter.",
        ],
        _ => [
            "Aktion konnte nicht abgeschlossen werden",
            "Die genaue Ursache ist noch nicht bekannt.",
            "Aktualisiere die Ansicht. Bleibt das Problem bestehen, gib Fehlercode und Anfrage-ID an die Serververwaltung weiter.",
        ],
    }
}
