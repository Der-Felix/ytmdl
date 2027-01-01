//! Track rows: the mix table and what every row shares.
use super::{
    Act, Overlay, Page,
    format::{artists, duration, n, s},
    ui::icon,
};
use crate::api::encode;
use serde_json::Value;
use std::collections::HashSet;
use wasm_bindgen::JsCast;
use web_sys::{Element, HtmlInputElement, HtmlSelectElement};
use yew::prelude::*;

/// The playlist and metadata endpoints take at most this many tracks.
pub const BULK_LIMIT: usize = 100;
const MENU_WIDTH: f64 = 288.0;

#[derive(Properties, PartialEq)]
pub struct TrackProps {
    pub track: Value,
}

/// The artist line; a link when the track carries the library artist.
#[component(ArtistLink)]
pub fn artist_link(props: &TrackProps) -> Html {
    let name = artists(&props.track);
    match s(&props.track, "artist_id") {
        "" => html! { { name } },
        id => html! { <a href={format!("/library/artists/{}", encode(id))}>{ name }</a> },
    }
}

/// Handlers that open a track's menu: from its "more" button and by right-click.
pub fn menu_events(
    act: &Callback<Act>,
    track: &Value,
) -> (Callback<MouseEvent>, Callback<MouseEvent>) {
    let open = {
        let (act, track) = (act.clone(), track.clone());
        move |x, y| act.emit(Act::Open(Overlay::Menu(track.clone(), x, y)))
    };
    let below = {
        let open = open.clone();
        move |element: &Element| {
            let rect = element.get_bounding_client_rect();
            open(rect.right() - MENU_WIDTH, rect.bottom() + 6.0);
        }
    };
    let button = {
        let below = below.clone();
        Callback::from(move |event: MouseEvent| below(&event.target_unchecked_into()))
    };
    let context = Callback::from(move |event: MouseEvent| {
        let target: Element = event.target_unchecked_into();
        let touch = js_sys::Reflect::get(&event, &"pointerType".into()).is_ok_and(|t| t == "touch");
        // A right-click on a link keeps the browser's own menu.
        if touch || matches!(target.closest("a[href], input, select"), Ok(Some(_))) {
            return;
        }
        event.prevent_default();
        // The context menu key reports no position.
        if event.client_x() == 0 && event.client_y() == 0 {
            below(&target);
        } else {
            open(event.client_x().into(), event.client_y().into());
        }
    });
    (button, context)
}

#[derive(Properties, PartialEq)]
pub struct TableProps {
    pub tracks: Vec<Value>,
    pub sort: String,
    pub descending: bool,
    /// The chosen field (empty for the mix's own order) and direction.
    pub onsort: Callback<(String, bool)>,
}

#[component(TrackTable)]
pub fn track_table(props: &TableProps) -> Html {
    let page = use_context::<Page>().expect("listen page");
    let selection = use_state(HashSet::<String>::new);
    let TableProps {
        tracks,
        sort,
        descending,
        onsort,
    } = props;

    let header = |label: &str, field: &'static str, class: &'static str| {
        let current = sort == field;
        let next = (field.to_owned(), current && !descending);
        let arrow = if current && *descending { "down" } else { "up" };
        let order = if !current {
            "none"
        } else if *descending {
            "descending"
        } else {
            "ascending"
        };
        html! {
            <th role="columnheader" scope="col" {class} aria-sort={order}>
                <button type="button" class={classes!("listen-sort", current.then_some("on"))} onclick={onsort.reform(move |_: MouseEvent| next.clone())}>
                    { label }{ icon(arrow) }
                </button>
            </th>
        }
    };
    let chosen: Vec<Value> = tracks
        .iter()
        .filter(|t| selection.contains(s(t, "id")))
        .cloned()
        .collect();
    let too_many = chosen.len() > BULK_LIMIT;
    let for_chosen = |make: fn(Vec<Value>) -> Act| {
        let (act, chosen) = (page.act.clone(), chosen.clone());
        Callback::from(move |_: MouseEvent| act.emit(make(chosen.clone())))
    };
    let all = chosen.len() == tracks.len();
    let select_all = {
        let (selection, tracks) = (selection.clone(), tracks.clone());
        Callback::from(move |event: Event| {
            let on = event.target_unchecked_into::<HtmlInputElement>().checked();
            selection.set(
                tracks
                    .iter()
                    .filter(|_| on)
                    .map(|t| s(t, "id").into())
                    .collect(),
            );
        })
    };
    let clear = {
        let selection = selection.clone();
        Callback::from(move |_: MouseEvent| selection.set(HashSet::new()))
    };
    let pick = {
        let onsort = onsort.clone();
        Callback::from(move |event: Event| {
            onsort.emit((
                event.target_unchecked_into::<HtmlSelectElement>().value(),
                false,
            ))
        })
    };
    let turn = {
        let next = (sort.clone(), !descending);
        onsort.reform(move |_: MouseEvent| next.clone())
    };
    let reset = onsort.reform(|_: MouseEvent| (String::new(), false));

    html! {
        <div class="listen-tracks">
            <div class="listen-toolbar">
                if chosen.is_empty() {
                    <h2>{ "Titel" }</h2>
                    <label>
                        <span class="muted">{ "Sortierung" }</span>
                        <select onchange={pick}>
                            { for [("", "Mix-Reihenfolge"), ("title", "Titel"), ("artist", "Künstler"), ("album", "Album"), ("duration", "Dauer"), ("track_number", "Nummer")]
                                .into_iter().map(|(value, label)| html! { <option {value} selected={sort == value}>{ label }</option> }) }
                        </select>
                    </label>
                    if !sort.is_empty() {
                        <button type="button" class="listen-more" aria-label={if *descending { "Aufsteigend sortieren" } else { "Absteigend sortieren" }} onclick={turn}>
                            { icon(if *descending { "down" } else { "up" }) }
                        </button>
                        <button type="button" class="listen-reset" onclick={reset}>{ "Mix-Reihenfolge" }</button>
                    }
                } else {
                    <div class="listen-selection" role="region" aria-label="Ausgewählte Titel">
                        <strong>{ format!("{} ausgewählt", chosen.len()) }</strong>
                        <button type="button" onclick={for_chosen(Act::Enqueue)}>{ "Zur Warteschlange" }</button>
                        <button type="button" disabled={too_many} onclick={for_chosen(|t| Act::Open(Overlay::AddTo(t)))}>{ "Zur Playlist" }</button>
                        if page.admin {
                            <button type="button" disabled={too_many} onclick={for_chosen(|t| Act::Open(Overlay::Metadata(t.iter().map(|t| s(t, "id").into()).collect())))}>{ "Metadaten bearbeiten" }</button>
                        }
                        <button type="button" onclick={clear}>{ "Auswahl aufheben" }</button>
                        if too_many { <span class="muted listen-small">{ "Für Playlist und Metadaten maximal 100 Titel auswählen." }</span> }
                    </div>
                }
            </div>
            // The explicit roles survive the grid layout used in narrow columns.
            <table role="table">
                <thead role="rowgroup">
                    <tr role="row">
                        <th role="columnheader" scope="col" class="t-select"><input type="checkbox" aria-label="Alle angezeigten Titel auswählen" checked={all} onchange={select_all} /></th>
                        { header("#", "track_number", "t-play") }
                        { header("Titel", "title", "t-name") }
                        { header("Künstler", "artist", "t-artist") }
                        { header("Album", "album", "t-album") }
                        <th role="columnheader" scope="col" class="t-format">{ "Format" }</th>
                        <th role="columnheader" scope="col" class="t-lyrics">{ "Songtext" }</th>
                        { header("Dauer", "duration", "t-time") }
                        <th role="columnheader" scope="col" class="t-actions"><span class="listen-sr">{ "Aktionen" }</span></th>
                    </tr>
                </thead>
                <tbody role="rowgroup">
                    { for tracks.iter().enumerate().map(|(index, track)| row(&page, &selection, tracks, index, track)) }
                </tbody>
            </table>
        </div>
    }
}

fn row(
    page: &Page,
    selection: &UseStateHandle<HashSet<String>>,
    tracks: &[Value],
    index: usize,
    track: &Value,
) -> Html {
    let (id, title) = (s(track, "id").to_owned(), s(track, "title"));
    let selected = selection.contains(&id);
    let favorite = page.favorites.contains(&id);
    let current = page.now.0 == id;
    let playing = current && page.now.1;
    let play = {
        let (act, tracks) = (page.act.clone(), tracks.to_vec());
        move || act.emit(Act::Row(tracks.clone(), index))
    };
    let onclick = {
        let play = play.clone();
        Callback::from(move |_: MouseEvent| play())
    };
    // The number button pauses; the title and a double-click only ever start.
    let number_click = if playing {
        Callback::from(|_: MouseEvent| crate::player::pause())
    } else {
        onclick.clone()
    };
    let ondblclick = Callback::from(move |event: MouseEvent| {
        let target: Element = event.target_unchecked_into();
        if matches!(target.closest("button, a, input"), Ok(None)) {
            play();
        }
    });
    let toggle = {
        let (selection, id) = (selection.clone(), id.clone());
        Callback::from(move |_: Event| {
            let mut next = (*selection).clone();
            if !next.remove(&id) {
                next.insert(id.clone());
            }
            selection.set(next);
        })
    };
    let heart = {
        let id = id.clone();
        page.act
            .reform(move |_: MouseEvent| Act::Favorite(id.clone()))
    };
    let (open, oncontextmenu) = menu_events(&page.act, track);
    let number = match n(track, "track_number") {
        0 => "–".to_owned(),
        number => number.to_string(),
    };
    let format = match (s(track, "codec"), n(track, "bitrate_kbps")) {
        ("", _) => "–".to_owned(),
        (codec, 0) => codec.to_uppercase(),
        (codec, rate) => format!("{} {rate}k", codec.to_uppercase()),
    };
    let lyrics = match s(track, "lyrics_state") {
        "available_synced" => "Synchron",
        "available_plain" => "Text",
        "instrumental" => "Instrumental",
        _ => "",
    };
    let album = s(track, "album");
    let favorite_label = if favorite {
        "Aus Favoriten entfernen"
    } else {
        "Zu Favoriten hinzufügen"
    };
    html! {
        <tr role="row" key={id.clone()} class={classes!(selected.then_some("on"), current.then_some("current"))} aria-current={current.then_some("true")} {ondblclick} {oncontextmenu}>
            <td role="cell" class="t-select"><input type="checkbox" aria-label={format!("{title} auswählen")} checked={selected} onchange={toggle} /></td>
            <td role="cell" class="t-play">
                <button type="button" aria-label={format!("{title} {}", if playing { "pausieren" } else { "abspielen" })} onclick={number_click}><span>{ number }</span>{ icon(if playing { "pause" } else { "play" }) }</button>
            </td>
            <td role="cell" class="t-name"><button type="button" title={title.to_owned()} {onclick}>{ title }</button></td>
            <td role="cell" class="t-artist"><ArtistLink track={track.clone()} /></td>
            <td role="cell" class="t-album">
                { match (album, s(track, "release_id")) {
                    ("", _) => html! { "–" },
                    (_, "") => html! { { album } },
                    (_, release) => html! { <a href={format!("/library/releases/{}", encode(release))}>{ album }</a> },
                } }
            </td>
            <td role="cell" class="t-format">{ format }</td>
            <td role="cell" class="t-lyrics">if !lyrics.is_empty() { <span>{ lyrics }</span> }</td>
            <td role="cell" class="t-time">{ duration(n(track, "duration_ms")) }</td>
            <td role="cell" class="t-actions">
                <button type="button" class={classes!("listen-more", "listen-heart", favorite.then_some("on"))} aria-pressed={favorite.to_string()} title={favorite_label}
                    aria-label={format!("{title} als Favorit")} onclick={heart}>{ icon("heart") }</button>
                <button type="button" class="listen-more" aria-haspopup="dialog" aria-label={format!("Weitere Aktionen für {title}")} onclick={open}>{ icon("more") }</button>
            </td>
        </tr>
    }
}

/// Moves the focus through a vertical list of buttons and links.
pub fn arrow_keys(event: KeyboardEvent) {
    let target: Element = event.target_unchecked_into();
    let next = match event.key().as_str() {
        "ArrowDown" => target.next_element_sibling(),
        "ArrowUp" => target.previous_element_sibling(),
        _ => return,
    };
    event.prevent_default();
    if let Some(next) = next.and_then(|e| e.dyn_into::<web_sys::HtmlElement>().ok()) {
        let _ = next.focus();
    }
}
