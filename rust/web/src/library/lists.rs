//! The library's start page: search, filters and the three long lists.
use super::{
    maintenance::*, search::SearchField, tools::ToolsPanel, tracks::*, ui::*, util::*,
    virtual_list::*, windowed::*,
};
use crate::api;
use serde_json::{Value, json};
use std::rc::Rc;
use wasm_bindgen_futures::spawn_local;
use yew::prelude::*;

/// Changes the address's filters; an old page number goes with any change.
pub(super) fn update(changes: &[(&str, &str)]) {
    let (_, mut params) = location();
    params.set("page", "");
    for (key, value) in changes {
        params.set(key, value);
    }
    let to = params.to("/library");
    if to != location().1.to("/library") {
        api::navigate(&to);
    }
}
const RESET: [(&str, &str); 9] = [
    ("q", ""),
    ("genre", ""),
    ("genre_missing", ""),
    ("type", ""),
    ("year", ""),
    ("lyrics", ""),
    ("favorite", ""),
    ("artist", ""),
    ("release", ""),
];

/// Where a list opens: an old link's page, else where it was left.
fn opening(params: &Params) -> Option<(usize, f64)> {
    let Ok(page) = params.get("page").parse::<usize>() else {
        return read_position(&list_key(params));
    };
    let size = if params.get("view") == "tracks" {
        50
    } else {
        24
    };
    (page > 1).then(|| ((page - 1).saturating_mul(size), 0.0))
}

#[derive(Properties, PartialEq)]
pub struct PageProps {
    pub path: String,
}

#[component(ListPage)]
pub fn list_page(p: &PageProps) -> Html {
    let ctx = use_ctx();
    let params = Params::of(&p.path);
    let filters = Rc::new(Filters::of(&params));
    let key = list_key(&params);
    let open_at = *use_memo(key.clone(), |_| opening(&params));
    let stats = use_get("/library/stats".into());
    let manage = use_state(|| false);
    let unfolded = use_state(|| false);
    let task = use_task();
    let message = use_state(String::new);
    let report = use_state(|| None::<Rc<Value>>);
    let track = use_state(|| params.get("track").to_owned());
    let refresh = use_state(|| 0u32);
    let deleted = use_state(|| None::<String>);
    {
        let track = track.clone();
        use_effect_with(p.path.clone(), move |path| {
            let params = Params::of(path);
            track.set(params.get("track").to_owned());
            if !params.get("page").is_empty() {
                replace_address(&params.with("page", "").to("/library"));
            }
        });
    }
    // Opening a title's details must not move the list, so the router is not told.
    let show_track = {
        let track = track.clone();
        Callback::from(move |id: String| {
            replace_address(&location().1.with("track", &id).to("/library"));
            track.set(id);
        })
    };
    let changed = {
        let refresh = refresh.clone();
        Callback::from(move |()| refresh.set(*refresh + 1))
    };
    let view = filters.view.clone();
    let managing = matches!(view.as_str(), "tools" | "maintenance");
    let go = |to: &'static str| {
        let sort = params.get("sort").to_owned();
        click(move || {
            // The order goes along only where the other list knows it too.
            if knows_sort(to, &sort) {
                update(&[("view", to)])
            } else {
                update(&[("view", to), ("sort", ""), ("order", "")])
            }
        })
    };
    let start = |path: &'static str, done: &'static str| {
        let (task, message, stats) = (task.clone(), message.clone(), stats.reload.clone());
        click(move || {
            let (message, stats) = (message.clone(), stats.clone());
            message.set(String::new());
            task.send("POST", path.into(), None, move |_| {
                message.set(done.into());
                stats.emit(());
            });
        })
    };
    let check = {
        let (task, report) = (task.clone(), report.clone());
        click(move || {
            let report = report.clone();
            task.send("GET", "/library/compatibility".into(), None, move |v| {
                report.set(Some(Rc::new(v)))
            });
        })
    };
    let answer = stats.answer();
    let stat = |name: &str| answer.as_ref().and_then(|a| a["data"][name].as_f64());
    let active = filters.active();
    let busy = *task.busy;
    let tab = |to: &'static str, label: &str, total: Option<f64>| {
        let on = view == to;
        html! {<button type="button" class={classes!("lib-tab", on.then_some("on"))} aria-pressed={on.to_string()} onclick={go(to)}>
        {label}if let Some(total) = total {<small>{number(total)}</small>}</button>}
    };
    let search = { Callback::from(|q: String| update(&[("view", "tracks"), ("q", &q)])) };
    html! {<div class={classes!("lib-stack", unfolded.then_some("lib-unfolded"))}>
        <header class="lib-page-head"><div><h1>{"Bibliothek"}</h1>
            // The line stands from the start, so the page below does not jump.
            <p class="muted">{if answer.is_some() {[stat("total_releases").map(albums), stat("total_tracks").map(titles), stat("total_artists").map(|x| count(x, "Künstler", "Künstler")), stat("total_bytes").map(bytes)]
                .into_iter().flatten().collect::<Vec<_>>().join(" · ")} else {"\u{a0}".into()}}</p></div>
            <button type="button" class={classes!("lib-b", managing.then_some("on"))} aria-expanded={manage.to_string()} aria-controls="library-management"
                onclick={let m = manage.clone(); click(move || m.set(!*m))}>{"Verwalten"}{icon("down")}</button></header>
        <div id="library-management" class="card lib-tools" hidden={!*manage}>
            <button type="button" class="lib-b" disabled={busy} onclick={start("/library/scan", "Bibliotheks-Scan erfolgreich abgeschlossen.")}>{"Scan"}</button>
            <button type="button" class="lib-b" disabled={busy} onclick={check}>{"Kompatibilität"}</button>
            <button type="button" class="lib-b" disabled={busy} onclick={start("/library/lyrics/backfill", "Fehlende Songtexte werden im Hintergrund ergänzt.")}>{"Songtexte ergänzen"}</button>
            {choice("Werkzeuge", view == "tools", go("tools"))}{choice("Wartung", view == "maintenance", go("maintenance"))}
            if busy {<span class="muted" role="status">{"Wird ausgeführt …"}</span>}
        </div>
        {task.alert()}
        if !message.is_empty() {<div class="lib-note lib-between" role="status"><span>{&*message}</span><button type="button" class="lib-b icon quiet" aria-label="Meldung schließen" onclick={let m = message.clone(); click(move || m.set(String::new()))}>{icon("x")}</button></div>}
        <SearchField value={filters.q.clone()} {search} clear={Callback::from(|()| update(&[("q", "")]))}/>
        <div class="lib-tabs">
            {tab("releases", "Alben", stat("total_releases"))}{tab("tracks", "Titel", stat("total_tracks"))}{tab("artists", "Künstler", stat("total_artists"))}
            if !managing {<button type="button" class={classes!("lib-b", "small", "lib-filter-button", (active > 0 || *unfolded).then_some("on"))} aria-expanded={unfolded.to_string()}
                aria-label={if active > 0 {format!("Filter und Sortierung, {active} aktiv")} else {"Filter und Sortierung".into()}}
                onclick={let u = unfolded.clone(); click(move || u.set(!*u))}>{icon("filter")}if active > 0 {{active}}</button>}
        </div>
        if !managing {<div class={classes!("lib-tools", (active == 0).then_some("lib-foldable"))}>
            <GenreSelect filters={filters.clone()}/>
            if !filters.genre.is_empty() || filters.genre_missing {{chip("Genre zurücksetzen", or(&filters.genre, "Ohne Genre").to_owned(), &["genre", "genre_missing"])}}
            if active > 0 {<button type="button" class="lib-b small quiet" onclick={click(|| update(&RESET))}>{"Filter zurücksetzen"}</button>}
        </div>}
        {match view.as_str() {
            "tracks" => html! {<TrackList filters={filters.clone()} list_key={key} opening={open_at} refresh={*refresh} deleted={(*deleted).clone()}
                details={show_track.reform(|t: Item| s(&t, "id").to_owned())} changed={changed.clone()}/>},
            "artists" => html! {<CardList filters={filters.clone()} list_key={key} opening={open_at} refresh={*refresh}/>},
            "tools" => html! {<><h2>{"Werkzeuge"}</h2><ToolsPanel tool={params.get("tool").to_owned()}/></>},
            "maintenance" => html! {<><h2>{"Wartung"}</h2><NamingCard/><CompleteCard/><IntegrityPanel/></>},
            _ => html! {<CardList filters={filters.clone()} list_key={key} opening={open_at} refresh={*refresh}/>},
        }}
        if !track.is_empty() {<TrackDialog key={(*track).clone()} id={(*track).clone()} updated={changed.clone()}
            close={show_track.reform(|()| String::new())}
            deleted={let (show, deleted, id, changed, stats, toast) = (show_track.clone(), deleted.clone(), (*track).clone(), changed.clone(), stats.reload.clone(), ctx.toast.clone());
                Callback::from(move |()| {show.emit(String::new()); deleted.set(Some(id.clone())); changed.emit(()); stats.emit(()); toast.emit((false, "Titel gelöscht.".into()))})}/>}
        if let Some(data) = &*report {<CompatDialog report={data.clone()} close={let r = report.clone(); Callback::from(move |()| r.set(None))}
            done={let (r, m, stats) = (report.clone(), message.clone(), stats.reload.clone()); Callback::from(move |v: Value| {
                m.set(format!("Reorganisation abgeschlossen: {} Dateien verschoben.", number(n(&v, "moved")))); r.set(None); stats.emit(())})}/>}
    </div>}
}

#[derive(Properties, PartialEq)]
struct GenreProps {
    filters: Rc<Filters>,
}

/// On its own, so that the genres are only loaded where they can be chosen.
#[component(GenreSelect)]
fn genre_select(p: &GenreProps) -> Html {
    let filters = &p.filters;
    let genres = use_get("/library/genres".into());
    let mut names: Vec<String> = genres
        .answer()
        .map(|a| strings(&a, "data"))
        .unwrap_or_default();
    if !filters.genre.is_empty() && !names.contains(&filters.genre) {
        names.push(filters.genre.clone());
    }
    let pick = |e: Event| match input_value(&e) {
        v if v == "missing" => update(&[("genre", ""), ("genre_missing", "true")]),
        v => update(&[
            ("genre", v.strip_prefix("genre:").unwrap_or_default()),
            ("genre_missing", ""),
        ]),
    };
    html! {<>
        <label class="lib-foldable">{"Genre"}<select aria-label="Genre" onchange={pick}>
            <button type="button"><selectedcontent></selectedcontent></button>
            <option value="" selected={filters.genre.is_empty() && !filters.genre_missing}>{"Alle Genres"}</option>
            <option value="missing" selected={filters.genre_missing}>{"Ohne Genre"}</option>
            {for names.iter().map(|g| html!{<option key={g.clone()} value={format!("genre:{g}")} selected={*g == filters.genre}>{g}</option>})}
        </select></label>
        if matches!(*genres.state, Load::Failed(_)) {<span class="muted" role="status">{"Genres konnten nicht geladen werden."}</span>}
    </>}
}

/// One active filter with the button that removes it.
fn chip(label: &str, text: String, keys: &'static [&'static str]) -> Html {
    let remove = click(move || update(&keys.iter().map(|k| (*k, "")).collect::<Vec<_>>()));
    html! {<span class="lib-chip">{text}<button type="button" aria-label={label.to_owned()} onclick={remove}>{icon("x")}</button></span>}
}
const LYRICS: [(&str, &str); 5] = [
    ("", "Alle"),
    ("available_synced", "Synchronisiert"),
    ("available_plain", "Nur Text"),
    ("instrumental", "Instrumental"),
    ("not_found", "Nicht gefunden"),
];
fn chips(f: &Filters) -> Html {
    let tracks = f.view == "tracks";
    let lists = f.view != "artists";
    html! {<div class="lib-tools small lib-chips">
        if !f.q.is_empty() {{chip("Suchbegriff entfernen", format!("Suche: „{}“", f.q), &["q"])}}
        if tracks && f.favorite {{chip("Favoriten-Filter entfernen", "Nur Favoriten".into(), &["favorite"])}}
        if !tracks && lists && !f.kind.is_empty() {{chip("Typ-Filter entfernen", format!("Typ: {}", type_label(&f.kind)), &["type"])}}
        if lists && !f.year.is_empty() {{chip("Jahr-Filter entfernen", format!("Jahr: {}", f.year), &["year"])}}
        if tracks && !f.lyrics.is_empty() {{chip("Songtext-Filter entfernen", format!("Songtext: {}", LYRICS.iter().find(|x| x.0 == f.lyrics).map_or("Unbekannt", |x| x.1)), &["lyrics"])}}
        if lists && !f.artist.is_empty() {{chip("Künstler-Filter entfernen", "Künstler gewählt".into(), &["artist"])}}
        if tracks && !f.release.is_empty() {{chip("Album-Filter entfernen", "Album gewählt".into(), &["release"])}}
    </div>}
}
fn sort_select(f: &Filters, options: &[(&'static str, &'static str)]) -> Html {
    let pick = |e: Event| update(&[("sort", &input_value(&e)), ("order", "")]);
    html! {<label>{"Sortierung"}<select aria-label="Sortierung" onchange={pick}>
        {for options.iter().map(|(v, l)| html!{<option value={*v} selected={f.sort == *v}>{*l}</option>})}
    </select></label>}
}
/// The failure or the empty state of a list, if it has nothing to show.
fn nothing(f: &Filters, list: &List, symbol: &str, noun: &str) -> Option<Html> {
    if list.count() > 0 || list.loading() {
        return None;
    }
    if let Some(e) = list.error() {
        let list = list.clone();
        return Some(failure(&e, click(move || list.retry())));
    }
    let filtered = f.active() > 0;
    let text = if !f.q.is_empty() {
        format!(
            "Keine {noun} für „{}“ mit den ausgewählten Filtern gefunden.",
            f.q
        )
    } else if filtered {
        format!("Keine {noun} mit den ausgewählten Filtern gefunden.")
    } else {
        "Lade Musik über die Suche herunter.".into()
    };
    let title = if filtered {
        "Keine Treffer".to_owned()
    } else {
        format!("Keine {noun} in der Bibliothek")
    };
    let reset = click(|| update(&RESET));
    Some(empty(
        symbol,
        &title,
        &text,
        html! {if filtered {<button type="button" class="lib-b" onclick={reset}>{"Filter zurücksetzen"}</button>}},
    ))
}
/// Rows may be there, but the list does not go on without its index.
fn incomplete(list: &List) -> Html {
    let Some(_) = list.error().filter(|_| list.count() > 0) else {
        return Html::default();
    };
    let list = list.clone();
    html! {<div class="error lib-between" role="alert">{"Die Liste konnte nicht vollständig geladen werden."}<button type="button" class="lib-b small" onclick={click(move || list.retry())}>{"Erneut versuchen"}</button></div>}
}
#[hook]
fn use_refresh(list: &List, refresh: u32) {
    let list = list.clone();
    use_effect_with(refresh, move |x| {
        if *x > 0 {
            list.refresh();
        }
    });
}

#[derive(Properties, PartialEq)]
struct CardsProps {
    filters: Rc<Filters>,
    list_key: String,
    opening: Option<(usize, f64)>,
    refresh: u32,
}

/// Albums or artists as one long grid of cards.
#[component(CardList)]
fn card_list(p: &CardsProps) -> Html {
    let ctx = use_ctx();
    let f = &p.filters;
    let artists = f.view == "artists";
    let kind = if artists { "artists" } else { "releases" };
    let list = use_windowed(kind, f.query(), p.opening.map_or(0, |x| x.0));
    use_refresh(&list, p.refresh);
    let noun = if artists { "Künstler" } else { "Alben" };
    let render = {
        let list = list.clone();
        Callback::from(move |row: usize| match list.row(row) {
            Some(item) if artists => artist_card(&ctx, &item),
            Some(item) => release_card(&ctx, &item),
            None if list.failed(row) => {
                let list = list.clone();
                html! {<div class="lib-card failed"><span>{"Nicht geladen"}</span><button type="button" class="lib-b small" onclick={click(move || list.retry())}>{"Erneut versuchen"}</button></div>}
            }
            None => html! {<div class="lib-card lib-skeleton" aria-label="Wird geladen"/>},
        })
    };
    let total = list.ready().then(|| list.count() as f64);
    html! {<>
        <div class="lib-tools small lib-between lib-foldable">
            <div class="lib-tools small">if !artists {
                {for [("", "Alle"), ("album", "Album"), ("ep", "EP"), ("single", "Single"), ("compilation", "Compilation")].into_iter()
                    .map(|(v, l)| choice(l, f.kind == v, click(move || update(&[("type", v)]))))}
            }</div>
            <div class="lib-tools small"><span class="muted" role="status">{total.map(|x| if artists {count(x, "Künstler", "Künstler")} else {albums(x)})}</span>
                {sort_select(f, if artists {&[("name", "Name (A–Z)"), ("recent", "Zuletzt hinzugefügt"), ("release_count", "Anzahl Alben")]}
                    else {&[("recent", "Zuletzt hinzugefügt"), ("year", "Erscheinungsjahr"), ("title", "Titel"), ("artist", "Künstler")]})}</div>
        </div>
        {chips(f)}
        if let Some(text) = nothing(f, &list, if artists {"user"} else {"disc"}, noun) {{text}} else {<>
            {incomplete(&list)}
            <VirtualList count={list.count()} shape={if artists {Shape::Artist} else {Shape::Release}} {render} {noun}
                label={if f.q.is_empty() {format!("{noun} der Bibliothek")} else {format!("{noun} für „{}“", f.q)}}
                list_key={p.list_key.clone()} opening={p.opening} ready={list.ready()} letters={list.letters()}
                visible={let l = list.clone(); Callback::from(move |(a, z)| l.set_visible(a, z))} keep={let l = list.clone(); Callback::from(move |x| l.keep(x))}/>
        </>}
    </>}
}

/// Plays everything of an album or artist; the tracks load on the first click.
fn card_play(ctx: &Ctx, kind: &'static str, id: &str, title: &str) -> Html {
    let path = format!("/library/{kind}/{}", api::encode(id));
    let current = ctx.player["context"]["path"] == path;
    let playing = current && b(&ctx.player, "playing");
    let label = if playing { "pausieren" } else { "abspielen" };
    let context =
        json!({"kind":if kind=="releases" {"release"}else{"artist"},"path":path,"title":title});
    let toast = ctx.toast.clone();
    let run = click(move || {
        if current {
            crate::player::toggle();
            return;
        }
        let (path, toast, context) = (path.clone(), toast.clone(), context.clone());
        let queue = crate::player::queue_identity();
        let route = crate::location();
        spawn_local(async move {
            let result = api::get(&path).await;
            if route != crate::location() || !queue.ptr_eq(&crate::player::queue_identity()) {
                return;
            }
            match result {
                Ok(mut v) => {
                    let mut tracks = take_items(v["tracks"].take());
                    if kind == "releases" {
                        tracks = sort_tracks(&tracks, "track_number", "asc");
                    }
                    crate::player::play_collection(&tracks, context);
                }
                Err(e) => {
                    toast.emit((true, format!("Die Titel konnten nicht geladen werden: {e}")))
                }
            }
        });
    });
    html! {<button type="button" class="lib-play" aria-label={format!("{title} {label}")} title={if playing {"Pause"}else{"Abspielen"}} onclick={run}>{icon(if playing {"pause"}else{"play"})}</button>}
}
pub fn release_card(ctx: &Ctx, x: &Value) -> Html {
    let (id, title) = (s(x, "id"), s(x, "title"));
    let year = i(x, "year");
    let count = titles(n(x, "track_count_in_library"));
    html! {<article class="lib-card release">
        <div class="lib-art"><Cover src={cover("releases", id, 384, s(x, "cover_hash"))} fallback={s(x, "cover_url").to_owned()}/>{card_play(ctx, "releases", id, title)}</div>
        <a href={release_href(id)} title={title.to_owned()}>{title}</a>
        <p class="muted">{if year > 0 {format!("{year} · {count}")} else {count}}</p>
    </article>}
}
fn artist_card(ctx: &Ctx, x: &Value) -> Html {
    let (id, name) = (s(x, "id"), s(x, "name"));
    let genres = strings(x, "genres");
    let provider = match s(x, "provider") {
        "ytmusic" => "YouTube Music",
        "youtube" => "YouTube",
        "spotify" => "Spotify",
        "deezer" => "Deezer",
        "musicbrainz" => "MusicBrainz",
        other => other,
    };
    html! {<article class="lib-card artist">
        <div class="lib-art"><Cover round={true} src={s(x, "image_url").to_owned()} fallback={cover("artists", id, 384, s(x, "cover_hash"))}/>{card_play(ctx, "artists", id, name)}</div>
        <a href={artist_href(id)} title={name.to_owned()}>{name}</a>
        <p class="muted">{format!("{} · {}", albums(n(x, "release_count")), titles(n(x, "track_count")))}</p>
        <p class="muted">{genres.iter().take(2).cloned().collect::<Vec<_>>().join(" · ")}</p>
        <p class="muted">{provider}</p>
    </article>}
}

#[derive(Properties, PartialEq)]
struct TracksProps {
    filters: Rc<Filters>,
    list_key: String,
    opening: Option<(usize, f64)>,
    refresh: u32,
    deleted: Option<String>,
    details: Callback<Item>,
    changed: Callback<()>,
}

/// Plays the list from `row` on: at once with the rows that are loaded, then
/// the rest follows while the queue is still the one started here.
fn play_list(list: List, row: usize, toast: Callback<(bool, String)>) {
    let loaded = list.loaded_from(row);
    let Some(first) = loaded.first().map(|t| t["id"].clone()) else {
        return;
    };
    if crate::player::now_playing()["track_id"] == first {
        start(&loaded, 0);
        return;
    }
    play(&loaded, 0);
    let queue = crate::player::queue_identity();
    let end = list.count().min(row + PLAY_CAP);
    if row + loaded.len() >= end {
        return;
    }
    spawn_local(async move {
        match list.rows_from(row).await {
            Ok(all) => {
                if all.len() > loaded.len() && all.starts_with(&loaded) {
                    crate::player::extend_list(&queue, &all[loaded.len()..]);
                }
            }
            Err(e) => toast.emit((
                true,
                format!("Weitere Titel konnten nicht geladen werden: {e}"),
            )),
        }
    });
}

/// Every title in one long list.
#[component(TrackList)]
fn track_list(p: &TracksProps) -> Html {
    let ctx = use_ctx();
    let f = &p.filters;
    let list = use_windowed("tracks", f.query(), p.opening.map_or(0, |x| x.0));
    use_refresh(&list, p.refresh);
    let busy = use_state(|| false);
    let total = list.count();
    let play_all = |mix: bool| {
        let (list, busy, toast) = (list.clone(), busy.clone(), ctx.toast.clone());
        click(move || {
            let (list, busy, toast) = (list.clone(), busy.clone(), toast.clone());
            busy.set(true);
            spawn_local(async move {
                match list.rows_from(0).await {
                    Ok(rows) if mix => play_shuffled(&rows),
                    Ok(rows) => play(&rows, 0),
                    Err(e) => {
                        toast.emit((true, format!("Die Titel konnten nicht geladen werden: {e}")))
                    }
                }
                busy.set(false);
            });
        })
    };
    let off = *busy || !list.ready() || total == 0;
    let toolbar = html! {<div class="lib-tools small">
        <button type="button" class="lib-b primary" disabled={off} onclick={play_all(false)}>{icon("play")}{"Alle abspielen"}</button>
        <button type="button" class="lib-b" disabled={off} onclick={play_all(true)}>{icon("shuffle")}{"Zufällig"}</button>
        <span class="muted">{if total > PLAY_CAP {format!("Spielt die ersten {PLAY_CAP} von {} Titeln", number(total as f64))} else {titles(total as f64)}}</span>
    </div>};
    let placeholder = {
        let list = list.clone();
        Callback::from(move |row: usize| {
            if list.failed(row) {
                let list = list.clone();
                return html! {<div role="gridcell" class="lib-fill muted">{"Titel konnten nicht geladen werden."}<button type="button" class="lib-b small" onclick={click(move || list.retry())}>{"Erneut versuchen"}</button></div>};
            }
            html! {<div role="gridcell" class="lib-fill" aria-label="Wird geladen"><span class={["lib-skeleton w1", "lib-skeleton w2", "lib-skeleton w3"][row % 3]}/></div>}
        })
    };
    let on_sort = {
        let (sort, order) = (f.sort.clone(), f.order.clone());
        Callback::from(move |field: String| {
            let order = if sort == field && order == "asc" {
                "desc"
            } else {
                "asc"
            };
            update(&[("sort", &field), ("order", order)]);
        })
    };
    let mut sorts = vec![
        ("recent", "Zuletzt hinzugefügt"),
        ("title", "Titel"),
        ("artist", "Künstler"),
        ("album", "Album"),
        ("year", "Erscheinungsjahr"),
        ("duration", "Dauer"),
    ];
    if !f.q.is_empty() {
        sorts.insert(0, ("relevance", "Relevanz"));
    }
    if f.sort == "track_number" {
        sorts.push(("track_number", "Titelnummer"));
    }
    let favorite = f.favorite;
    html! {<>
        <div class="lib-tools small lib-between lib-foldable">
            <div class="lib-tools small">{choice("Nur Favoriten", favorite, click(move || update(&[("favorite", if favorite {""} else {"true"})])))}
                <span class="muted">{"Songtext:"}</span>
                {for LYRICS.iter().map(|(v, l)| choice(l, f.lyrics == *v, click(move || update(&[("lyrics", v)]))))}</div>
            {sort_select(f, &sorts)}
        </div>
        {chips(f)}
        if let Some(text) = nothing(f, &list, "list", "Titel") {{text}} else {<>
            {incomplete(&list)}
            <TrackRows count={total} get={let l = list.clone(); Callback::from(move |row| l.row(row))} {placeholder} {toolbar}
                label={if f.q.is_empty() {"Titel der Bibliothek".to_owned()} else {format!("Titel für „{}“", f.q)}}
                list_key={p.list_key.clone()} opening={p.opening} ready={list.ready()} letters={list.letters()}
                visible={let l = list.clone(); Callback::from(move |(a, z)| l.set_visible(a, z))} keep={let l = list.clone(); Callback::from(move |x| l.keep(x))}
                sort={f.sort.clone()} order={f.order.clone()} on_sort={Some(on_sort)}
                play={let (l, t) = (list.clone(), ctx.toast.clone()); Callback::from(move |row| play_list(l.clone(), row, t.clone()))}
                details={p.details.clone()} changed={p.changed.clone()} deleted={p.deleted.clone()}/>
        </>}
    </>}
}

#[derive(Properties, PartialEq)]
struct CompatProps {
    report: Rc<Value>,
    close: Callback<()>,
    done: Callback<Value>,
}

#[component(CompatDialog)]
fn compat_dialog(p: &CompatProps) -> Html {
    let task = use_task();
    let chosen = use_state(Vec::<String>::new);
    const SHOWN: usize = 100;
    let offset = use_state(|| 0usize);
    let issues = arr(&p.report, "issues");
    let movable = |x: &Value| !s(x, "to").is_empty() && s(x, "to") != s(x, "from");
    let apply = {
        let (task, chosen, report, done) = (
            task.clone(),
            chosen.clone(),
            p.report.clone(),
            p.done.clone(),
        );
        click(move || {
            let ids = if chosen.is_empty() {
                arr(&report, "issues")
                    .iter()
                    .map(|x| s(x, "id").to_owned())
                    .collect()
            } else {
                (*chosen).clone()
            };
            let done = done.clone();
            task.send(
                "POST",
                "/library/reorganize".into(),
                Some(json!({"confirm": true, "issue_ids": ids})),
                move |v| done.emit(v),
            );
        })
    };
    let actions = html! {<>
        <button type="button" class="lib-b quiet" disabled={*task.busy} onclick={p.close.reform(|_| ())}>{"Schließen"}</button>
        if !issues.is_empty() {<button type="button" class="lib-b primary" disabled={*task.busy} onclick={apply}>{format!("Reorganisieren ({})", if chosen.is_empty() {"Alle".into()} else {chosen.len().to_string()})}</button>}
    </>};
    html! {<Dialog title="Server-Kompatibilitätsprüfung" wide={true} close={p.close.clone()} busy={*task.busy} {actions}
        text={format!("Prüfung auf standardkonforme Ordner- und Dateistrukturen für Plex, Jellyfin und Emby. ({} Dateien geprüft)", number(n(&p.report, "files_scanned")))}>
        {task.alert()}
        if issues.is_empty() {{empty("check", "Alles optimal strukturiert", "Keine Abweichungen für Plex, Jellyfin oder Emby gefunden.", Html::default())}}
        {for issues.iter().skip(*offset).take(SHOWN).map(|x| {
            let id = s(x, "id").to_owned();
            let on = chosen.contains(&id);
            let pick = {let (chosen, id) = (chosen.clone(), id.clone()); move |_: Event| {
                let mut next = (*chosen).clone();
                if on {next.retain(|y| *y != id)} else {next.push(id.clone())}
                chosen.set(next);
            }};
            html! {<label class="lib-box lib-tick" key={id}>
                if movable(x) {<input type="checkbox" checked={on} onchange={pick} aria-label={format!("{} auswählen", s(x, "from"))}/>}
                <div>{badge("warn", s(x, "kind"))}<code>{s(x, "from")}</code>if movable(x) {<code class="good">{format!("→ {}", s(x, "to"))}</code>}</div>
            </label>}
        })}
        if issues.len() > SHOWN {
            <div class="lib-actions">
                <button class="lib-b" type="button" disabled={*offset==0} onclick={let page=offset.clone(); move |_|page.set(page.saturating_sub(SHOWN))}>{"Vorherige Seite"}</button>
                <span role="status">{format!("{}–{} von {}",*offset+1, (*offset+SHOWN).min(issues.len()),issues.len())}</span>
                <button class="lib-b" type="button" disabled={*offset+SHOWN>=issues.len()} onclick={let page=offset.clone(); move |_|page.set(*page+SHOWN)}>{"Nächste Seite"}</button>
            </div>
            <p class="muted">{"Ohne Auswahl werden alle Seiten bearbeitet."}</p>
        }
    </Dialog>}
}
