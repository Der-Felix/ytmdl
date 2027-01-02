//! Finding music at the providers: search, artist and release.

use js_sys::{Array, JsString, Object};
use serde_json::{Value, json};
use wasm_bindgen_futures::spawn_local;
use yew::prelude::*;

use super::{
    icons::icon,
    live::{use_alive, use_events, use_fetch},
    replace, set_title,
    ui::{
        Cover, DownloadButton, Modal, SearchField, badge, busy_icon, checkbox, empty, failure,
        rows, tiles,
    },
    util::*,
};
use crate::api;

/// The filter keys in the order they are offered, and whether the server
/// selects them by default.
const FILTERS: [(&str, &str, bool); 6] = [
    ("albums", "album", true),
    ("singles", "single", true),
    ("eps", "ep", true),
    ("live", "live", false),
    ("compilations", "compilation", false),
    ("remixes", "remix", false),
];

/// The order release groups appear in on the artist page.
const GROUPS: [&str; 6] = ["album", "ep", "single", "live", "compilation", "remix"];

fn from_provider(provider: &str) -> String {
    if provider.is_empty() {
        String::new()
    } else {
        format!("?provider={}", api::encode(provider))
    }
}

fn source_id(v: &Value) -> &str {
    or(s(v, "source_id"), s(v, "id"))
}

/* --------------------------------------------------------------- discover */

#[derive(Properties, PartialEq)]
pub struct QueryProps {
    pub query: String,
}

#[component(Discover)]
pub fn discover(props: &QueryProps) -> Html {
    let query = props.query.trim().to_owned();
    html! {
        <>
            <header class="dl-stack">
                <div>
                    <h1>{"Suche"}</h1>
                    <p class="muted">{"Künstler und Alben suchen oder einen Link einfügen."}</p>
                </div>
                <SearchField query={props.query.clone()} focus={query.is_empty()} />
            </header>
            if query.is_empty() {
                <div class="card">{empty("search", "Wonach suchst du?",
                    "Gib den Namen eines Künstlers ein — oder füge einen Link von Deezer, Spotify, YouTube Music oder YouTube ein.", html! {})}</div>
            } else if looks_like_address(&query) {
                <Address key={query.clone()} query={query.clone()} />
            } else {
                <Results key={query.clone()} query={query.clone()} />
            }
        </>
    }
}

/// Resolves a pasted address and moves on to what it points at. The server
/// does it, because only it can look up the channel behind a handle.
#[component(Address)]
fn address(props: &QueryProps) -> Html {
    let found = use_fetch(format!("/resolve?url={}", api::encode(&props.query)));
    let target = found.data().and_then(|data| {
        let area = match s(data, "kind") {
            "artist" => "artists",
            "release" => "releases",
            _ => return None,
        };
        Some(format!(
            "/{area}/{}{}",
            api::encode(s(data, "id")),
            from_provider(s(data, "provider"))
        ))
    });
    use_effect_with(target.clone(), |target| {
        // Replaces the search, so going back does not bounce through it.
        if let Some(target) = target {
            replace(target);
        }
    });
    if let Some(error) = &found.error {
        html! {
            <div class="card">{empty("link", "Dieser Link lässt sich nicht öffnen", error, html! {
                <button type="button" class="dl-btn" onclick={found.reload().reform(|_| ())}>{icon("rotate-ccw")}{"Erneut versuchen"}</button>
            })}</div>
        }
    } else if found.loading() || target.is_some() {
        tiles("Link wird geöffnet", 4)
    } else {
        html! {
            <div class="card">{empty("link", "Einzelne Tracks lassen sich hier nicht öffnen",
                "Ein Track kann aus der Albumansicht heruntergeladen werden. Verwende den Link des Albums oder des Künstlers.", html! {})}</div>
        }
    }
}

#[component(Results)]
fn results(props: &QueryProps) -> Html {
    let found = use_fetch(format!("/search/artists?q={}", api::encode(&props.query)));
    if let Some(error) = &found.error {
        return failure(error, found.reload());
    }
    let Some(data) = found.data() else {
        return tiles("Suchergebnisse werden geladen", 5);
    };
    let artists = list(data);
    if artists.is_empty() {
        return html! {
            <div class="card">{empty("search", &format!("Keine Treffer für „{}“", props.query),
                "Prüfe die Schreibweise oder versuche einen anderen Namen.", html! {})}</div>
        };
    }
    html! {
        <section aria-label="Suchergebnisse" class="dl-stack">
            <p class="muted">{plural(artists.len() as i64, "Treffer", "Treffer")}</p>
            <div class="dl-tiles">{for artists.iter().map(artist_card)}</div>
        </section>
    }
}

fn artist_card(artist: &Value) -> Html {
    let (id, provider) = (s(artist, "id"), s(artist, "provider"));
    let genres: Vec<_> = list(&artist["genres"])
        .iter()
        .filter_map(Value::as_str)
        .filter(|g| !g.is_empty())
        .take(2)
        .collect();
    html! {
        <article class="card dl-card center" key={format!("{provider}:{id}")}>
            <Cover src={s(artist, "image_url").to_owned()} round=true />
            <a href={format!("/artists/{}{}", api::encode(id), from_provider(provider))}>{s(artist, "name").to_owned()}</a>
            if !genres.is_empty() { <p class="muted dl-small">{genres.join(" · ")}</p> }
            if n(artist, "popularity") > 0 { <p class="muted dl-small">{format!("Popularität {}", num(n(artist, "popularity")))}</p> }
            <p class="muted dl-small dl-end">{provider_label(provider).to_owned()}</p>
        </article>
    }
}

/* ----------------------------------------------------------------- artist */

#[derive(Properties, PartialEq)]
pub struct EntityProps {
    pub id: String,
    /// Empty when the address names none; the server then uses its default.
    pub provider: String,
    pub admin: bool,
}

#[component(Artist)]
pub fn artist(props: &EntityProps) -> Html {
    let id = api::encode(&props.id);
    let artist = use_fetch(format!("/artists/{id}{}", from_provider(&props.provider)));
    // Every type is asked for, so the page shows what exists rather than the
    // server's default selection.
    let releases = use_fetch(format!(
        "/artists/{id}/discography?{}{}",
        FILTERS.map(|f| format!("{}=true", f.0)).join("&"),
        from_provider(&props.provider).replace('?', "&"),
    ));
    use_effect_with(artist.data().map(|a| s(a, "name").to_owned()), |name| {
        set_title(name.as_deref())
    });

    if let Some(error) = &artist.error {
        return failure(error, artist.reload());
    }
    let known = releases.data().map(list);
    html! {
        <>
            if let Some(artist) = artist.data() {
                <header class="dl-hero">
                    <Cover src={s(artist, "image_url").to_owned()} round=true />
                    <div class="dl-stack dl-grow">
                        <div>
                            <h1>{s(artist, "name").to_owned()}</h1>
                            <p class="muted">{known.map_or("Alben werden geladen …".into(), tally)}</p>
                        </div>
                        <div class="dl-actions">
                            if let Some(releases) = known.filter(|r| !r.is_empty()) {
                                <Discography artist={artist.clone()} counts={GROUPS.map(|g| count(releases, g)).to_vec()} />
                            }
                            <Subscribe artist={artist.clone()} admin={props.admin} />
                        </div>
                    </div>
                </header>
            } else {
                {rows("Künstler wird geladen", 2)}
            }
            {match (known, &releases.error) {
                (_, Some(error)) => failure(error, releases.reload()),
                (None, _) => tiles("Diskografie wird geladen", 8),
                (Some([]), _) => html! {
                    <div class="card">{empty("disc", "Keine Alben", "Der Metadatenprovider liefert für diesen Künstler keine Alben.", html! {})}</div>
                },
                (Some(releases), _) => html! { {for GROUPS.iter().filter_map(|g| group(releases, g, &props.provider))} },
            }}
        </>
    }
}

fn count(releases: &[Value], kind: &str) -> i64 {
    releases
        .iter()
        .filter(|r| s(r, "release_type") == kind)
        .count() as i64
}

/// The counts under the name. Titles are only summed when every release knows
/// its own: the YouTube Music listing sends 0, and a sum would be invented.
fn tally(releases: &[Value]) -> String {
    if releases.is_empty() {
        return "Keine Alben gefunden".into();
    }
    let mut parts = vec![plural(releases.len() as i64, "Album", "Alben")];
    parts.extend(GROUPS.iter().filter_map(|kind| {
        let (one, many) = release_type(kind);
        Some(count(releases, kind))
            .filter(|c| *c > 0)
            .map(|c| plural(c, one, many))
    }));
    if releases.iter().all(|r| n(r, "track_count") > 0) {
        parts.push(plural(
            releases.iter().map(|r| n(r, "track_count")).sum(),
            "Titel",
            "Titel",
        ));
    }
    parts.join(" · ")
}

fn group(releases: &[Value], kind: &str, provider: &str) -> Option<Html> {
    let mut releases: Vec<_> = releases
        .iter()
        .filter(|r| s(r, "release_type") == kind)
        .collect();
    if releases.is_empty() {
        return None;
    }
    let locale = Array::of1(&"de".into());
    releases.sort_by(|a, b| {
        n(b, "year").cmp(&n(a, "year")).then_with(|| {
            JsString::from(s(a, "title"))
                .locale_compare(s(b, "title"), &locale, &Object::new())
                .cmp(&0)
        })
    });
    Some(html! {
        <section class="dl-stack" key={kind.to_owned()}>
            <h2 class="dl-section">{release_type(kind).1}<span class="muted">{num(releases.len() as i64)}</span></h2>
            <div class="dl-tiles">{for releases.into_iter().map(|r| release_card(r, provider))}</div>
        </section>
    })
}

fn release_card(release: &Value, provider: &str) -> Html {
    let (id, provider) = (source_id(release), or(provider, s(release, "provider")));
    let (year, tracks) = (n(release, "year"), n(release, "track_count"));
    let facts: Vec<_> = [
        (year > 0).then(|| year.to_string()),
        (tracks > 0).then(|| plural(tracks, "Titel", "Titel")),
    ]
    .into_iter()
    .flatten()
    .collect();
    let title = s(release, "title");
    html! {
        <article class="card dl-card" key={format!("{provider}:{id}")}>
            <Cover src={s(release, "cover_url").to_owned()} />
            <a href={format!("/releases/{}{}", api::encode(id), from_provider(provider))}>{title.to_owned()}</a>
            <p class="muted dl-small">{if facts.is_empty() { "Kein Erscheinungsjahr".into() } else { facts.join(" · ") }}</p>
            <div class="dl-end">
                <DownloadButton kind="release" compact=true label={format!("„{title}“ herunterladen")}
                    body={json!({"release_id": id, "provider": provider})} />
            </div>
        </article>
    }
}

#[derive(Properties, PartialEq)]
struct DiscographyProps {
    artist: Value,
    /// How many releases of each of GROUPS exist.
    counts: Vec<i64>,
}

/// Picks what a discography download covers. Codec and bitrate are absent on
/// purpose: the server always takes the best native stream.
#[component(Discography)]
fn discography(props: &DiscographyProps) -> Html {
    let settings = use_fetch("/settings".into());
    // The server's own default while the settings load or are out of reach.
    let skip_default = settings
        .data()
        .and_then(|d| d["skip_existing"].as_bool())
        .unwrap_or(true);
    let open = use_state_eq(|| false);
    let filter = use_state_eq(|| FILTERS.map(|f| f.2));
    let skip = use_state_eq(|| None::<bool>);
    let pending = use_state_eq(|| false);
    let error = use_state_eq(|| None::<String>);
    let alive = use_alive();

    let of = |kind: &str| {
        GROUPS
            .iter()
            .position(|g| *g == kind)
            .map_or(0, |i| props.counts[i])
    };
    let selected: i64 = FILTERS
        .iter()
        .zip(*filter)
        .filter(|(_, on)| *on)
        .map(|(f, _)| of(f.1))
        .sum();
    let nothing = !filter.contains(&true);
    let skipping = skip.unwrap_or(skip_default);

    let start = {
        // Reopening starts from the defaults, not from the last attempt.
        let (open, filter, skip, error) =
            (open.clone(), filter.clone(), skip.clone(), error.clone());
        Callback::from(move |_: MouseEvent| {
            filter.set(FILTERS.map(|f| f.2));
            skip.set(None);
            error.set(None);
            open.set(true);
        })
    };
    let close = {
        let open = open.setter();
        Callback::from(move |()| open.set(false))
    };
    let submit = {
        let chosen: serde_json::Map<_, _> = FILTERS
            .iter()
            .zip(*filter)
            .map(|(f, on)| (f.0.to_owned(), on.into()))
            .collect();
        let body = json!({
            "artist_id": props.artist["id"], "provider": props.artist["provider"],
            "release_filter": chosen, "skip_existing": skipping,
        });
        let (pending, error) = (pending.setter(), error.setter());
        Callback::from(move |_: MouseEvent| {
            let (pending, error) = (pending.clone(), error.clone());
            let (body, alive) = (body.clone(), alive.clone());
            pending.set(true);
            error.set(None);
            spawn_local(async move {
                match api::request("POST", "/downloads/artist", Some(body)).await {
                    Ok(_) if alive.get() => api::navigate("/downloads"),
                    Ok(_) => {}
                    Err(message) => error.set(Some(message)),
                }
                pending.set(false);
            });
        })
    };
    html! {
        <>
            <button type="button" class="dl-btn primary" onclick={start}>{icon("download")}{"Diskografie herunterladen"}</button>
            if *open {
                <Modal title="Diskografie herunterladen" on_close={close.clone()}
                    text={format!("Welche Veröffentlichungen von {} sollen geladen werden?", s(&props.artist, "name"))}>
                    <fieldset>
                        <legend class="dl-sr">{"Releasetypen"}</legend>
                        {for FILTERS.iter().enumerate().map(|(i, (_, kind, _))| {
                            let (found, checked, filter) = (of(kind), filter[i], filter.clone());
                            let change = Callback::from(move |on| {
                                let mut next = *filter;
                                next[i] = on;
                                filter.set(next);
                            });
                            checkbox(checked, found == 0, change, html! {
                                <>
                                    <span class="dl-grow">{release_type(kind).1}</span>
                                    <span class="muted dl-small">{if found == 0 { "keine".into() } else { num(found) }}</span>
                                </>
                            })
                        })}
                    </fieldset>
                    {checkbox(skipping, false, { let skip = skip.clone(); Callback::from(move |on| skip.set(Some(on))) }, html! {
                        <span><b>{"Bereits vorhandene Titel überspringen"}</b>
                            <span class="muted dl-small">{"Titel, die schon in der Bibliothek liegen, werden nicht erneut geladen."}</span></span>
                    })}
                    if let Some(error) = &*error { <p role="alert" class="error">{error.clone()}</p> }
                    <footer>
                        <button type="button" class="dl-btn ghost" onclick={close.reform(|_| ())}>{"Abbrechen"}</button>
                        <button type="button" class="dl-btn primary" disabled={nothing || *pending} onclick={submit}>
                            {busy_icon(*pending, "download")}
                            {if selected > 0 { format!("{} laden", plural(selected, "Album", "Alben")) } else { "Herunterladen".into() }}
                        </button>
                    </footer>
                </Modal>
            }
        </>
    }
}

/* ----------------------------------------------------------- subscription */

#[derive(Properties, PartialEq)]
struct SubscribeProps {
    artist: Value,
    admin: bool,
}

/// Whether the artist is watched, on the provider it was found on. Only
/// administrators change that; the server refuses everyone else.
#[component(Subscribe)]
fn subscribe(props: &SubscribeProps) -> Html {
    let artist = &props.artist;
    let found = use_fetch(format!(
        "/subscriptions?provider={}&artist_source_id={}",
        api::encode(s(artist, "provider")),
        api::encode(s(artist, "source_id"))
    ));
    let pending = use_state_eq(|| false);
    let error = use_state_eq(|| None::<String>);
    let current = found.data().and_then(|data| list(data).first()).cloned();
    let id = current.as_ref().map(|c| s(c, "id").to_owned());
    {
        // A run that ends elsewhere has to reach this button too.
        let patch = found.patch();
        use_events(id.clone(), move |event| {
            let syncing = match s(event, "type") {
                "subscription.sync.started" => true,
                "subscription.sync.completed" | "subscription.sync.failed" => false,
                _ => return,
            };
            if id.as_deref() == Some(s(event, "subscription_id")) {
                patch.emit(Box::new(move |body| {
                    body["data"][0]["syncing"] = syncing.into()
                }));
            }
        });
    }
    let act = {
        let (pending, error, patch) = (pending.setter(), error.setter(), found.patch());
        Callback::from(
            move |(method, path, body): (&'static str, String, Option<Value>)| {
                let (pending, error, patch) = (pending.clone(), error.clone(), patch.clone());
                pending.set(true);
                error.set(None);
                spawn_local(async move {
                    match api::request(method, &path, body).await {
                        Ok(subscription) => {
                            patch.emit(Box::new(move |body| body["data"] = json!([subscription])));
                        }
                        Err(message) => error.set(Some(message)),
                    }
                    pending.set(false);
                });
            },
        )
    };
    if found.loading() {
        return html! { <div class="dl-skeleton button" aria-hidden="true" /> };
    }
    if let Some(error) = &found.error {
        return html! {
            <div class="dl-stack">
                <p role="alert" class="error">{error.clone()}</p>
                <button type="button" class="dl-btn small" onclick={found.reload().reform(|_| ())}>{"Erneut versuchen"}</button>
            </div>
        };
    }
    let enabled = current.as_ref().is_some_and(|c| on(c, "enabled"));
    if !props.admin {
        return match current {
            Some(_) => html! {
                <span class={classes!("dl-badge", enabled.then_some("info"))} title="Abonnements verwaltet ein Administrator.">
                    {icon("bell-ring")}{if enabled { "Abonniert" } else { "Abo pausiert" }}
                </span>
            },
            None => html! {},
        };
    }
    html! {
        <div class="dl-stack">
            if let Some(current) = current {
                <div class="dl-actions">
                    <button type="button" class="dl-btn good" disabled={*pending}
                        title={if enabled { "Automatische Prüfung pausieren" } else { "Automatische Prüfung fortsetzen" }}
                        onclick={let path = subscription_path(&current); act.reform(move |_| ("PATCH", path.clone(), Some(json!({"enabled": !enabled}))))}>
                        {icon("bell-ring")}{if enabled { "Abonniert" } else { "Pausiert" }}
                    </button>
                    <button type="button" class="dl-btn" disabled={*pending || on(&current, "syncing")}
                        onclick={let path = format!("{}/sync", subscription_path(&current)); act.reform(move |_| ("POST", path.clone(), None))}>
                        {busy_icon(on(&current, "syncing"), "refresh-cw")}{if on(&current, "syncing") { "Wird geprüft …" } else { "Jetzt prüfen" }}
                    </button>
                </div>
                {checkbox(on(&current, "auto_download"), *pending, {
                    let path = subscription_path(&current);
                    act.reform(move |on: bool| ("PATCH", path.clone(), Some(json!({"auto_download": on}))))
                }, html! { <span class="muted">{"Neue Tracks automatisch herunterladen"}</span> })}
            } else {
                <button type="button" class="dl-btn" disabled={*pending} onclick={
                    let body = json!({
                        "provider": artist["provider"], "artist_source_id": artist["source_id"],
                        "artist_name": artist["name"], "artist_image_url": s(artist, "image_url"),
                    });
                    act.reform(move |_| ("POST", "/subscriptions".to_owned(), Some(body.clone())))
                }>{busy_icon(*pending, "bell")}{"Abonnieren"}</button>
            }
            if let Some(error) = &*error { <p role="alert" class="error">{error.clone()}</p> }
        </div>
    }
}

fn subscription_path(subscription: &Value) -> String {
    format!("/subscriptions/{}", api::encode(s(subscription, "id")))
}

/* ---------------------------------------------------------------- release */

#[component(Release)]
pub fn release(props: &EntityProps) -> Html {
    let found = use_fetch(format!(
        "/releases/{}{}",
        api::encode(&props.id),
        from_provider(&props.provider)
    ));
    let lyrics = use_state_eq(|| None::<Value>);
    use_effect_with(
        found.data().map(|d| s(&d["release"], "title").to_owned()),
        |title| set_title(title.as_deref()),
    );

    if let Some(error) = &found.error {
        return failure(error, found.reload());
    }
    let Some(data) = found.data() else {
        return rows("Titel werden geladen", 8);
    };
    let (release, tracks) = (&data["release"], list(&data["tracks"]));
    let provider = or(&props.provider, s(release, "provider"));
    let id = source_id(release);
    let amount = if tracks.is_empty() {
        n(release, "track_count")
    } else {
        tracks.len() as i64
    };
    let length: i64 = tracks.iter().map(|t| n(t, "duration_ms")).sum();
    let facts: Vec<_> = [
        (n(release, "year") > 0).then(|| n(release, "year").to_string()),
        (amount > 0).then(|| plural(amount, "Titel", "Titel")),
        (length > 0).then(|| duration(length)),
    ]
    .into_iter()
    .flatten()
    .collect();
    let back = |_: MouseEvent| {
        if let Some(history) = web_sys::window().and_then(|w| w.history().ok()) {
            let _ = history.back();
        }
    };
    html! {
        <>
            <div><button type="button" class="dl-btn small ghost" onclick={back}>{icon("arrow-left")}{"Zurück"}</button></div>
            <header class="dl-hero">
                <Cover src={s(release, "cover_url").to_owned()} />
                <div class="dl-stack dl-grow">
                    <div>
                        <p class="dl-kind">{release_type(s(release, "release_type")).0}</p>
                        <h1>{s(release, "title").to_owned()}</h1>
                        <p>{if list(&release["artists"]).is_empty() { s(release, "album_artist").to_owned() } else { artists(&release["artists"]) }}</p>
                        <p class="muted dl-small">{facts.join(" · ")}</p>
                    </div>
                    <DownloadButton kind="release" label="Album herunterladen" on_started={|()| api::navigate("/downloads")}
                        body={json!({"release_id": id, "provider": provider})} />
                </div>
            </header>
            <section aria-label="Titelliste" class="card dl-flush">
                if tracks.is_empty() {
                    {empty("disc", "Keine Titel vorhanden", "Für dieses Album wurden keine einzelnen Titel gefunden.", html! {})}
                }
                <ul class="dl-tracks">{for tracks.iter().enumerate().map(|(i, track)| {
                    let title = s(track, "title");
                    let words = match s(track, "lyrics_state") {
                        "available_synced" => "Synchron",
                        "available_plain" => "Text",
                        "instrumental" => "Inst.",
                        _ => "",
                    };
                    html! {
                        <li key={i}>
                            <span class="muted dl-figures dl-number">{Some(n(track, "track_number")).filter(|t| *t > 0).unwrap_or(i as i64 + 1)}</span>
                            <div class="dl-grow">
                                <p class="dl-line"><b class="dl-cut">{title.to_owned()}</b>
                                    if !words.is_empty() {
                                        <button type="button" class="dl-badge info" aria-label={format!("Songtext zu {title}: {words}")}
                                            onclick={let (lyrics, track) = (lyrics.setter(), track.clone()); move |_| lyrics.set(Some(track.clone()))}>{words}</button>
                                    }
                                </p>
                                if !list(&track["artists"]).is_empty() { <p class="muted dl-small dl-cut">{artists(&track["artists"])}</p> }
                            </div>
                            <span class="muted dl-small dl-figures">{duration(n(track, "duration_ms"))}</span>
                            <DownloadButton kind="track" compact=true label={format!("„{title}“ herunterladen")} body={json!({
                                "track_id": source_id(track), "provider": or(s(track, "source_provider"), provider), "release_id": id,
                            })} />
                        </li>
                    }
                })}</ul>
            </section>
            if let Some(track) = &*lyrics {
                <Lyrics track={track.clone()} on_close={let lyrics = lyrics.setter(); move |()| lyrics.set(None)} />
            }
        </>
    }
}

#[derive(Properties, PartialEq)]
struct LyricsProps {
    track: Value,
    on_close: Callback<()>,
}

#[component(Lyrics)]
fn lyrics(props: &LyricsProps) -> Html {
    let track = &props.track;
    let path = format!("/library/tracks/{}/lyrics", api::encode(s(track, "id")));
    let found = use_fetch(path.clone());
    let stamps = use_state_eq(|| false);
    let pending = use_state_eq(|| false);
    let error = use_state_eq(|| None::<String>);
    let act = {
        let (pending, error, patch) = (pending.setter(), error.setter(), found.patch());
        let reload = found.reload();
        let loaded = found.body.is_some();
        Callback::from(move |method: &'static str| {
            let (pending, error, patch) = (pending.clone(), error.clone(), patch.clone());
            let reload = reload.clone();
            let path = if method == "POST" {
                format!("{path}/refresh")
            } else {
                path.clone()
            };
            pending.set(true);
            error.set(None);
            spawn_local(async move {
                match api::request(method, &path, None).await {
                    Ok(_) if !loaded => reload.emit(()),
                    Ok(lyrics) => patch.emit(Box::new(move |body| body["data"] = lyrics)),
                    Err(message) => error.set(Some(message)),
                }
                pending.set(false);
            });
        })
    };
    let none = Value::Null;
    let data = found.data().unwrap_or(&none);
    let (state, content) = (s(data, "state"), s(data, "content"));
    let lines = if state == "available_synced" || on(data, "synced") {
        parse_lrc(content)
    } else {
        vec![]
    };
    let credit = if list(&track["artists"]).is_empty() {
        s(track, "album_artist").to_owned()
    } else {
        artists(&track["artists"])
    };
    let text = [
        credit,
        s(track, "album").to_owned(),
        match s(data, "provider") {
            "" => String::new(),
            provider => format!("Quelle: {}", provider.to_uppercase()),
        },
    ]
    .into_iter()
    .filter(|t| !t.is_empty())
    .collect::<Vec<_>>()
    .join(" · ");
    let problem = error.as_ref().or(found.error.as_ref());
    html! {
        <Modal title={s(track, "title").to_owned()} {text} on_close={props.on_close.clone()}>
            <div class="dl-actions">
                {match state {
                    "available_synced" => badge("good", "Synchronisiert"),
                    "available_plain" => badge("info", "Text"),
                    "instrumental" => badge("", "Instrumental"),
                    "not_found" => badge("", "Nicht gefunden"),
                    "unknown" => badge("", "Ungeprüft"),
                    _ => html! {},
                }}
                if !lines.is_empty() {
                    <button type="button" class="dl-btn small ghost" aria-pressed={stamps.to_string()}
                        onclick={let stamps = stamps.clone(); move |_| stamps.set(!*stamps)}>{icon("clock")}{"Zeitstempel"}</button>
                }
            </div>
            <div class="dl-lyrics" tabindex="0">
                if let Some(problem) = problem {
                    <p role="alert" class="error">{problem.clone()}</p>
                } else if found.loading() {
                    {rows("Songtext wird geladen", 2)}
                } else if !lines.is_empty() {
                    {for lines.iter().map(|(_, at, text)| html! {
                        <p>if *stamps { <span class="muted dl-figures">{at.clone()}{"  "}</span> }{or(text, "\u{a0}").to_owned()}</p>
                    })}
                } else if !content.is_empty() {
                    {content.to_owned()}
                } else if state == "instrumental" {
                    {empty("music", "Instrumentaler Titel", "Für diesen Track ist hinterlegt, dass kein Gesang vorhanden ist.", html! {})}
                } else if state == "not_found" {
                    {empty("search", "Kein Songtext gefunden", "Bei den konfigurierten Providern (LRCLIB, YouTube Music) wurden keine Texte gefunden.", html! {
                        if !s(data, "checked_at").is_empty() { <p class="muted dl-small">{"Zuletzt geprüft "}{relative(s(data, "checked_at"))}</p> }
                    })}
                } else {
                    {empty("search", "Kein Songtext vorhanden", "Mit „Aktualisieren“ wird bei den konfigurierten Providern gesucht.", html! {})}
                }
            </div>
            <footer>
                <button type="button" class="dl-btn" disabled={*pending || found.loading()} onclick={act.reform(|_| "POST")}>
                    {busy_icon(*pending, "refresh-cw")}{"Aktualisieren"}
                </button>
                if !content.is_empty() {
                    <button type="button" class="dl-btn danger" disabled={*pending} onclick={act.reform(|_| "DELETE")}>{icon("trash-2")}{"Löschen"}</button>
                }
                <span class="dl-grow" />
                <button type="button" class="dl-btn ghost" onclick={props.on_close.reform(|_| ())}>{"Schließen"}</button>
            </footer>
        </Modal>
    }
}
