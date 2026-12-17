# Native listening preview 0.7.0 — build 50

The native app is a player for an existing YTMDL library. Its version is independent
of the server version. This preview does not promise full Spotify/Plexamp parity.

Build 33 only fixes defects (see [HANDOFF.md](HANDOFF.md)). The matrix below includes the listening parity with web 1.10 that build 34 adds and build 35 completes, the Apple TV side that build 36 adds and the Apple TV sound settings of build 37 (see below).
See [AUDIT.md](AUDIT.md) for the dated functional audit through build 32, test evidence,
corrected defects and the remaining real-device release checks.
The [release checklist](RELEASE-CHECKLIST.md) tracks qualification separately
from implemented features and simulator verification.

| Feature | Current implementation |
| --- | --- |
| iPhone/iPad Start | Greeting by time of day, **Weiterhören** for a paused or saved queue, then the sections in the listener's order (**Start anpassen**, build 43): quick access with up to eight pinned tiles (defaults: Favoriten, Für dich, first mixes, playlists), personal mixes, **Wieder einsteigen**, server history **Zuletzt gehört** (local list as fallback), **Neu in der Mediathek**, **Am meisten gehört**, and optional Entdecken, Deine Top-Künstler, Deine Genres, Favoriten, Playlists; offline hint when the server is unreachable. Mac Start shows the same mixes and server history. Apple TV has its own **Start** tab with the same sections as focusable shelves |
| Personal mixes | `GET /library/mixes`: "Dein Mix 1…n" with genre label plus the listening mixes, collage cover, track count, play button; **Für dich** overview (also on Apple TV) and mix page with play, shuffle, play next, add to queue, **Als Playlist speichern** (needs a connection) and track sorting like the web. Older servers keep the previous local genre shortcuts |
| Artist page | **Am meisten gehört** from `GET /library/artists/{id}/top-tracks` (5, up to 10 on request); queue actions for the whole artist |
| Library/search | Library artists, albums, tracks, genre filter and authenticated artwork. iPhone search has an always visible field: results while typing as Top-Treffer, Titel, Alben, Künstler, Playlists, from the copy on the device where there is one (build 49); recent searches; genres to browse |
| Local library copy (build 47; iPhone, iPad, Mac) | With a server that reports `library.changes`: every artist, album and track as a local directory, fetched once and then only changed. State, size and duration under **Einstellungen → Bibliothek auf diesem Gerät**; deleted on sign-out |
| Favorites/playlists | Native editing, ordering, membership, smart server rules and favorites |
| Offline music (iOS/iPadOS/macOS) | Track, album, artist, favorites and playlist snapshots; visible collection groups, cached covers, saved playlist order, local search, artist/album/title/date sorting and shuffle |
| Downloads | Background URLSession on real iOS, progress, pause/retry, Wi-Fi preference, music storage cap, remove local copies |
| Smart offline storage | Optional played-track cache; favorites and selected collections refresh when the library is refreshed |
| Player access | Native mini-player above the floating iPhone tab bar, retained inside pushed collections; tap or swipe up opens the expanded player (no toolbar entry since build 39) |
| Collection artwork | Up to four distinct album covers on collection headers; shared, bounded previews in mobile Start and Playlists |
| Mobile collection design | One header for album, artist, playlist, favorites and mix pages (build 41): large cover, title, artist link, summary line, equal-width play/shuffle actions with 52-point minimum height and a row of secondary actions (one menu at accessibility text sizes); one track row with the playing indicator, swipe actions and the queue's menu labels |
| iPhone/iPad Bibliothek (build 41) | Shortcut tiles (Favoriten, Künstler, Titel, Genres, Offline, Playlists), albums sorted by the server (Zuletzt hinzugefügt, Titel, Künstler, Jahr) as grid or list, both remembered; server-side filter field, genre chips, loading skeletons, empty and error states; Künstler A–Z with section index and filter |
| Home/Lock Screen widgets (iOS/iPadOS) | Small/medium Home widgets and circular/rectangular/inline Lock Screen widgets open the player; medium Home widgets also link to favorites and playlists. Navigation only, no live song state or playback controls |
| Mobile transport | Scrubber with remaining time, previous/next, shuffle mode, repeat queue/track, native device volume and AirPlay, haptics (build 40) |
| System artwork | Now Playing artwork published after authenticated/local loading, retained across progress updates, cleared on title change or stop; actual lock-screen review remains required |
| Mobile sound | Ten-band EQ, presets, preamp/headroom, measured loudness normalization, 0–12 second crossfade, adjacent-album protection, preload, fast start, speed, sleep timer. Apple TV has the same settings under **Einstellungen (gear) → Klang & Wiedergabe** (each value opens a list of choices; the tab was called **Optionen** before build 46) plus sleep timer and tempo in **Jetzt läuft** |
| Mobile visualization | Four mobile FFT-driven styles, cover overlay/no cover, preset or custom color, Reduce Motion support |
| Lyrics | Cached/plain text; LRC timing, optional following and tap-to-seek when time tags exist |
| Queue | Sections like the web: **Als Nächstes** (queued), **Weiter aus: …** (started context), **Ähnliche Titel** (autoplay). Occurrence-based play/remove/insert-next/reorder, filter, clear upcoming/all with **Rückgängig** for a few seconds, save as playlist, local resume state and explicit restore that keeps each entry's section and the started context; whole albums, artists, playlists and mixes can be queued. Apple TV edits upcoming entries through a long-press menu and has the same filter |
| Song/genre radio | Existing local-library server recommendations; **Automatisch weiterspielen** (on by default) appends at most 12 similar titles when two or fewer remain, leaving out titles already queued or played earlier in the session (last 200, per account and server), and tops up again at the next lookahead. Build 43: song, artist, album and genre radio from rows, pages, the player and Für dich; a started radio keeps its first list, names itself "Radio: …" and tops up even with autoplay off. Not with repeat, sleep timer or offline-only playback |
| Listening history | Local recent metadata and queue; plays and skips with the web's rules (`ListeningTracker`) as idempotent server events, also for local files, queued while offline and scoped to origin/account |
| Playback transfer | Explicit save/pause and fetch/accept via existing server handoff routes; no remote automatic playback |
| Appearance | Light/dark/system and six mobile accent palettes; cover-derived player background |
| Device login | Existing device-code approval; backend support/deployment required |

## Small covers (build 50)

Ships as 0.7.0 (50). Needs a server that reports `library.covers` in `/health`; an older server
is asked for the original of every cover as before.

- **Three sizes** (docs/api.md, "Covers"): a view takes the smallest of 128, 384 and 800 pixels
  that it enlarges by at most 1.4. On iPhone, rows take 128, cards 384 and headers 800. Larger
  views and the running track keep the original.
- **A title shows the cover of its album,** so an album loads one picture, not one for each title.
- **Kept on the device:** a cover whose hash is known is stored and shows after the next start
  without a request. A new cover has a new hash. The hash comes with the server's answers, and
  for mixes, pins and statistics from the copy of the library.
- **Limits:** 200 MB, on Apple TV 100 MB; the covers that were not shown for the longest time go
  first. The folder lies among the app's caches, which the system may empty, and is not backed
  up. Signing out deletes it; an expired session keeps it.

| Cover of 1,200 pixels | Original | 800 | 384 | 128 |
| :--- | ---: | ---: | ---: | ---: |
| Bytes over the network (median of 40) | 551 kB | 111 kB | 17 kB | 2 kB |

The server makes a size when it is first asked for, in about 40 ms here.

## Search while typing (build 49)

Ships as 0.7.0 (49). Where the copy of the library is complete (iPhone, iPad, Mac with
`library.changes`), names are searched on the device with every letter, without waiting for a
pause or an answer. Without a copy, and on Apple TV, the server is asked as before.

- **Same hits as the server,** in the same order, from three letters on: upper and lower case,
  accents, "ß", punctuation and leading zeros do not matter, parts of words count, equal and
  beginning names come first, then album artists and albums (docs/api.md). Compared with a real
  server for 139 texts over 250,000 tracks.
- **One or two letters** are the beginning of a name as it is sorted, without its article: "ar"
  finds "Arcade" and "Die Ärzte", not "Star", and "di" does not find "Die Ärzte". The server
  looks anywhere in the name. Short texts with digits or in other scripts ("U2", "19") are
  looked for like longer ones.
- **Still the server's:** lyrics (on iPhone and iPad added below the names after a short pause),
  and whatever is no name, such as an ISRC: if the copy finds nothing, the server is asked.
  Playlists are filtered from the loaded list as before. If the server does not answer, the
  names stay.
- **"Alben filtern", "Künstler filtern"** are part of the whole list: they work with the chosen
  order and genre and are no longer cut off; a server with `library.windows` does the same.
- **Settings** show **Suchzeit**: the median and the longest of the last 50 searches with three or
  more letters since the start of the app or the sign-in, from the letter to the hits, without
  drawing them. A search that the next letter cut short counts if it already took longer than the median.
  Above 50 ms on a phone, an index for words is the next step.

From the letter to the hits on screen, median of five (250,000 tracks, server 60 ms away, Debug
build with optimisation, Apple M5). "Before" includes the pause of 250 or 300 ms:

| Typed | iPhone 17 simulator before | after | Mac before | after |
| :--- | ---: | ---: | ---: | ---: |
| st | 429 ms | 33 ms | 463 ms | 38 ms |
| gro | 393 ms | 62 ms | 454 ms | 77 ms |
| strasse | 372 ms | 55 ms | 434 ms | 75 ms |
| bjork | 370 ms | 55 ms | 423 ms | 71 ms |

The folded names make the copy larger: 169 MB instead of 134 MB on the device, and 13 to 22
seconds for the first one. A phone was not measured.

## Lists of the whole library (build 48)

Ships as 0.7.0 (48). Needs a server that reports `library.windows` in `/health`; with
`library.changes` too, the lists come from the copy on the device. With an older server the
lists stay as they were: pages that grow while scrolling, and "#" behind Z.

- **Künstler, Alben, Titel** are complete from the start: their length is known, a row is read
  when it comes on screen, and a placeholder stands there until then. A queue still holds 500
  tracks: a tap on a row plays from there, *Zufall* takes tracks from the whole library.
- **Letters:** iPhone and iPad use the system's index in Künstler and Titel, and a bar beside the
  albums once the covers reach the top. Mac has the bar beside all three, and on Apple TV it
  takes the focus: right from a row, then up and down, and a click jumps. It shows when a list
  is sorted by a name and has more than three groups. "#" is first, other scripts ("…") last.
- **Order:** exactly the server's (docs/api.md, "Sort order"), from the copy and in windows.
- **New on Mac and Apple TV:** a page **Titel**, sorted by date added, title, artist or album, and
  the order of the album page.
- **What the server still answers:** favorites, an artist's and an album's tracks, and everything
  on Apple TV, in windows by position. The text filters "Alben filtern" and "Künstler filtern"
  use the copy since build 49.
- **Changes** of the library appear when the next sync brings them; a list that is open stays at
  its place. If a window does not arrive, the rows stay and **Erneut laden** asks again.

Measured like the copy (250,000 tracks, server 60 ms away, Debug build with optimisation). "First"
is the first opening after the start, the slowest of five:

| Opening | iPhone 17 simulator before | after | first | Mac before | after | first |
| :--- | ---: | ---: | ---: | ---: | ---: | ---: |
| Alben | 12 ms | 24 ms | 176 ms | 77 ms | 73 ms | 80 ms |
| Künstler | 242 ms | 49 ms | 264 ms | 117 ms | 70 ms | 78 ms |
| Künstler, complete | 2,154 ms | 41 ms | 64 ms | – | – | – |
| Titel, newest first | 126 ms | 68 ms | 199 ms | – | 87 ms | 118 ms |
| Titel by title | 128 ms | 66 ms | 149 ms | – | 86 ms | 118 ms |
| Titel by artist | 112 ms | 64 ms | 125 ms | – | 88 ms | 106 ms |
| Titel by album | 128 ms | 74 ms | 121 ms | – | 97 ms | 103 ms |

"Before" showed the first page of 60 or 100 rows, "after" has all of them. Memory at the end of
the run: 51 MB on iPhone (before 49 MB) and 155 MB on the Mac (before 130 MB). On Apple TV each press of the remote
takes the same time anywhere in the list.

## Local copy of the library (build 47)

Ships as 0.7.0 (47). Needs a server that reports `library.changes` in `/health` (1.15.0-rc.2).
With an older server nothing changes: no request, no file, no setting.

- **What it is:** one SQLite file per server and account with every artist, release and track as
  `GET /library/changes` delivers them (docs/api.md, "Keeping a copy"). No music, no covers, and
  nothing that belongs to an account (favorites, playlists, history).
- **First copy:** runs in the background while the app is used as before; the library page shows
  its progress. An interruption goes on behind the last stored page. In Low Data Mode it waits
  for another network or for **Jetzt laden**; changes are fetched in Low Data Mode too.
- **Afterwards:** only changes, at the start, on return to the app, when the library is
  refreshed, and every 15 minutes while the app is open.
- **If the server no longer knows the cursor** a new copy is fetched, and the old one stays in
  use until the new one is complete. An expired session keeps the copy and the cursor.
- **Settings:** **Bibliothek auf diesem Gerät** (Mac: **Konto → Bibliothek auf diesem Mac**) with
  state, contents, size, duration of the first copy and **Jetzt abgleichen**.
- **Sign-out** deletes the copy. A second account or server replaces the first one's copy.
- **Apple TV** keeps none and asks the server.

Measured with 250,000 tracks, 30,000 albums and 2,500 artists, server 60 ms away, Debug build
with optimisation, iPhone 17 simulator on an Apple M5: 13 seconds for the first copy, at most
53 MB of memory meanwhile, 134 MB on the device. A phone was not measured; it will take longer.

The lists use the copy since build 48, the search since build 49.

## Apple TV now playing and visible playback (build 46)

Ships as 0.6.3 (46). Works with every server version; no new server request. iPhone, iPad
and Mac only change in the connection messages.

- **Jetzt läuft on Apple TV:** full screen over the tabs, led by a large cover on a blurred,
  darkened copy of it. Where the queue plays from ("Aus: …", or the radio), the title in large
  type on up to two lines, the artist and the album as links to their pages (when the library
  knows them), a scrubber with elapsed and remaining time, and the transport for the sofa:
  shuffle, previous, play/pause, next, repeat (off, queue, title) and favourite, white and
  lifted when focused, the active modes in the accent with a dot.
- **Seeking:** focus the scrubber (up from the transport); left and right seek 10 s, quick
  repeated presses or a held edge of the touch surface move 20, 30 and at most 60 s.
- **Secondary actions** sit lower and smaller: **Warteschlange** and **Lyrics**, then sleep
  timer, tempo, song radio, **Weniger davon** (with server 1.11) and **Weitere Aktionen**
  (playlist, handoff, artist exclusion). The line below names the focused icon, shows a
  confirmation, or says what plays next.
- **Panels:** Warteschlange and Lyrics open beside a smaller cover with title and progress. The
  queue keeps everything of before (autoplay, **Warteschlange leeren** with Rückgängig, **Als
  Playlist speichern**, filter, sections, long-press menu) and marks the playing title with
  moving bars. Lyrics are large lines; timed lyrics follow the song and a line can be chosen to
  jump there. The Menu button closes a panel, then Jetzt läuft; playback continues.
- **Resting state:** after 10 s without input while playing, the controls fade; cover, title and
  progress stay. Any press, Menu included, brings them back without triggering a button. With
  Reduce Motion it only fades.
- **Opens by itself:** choosing a title, album, playlist, mix, radio or **Letzte Wiedergabe
  fortsetzen** opens Jetzt läuft. The next title, a continued radio, restoring and play/pause do
  not.
- **Visible everywhere:** while something is loaded, every page of every tab shows a bar at the
  bottom with cover, title, artist, moving bars, "Läuft"/"Pausiert" and the progress; it takes
  the focus below the content and opens Jetzt läuft. Playing rows (album, artist, playlist,
  search, queue, Zuletzt gehört) show the moving bars too.
- **Tabs:** Start, Bibliothek, Suche, Playlists and a gear for the settings. The Player tab is
  replaced by the bar and Jetzt läuft; Favoriten are in Bibliothek (as on iPhone). Nothing in the
  tab bar is cut off at 1920 × 1080.
- **Play/pause on the remote** works wherever the focus is; one press never toggles twice.
- **Connection messages (all devices):** a failed connection says what is wrong: no network, no
  server under this address, a server that does not answer, a certificate this device does not
  trust (a private certificate authority must be installed and fully trusted under Einstellungen
  › Allgemein › Info › Zertifikatsvertrauenseinstellungen), an expired certificate, HTTPS
  required, or an answer that is not from YTMDL. The app still never overrides certificate
  checks. Alert and dialog buttons on Apple TV show their label again (the white tint made them
  blank).

## Genre artwork and stability (build 45)

Ships as 0.6.2 (45). Works with every server version; no new server request.

- **Genre tiles with covers:** every genre tile and row shows covers of the genre's newest
  albums: Suche → Stöbern, **Deine Genres** in Für dich and on Start, the library's genre list,
  a pinned genre on Start, the statistics' top genres, the genre rows of Empfehlungen and a new
  header on the genre page. One cover, a pair or a 2 × 2 mosaic under a dark scrim (white name
  at 4.5:1 or more); the genre's own colour while covers load and when it has no albums. Fixed
  proportions, covers fade in (instantly with Reduce Motion).
- **How they load:** `GET /library/releases?genre=…&limit=4&sort=recent` per genre, only while
  its tile is on screen, at most four at a time, each genre once per session (again after a pull
  to refresh), owned by the model so a rebuilt view never cancels it. The genre → album mapping
  is remembered per account and server (up to 400 genres), so tiles show their covers right away
  on the next launch; the genre page's first albums also serve its tile.
- **Covers in general:** every server cover is fetched once per session and decoded off the
  main thread at the size it is shown (the API session has no URL cache, so covers used to be
  fetched and decoded again whenever a row scrolled back in). Large JSON answers decode off the
  main thread too.
- **Audio session:** category and activation run on their own queue instead of the main thread,
  in order (a stop's deactivation before the next start, playback only after activation); calls
  and alarms pause playback and it goes on afterwards when the system says so.
- **Confirmations** (`app-notice`) sit at the bottom above the mini player and the tab bar (iPad:
  above the floating mini player), so they never cover the back button of a pushed page.
- **Light mode:** the secondary buttons and action tiles of album, artist, playlist and mix pages
  have a visible fill.
- **Stability:** see HANDOFF.md "Build 45" for the list of fixed races (stuck statistics
  skeleton, cancelled Start loads read as "Keine Verbindung", radio top-ups overwriting a newer
  station, lifted exclusions coming back, foreground refresh of the daily mixes).

## Server 1.11 listening features (build 44)

Ships as 0.6.1 (44). Uses the server 1.11 contract in `docs/features/listening.md` and only
what `GET /health` lists under `features`; read on connect and on every return to the
foreground. A server without `features` (1.10.1) keeps the build 43 behaviour, never gets the
new requests and shows one hint under Einstellungen → Verbindung. Apple TV and Mac are unchanged
apart from the server radio stations and mixes they share with iPhone.

- **Radio (`radio.station`):** song, artist, album and genre radio and the top-ups come from
  `GET /library/radio/station` (50 titles to start, 12 per top-up, the cursor and nonce of the
  station, `exclude` with what is queued and was played). The server names the station. Without
  the feature: as in build 43.
- **Mixes (`mixes.*`):** `tz` with the device's time zone; artist mixes show the artist's picture
  (or monogram) and link to the artist; decade and time-of-day eyebrows; **Favoriten-Mix** and
  **Vergessene Favoriten**; sections follow the server's `group`.
- **Deine Statistik (`history.stats`):** from Für dich ("Dein Hören"), Einstellungen → Dein Hören,
  and as the optional Start section or pin **Statistik**. Woche/Monat/Jahr/Gesamt; totals with
  "ca." listening time; Swift Charts plays per day or month; top titles, artists, albums and
  genres with proportional bars (two columns on iPad); **Top-Titel abspielen**, **Als Playlist
  speichern**; a note when the history begins inside the window or plays have no time; loading,
  empty and "Erneut laden" states.
- **Lyrics search (`search.lyrics`):** a **Liedtexte** group in Suche (three rows, "Alle
  anzeigen"), the matching words bold; tapping plays the title, the menu is that of a title row.
- **Empfehlungen steuern (`listening.preferences`):** **Weniger davon** (title menus, player;
  in the player a mix or radio skips the title), **Künstler/Genre nicht mehr vorschlagen** (title,
  artist and genre menus). Optimistic with **Rückgängig** in the banner and rollback when the
  server refuses; upcoming mix, radio and autoplay titles that match leave the queue, titles the
  listener queued stay. The **Empfehlungen** page lists and lifts exclusions.

## Für dich, radio everywhere and Start anpassen (build 43)

Ships as 0.6.0 (43); the server API is unchanged (1.10.1 is enough). Apple TV and Mac keep
their screens; the queue headings of a radio ("Radio: …", "Mehr aus diesem Radio") apply there too.

- **Für dich (iPhone/iPad):** `GET /library/mixes` grouped by `MixGroup`: **Für dich gemacht**
  (genre mixes, In Dauerschleife), **Entdecken** (Wiederentdecken, Noch nicht gehört, Neu in der
  Mediathek), **Rückblick**, and **Weitere Mixe** for kinds or groups this version does not know.
  A server `group` wins over the kind. The first mix is a large card with its own play button.
  **Deine Genres** (genres of the genre mixes first) open the genre page; **Deine Top-Künstler**
  ranks artists by plays in `GET /history?sort=frequent`, each opens its page or starts its radio.
  Reached from "Alle" on Start's mixes and from the **Für dich** quick tile.
- **Mix page:** Abspielen, Zufall, Einreihen, Als Playlist speichern and now **Offline**; the
  "…" menu pins the mix to Start.
- **Radio:** track rows and their context menus (**Radio starten**), the player's "…" menu
  (**Radio zu diesem Titel**), the album page's "…" menu (**Album-Radio starten**), the artist
  page's **Radio** tile, the genre page's **Genre-Radio starten** and "Für dich". The queue is
  replaced by the seed and the radio's titles minus the session's played titles, named
  "Radio: …" (queue header, player title line, radio symbol and VoiceOver label in the mini
  player), and topped up with 12 new titles whenever two or fewer remain, also with autoplay
  off. A banner confirms the start. How each radio is seeded: see HANDOFF.md, build 43.
- **Start anpassen:** at the end of Start and under Einstellungen → Darstellung. Shown sections
  with drag handles and a minus, hidden ones with a plus; VoiceOver offers "Nach oben"/"Nach
  unten". Optional sections: Entdecken, Deine Top-Künstler, Deine Genres, Favoriten (first 20
  favorites) and Playlists. **Zurücksetzen** restores the defaults and unpins everything.
- **Pinned tiles:** **An Start anheften** / **Von Start lösen** in the menus of playlists,
  albums, artists, mixes, genres, favorites and in quick-access tiles; up to eight. Pinned tiles
  lead quick access; favorites, Für dich, mixes and playlists fill the rest. A pinned playlist
  that was deleted or a mix not offered today stays hidden.
- **Weiterhören and Wieder einsteigen:** Start's one large card resumes a paused queue (or the
  saved one) with its source and progress; **Wieder einsteigen** lists the last twelve albums,
  playlists, mixes, artists, radios and favorites started on this device.
- **Storage:** `HomeLayout` (version 1) and `RecentSources` in `UserDefaults` per server and
  account, read tolerantly: unknown sections and pins are dropped, new sections join at their
  default place.

## iPhone and iPad polish (build 42)

Ships as 0.5.3 (42); the server API is unchanged. Apple TV and Mac are unchanged apart from
the German system texts.

- **Titles:** Start, Bibliothek and Playlists show their own large title right under the status
  bar (the empty navigation bar row above it is gone); pushed copies of these pages keep the
  bar and its back button. The Start greeting wraps or shrinks instead of truncating.
- **Tabs:** Start, Bibliothek, Playlists and Suche. **Einstellungen** opens from the gear next to
  the Start greeting; the iPad sidebar keeps its entry.
- **Bottom edge:** section titles of album, artist, search and Künstler pages are rows, not
  pinned headers, so nothing reads below the tab bar's hard edge on any page.
- **Consistency:** one row (48 pt cover, 6 pt insets, 16 pt margin) for titles, albums,
  artists, search results and the queue; one 12 pt radius for tiles, cards, action buttons
  and boxes; one section title style; "Als Nächstes spielen" and "Zur Warteschlange" in every
  menu; every failure offers **Erneut laden**.
- **Feedback:** "Als Nächstes spielen", "Zur Warteschlange" and "Zur Playlist hinzufügen" show a
  short banner (4 s) with a success haptic; a confirmed favourite taps lightly. Buttons and
  tiles shrink to 97 % when pressed (140 ms, ease-out); Start's shelves fade in from their
  placeholders. With Reduce Motion nothing moves; the banner only fades.
- **States:** placeholder rows while a mix, search or artist filter loads; German empty states
  ("Keine Treffer für …"); the app declares German as its language, so system texts (back
  button, search field, empty results) are German whatever the device language.
- **Light appearance:** a UI test now captures Start, Bibliothek, an album page, the queue
  confirmation and the player in light mode.

## iPhone and iPad library, album, artist and playlist pages (build 41)

Ships as 0.5.2 (41); the server API is unchanged (the album page also asks
`GET /library/releases/{id}` for its type and artist, and `GET /library/releases?artist_id=…`).
Apple TV and Mac keep their pages.

- **Bibliothek** starts with six tiles (Favoriten, Künstler, Titel, Genres, Offline, Playlists),
  then **Alben**: sort (Zuletzt hinzugefügt, Titel, Künstler, Jahr; the server sorts, so it
  holds for the whole library) and grid/list are remembered on the device. A filter field asks
  the server (title and artist), genre chips filter in place. While the first page loads the
  grid shows placeholders; a failed load keeps **Erneut laden**. More albums load as you
  reach the end. Margins are 16 pt like Start.
- **Album page:** the cover is the page's one large element, then title, the artist as a link,
  type · year · titles · length, **Abspielen** and **Zufall**, and one row with **Favorit**
  (all titles), **Offline**, **Einreihen** (Als Nächstes spielen / Zur Warteschlange) and
  **Playlist**. Titles are numbered (by disc when there are several), the playing one shows the
  moving indicator. **Mehr von …** at the end. The title moves into the bar once it scrolls away.
- **Artist page:** round picture (or a monogram on a colour of the name), play and shuffle,
  **Beliebte Titel** (play history, else the first titles), **Alben** by year with a sort
  menu, **Singles & EPs** apart, then all titles.
- **Künstler:** all artists A–Z in sections with the system's index, round pictures, a filter
  that asks the server. Pages of 120 load in the background while the list is shown.
- **Titel** (all titles, sortable) and **Genres** (each opens its albums) are new.
- **Playlists:** no slogan; filter and order on top, **Neue Playlist** as the first row, then
  each playlist with its cover mosaic, count and length; a smart playlist gets a small sparkle.
  The playlist page uses the album header; queue and offline moved from "…" into its action row.
- **Track rows** everywhere on iPhone and iPad: swipe right for **Als Nächstes**, left for
  **Warteschlange** (and **Entfernen** in a manual playlist); the context menu and "…" use the
  queue's labels.
- Relative dates and times are German whatever the device language ("vor 3 Tagen", "15:04").
- iPad: pages stop at a readable width and centre; the header puts the cover beside the text.

## iPhone and iPad player and queue (build 40)

Ships as 0.5.1 (40); the server API is unchanged. Apple TV and Mac keep their players.

- **Jetzt läuft** is one column of at most 480 pt, so the iPad cover stops at 420 pt. The
  cover is the one large element: it steps back while paused and springs forward on play
  (still with Reduce Motion) over a blurred, veiled copy of the artwork (off with **Player-Farben
  aus dem Cover**). Below it are:
  - title and favourite; the artist opens their page, and with several artists you choose one.
    **Zum Album** and **Zum Künstler** are in the "…" menu, found by name in the library.
  - a scrubber that grows while dragged and seeks once on release, with elapsed and
    remaining time. VoiceOver adjusts it in 10-second steps.
  - transport with 80/64/44 pt targets. Shuffle and repeat show their state by colour and a
    dot; shuffle is a mode now and restores the context's order when turned off.
  - volume and AirPlay. Device volume on a device; the simulator, which draws no system
    slider, shows the player's own volume.
  - a row for **Liedtext** (in place of the cover), **Schlaf-Timer**, **Werkzeuge** and
    **Warteschlange**, with a dot on the ones that are on.

  At default text size nothing scrolls; larger text shrinks the cover first, then scrolls.
  Drag down or **Schließen** closes it. Haptics on play/pause, skip and favourite.
- **Warteschlange** is a sheet (half or full height):
  - **Zufall**, **Wiederholen** and **Autoplay** at the top, then the filter.
  - sections **Jetzt läuft**, **Als Nächstes**, **Weiter aus: …** and **Ähnliche Titel**;
    already played titles are behind **Zuvor gespielt anzeigen**. The current title has a
    moving indicator.
  - tap to jump; drag to reorder within a section (or **Reihenfolge ändern**); swipe to
    remove or to play next. The context menu and "…" offer **Als Nächstes spielen**, up/down,
    playlist, favourite, offline and remove.
  - **Nächste leeren** and **Leeren und stoppen** with **Rückgängig**, and an empty state.
- **Mini player:** cover, title and artist, play/pause, next and a thin progress line; tap or
  swipe up opens the player. iPad uses it too, on a floating bar of at most 640 pt.

## iPhone search, navigation and Start (build 39)

Ships as 0.5.0 (39); the server API is unchanged (Start also asks `GET /history?sort=frequent`).

- **Suche** is the system search tab with the field always shown under the title; choosing the tab
  again puts the cursor in it, scrolling hides the keyboard. Results appear while typing
  (from two characters, 250 ms pause) as **Top-Treffer**, **Titel**, **Alben**, **Künstler**
  and **Playlists** (the loaded playlists, searched on the device), each with its count and
  **Alle anzeigen**. A title plays with the results as its queue. Before typing:
  **Zuletzt gesucht** (ten per account and server, removable) and **Stöbern**, a genre grid
  that opens the Bibliothek filtered by that genre. Loading, no results and errors with
  **Erneut versuchen** have their own states. Offline browsing keeps its local search.
- **No player button in the bars:** the mini player opens the player (tap or swipe up);
  without playback Start offers **Weiterhören**. Choosing the shown tab again returns to
  its first page.
- **Start:** the title greets by time of day. A grid of up to six entries comes first
  (Weiterhören for the saved queue, Favoriten, the first mixes, playlists), then shelves
  **Deine Mixe** (with **Alle**), **Zuletzt gehört**, **Neu in der Mediathek** (with
  **Alle**) and **Am meisten gehört**. Shelves show placeholders while loading and their own
  error with retry; at accessibility text sizes the grid uses one column. Künstler and
  Offline are reached from the Bibliothek.

## Apple TV sound and queue filter (build 37)

Added on top of build 36; it uses the server API of v1.10.x unchanged. It ships as 0.4.3 (37).

- **Klang & Wiedergabe on Apple TV**: **Optionen** has a **Klang** section that opens the
  iPhone's sound settings for the remote. **Sleep-Timer** (all choices, with the time left
  while a minute timer runs), **Tempo** (0.5× to 2×), **Überblendung** (0–12 s),
  **Albentitel ohne Überblendung**, **Nächsten Titel vorladen**, **Schneller
  Abspielstart**, **Automatisch weiterspielen**, **Lautstärke-Normalisierung** with its
  status and **Lautheit erneut prüfen**, and the equalizer: **Equalizer aktivieren**,
  **Klangprofil**, the ten bands and **Vorverstärkung** (in 1 dB steps), **Automatischer
  EQ-Pegelschutz** and **Klang zurücksetzen**. tvOS has no slider, so each value opens a list
  of its choices (−/+ buttons inside a settings row cannot take the remote's focus). The bands appear only while
  the equalizer is on. The settings use the same player and the same stored values as the
  other platforms; the audio processing tap and time-pitch algorithms run on tvOS too.
- **Player on Apple TV**: under the transport, **Sleep-Timer** (shows the time left),
  **Tempo** and **Titel-Aktionen** (**Song-Radio starten**, **Zur Playlist hinzufügen**)
  menus. Repeat cycles off, queue and this title like on the iPhone. The large "Player"
  title is gone; it overlapped the queue panel when that scrolled (the tab bar names the tab).
- **Queue filter on Apple TV**: **Warteschlange filtern** above the titles, the same filter
  as on the iPhone (title, artists, album). Selecting it opens the keyboard; **Filter
  leeren** shows everything again. Rows keep their place in the queue, so the long-press
  menu edits the title that is shown; after removing one, focus moves to the next shown
  title. **Warteschlange leeren** still removes all upcoming titles, as **Nächste leeren**
  does on the iPhone, and **Rückgängig** brings them back.
- **More in the queue menu on Apple TV**: every title also offers **Zur Playlist
  hinzufügen** and **Zu Favoriten hinzufügen**/**Aus Favoriten entfernen** while online.
- **History and handoff on Apple TV**: **Optionen** also has the iPhone's **Hörverlauf &
  Übergabe** settings (local history, server sync, clearing, **Wiedergabe von anderem Gerät
  prüfen** and **Wiedergabe hier fortsetzen**); **Wiedergabe übergeben** is in the player's
  **Titel-Aktionen**.
- **Not on Apple TV**: the visualizer (there is no cover-overlay player on TV) and offline
  music (see WEB-PARITY.md for why tvOS has no offline catalogue).

Review on Apple TV with the remote: **Optionen → Klang & Wiedergabe**, set a 15-minute
sleep timer and watch the time left; set tempo 1.25× and listen; raise **Überblendung** to
6 s and let a title run out; turn on the equalizer, choose **Mehr Bass**, then
change one band and see **Eigener Klang**. In **Player**, open the sleep and tempo menus,
filter the queue for an artist and long-press a shown title to play it next.

## Apple TV and undo (build 36)

Added on top of build 35; it uses the server API of v1.10.x unchanged. It ships as 0.4.2 (36).

- **Für dich on Apple TV**: the first mix row on **Start** ends with an **Alle Mixe** card.
  It opens a grid of all mixes of the day, "Dein Mix 1…n" first, then the mixes from
  listening, each a focusable cover card with label, title and track count. Select opens
  the mix page; a long press offers **Abspielen** and **Zufällig abspielen**, as on Start.
  Loading, no mixes yet, a server without mixes and errors each have their own state;
  errors and the empty state offer **Erneut laden**.
- **Editing the queue on Apple TV**: in **Player**, a long press on an upcoming title
  offers **Als Nächstes abspielen**, **Nach oben**, **Nach unten** and **Aus
  Warteschlange entfernen**, only where they apply. The playing title and titles already
  played have no menu. Focus stays on the moved title, or on the title that took the
  removed one's place. **Warteschlange leeren** removes the upcoming titles (the current
  one keeps playing); **Als Playlist speichern** saves the queue (needs a connection).
- **Rückgängig after clearing the queue** (all platforms), like the web's toast: after
  **Leeren und stoppen** or **Nächste leeren** a small bar (iPhone/iPad at the bottom of
  the player, Mac at its top) or, on Apple TV, a focused button in the queue panel offers
  **Rückgängig** for ten seconds. It restores the removed titles with their sections and
  the started context; after a full clear the title returns at its position and plays
  only if it was playing. Starting or queuing something else ends the offer; similar
  titles that autoplay appended in the meantime make way for the restored ones.
- **Sorting a mix** (all platforms), as on the web's mix page: **Sortieren** offers the
  mix order, title, artist, album, duration or track number, ascending or descending.
  Playing and **Als Playlist speichern** follow the shown order. On iPhone, iPad and Mac
  it sits in the toolbar, on Apple TV above the titles.

Review on Apple TV with the remote: open **Start**, move to the end of **Deine Mixe** and
open **Alle Mixe**; move through the grid and long-press a mix to play it. In **Player**,
long-press upcoming titles to move them up and down, play one next and remove one, and
check where focus lands. Choose **Warteschlange leeren**, then **Rückgängig**. On a phone:
**Leeren und stoppen**, then **Rückgängig** within ten seconds; sort a mix by artist and
play it.

## Rest of the listening parity (build 35)

Added on top of build 34; it uses the server API of v1.10.x unchanged. It ships as 0.4.1 (35).

- **Autoplay like web 1.10.1**: each top-up appends at most `PlaybackQueue.autoplayBatch`
  (12) similar titles and leaves out titles already in the queue and the last 200 titles
  played in this session (`SessionPlayHistory`). The session belongs to one account on one
  server and starts over when either changes. When the lookahead (two titles left) is
  reached again, the next batch is requested. A song radio the user starts keeps its full
  list; the fallback radio after a queue that already ended is limited like a top-up.
- **Queue origins survive a restart**: the saved queue (same account and server binding as
  before) stores each entry's origin and the started context, so **Letzte Wiedergabe
  fortsetzen** shows the same sections and autoplay seeds from the right title. Queues saved
  by build 34 or earlier have no origins and restore as a plain context, as before. Offline,
  only titles with a local file return, each with its own origin.
- **Mix als Playlist speichern** on the mix page (iPhone, iPad, Mac, Apple TV): the existing
  playlist sheet with the heading "Mix als Playlist speichern" and the suggested name
  "{Mix} · dd.mm.yyyy", using the same create and bulk-add calls as saving the queue.
  Success shows a row that opens the new playlist; errors stay in the sheet. Without a
  connection the button is disabled and a note explains why. There is no mix menu
  elsewhere in the app, so nothing else gained the action.
- **Apple TV**: a **Start** tab (now the first tab) with Weiterhören, the day's mixes as
  focusable cover cards (long press plays), **Zuletzt gehört** and **Neu in der Mediathek**;
  the mix page has a large cover and a row of focusable actions. The player's queue panel
  shows the sections and the **Automatisch weiterspielen** switch.

Review on a phone: play a mix to its last two titles with autoplay on and check that
**Ähnliche Titel** grows by at most 12 and never repeats what you already heard; quit the
app, reopen, choose **Weiterhören** and check the sections are unchanged; save a mix as a
playlist and open it. On Apple TV: open **Start**, move through the shelves with the remote,
open a mix, play and shuffle it, and check the queue sections and the autoplay switch in
**Player**.
## Listening parity with web 1.10 (build 34)

Added in [PR #108](https://github.com/Der-Felix/ytmdl/pull/108); it uses the server API of
v1.10.0 unchanged. It ships as 0.4.0 (34).

- **Plays and skips** follow `frontend/src/lib/audio/listeningTracker.ts`: a play counts
  after min(30 s, half the duration ÷ tempo) of actual playing time, once per start.
  Moving on actively (next, previous to another title, choosing a queue entry, starting
  something else) after at least 2 s and before that threshold is a skip, unless the
  title stood paused for more than three minutes. Natural ends, failed titles and staying
  on the same title are never skips. Unlike the web, plays and skips of local files are
  queued and sent later, so offline listening shapes the mixes too. The local "recently
  played" list and automatic offline caching still record after one second.
- Events wait in the existing account- and origin-scoped queue (`ListeningHistory`) and
  keep their event ID across retries. A definite refusal of one event (for example 404
  from a server without skips) drops it instead of blocking later events.
- Each Start section loads on its own and never raises an alert. A server without mixes or
  history hides those sections; an unreachable server shows a hint to the saved music.
- In build 34 tvOS kept its tab layout without a Start screen and its queue panel had no sections; build 35 adds both (see above).

Review on a phone: open **Start** and check mixes, **Alle Mixe**, a mix page (play, shuffle,
queue), **Zuletzt gehört** and the artist page's **Am meisten gehört**. Play a title for
10 s and skip it, play another for more than 30 s, then check the web's mixes/history
reflect it after a day's recomputation. Repeat in airplane mode with saved music, then
go online and refresh: the queued events are sent once. In the player, queue a title with
**Als Nächstes** and an album with **Zur Warteschlange** and check the sections; with
**Automatisch weiterspielen** on, **Ähnliche Titel** appear when two titles remain.

## Player access review (build 26)

1. Start a track. The mini-player must remain above the tab bar on Start, Search, Library, Playlists and Settings, including opened playlists.
2. Tap its cover/title to open **Jetzt läuft**. Seeking and transport controls are visible; **Werkzeuge** opens EQ, transitions, timer, tempo and visualizer settings.
3. Close the player and change tabs. The queue is retained. Before starting music, the **Player** toolbar button opens the empty player instead of forcing playback.
4. The iPhone and iPad regression tests seed a paused queue using a loopback fixture, without creating an audio item or playing test sounds. Real codecs, AirPlay and background audio still need device review.

## Offline review on a phone

1. Sign in to your server. On a track's actions choose **Offline speichern**;
   an album/artist/favorites also has a download toolbar action. For playlists,
   choose **Playlist (…) → Offline speichern**.
2. Open **Start → Offline** (also reachable from Library or Settings). The
   **Sammlungen** view groups saved playlists, favorites, albums and artists. Wait
   until the card says all intended tracks are offline; open it to inspect titles
   and cached covers. Cover/lyrics sidecars arrive separately when available.
3. Verify the playlist's original order. Try **Sortierung** (title, artist, album,
   date) and search for an artist or a nonexistent title. Return to the overview
   and choose **Alle Titel** for individually saved/legacy downloads. The all-title
   sort preference persists. Refresh synchronization is optional while online;
   it downloads newly resolved members, preserving earlier local files.
4. Turn on airplane mode. Play a downloaded title, seek and skip between downloaded
   titles. Quit and reopen the app. From the connection screen choose
   **Offline-Musik öffnen**, then your saved account. This path requires no login
   request, keychain token or reachable server; it displays only local music.
5. Online again, sign in and refresh the library. Pending listening events use the
   same account and stable event IDs. Server sync and local recording can be disabled.
6. Removing a local copy affects only the device. Logout can optionally remove this
   account's offline music; otherwise audio and metadata remain locally accessible
   through the offline picker. This is explained in Settings.

## Bounds and limitations

- A collection action snapshots at most 500 tracks; a device stores at most 10,000
  records. Music budget is 1–128 GiB (8 by default), shared across saved accounts;
  individual audio files are capped at 256 MiB. Covers/metadata require additional
  space. Pinned downloads are never automatically evicted; played-cache eviction
  excludes current/prepared titles. Downloads beyond available budget fail visibly.
- Transfers are serialized and redirect-free. The iOS background daemon schedules
  work; force-quitting can interrupt it. Missing tasks become paused and require
  authenticated retry. Paused live tasks resume; lost/interrupted tasks start again,
  without persisting credential-bearing resume blobs. Wi-Fi settings apply to new
  transfers. Cached files take precedence over streaming, including next-track preload.
- Offline mode has local search/collection filters, playback and sound settings.
  Server playlist mutations, recommendations and device-transfer calls require online
  sign-in. It never presents a saved account as proof of current server authorization.
- Header/container checks reject HTML, unsupported containers, wrong origins and
  oversized files. They are not a decoder certification. Real codecs, background
  completion after suspension, interruption behavior and airplane-mode playback still
  need physical-device qualification. No library audio is re-encoded or downloaded
  from an external provider by the client.
- Adjacent album tracks skip crossfade; sample-perfect gapless playback is **not**
  promised. Loudness normalization uses the existing server analysis and cached offline
  measurements; missing or invalid measurements bypass normalization. EQ headroom is
  separate. Acoustic recommendations require separate analysis. Radio uses the existing
  server metadata-based implementation, not Plex's sonic database.
- Spotify's catalog, podcasts/audiobooks, social network, Jam, commercial AI DJs and
  proprietary Spotify Connect/Plex integrations are not part of this self-hosted client.
  CarPlay requires Apple's approved audio entitlement; Siri/Shortcuts, live
  playback widgets, Live Activities and Apple Watch remain separate work.

## Widgets and collection design review (build 30)

1. Open a playlist or favorites. The cover, title and readable duration share one
   header. **Abspielen** and **Zufall** have equal width and at least 52 points of
   height. At accessibility text sizes they stack vertically. Empty collections
   disable both actions. **Playlist (…)** groups download, edit, add, reload and
   confirmed deletion instead of scattering actions across the toolbar.
2. Add **YTMDL → Deine Musik** from the system's Home Screen widget gallery. The
   small widget opens the player; the medium widget also opens favorites/playlists.
   The app does not place widgets automatically. Add a YTMDL accessory from the
   Lock Screen widget gallery to open the player after the system unlocks.
3. Opening a widget never starts music. If signed out, authenticate in the app;
   the pending destination is then opened. Widgets have no server requests,
   session tokens, shared account state, or App Group. They are entry points,
   not current-track displays or replacement system Now Playing controls.
   In explicitly opened offline mode, collection shortcuts retain the local
   saved-music overview; the player shortcut opens the local player.
4. Review the actual system widget gallery, light/dark/tinted rendering and Lock
   Screen on a physical device. Compilation and app deep-link tests do not
   establish system widget appearance or placement on that device.

## Verification

All local verification must remain silent; do not run the audible AVPlayer audio
suite on the user's speakers. The full support target is compiled. CPU/state tests
cover queue/history isolation, LRC parsing and the handoff wire payload. Isolated
file tests cover reboot persistence, symlink/error-page rejection and account-safe
removal. A loopback-only test additionally downloads synthetic silent WAV bytes,
cover and lyrics, then inspects an AVPlayerItem local URL **without playback**.

Run the bounded loopback test with the provided fixture in a separate terminal:

```sh
python3 apple/Scripts/fixture-server.py --port 59583
YTMDL_OFFLINE_FIXTURE_URL=http://127.0.0.1:59583 swift test --package-path apple \
  --filter 'offline|timedLyrics|deviceHandoff|listeningQueue'
```

The iPhone UI test `testMobileHomeDownloadsAndSoundSettingsWithoutPlayback`
checks Home → album download → Offline → sound settings without playing.
Normal fixture transfers use an isolated ephemeral session and private temporary
store, never the production background session or user offline store.

Sources used for the design: [Apple background downloads](https://developer.apple.com/documentation/foundation/downloading-files-in-the-background),
[Apple CarPlay entitlements](https://developer.apple.com/documentation/carplay/requesting-carplay-entitlements),
[Spotify offline listening](https://support.spotify.com/ly-en/article/listen-offline/),
[Plexamp overview](https://www.plex.tv/en-gb/plexamp/),
[Plex sonic analysis](https://support.plex.tv/articles/sonic-analysis-music/).

## Web parity audit (build 32)

See [WEB-PARITY.md](WEB-PARITY.md) for the complete listening-feature inventory,
closed gaps and explicit remaining differences. Build 32 adds occurrence-safe queue
reordering, insert-next, mobile queue filter/save/clear, measured normalization, Mac
offline browsing and synchronized lyrics, and the missing 45-minute/1.75× choices.
Advanced web DSP, reversible shuffle and tvOS parity remain open; this preview is
not a complete web-parity or hardware-qualified stable release.
