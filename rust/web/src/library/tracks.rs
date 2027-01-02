//! Track rows and everything done with tracks: selection, menu, playlists,
//! metadata, details and lyrics.
use super::{ui::*, util::*, virtual_list::*, windowed::Letter};
use crate::api;
use gloo_events::EventListener;
use serde_json::{Map, Value, json};
use std::{collections::HashSet, rc::Rc};
use wasm_bindgen::JsCast;
use web_sys::{Element, HtmlElement};
use yew::prelude::*;

/// True from 1024 pixels on, where rows have one line and a header.
#[hook]
pub fn use_wide() -> bool {
    let is = || {
        win()
            .inner_width()
            .ok()
            .and_then(|x| x.as_f64())
            .unwrap_or(0.0)
            >= 1024.0
    };
    let wide = use_state_eq(is);
    {
        let wide = wide.setter();
        use_effect_with((), move |_| {
            let listener = EventListener::new(&win(), "resize", move |_| wide.set(is()));
            move || drop(listener)
        });
    }
    *wide
}

#[derive(Properties, PartialEq)]
pub struct RowsProps {
    pub count: usize,
    /// The track of a row, or None while it is not loaded.
    pub get: Callback<usize, Option<Item>>,
    #[prop_or_else(|| Callback::from(|_| Html::default()))]
    pub placeholder: Callback<usize, Html>,
    /// All tracks, when the list has them; selecting all then means these.
    #[prop_or_default]
    pub all: Option<Rc<Vec<Item>>>,
    pub label: String,
    #[prop_or_default]
    pub list_key: String,
    #[prop_or_default]
    pub opening: Option<(usize, f64)>,
    #[prop_or(true)]
    pub ready: bool,
    #[prop_or_default]
    pub letters: Rc<Vec<Letter>>,
    #[prop_or_default]
    pub visible: Callback<(usize, usize)>,
    #[prop_or_default]
    pub keep: Callback<Option<usize>>,
    #[prop_or_default]
    pub sort: String,
    #[prop_or_default]
    pub order: String,
    #[prop_or_default]
    pub on_sort: Option<Callback<String>>,
    /// Plays the list from this row on.
    pub play: Callback<usize>,
    pub details: Callback<Item>,
    #[prop_or(true)]
    pub show_album: bool,
    #[prop_or(true)]
    pub show_artist: bool,
    /// Shown above the rows while nothing is selected.
    #[prop_or_default]
    pub toolbar: Html,
    /// Metadata of selected tracks changed.
    #[prop_or_default]
    pub changed: Callback<()>,
    /// A deleted track leaves the selection.
    #[prop_or_default]
    pub deleted: Option<String>,
}

/// Tracks as rows with selection, sorting and the toolbar for what is chosen.
#[component(TrackRows)]
pub fn track_rows(p: &RowsProps) -> Html {
    let ctx = use_ctx();
    let wide = use_wide();
    // Selected tracks themselves: a row that scrolled away stays usable.
    let chosen = use_state(Vec::<Item>::new);
    let dialog = use_state(|| false);
    let range = use_state_eq(|| (0, 0));
    {
        let chosen = chosen.clone();
        use_effect_with(p.list_key.clone(), move |_| chosen.set(Vec::new()));
    }
    {
        let chosen = chosen.clone();
        use_effect_with(p.deleted.clone(), move |id| {
            if let Some(id) = id {
                chosen.set(
                    chosen
                        .iter()
                        .filter(|t| s(t, "id") != id)
                        .cloned()
                        .collect(),
                );
            }
        });
    }
    let ids: Rc<HashSet<String>> = Rc::new(chosen.iter().map(|t| s(t, "id").to_owned()).collect());
    let pool: Vec<Item> = match &p.all {
        Some(all) => all.to_vec(),
        None => (range.0..range.1).filter_map(|i| p.get.emit(i)).collect(),
    };
    let all_chosen = !pool.is_empty() && pool.iter().all(|t| ids.contains(s(t, "id")));
    let choose_all = {
        let (chosen, ids) = (chosen.clone(), ids.clone());
        move |e: Event| {
            let here: HashSet<&str> = pool.iter().map(|t| s(t, "id")).collect();
            let next = if checked(&e) {
                chosen
                    .iter()
                    .chain(pool.iter().filter(|t| !ids.contains(s(t, "id"))))
                    .cloned()
                    .collect()
            } else {
                chosen
                    .iter()
                    .filter(|t| !here.contains(s(t, "id")))
                    .cloned()
                    .collect()
            };
            chosen.set(next);
        }
    };
    let choose = {
        let chosen = chosen.clone();
        Callback::from(move |track: Item| {
            let mut next: Vec<Item> = chosen
                .iter()
                .filter(|t| t["id"] != track["id"])
                .cloned()
                .collect();
            if next.len() == chosen.len() {
                next.push(track);
            }
            chosen.set(next);
        })
    };

    let header_cell = |label: &str, field: &'static str, class: &'static str| {
        let on = p.sort == field;
        let order = on.then_some(if p.order == "asc" {
            "ascending"
        } else {
            "descending"
        });
        html! {<div role="columnheader" aria-sort={order} {class}>
            if let Some(sort) = p.on_sort.clone() {
                <button type="button" class="lib-sort" onclick={click(move || sort.emit(field.into()))}>{label}{icon(match order {None => "sort", Some("ascending") => "asc", _ => "desc"})}</button>
            } else {{label}}
        </div>}
    };
    let columns = classes!(
        "lib-tracks",
        (!p.show_album).then_some("no-album"),
        (!p.show_artist).then_some("no-artist")
    );
    let header = if wide {
        html! {<div role="row" aria-rowindex="1" class={classes!("lib-head", columns.clone())}>
            <div role="columnheader"><input type="checkbox" checked={all_chosen} onchange={choose_all}
                aria-label={if p.all.is_some() {"Alle angezeigten Titel auswählen"} else {"Alle sichtbaren Titel auswählen"}}/></div>
            {header_cell("#", "track_number", "center")}
            {header_cell("Titel", "title", "")}
            if p.show_artist {{header_cell("Künstler", "artist", "")}}
            if p.show_album {{header_cell("Album", "album", "")}}
            <div role="columnheader" class="center format">{"Format"}</div>
            <div role="columnheader" class="center lyrics">{"Songtext"}</div>
            {header_cell("Dauer", "duration", "end")}
            <div role="columnheader"><span class="lib-hidden">{"Aktionen"}</span></div>
        </div>}
    } else {
        Html::default()
    };
    let small_sort = match (&p.on_sort, wide) {
        (Some(sort), false) if p.all.is_some() => {
            let (pick, turn, field) = (sort.clone(), sort.clone(), p.sort.clone());
            html! {<div class="lib-tools small">
                <select aria-label="Titel sortieren nach" onchange={move |e: Event| pick.emit(input_value(&e))}>
                    {for [("recent", "Zuletzt hinzugefügt"), ("track_number", "Nummer"), ("title", "Titel"), ("artist", "Künstler"), ("album", "Album"), ("duration", "Dauer")]
                        .into_iter().map(|(v, l)| html!{<option value={v} selected={p.sort == v}>{l}</option>})}
                </select>
                <button type="button" class="lib-b icon quiet" aria-label={if p.order == "asc" {"Absteigend sortieren"} else {"Aufsteigend sortieren"}}
                    onclick={click(move || turn.emit(field.clone()))}>{icon(if p.order == "asc" {"asc"} else {"desc"})}</button>
            </div>}
        }
        _ => Html::default(),
    };

    let render = {
        let (ctx, get, placeholder, ids) = (
            ctx.clone(),
            p.get.clone(),
            p.placeholder.clone(),
            ids.clone(),
        );
        let (play, details) = (p.play.clone(), p.details.clone());
        let (album, artist) = (p.show_album, p.show_artist);
        Callback::from(move |row: usize| {
            let Some(track) = get.emit(row) else {
                return placeholder.emit(row);
            };
            let id = s(&track, "id").to_owned();
            let title = s(&track, "title").to_owned();
            let (current, playing) = (ctx.is_current(&track), ctx.is_playing(&track));
            let favorite = ctx.favorites.contains(&id);
            let start = {
                let play = play.clone();
                click(move || play.emit(row))
            };
            // The number pauses what plays; the title only ever starts.
            let number = {
                let play = play.clone();
                click(move || {
                    if playing {
                        crate::player::pause()
                    } else {
                        play.emit(row)
                    }
                })
            };
            let no = match i(&track, "track_number") {
                0 => "–".to_owned(),
                x => x.to_string(),
            };
            let (choose, picked) = (choose.clone(), track.clone());
            let heart = if favorite {
                "Aus Favoriten entfernen"
            } else {
                "Zu Favoriten hinzufügen"
            };
            html! {<>
                <div role="gridcell" class="center"><label class="lib-check"><input type="checkbox" checked={ids.contains(&id)}
                    aria-label={format!("{title} auswählen")} onchange={move |_| choose.emit(picked.clone())}/></label></div>
                <div role="gridcell" class="center"><button type="button" class={classes!("lib-number", current.then_some("on"))}
                    aria-label={format!("{title} {}", if playing {"pausieren"} else {"abspielen"})} onclick={number}>
                    <span>{no}</span>{icon(if playing {"pause"} else {"play"})}</button></div>
                <div role="gridcell" class="lib-name">
                    <button type="button" class={classes!("lib-title", current.then_some("on"))} title={title.clone()} onclick={start}>{&title}</button>
                    if artist {<div class="lib-sub muted">{artist_link(&track)}</div>}
                    else if album {<div class="lib-sub muted">{album_link(&track)}</div>}
                </div>
                if artist {<div role="gridcell" class="lib-cut wide muted">{artist_link(&track)}</div>}
                if album {<div role="gridcell" class="lib-cut wide muted">{album_link(&track)}</div>}
                <div role="gridcell" class="center format">{if s(&track, "codec").is_empty() {html!{"–"}} else {badge("", codec(&track))}}</div>
                <div role="gridcell" class="center lyrics">{lyrics_badge(s(&track, "lyrics_state"))}</div>
                <div role="gridcell" class="end time muted">{duration(n(&track, "duration_ms"))}</div>
                <div role="gridcell" class="lib-actions">
                    <button type="button" class={classes!("lib-b", "icon", "quiet", "heart", favorite.then_some("on"))} aria-pressed={favorite.to_string()}
                        aria-label={format!("{title}: {heart}")} title={heart} onclick={let f = ctx.favorite.clone(); click(move || f.emit(id.clone()))}>{icon("heart")}</button>
                    {menu_button(&ctx, &track, &details)}
                </div>
            </>}
        })
    };
    let double = {
        let play = p.play.clone();
        Callback::from(move |(e, row): (MouseEvent, usize)| {
            if is_row_gesture(&e) {
                play.emit(row);
            }
        })
    };
    let context = {
        let (ctx, get, details) = (ctx.clone(), p.get.clone(), p.details.clone());
        Callback::from(move |(e, row): (MouseEvent, usize)| {
            if let Some(track) = get.emit(row) {
                context_menu(&ctx, &track, &details).emit(e);
            }
        })
    };
    let selected = {
        let (get, ids) = (p.get.clone(), ids.clone());
        Callback::from(move |row: usize| get.emit(row).is_some_and(|t| ids.contains(s(&t, "id"))))
    };
    let seen = {
        let (range, visible) = (range.clone(), p.visible.clone());
        Callback::from(move |x: (usize, usize)| {
            range.set(x);
            visible.emit(x);
        })
    };
    let many = chosen.len() > 100;
    let limit = many.then_some("Für Playlist und Metadaten maximal 100 Titel auswählen.");
    let toolbar = if chosen.is_empty() {
        p.toolbar.clone()
    } else {
        let (queue, playlist, edit, clear) = (
            chosen.clone(),
            chosen.clone(),
            dialog.clone(),
            chosen.clone(),
        );
        let to = ctx.playlist.clone();
        html! {<div role="region" aria-label="Ausgewählte Titel" class="lib-tools small">
            <strong>{format!("{} ausgewählt", chosen.len())}</strong>
            <button type="button" class="lib-b small" onclick={click(move || enqueue(&queue))}>{"Zur Warteschlange"}</button>
            <button type="button" class="lib-b small" disabled={many} title={limit} onclick={click(move || to.emit(playlist.to_vec()))}>{"Zur Playlist"}</button>
            if ctx.admin {<button type="button" class="lib-b small" disabled={many} title={limit} onclick={click(move || edit.set(true))}>{"Metadaten bearbeiten"}</button>}
            <button type="button" class="lib-b small quiet" onclick={click(move || clear.set(Vec::new()))}>{"Auswahl aufheben"}</button>
            if let Some(limit) = limit {<span class="muted">{limit}</span>}
        </div>}
    };
    let saved = {
        let (chosen, changed) = (chosen.clone(), p.changed.clone());
        Callback::from(move |patch: Value| {
            let next = chosen.iter().map(|t| {
                let mut track = (**t).clone();
                for (k, v) in patch.as_object().into_iter().flatten() {
                    track[k.as_str()] = v.clone();
                }
                Rc::new(track)
            });
            chosen.set(next.collect());
            changed.emit(());
        })
    };
    let node = use_node_ref();
    let bar = [&toolbar, &small_sort]
        .into_iter()
        .any(|x| *x != Html::default());
    use_styles(
        &node,
        vec![("--lib-bar", format!("{}px", if bar { 56 } else { 0 }))],
    );
    let sticky = if bar { 56.0 } else { 0.0 } + if wide { 40.0 } else { 0.0 };
    html! {<div ref={node} class="lib-track-list">
        if bar {<div class="lib-stick">{toolbar}{small_sort}</div>}
        <VirtualList count={p.count} shape={Shape::Row(if wide {48.0} else {56.0})} {render} label={p.label.clone()} noun="Titel"
            {sticky} {header} list_key={p.list_key.clone()} opening={p.opening} ready={p.ready}
            letters={p.letters.clone()} visible={seen} keep={p.keep.clone()} activate={p.play.clone()} selected={Some(selected)}
            row_class={columns} {double} {context}/>
        if *dialog {<MetadataDialog ids={chosen.iter().map(|t| s(t, "id").to_owned()).collect::<Vec<_>>()} {saved} close={let d = dialog.clone(); Callback::from(move |()| d.set(false))}/>}
    </div>}
}

#[derive(Properties, PartialEq)]
pub struct TableProps {
    pub tracks: Rc<Vec<Item>>,
    /// What plays when a row starts; the shown order when missing.
    #[prop_or_default]
    pub queue: Option<Rc<Vec<Item>>>,
    pub label: String,
    #[prop_or("track_number")]
    pub sort: &'static str,
    #[prop_or("asc")]
    pub order: &'static str,
    #[prop_or(true)]
    pub show_album: bool,
    #[prop_or(true)]
    pub show_artist: bool,
    #[prop_or(true)]
    pub sortable: bool,
    pub details: Callback<Item>,
    #[prop_or_default]
    pub changed: Callback<()>,
}

pub fn sort_tracks(tracks: &[Item], field: &str, order: &str) -> Vec<Item> {
    let mut rows = tracks.to_vec();
    let down = order == "desc";
    let numbers = |rows: &mut Vec<Item>, key: &dyn Fn(&Value) -> f64| {
        rows.sort_by(|a, b| {
            let by = key(a).total_cmp(&key(b));
            if down { by.reverse() } else { by }
        });
    };
    match field {
        "title" | "artist" | "album" => {
            let mut keyed: Vec<(String, Item)> = rows
                .into_iter()
                .map(|t| {
                    (
                        fold(&if field == "artist" {
                            artists(&t)
                        } else {
                            s(&t, field).to_owned()
                        }),
                        t,
                    )
                })
                .collect();
            keyed.sort_by(|a, b| if down { b.0.cmp(&a.0) } else { a.0.cmp(&b.0) });
            rows = keyed.into_iter().map(|(_, t)| t).collect();
        }
        "duration" => numbers(&mut rows, &|t| n(t, "duration_ms")),
        "year" => numbers(&mut rows, &|t| n(t, "year")),
        "track_number" => numbers(&mut rows, &|t| {
            n(t, "disc_number").max(1.0) * 10_000.0 + n(t, "track_number")
        }),
        _ => {
            let mut keyed: Vec<(f64, Item)> = rows
                .into_iter()
                .map(|t| (js_sys::Date::parse(s(&t, "created_at")), t))
                .collect();
            keyed.sort_by(|a, b| {
                if down {
                    b.0.total_cmp(&a.0)
                } else {
                    a.0.total_cmp(&b.0)
                }
            });
            rows = keyed.into_iter().map(|(_, t)| t).collect();
        }
    }
    rows
}

/// Tracks a page already has, sorted in the browser.
#[component(TrackTable)]
pub fn track_table(p: &TableProps) -> Html {
    let sort = use_state(|| (p.sort.to_owned(), p.order.to_owned()));
    let rows = use_memo(
        (p.tracks.clone(), (*sort).clone(), p.sortable),
        |(tracks, (field, order), sortable)| {
            if *sortable {
                sort_tracks(tracks, field, order)
            } else {
                tracks.to_vec()
            }
        },
    );
    let play_row = {
        let (rows, queue) = (rows.clone(), p.queue.clone());
        Callback::from(move |row: usize| {
            let queue = queue.as_ref().unwrap_or(&rows);
            let at = rows
                .get(row)
                .and_then(|t| queue.iter().position(|x| x["id"] == t["id"]));
            if let Some(at) = at {
                start(queue, at);
            }
        })
    };
    let on_sort = {
        let sort = sort.clone();
        Callback::from(move |field: String| {
            let down = if sort.0 == field {
                sort.1 == "asc"
            } else {
                default_order(&field) == "desc"
            };
            sort.set((field, if down { "desc" } else { "asc" }.into()));
        })
    };
    let get = {
        let rows = rows.clone();
        Callback::from(move |row: usize| rows.get(row).cloned())
    };
    html! {<TrackRows count={rows.len()} {get} all={rows.clone()} label={p.label.clone()} sort={sort.0.clone()} order={sort.1.clone()}
    on_sort={p.sortable.then_some(on_sort)} play={play_row} details={p.details.clone()} show_album={p.show_album} show_artist={p.show_artist}
    changed={p.changed.clone()}/>}
}

/* ------------------------------------------------------------ track menu */

#[derive(Properties, PartialEq)]
pub struct MenuProps {
    pub request: MenuRequest,
    pub close: Callback<()>,
}

#[component(TrackMenu)]
pub fn track_menu(p: &MenuProps) -> Html {
    let ctx = use_ctx();
    let node = use_node_ref();
    use_styles(
        &node,
        vec![
            (
                "left",
                format!("clamp(8px,{}px,calc(100vw - 296px))", p.request.x),
            ),
            (
                "top",
                format!("clamp(8px,{}px,calc(100dvh - 400px))", p.request.y),
            ),
        ],
    );
    {
        let node = node.clone();
        let before = win().document().and_then(|d| d.active_element());
        use_effect_with((), move |_| {
            if let Some(first) = node
                .cast::<Element>()
                .and_then(|x| x.query_selector("[role=menuitem]").ok().flatten())
            {
                let _ = first.unchecked_into::<HtmlElement>().focus();
            }
            move || {
                if let Some(before) = before.and_then(|x| x.dyn_into::<HtmlElement>().ok()) {
                    let _ = before.focus();
                }
            }
        });
    }
    let keydown = {
        let (node, close) = (node.clone(), p.close.clone());
        move |e: KeyboardEvent| {
            let Some(all) = node
                .cast::<Element>()
                .and_then(|x| x.query_selector_all("[role=menuitem]").ok())
            else {
                return;
            };
            let here = target(&e);
            let last = all.length().saturating_sub(1);
            let at = (0..=last)
                .find(|i| all.get(*i).and_then(|x| x.dyn_into::<Element>().ok()) == here)
                .unwrap_or(0);
            let next = match e.key().as_str() {
                "ArrowDown" => {
                    if at == last {
                        0
                    } else {
                        at + 1
                    }
                }
                "ArrowUp" => {
                    if at == 0 {
                        last
                    } else {
                        at - 1
                    }
                }
                "Home" => 0,
                "End" => last,
                "Escape" | "Tab" => {
                    e.prevent_default();
                    close.emit(());
                    return;
                }
                _ => return,
            };
            e.prevent_default();
            if let Some(el) = all.get(next) {
                let _ = el.unchecked_into::<HtmlElement>().focus();
            }
        }
    };
    let track = &p.request.track;
    let id = s(track, "id").to_owned();
    let favorite = ctx.favorites.contains(&id);
    let item = |symbol: &str, label: &str, act: Box<dyn Fn()>| {
        let close = p.close.clone();
        let run = click(move || {
            close.emit(());
            act();
        });
        html! {<button type="button" role="menuitem" tabindex="-1" onclick={run}>{icon(symbol)}{label}</button>}
    };
    let (path, _) = location();
    let link = |symbol: &str, label: &str, href: String| {
        let close = p.close.clone();
        html! {if href != path {<a role="menuitem" tabindex="-1" {href} onclick={move |_| close.emit(())}>{icon(symbol)}{label}</a>}}
    };
    let (next, queue, radio, list, info) = (
        track.clone(),
        track.clone(),
        track.clone(),
        track.clone(),
        track.clone(),
    );
    let (toast, playlist, details, heart) = (
        ctx.toast.clone(),
        ctx.playlist.clone(),
        p.request.details.clone(),
        ctx.favorite.clone(),
    );
    let (artist, release) = (s(track, "artist_id"), s(track, "release_id"));
    html! {<div class="lib-menu-layer" onclick={let c = p.close.clone(); move |_| c.emit(())} oncontextmenu={let c = p.close.clone(); move |e: MouseEvent| {e.prevent_default(); c.emit(())}}>
        <div ref={node} role="menu" class="lib-menu" aria-label={format!("Aktionen für {}", s(track, "title"))} onkeydown={keydown}>
            <p class="muted" aria-hidden="true">{s(track, "title")}</p>
            {item("next", "Als Nächstes abspielen", Box::new(move || crate::player::play_next(vec![(*next).clone()])))}
            {item("queue", "Zur Warteschlange hinzufügen", Box::new(move || enqueue(std::slice::from_ref(&queue))))}
            {item("radio", "Song-Radio starten", Box::new(move || start_radio(radio.clone(), toast.clone())))}
            {item("list", "Zu Playlist hinzufügen …", Box::new(move || playlist.emit(vec![list.clone()])))}
            {item("heart", if favorite {"Aus Favoriten entfernen"} else {"Zu Favoriten hinzufügen"}, Box::new(move || heart.emit(id.clone())))}
            if !artist.is_empty() {{link("user", "Zum Künstler", artist_href(artist))}}
            if !release.is_empty() {{link("disc", "Zum Album", release_href(release))}}
            {item("info", "Details anzeigen", Box::new(move || details.emit(info.clone())))}
        </div>
    </div>}
}

/// Similar titles from the library, beginning with this one.
fn start_radio(seed: Item, toast: Callback<(bool, String)>) {
    wasm_bindgen_futures::spawn_local(async move {
        let path = Params::default()
            .with("seed", s(&seed, "id"))
            .with("nonce", &nonce())
            .to("/library/radio");
        match api::get(&path).await {
            Ok(v) => {
                let rest: Vec<Item> = take_items(v)
                    .into_iter()
                    .filter(|t| t["id"] != seed["id"])
                    .collect();
                if rest.is_empty() {
                    toast.emit((
                        true,
                        "Kein Radio möglich: Es gibt noch keine weiteren Titel, die dazu passen."
                            .into(),
                    ));
                    return;
                }
                toast.emit((
                    false,
                    format!(
                        "Song-Radio: {} ähnliche Titel aus deiner Bibliothek",
                        rest.len()
                    ),
                ));
                let queue: Vec<Item> = std::iter::once(seed.clone()).chain(rest).collect();
                play(&queue, 0);
            }
            Err(e) => toast.emit((true, format!("Radio konnte nicht gestartet werden: {e}"))),
        }
    });
}

/* --------------------------------------------------------------- dialogs */

#[derive(Properties, PartialEq)]
pub struct PlaylistProps {
    pub tracks: Vec<Item>,
    pub close: Callback<()>,
}

#[component(PlaylistDialog)]
pub fn playlist_dialog(p: &PlaylistProps) -> Html {
    let ctx = use_ctx();
    let lists = use_get("/playlists".into());
    let task = use_task();
    let name = use_state(String::new);
    let creating = use_state(|| false);
    let ids: Vec<String> = p.tracks.iter().map(|t| s(t, "id").to_owned()).collect();
    let add = {
        let (task, close, toast) = (task.clone(), p.close.clone(), ctx.toast.clone());
        Callback::from(move |(id, name): (Option<String>, String)| {
            let (ids, close, toast) = (ids.clone(), close.clone(), toast.clone());
            let done = if ids.len() > 1 {
                format!("{} Titel zur Playlist „{name}“ hinzugefügt", ids.len())
            } else {
                format!("Zur Playlist „{name}“ hinzugefügt")
            };
            task.run(
                async move {
                    let id = match id {
                        Some(id) => id,
                        None => s(
                            &api::request("POST", "/playlists", Some(json!({"name": name})))
                                .await?,
                            "id",
                        )
                        .to_owned(),
                    };
                    let path = format!("/playlists/{}/tracks", api::encode(&id));
                    match ids.as_slice() {
                        [one] => api::request("POST", &path, Some(json!({"track_id": one}))).await,
                        all => {
                            api::request(
                                "POST",
                                &format!("{path}/bulk"),
                                Some(json!({"track_ids": all})),
                            )
                            .await
                        }
                    }
                },
                move |_| {
                    toast.emit((false, done));
                    close.emit(());
                },
            );
        })
    };
    let create = {
        let (add, name) = (add.clone(), name.clone());
        move |e: SubmitEvent| {
            e.prevent_default();
            if !name.trim().is_empty() {
                add.emit((None, name.trim().to_owned()));
            }
        }
    };
    let text = match p.tracks.as_slice() {
        [one] => format!("„{}“ hinzufügen", s(one, "title")),
        all => format!("{} Titel hinzufügen", all.len()),
    };
    html! {<Dialog title="Zur Playlist hinzufügen" {text} close={p.close.clone()} busy={*task.busy}>
        {task.alert()}{lists.status()}
        if let Some(answer) = lists.answer() {
            <div class="lib-picks">
                {for arr(&answer, "data").iter().filter(|x| x["smart_rules"].is_null()).map(|x| {
                    let (add, id, name) = (add.clone(), s(x, "id").to_owned(), s(x, "name").to_owned());
                    html! {<button type="button" class="lib-pick" key={id.clone()} disabled={*task.busy} onclick={let name = name.clone(); click(move || add.emit((Some(id.clone()), name.clone())))}>
                        <span>{&name}</span><small class="muted">{titles(n(x, "track_count"))}</small></button>}
                })}
                if !arr(&answer, "data").iter().any(|x| x["smart_rules"].is_null()) {<p class="muted">{"Du hast noch keine Playlists."}</p>}
            </div>
        }
        if *creating {
            <form class="lib-tools" onsubmit={create}>
                <input aria-label="Name der neuen Playlist" placeholder="Playlist-Name …" maxlength="100" value={(*name).clone()} disabled={*task.busy}
                    oninput={let name = name.clone(); move |e: InputEvent| name.set(input_value(&e))}/>
                <button type="submit" class="lib-b primary" disabled={*task.busy || name.trim().is_empty()}>{"Erstellen und hinzufügen"}</button>
                <button type="button" class="lib-b quiet" disabled={*task.busy} onclick={let c = creating.clone(); click(move || c.set(false))}>{"Abbrechen"}</button>
            </form>
        } else {
            <button type="button" class="lib-b" onclick={let c = creating.clone(); click(move || c.set(true))}>{"Neue Playlist erstellen"}</button>
        }
    </Dialog>}
}

#[derive(Properties, PartialEq)]
struct MetadataProps {
    ids: Vec<String>,
    saved: Callback<Value>,
    close: Callback<()>,
}

/// Only ticked fields go into the change; an empty one clears its value.
fn metadata_patch(fields: &[(&str, bool, String)]) -> Result<Value, String> {
    let mut patch = Map::new();
    for (key, on, value) in fields {
        if !on {
            continue;
        }
        let value = value.trim();
        let value = match *key {
            "artists" => json!(
                value
                    .split(',')
                    .map(str::trim)
                    .filter(|x| !x.is_empty())
                    .collect::<Vec<_>>()
            ),
            "year" if value.is_empty() => json!(0),
            "year" => match value.parse::<u16>() {
                Ok(year) if year <= 9999 => json!(year),
                _ => return Err("Das Jahr muss eine Zahl zwischen 0 und 9999 sein.".into()),
            },
            _ => json!(value),
        };
        patch.insert((*key).into(), value);
    }
    Ok(Value::Object(patch))
}

#[component(MetadataDialog)]
fn metadata_dialog(p: &MetadataProps) -> Html {
    let task = use_task();
    let fields = use_state(|| {
        [
            ("album", false, String::new()),
            ("album_artist", false, String::new()),
            ("artists", false, String::new()),
            ("year", false, String::new()),
        ]
    });
    let labels = [
        "Album",
        "Album-Künstler",
        "Künstler (mit Kommas trennen)",
        "Jahr",
    ];
    let save = {
        let (task, fields, ids, saved, close) = (
            task.clone(),
            fields.clone(),
            p.ids.clone(),
            p.saved.clone(),
            p.close.clone(),
        );
        move |e: SubmitEvent| {
            e.prevent_default();
            let patch = match metadata_patch(&*fields) {
                Ok(patch) => patch,
                Err(e) => return task.error.set(e),
            };
            let (saved, close) = (saved.clone(), close.clone());
            let body = json!({"track_ids": ids, "patch": patch.clone()});
            task.send(
                "PATCH",
                "/library/tracks/metadata".into(),
                Some(body),
                move |_| {
                    saved.emit(patch);
                    close.emit(());
                },
            );
        }
    };
    html! {<Dialog title={format!("Metadaten für {} Titel", p.ids.len())} close={p.close.clone()} busy={*task.busy}
        text="Nur angehakte Felder werden geändert. Ein leeres Feld löscht seinen Wert. Die Änderungen gelten in der Bibliothek; Audiodateien und Ordner bleiben unverändert.">
        <form class="lib-stack" onsubmit={save}>
            {for labels.iter().enumerate().map(|(at, label)| {
                let (_, on, value) = fields[at].clone();
                let (tick, text) = (fields.clone(), fields.clone());
                html! {<div class="lib-field">
                    <label class="lib-tick"><input type="checkbox" checked={on} disabled={*task.busy} onchange={move |e: Event| {let mut x = (*tick).clone(); x[at].1 = checked(&e); tick.set(x)}}/>{*label}</label>
                    <input aria-label={*label} {value} disabled={!on || *task.busy} inputmode={(at == 3).then_some("numeric")} oninput={move |e: InputEvent| {let mut x = (*text).clone(); x[at].2 = input_value(&e); text.set(x)}}/>
                </div>}
            })}
            {task.alert()}
            <button type="submit" class="lib-b primary" disabled={*task.busy || !fields.iter().any(|x| x.1)}>{if *task.busy {"Speichere …"} else {"Änderungen speichern"}}</button>
        </form>
    </Dialog>}
}

#[derive(Properties, PartialEq)]
pub struct DetailProps {
    pub id: String,
    pub close: Callback<()>,
    #[prop_or_default]
    pub updated: Callback<()>,
    #[prop_or_default]
    pub deleted: Callback<()>,
}

#[component(TrackDialog)]
pub fn track_dialog(p: &DetailProps) -> Html {
    let ctx = use_ctx();
    let path = format!("/library/tracks/{}", api::encode(&p.id));
    let detail = use_get(path.clone());
    let task = use_task();
    let lyrics = use_state(|| false);
    let asking = use_state(|| false);
    let answer = detail.answer();
    let data = answer.as_ref().map_or(&Value::Null, |x| &x["data"]);
    let (track, file) = (&data["track"], &data["file"]);
    let act = |kind: &'static str, done: &'static str| {
        let (task, path, updated, toast) = (
            task.clone(),
            path.clone(),
            p.updated.clone(),
            ctx.toast.clone(),
        );
        click(move || {
            let (updated, toast) = (updated.clone(), toast.clone());
            task.send("POST", format!("{path}/{kind}"), None, move |_| {
                toast.emit((false, done.into()));
                updated.emit(());
            });
        })
    };
    let delete = {
        let (task, path, deleted) = (task.clone(), path.clone(), p.deleted.clone());
        click(move || {
            let deleted = deleted.clone();
            task.send("DELETE", path.clone(), None, move |_| deleted.emit(()));
        })
    };
    let of = |no: &str, total: &str, none: &str| {
        let no = if i(track, no) > 0 {
            i(track, no).to_string()
        } else {
            none.to_owned()
        };
        if i(track, total) > 0 {
            format!("{no} / {}", i(track, total))
        } else {
            no
        }
    };
    let text_or = |v: &Value, k: &str| or(s(v, k), "–").to_owned();
    let off = *task.busy || !track.is_object();
    let actions = html! {<>
        <button type="button" class="lib-b" disabled={off} onclick={act("retag", "Tags wurden neu geschrieben.")}>{"Retag"}</button>
        <button type="button" class="lib-b" disabled={off} onclick={act("redownload", "Der Titel wird neu geladen.")}>{"Neu laden"}</button>
        if ctx.admin {<button type="button" class="lib-b danger" disabled={off} onclick={ask_delete(&asking, &task)}>{"Löschen"}</button>}
        <button type="button" class="lib-b quiet" disabled={*task.busy} onclick={p.close.reform(|_| ())}>{"Schließen"}</button>
    </>};
    let title = or(s(track, "title"), "Titel-Details").to_owned();
    let text = [artists(track), s(track, "album").to_owned()]
        .into_iter()
        .filter(|x| !x.is_empty())
        .collect::<Vec<_>>()
        .join(" · ");
    html! {<><Dialog {title} {text} close={p.close.clone()} busy={*task.busy} wide={true} {actions}>
        {task.alert()}{detail.status()}
        if track.is_object() {
            <div class="lib-tools small">{if s(file, "codec").is_empty() {html!{}} else {badge("", codec(file))}}{lyrics_badge(s(track, "lyrics_state"))}</div>
            {figures(&[("Titelnummer", of("track_number", "track_total", "–")), ("Disc", of("disc_number", "disc_total", "1")),
                ("Jahr", if i(track, "year") > 0 {i(track, "year").to_string()} else {"–".into()}), ("Dauer", duration(n(track, "duration_ms")))])}
            <section class="lib-box"><h3>{"Audiodatei"}</h3>
                if file.is_object() {
                    <code>{s(file, "path")}</code>
                    {figures(&[("Größe", bytes(n(file, "size_bytes"))), ("Format", or(s(file, "container"), &text_or(file, "codec")).to_owned()),
                        ("Rate", if n(file, "sample_rate") > 0.0 {format!("{:.1} kHz", n(file, "sample_rate") / 1000.0).replace('.', ",")} else {"–".into()}),
                        ("Kanäle", match i(file, "channels") {0 => "–".into(), 2 => "Stereo".into(), x => x.to_string()})])}
                } else {<p class="muted">{"Keine Datei mit diesem Titel verknüpft."}</p>}
            </section>
            <section class="lib-box"><h3>{"Kennungen"}</h3>
                {figures(&[("ISRC", text_or(track, "isrc")), ("Quelle", text_or(track, "source_provider")), ("Albumtyp", or(&type_label(s(&data["release"], "release_type")), "–").to_owned())])}
            </section>
            <section class="lib-box"><h3>{"Songtext"}</h3>
                <p>{match s(track, "lyrics_state") {
                    "available_synced" => "Synchronisierter Songtext im LRC-Format gespeichert.",
                    "available_plain" => "Songtext ohne Zeitmarken gespeichert.",
                    "instrumental" => "Als rein instrumental markiert.",
                    "not_found" => "Kein Songtext bei den Anbietern gefunden.",
                    _ => "Noch nicht gesucht.",
                }}</p>
                if !s(data, "lyrics_path").is_empty() {<code>{s(data, "lyrics_path")}</code>}
                <button type="button" class="lib-b" onclick={let l = lyrics.clone(); click(move || l.set(true))}>{"Songtext ansehen und verwalten"}</button>
            </section>
        }
    </Dialog>
    if *lyrics {<LyricsDialog id={p.id.clone()} title={s(track, "title").to_owned()} close={let l = lyrics.clone(); Callback::from(move |()| l.set(false))} changed={detail.reload.clone()}/>}
    {confirm_delete(&asking, &task, "Titel löschen?", format!("„{}“ und die zugehörige Audiodatei werden aus der Bibliothek gelöscht.", s(track, "title")), delete)}
    </>}
}

#[derive(Properties, PartialEq)]
struct LyricsProps {
    id: String,
    title: String,
    close: Callback<()>,
    changed: Callback<()>,
}

#[component(LyricsDialog)]
fn lyrics_dialog(p: &LyricsProps) -> Html {
    let path = format!("/library/tracks/{}/lyrics", api::encode(&p.id));
    let found = use_get(path.clone());
    let task = use_task();
    let stamps = use_state(|| false);
    let answer = found.answer();
    let data = answer.as_ref().map_or(&Value::Null, |x| &x["data"]);
    let content = s(data, "content");
    let lines = if s(data, "state") == "available_synced" || b(data, "synced") {
        parse_lrc(content)
    } else {
        Vec::new()
    };
    let refresh = {
        let (task, path, found, changed) =
            (task.clone(), path.clone(), found.clone(), p.changed.clone());
        click(move || {
            let (found, changed) = (found.clone(), changed.clone());
            task.send("POST", format!("{path}/refresh"), None, move |v| {
                found.set(v);
                changed.emit(());
            });
        })
    };
    let delete = {
        let (task, path, found, changed) =
            (task.clone(), path.clone(), found.clone(), p.changed.clone());
        click(move || {
            let (found, changed) = (found.clone(), changed.clone());
            task.send("DELETE", path.clone(), None, move |_| {
                found.set(Value::Null);
                changed.emit(());
            });
        })
    };
    let actions = html! {<>
        <button type="button" class="lib-b" disabled={*task.busy} onclick={refresh}>{if *task.busy {"Aktualisiere …"} else if content.is_empty() {"Songtext jetzt suchen"} else {"Aktualisieren"}}</button>
        if !content.is_empty() {<button type="button" class="lib-b danger" disabled={*task.busy} onclick={delete}>{"Löschen"}</button>}
        <button type="button" class="lib-b quiet" disabled={*task.busy} onclick={p.close.reform(|_| ())}>{"Schließen"}</button>
    </>};
    let text = if s(data, "provider").is_empty() {
        String::new()
    } else {
        format!("Quelle: {}", s(data, "provider").to_uppercase())
    };
    html! {<Dialog title={format!("Songtext: {}", p.title)} {text} close={p.close.clone()} busy={*task.busy} wide={true} {actions}>
        {task.alert()}{found.status()}
        if answer.is_some() {
            <div class="lib-tools small">{lyrics_badge(s(data, "state"))}
                if !lines.is_empty() {{choice("Zeitstempel", *stamps, {let x = stamps.clone(); click(move || x.set(!*x))})}}
            </div>
            if !lines.is_empty() {
                <div class="lib-lyrics">{for lines.iter().map(|(at, line)| html!{<p>if *stamps {<small class="muted">{at}</small>}{line}</p>})}</div>
            } else if !content.is_empty() {
                <div class="lib-lyrics plain">{content}</div>
            } else {
                <p class="muted">{match s(data, "state") {
                    "instrumental" => "Instrumentaler Titel: Für diesen Titel ist hinterlegt, dass kein Gesang vorhanden ist.".to_owned(),
                    "not_found" => format!("Kein Songtext bei den Anbietern gefunden. {}", if s(data, "checked_at").is_empty() {String::new()} else {format!("Zuletzt geprüft: {}", date_time(s(data, "checked_at")))}),
                    _ => "Kein Songtext vorhanden.".to_owned(),
                }}</p>
            }
        }
    </Dialog>}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patches_only_ticked_fields() {
        let patch = metadata_patch(&[
            ("album", true, String::new()),
            ("album_artist", false, "X".into()),
            ("artists", true, " A, ,B ".into()),
            ("year", true, "1999".into()),
        ]);
        assert_eq!(
            patch,
            Ok(json!({"album": "", "artists": ["A", "B"], "year": 1999}))
        );
        assert!(metadata_patch(&[("year", true, "abc".into())]).is_err());
        assert!(metadata_patch(&[("year", true, "-4".into())]).is_err());
    }

    #[test]
    fn sorts_names_and_discs() {
        let t = |title: &str, disc: i64, no: i64| {
            Rc::new(json!({"title": title, "disc_number": disc, "track_number": no}))
        };
        let rows = [t("Zebra", 1, 2), t("Ärger", 2, 1), t("bob", 1, 1)];
        let names = |x: Vec<Item>| {
            x.iter()
                .map(|t| s(t, "title").to_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            names(sort_tracks(&rows, "title", "asc")),
            ["Ärger", "bob", "Zebra"]
        );
        assert_eq!(
            names(sort_tracks(&rows, "track_number", "asc")),
            ["bob", "Zebra", "Ärger"]
        );
        assert_eq!(
            names(sort_tracks(&rows, "title", "desc")),
            ["Zebra", "bob", "Ärger"]
        );
    }
}
