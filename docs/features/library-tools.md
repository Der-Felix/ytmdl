# Library tools

The browser library supports manual and intelligent playlists, selection actions,
custom artwork, possible duplicate recordings, listening history and per-track
loudness adjustment. These tools use the local catalog and authenticated API.

## Intelligent playlists

Enable **Intelligente Playlist** when creating or editing a playlist. Rules can
combine up to 100 artists, 50 artist genres, song languages, release years,
favorites and an added-within period. A track must match every category you
set. Within a category, any selected value counts.

For example, select the artists you already have, add **Rock**, choose
**Deutsch** and select the 1980s. This gives you German-language rock from
1980 through 1989. For two independent lists, save one with Rock alone and
another with Deutsch and the decade. A language filter uses words from
indexed lyrics, so instrumental tracks and songs without enough lyrics may
be left out. It does not use the artist's nationality.

Choose title, newest, your most played
or your last played order, and a limit of 1–500 tracks. Membership is evaluated
when opening or playing the list; the currently playing queue remains a snapshot.
Smart lists do not accept manual additions, removals or ordering. Converting a
manual list to a smart list keeps its old membership, so converting back restores
that list. Favorites and listening statistics are scoped to the list owner.

::: warning Compatibility with older clients
Edit these new rules in the Rust web interface. Older Apple clients can drop
unrecognized fields when saving a rule. Server 2.0.1 may fail to list **all**
playlists for an account that has even one rule with multiple artists or genres,
language filters or a year range. Before downgrading, back up your database and
use the newer web interface to remove those criteria from every affected list.
A single artist and a single genre remain compatible.
:::

## Selection and metadata

Checkboxes select tracks in the library's track list; a track stays selected
while its row scrolls out of view, until a filter changes. Selected
tracks can be queued together or added atomically to a manual playlist. Existing
members are skipped while new members retain selection order. Administrators can
edit album, album artist, artist names and year together. Only checked fields
change; an empty checked field clears that value. Changes are catalog overrides
and survive provider metadata refresh. Original tags, recording identities and
media paths are unchanged. Genre remains assigned per artist.

## Artwork

Administrators can upload or remove a custom artist portrait or release cover
from the detail page or **Bibliothek → Werkzeuge → Cover verwalten**. JPEG/PNG
uploads up to 8 MiB and 4096 pixels per edge are decoded, resized to at most 1600
pixels and re-encoded as JPEG. Embedded metadata and active formats are not kept.
Images are stored in the database and included in database backups. Release
artwork is shared by its tracks. Removing an upload restores the usual provider
portrait/local cover fallback. The manager can show missing local artwork on the
current page; it does not initiate provider refreshes.

## Duplicate candidates and history

**Mögliche Duplikate** groups downloaded tracks by normalized title and artist
credit. This metadata comparison is a review aid: different album, live or remix versions
can be intentional. Explicit audio analysis can additionally find similar recordings
with different names; see Audioerkennung below. Each page has up to 20 groups, and the first
100 tracks of each group are shown for comparison. Review never deletes before a user makes a choice.

The **Wischvergleich** compares two versions at a time. Swipe left to keep the
incumbent or right to prefer the challenger; buttons and focused-card arrow keys
provide the same choices. Compare duration, album, year, codec and bitrate.
Hörproben use a shared start point and pause the main player without replacing its
queue. Undo is available within an unfinished comparison, or skip a group for
later. **Alle Versionen behalten** marks intentionally different versions as
reviewed. Decisions belong to the signed-in user and survive reloads. Changed
group membership, comparison metadata or file records make the decision stale.
Cursor pagination prevents reviewing a page from skipping later groups.

Administrators confirm deletion in a separate dialog by default. The dialog
lists every removable version; the winner cannot be selected. The switch
**Vor dem Löschen nachfragen** can explicitly disable repeated confirmation for
this account and browser. In direct mode the final comparison immediately moves
all losing versions to the seven-day trash without a dialog; the screen explains this before selection.
The setting can be changed between decisions. During a card transition or a
save/removal, confirmation and keep/skip/view controls are locked until the action
finishes. Other users and browsers default
to confirmation. Skipping and **Alle Versionen behalten** never delete. Removal hides catalog tracks, audio and unshared lyric
sidecars from the active library. A journal keeps media and a metadata snapshot
for seven-day restoration, including favorites and playlist memberships for all
remaining users. Expiration or explicitly confirmed purge deletes the archive. It does not transfer memberships or edit subscriptions; a later
subscription download may restore a removed recording. The server requires a
matching saved preference and current group snapshot, locks every affected track,
checks storage and all paths before mutation, and blocks unfinished track/release
download jobs. Shared files and lyrics referenced by retained tracks are protected.
Filesystem and database operations cannot be atomic together: a failure stops the
batch and reports completed track IDs plus the failed item. Reload the group
before retrying; interrupted journal entries can be recovered from the trash panel.
Groups exceeding 100 versions remain available in the table without bulk deletion.

Listening history counts actual playing wall time, excluding pause, buffering,
seeking and long background callback gaps. A play counts after 30 seconds, or
half the duration of short tracks adjusted for playback speed. Repeated network
submissions use the same event identifier. The server stores per-user counts and
last played times; up to 100 recent/frequent tracks are displayed. Existing
browser-only history is retained, but is not imported as verified plays. Users
can clear their own server history explicitly; that clears skips too.

The web player also records a skip when the user moves on to another track
(next, previous, choosing another track or a queue entry) after at least 2
seconds and before the track counted as a play. Natural ends, playback errors,
pausing, stopping, clearing the queue and offline copies never count, and a
track start yields at most one skip. Skips lower a track in the radio and in
personal mixes; they decay and are ignored once the last one is 90 days old.

## Loudness adjustment

Enable **Lautstärke angleichen** under Player → Audio. The current and next track
are measured sequentially with FFmpeg's [loudnorm filter](https://ffmpeg.org/ffmpeg-filters.html#loudnorm).
The browser applies a static gain toward −16 LUFS, limited by a −1.5 dB true-peak
ceiling and a −24…+6 dB gain range. Separate gain nodes for both decks preserve
crossfades. EQ and preamp may still change resulting loudness; the safety limiter
remains independent. Unmeasured tracks play at unity until their measurement is
available; silence keeps unity gain. Disabling adjustment restores unity.

Analysis is read-only, bounded to regular catalog files of at most 512 MiB and a
known duration of at most one hour, with a two-minute process timeout. Only one
analysis runs at a time; errors are shown in Audio settings. Files are opened
through a confined root and passed as an inherited descriptor, never a caller
URL. Only supported audio/container demuxers and local file/pipe protocols are
allowed. Measurements are cached by file identity, byte size and modification
time. First-time analysis has a CPU cost; it is disabled by default and no whole
library scan is automatically scheduled. The opt-in persists in this browser.

## Database upgrade

Migrations 0014–0018 add rules, metadata overrides, artwork, listening data,
loudness measurements, per-user duplicate review, seven-day trash, fingerprints
and playback handoff; migration 0019 records the identity scheme of each track; migration 0020 adds the
appearance setting of a subscription; migration 0021 adds the table of further
releases a recording is placed on; migration 0022 adds per-user skip signals
for personal mixes and the radio, and the record of provider genre lookups;
migration 0023 adds the table of listening exclusions; migration 0024 adds the
search index of stored lyrics; migration 0025 adds the account label of a media
session; migration 0026 records which account created a download job;
migration 0027 adds the table of known cover hashes; migration 0028 adds the
tables that library searches and lists read, filled and kept by triggers;
migration 0029 adds the list of library changes for clients that keep a copy.
The schema is additive: upgrading preserves existing
identities, audio and playlists and never removes candidates automatically.
Upgrades from supported older schemas require a verified database backup;
full schema rollback requires restoring it. Protect media separately because
music files are not contained in the database dump. Previously permanently
deleted recordings need a separate media backup for restoration.

## Papierkorb

Administratoren finden den Papierkorb unter **Bibliothek → Werkzeuge →
Papierkorb**. Im Duplikatvergleich entfernte Versionen werden sieben Tage
aufbewahrt; die Bestätigung vor dem Verschieben kann weiterhin pro Konto und
Browser ausgeschaltet werden. Die Originaldateien und Lyrics bleiben auf dem
Bibliotheksspeicher. Danach werden abgelaufene Einträge automatisch endgültig
entfernt. Ein ausdrücklich bestätigtes endgültiges Löschen ist vorher möglich.

Wiederherstellen erhält die ursprünglichen Titel- und Datei-IDs, eigene
Metadaten, Favoriten aller noch vorhandenen Konten und Zuordnungen zu noch
vorhandenen Playlists. Nachbarpositionen erlauben das Zurückholen mehrerer Titel
in beliebiger Reihenfolge, ohne inzwischen hinzugefügte Titel zu entfernen.
Vorhandene Dateien werden niemals überschrieben. Inzwischen gelöschte
Playlists/Konten werden nicht neu angelegt; Hörverlauf und abgeleitete Messungen
werden nicht wiederhergestellt. Erneut heruntergeladene Aufnahmen können eine
Wiederherstellung durch Identitäts- oder Dateipfadkonflikte blockieren.

Ein persistentes Journal schützt unterbrochene Datei-/Datenbankaktionen.
**Unterbrochene Aktionen wiederherstellen** prüft offene Vorgänge; automatische
Wartung versucht dies ebenfalls. Nicht sicher auflösbare Konflikte bleiben
sichtbar. Der Papierkorb verwendet atomare, nicht überschreibende Hardlinks auf
demselben Dateisystem. Speicher ohne Hardlink-Unterstützung lehnt Verschieben
sicher ab. `.ytmdl-trash` muss auch aus externen Media-Server-Scans ausgeschlossen
werden; YTMDL überspringt dieses reservierte Verzeichnis bereits.

Bereits endgültig gelöschte Dateien aus älteren Versionen werden nicht
wiederhergestellt. Der Papierkorb ersetzt kein separates Backup der Medien.

## Audioerkennung für Duplikate

Administratoren finden unter **Bibliothek → Werkzeuge → Audioerkennung**
einen ausdrücklich gestarteten, abbrechbaren Lauf für 10, 50 oder 100 Titel.
Chromaprint untersucht maximal 90 Sekunden pro Datei, lokal und ohne externe
Fingerabdruckdienste. Das offizielle Backend-Image enthält `fpcalc`.
Bereits gemessene Dateigenerationen werden gespeichert; ein neuer Durchlauf
setzt mit offenen Titeln fort. Das Verlassen des Bereichs beendet den Lauf.

Ähnliche Aufnahmen mit unterschiedlichen Namen erscheinen im normalen
Duplikatvergleich als **Ähnliche Audioaufnahme · bitte anhören**. Gleiche
Namen bleiben im bisherigen Metadatenvergleich. Treffer sind Hinweise:
Kurze, gleichförmige oder nicht lesbare Dateien können unklar bleiben, und
Versionen mit identischem Anfang können sich später unterscheiden. Keine
Analyse löscht Musik oder beeinflusst die Download-Eignung.

Ein Dateiwechsel macht die alte Messung und Entscheidung ungültig. **Analyseindex
zurücksetzen** entfernt ausschließlich abgeleitete Messungen und Audiotreffer;
Musik, Favoriten und Playlists bleiben erhalten. Der nächste Lauf prüft erneut.

## Lokales Song-Radio

Unter **Bibliothek → Werkzeuge → Song-Radio** entsteht ein Mix mit bis
zu 50 verfügbaren lokalen Titeln. Favoriten und Hörverlauf beeinflussen nur
für dein Konto die Auswahl; ähnliche Künstler und Genres des aktuellen Songs
können als Ausgangspunkt dienen. Ein Genre lässt sich gezielt auswählen.
Kürzlich gehörte Titel werden nach hinten gestellt, verschiedene Künstler
bevorzugt und gleich benannte Versionen eines Künstlers nicht mehrfach gewählt.

**Neuen Mix zusammenstellen** zeigt die Auswahl zuerst. **Titel abspielen**
ersetzt die Warteschlange; **Zur Warteschlange** hängt den Mix an und lässt die
aktuelle Wiedergabe weiterlaufen. Es werden keine Provider abgefragt und keine
neuen Songs heruntergeladen. Für Genres braucht die Bibliothek gepflegte
Genre-Zuordnungen; ohne Hörverlauf oder Favoriten entsteht ein abwechslungsreicher
lokaler Startmix.

## Für dich

**Für dich** zeigt automatische Mixe aus lokal vorhandenen Titeln, nur aus
deinem eigenen Hörverhalten: bis zu vier Genre-Mixe („Dein Mix 1–4“, etwa
60 % Titel, die du magst, 40 % kaum gehörte Titel des Genres), **In
Dauerschleife** (meistgespielt der letzten 30 Tage), **Wiederentdecken**
(mindestens dreimal gehört, seit 60 Tagen nicht mehr), **Noch nicht gehört**
(neue Titel deiner Künstler) und **Neu in der Mediathek** (Dateien der letzten
30 Tage). Jeder Mix hat höchstens 50 Titel, höchstens drei pro Künstler, und
erscheint erst ab zehn Titeln. Ohne Hörverlauf entstehen Genre-Mixe aus den
größten Genres der Bibliothek. Die Auswahl bleibt einen Kalendertag gleich und
wechselt am nächsten Tag. Übersprungene Titel rücken nach hinten oder fallen
heraus.

Genres kommen von Deezer: Deezer kennt für Künstler kein Genre, aber für jedes
Album. Ein Künstler erhält die ein bis drei häufigsten Album-Genres (jedes
mindestens ein Viertel so häufig wie das häufigste), mit deutschen Namen wie
„Klassik“ oder „Rap/Hip Hop“. Ein Hintergrundlauf ergänzt zwei Minuten nach dem
Start, danach alle sechs Stunden, Künstler ohne Genres, die einen Deezer-Bezug
haben (Künstler-ID, Abonnement oder ein Album aus Deezer): ein Künstler etwa
alle zwei Sekunden, also rund 25 Minuten für 700 Künstler. Ohne Treffer wird
ein Künstler erst nach 30 Tagen erneut gefragt. Ein abonnierter Künstler
erhält seine Genres zusätzlich bei der nächsten Synchronisierung. Von Hand
gesetzte Genres – auch eine leere Liste – werden nie überschrieben. Ohne
Genres gibt es keine Genre-Mixe; die Mixe aus dem Hörverlauf erscheinen
trotzdem.

## Geräteübergabe

**Bibliothek → Werkzeuge → Geräteübergabe** speichert bis zu 500 Titel
in ihrer aktuellen Reihenfolge, die Position und den Wiederholmodus für 15
Minuten. **Hier pausieren und übertragen** pausiert das Ausgangsgerät erst,
wenn der Server die Übergabe angenommen hat. Auf dem Zielgerät mit demselben
Konto **Aktualisieren**, dann **Übernehmen und abspielen** wählen. Der Player
setzt Warteschlange und Position gemeinsam; Lautstärke und Klang bleiben lokal.

Es gibt keine Hintergrundüberwachung der Geräte und keine automatische
Fernsteuerung. Beide Geräte brauchen eine Serververbindung. Ein neuer Eintrag
ersetzt die vorige Übergabe; fehlende Titel und veraltete Entscheidungen werden
abgewiesen. Eine Übergabe kann während ihrer Gültigkeit erneut übernommen oder
bewusst verworfen werden. Sleep-Timer und „Stopp nach …“ werden beim Übernehmen
ausgeschaltet, damit eine alte lokale Einstellung die neue Sitzung nicht beendet.

## Offline-Playlists im Browser

Unter **Playlists → Playlist öffnen → Diese Playlist offline mitnehmen** zuerst
**Musik und Metadaten in diesem Browserprofil aufbewahren** bestätigen, dann
**Offline-Kopie speichern / erneuern** wählen. Das funktioniert auch mit einer
intelligenten Playlist: gespeichert wird die aktuell angezeigte Auswahl.
Eine Kopie enthält 1–200 Titel, höchstens 64 MiB pro Audiodatei und insgesamt
512 MiB einschließlich verfügbarer lokaler Cover. Abbrechen oder ein fehlgeschlagenes
Erneuern lässt die vorherige vollständige Kopie erhalten. Der Server und die
ursprüngliche Playlist werden nicht verändert.

**Offline-Musik** in der Seitenleiste beziehungsweise `/offline` zeigt die
lokalen Kopien. Abspielen verwendet den vorhandenen Player mit Warteschlange,
Position, Lautstärke und lokalen Klangeinstellungen. **Lokale Kopie entfernen**
löscht nach Bestätigung ausschließlich den Browserbestand. Server-Favoriten,
Lyrics, Radio, Hörverlauf und neue Lautstärkemessungen sind dort nicht verfügbar.
Die Kopie ist an Browserprofil und Serveradresse gebunden; Audio und Metadaten
bleiben bewusst auch nach dem Abmelden zugänglich. Sie ist kein Serverbackup.

Für einen neuen Start bei geschlossenem Browser ohne Serververbindung ist HTTPS
und eine erfolgreich vorbereitete App-Hülle erforderlich (localhost gilt ebenfalls
als sicherer Ursprung). Über eine HTTP-IP-Adresse funktioniert die Wiedergabe nur
in einer bereits geöffneten App. Der Service Worker speichert nur öffentliche
App-Dateien, niemals authentifizierte API-Antworten oder Anmeldedaten, und lädt
keine laufende Wiedergabe zwangsweise neu. Browser können lokalen Speicher bei
Platzmangel entfernen; **Dauerhafte Aufbewahrung anfragen** verbessert dies nur,
wenn der Browser zustimmt. Vor dem Verlassen des Netzes einmal `/offline` öffnen
und die gewünschte Kopie mit abgeschalteter Verbindung testen.
