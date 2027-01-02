use super::{
    Ctx,
    dialogs::{AddDialog, MetadataDialog, codec_badge, lyrics_badge},
    rows::Rows,
    ui::{Anchor, Modal, Select, artists, duration, icon, list, num, on_check, text},
};
use crate::{api, player};
use serde_json::Value;
use std::{
    cmp::{Ordering, Reverse},
    collections::HashSet,
    rc::Rc,
};
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::spawn_local;
use web_sys::{Element, HtmlElement};
use yew::prelude::*;

/// True for a double-click on the row itself, not on a control inside it.
pub fn is_row_gesture(event: &MouseEvent) -> bool {
    event.target_dyn_into::<Element>().is_some_and(|target| {
        matches!(
            target.closest("button, a, input, label, select, textarea"),
            Ok(None)
        )
    })
}
fn below(element: &Element) -> Anchor {
    let rect = element.get_bounding_client_rect();
    Anchor {
        x: rect.right(),
        y: rect.bottom() + 6.,
        end: true,
    }
}
/// The place for the menu of a pressed "more" button.
pub fn button_anchor(event: &MouseEvent) -> Option<Anchor> {
    let target = event.target_dyn_into::<Element>()?;
    target.closest("button").ok()?.as_ref().map(below)
}
/// The place for the menu of a right-click or the context menu key. Touch and
/// links keep the browser's own menu.
pub fn context_anchor(event: &MouseEvent) -> Option<Anchor> {
    let kind = js_sys::Reflect::get(event, &"pointerType".into()).ok();
    if kind.and_then(|kind| kind.as_string()).as_deref() == Some("touch") {
        return None;
    }
    let target = event.target_dyn_into::<Element>()?;
    if !matches!(target.closest("a[href], input, textarea, select"), Ok(None)) {
        return None;
    }
    event.prevent_default();
    if event.button() != 2 || (event.client_x() == 0 && event.client_y() == 0) {
        return Some(below(&target));
    }
    Some(Anchor {
        x: event.client_x().into(),
        y: event.client_y().into(),
        end: false,
    })
}

pub fn artist_link(track: &Value) -> Html {
    link("artists", text(track, "artist_id"), artists(track))
}
pub fn album_link(track: &Value) -> Html {
    link(
        "releases",
        text(track, "release_id"),
        text(track, "album").into(),
    )
}
fn link(kind: &str, id: &str, label: String) -> Html {
    if id.is_empty() || label.is_empty() {
        return html! { <span>{label}</span> };
    }
    html! { <a href={format!("/library/{kind}/{}", api::encode(id))}>{label}</a> }
}

#[derive(Properties, PartialEq)]
pub struct HeartProps {
    pub id: String,
    pub title: String,
}
#[component(Heart)]
pub fn heart(props: &HeartProps) -> Html {
    let ctx = use_context::<Ctx>().expect("collections context");
    let on = ctx.is_favorite(&props.id);
    let label = if on {
        "Aus Favoriten entfernen"
    } else {
        "Zu Favoriten hinzufügen"
    };
    let id = props.id.clone();
    html! {
        <button type="button" class={classes!("icon", "like", on.then_some("on"))} title={label}
            aria-label={format!("{}: {label}", props.title)}
            onclick={move |_| ctx.toggle_favorite(&id)}>{icon("heart")}</button>
    }
}

/// An entry only the calling page can offer.
#[derive(Clone, PartialEq)]
pub struct Extra {
    pub icon: &'static str,
    pub label: &'static str,
    pub danger: bool,
    pub disabled: bool,
    pub run: Callback<()>,
}
#[derive(Properties, PartialEq)]
pub struct MenuProps {
    pub track: Value,
    pub anchor: Anchor,
    pub onclose: Callback<()>,
    /// Opens "Zur Playlist hinzufügen" for the track.
    pub onadd: Callback<Value>,
    #[prop_or_default]
    pub extras: Vec<Extra>,
}
async fn start_radio(ctx: Ctx, seed: Value) {
    let nonce = (js_sys::Math::random() * 1e15) as u64;
    let path = format!(
        "/library/radio?seed={}&nonce={nonce}",
        api::encode(text(&seed, "id"))
    );
    let similar = match api::get(&path).await {
        Ok(value) => list(&value)
            .iter()
            .filter(|track| track["id"] != seed["id"])
            .cloned()
            .collect::<Vec<_>>(),
        Err(error) => return ctx.failure("Radio konnte nicht gestartet werden", error),
    };
    if similar.is_empty() {
        return ctx.failure(
            "Kein Radio möglich",
            "In deiner Bibliothek gibt es noch keine weiteren Titel, die dazu passen.",
        );
    }
    ctx.success(
        "Song-Radio",
        format!("{} ähnliche Titel aus deiner Bibliothek", similar.len()),
    );
    player::play(std::iter::once(seed).chain(similar).collect(), 0);
}
#[component(TrackMenu)]
pub fn track_menu(props: &MenuProps) -> Html {
    let ctx = use_context::<Ctx>().expect("collections context");
    let node = use_node_ref();
    let id = text(&props.track, "id");
    let favorite = ctx.is_favorite(id);
    let onkeydown = {
        let node = node.clone();
        Callback::from(move |event: KeyboardEvent| {
            let Some(items) = node.cast::<Element>().and_then(|menu| {
                menu.query_selector_all("[role=menuitem]:not(:disabled)")
                    .ok()
            }) else {
                return;
            };
            let items = (0..items.length())
                .filter_map(|index| items.get(index)?.dyn_into::<HtmlElement>().ok())
                .collect::<Vec<_>>();
            let active = web_sys::window()
                .and_then(|window| window.document()?.active_element())
                .and_then(|active| items.iter().position(|item| **item == active));
            let last = items.len().saturating_sub(1);
            let next = match event.key().as_str() {
                "ArrowDown" => active.map_or(0, |index| if index == last { 0 } else { index + 1 }),
                "ArrowUp" => active.map_or(last, |index| index.checked_sub(1).unwrap_or(last)),
                "Home" => 0,
                "End" => last,
                _ => return,
            };
            event.prevent_default();
            if let Some(item) = items.get(next) {
                let _ = item.focus();
            }
        })
    };
    let item = |name: &'static str,
                label: &str,
                danger: bool,
                disabled: bool,
                run: Callback<()>| {
        let onclose = props.onclose.clone();
        html! {
            <button type="button" role="menuitem" class={classes!(danger.then_some("destructive"))} {disabled}
                onclick={move |_| { onclose.emit(()); run.emit(()); }}>{icon(name)}{label}</button>
        }
    };
    // The player reports queued titles itself.
    let queue = |send: fn(Vec<Value>)| {
        let track = props.track.clone();
        Callback::from(move |()| send(vec![track.clone()]))
    };
    let radio = {
        let (ctx, track) = (ctx.clone(), props.track.clone());
        Callback::from(move |()| spawn_local(start_radio(ctx.clone(), track.clone())))
    };
    let add = {
        let track = props.track.clone();
        props.onadd.reform(move |()| track.clone())
    };
    let like = {
        let id = id.to_owned();
        Callback::from(move |()| ctx.toggle_favorite(&id))
    };
    let (artist, album) = (
        text(&props.track, "artist_id"),
        text(&props.track, "release_id"),
    );
    html! {
        <Modal label={format!("Aktionen für {}", text(&props.track, "title"))} class="menu"
            anchor={props.anchor} onclose={props.onclose.clone()}>
            <div role="menu" ref={node} {onkeydown}>
                <p class="muted" aria-hidden="true">{text(&props.track, "title")}</p>
                {item("next", "Als Nächstes abspielen", false, false, queue(player::play_next))}
                {item("queue", "Zur Warteschlange hinzufügen", false, false, queue(player::enqueue))}
                {item("radio", "Song-Radio starten", false, false, radio)}
                {item("list", "Zu Playlist hinzufügen …", false, false, add)}
                {item("heart", if favorite { "Aus Favoriten entfernen" } else { "Zu Favoriten hinzufügen" }, false, false, like)}
                if !artist.is_empty() {
                    <a role="menuitem" href={format!("/library/artists/{}", api::encode(artist))}>{icon("person")}{"Zum Künstler"}</a>
                }
                if !album.is_empty() {
                    <a role="menuitem" href={format!("/library/releases/{}", api::encode(album))}>{icon("disc")}{"Zum Album"}</a>
                }
                if !props.extras.is_empty() { <hr /> }
                {for props.extras.iter().map(|extra| item(extra.icon, extra.label, extra.danger, extra.disabled, extra.run.clone()))}
            </div>
        </Modal>
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Sort {
    Title,
    Artist,
    Album,
    Duration,
    Number,
}
const SORTS: [(Sort, &str, &str); 5] = [
    (Sort::Title, "title", "Titel"),
    (Sort::Artist, "artist", "Künstler"),
    (Sort::Album, "album", "Album"),
    (Sort::Duration, "duration", "Dauer"),
    (Sort::Number, "track_number", "Nummer"),
];
pub fn sorted(mut tracks: Vec<Value>, sort: Sort, descending: bool) -> Vec<Value> {
    let name = |track: &Value| match sort {
        Sort::Title => text(track, "title").to_lowercase(),
        Sort::Album => text(track, "album").to_lowercase(),
        _ => track["artists"][0]
            .as_str()
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| text(track, "album_artist"))
            .to_lowercase(),
    };
    let order = |by: Ordering| if descending { by.reverse() } else { by };
    match sort {
        Sort::Duration | Sort::Number => {
            let key = if sort == Sort::Duration {
                "duration_ms"
            } else {
                "track_number"
            };
            tracks.sort_by(|a, b| order(num(a, key).total_cmp(&num(b, key))));
        }
        // Each name is folded once, not on every comparison.
        _ if descending => tracks.sort_by_cached_key(|track| Reverse(name(track))),
        _ => tracks.sort_by_cached_key(name),
    }
    tracks
}

#[derive(Properties, PartialEq)]
pub struct TableProps {
    /// In the shown order, which is also the order that plays.
    pub tracks: Rc<Vec<Value>>,
    pub sort: Sort,
    pub descending: bool,
    pub onsort: Callback<Sort>,
    pub ondetails: Callback<String>,
    pub onchanged: Callback<()>,
}
#[component(TracksTable)]
pub fn tracks_table(props: &TableProps) -> Html {
    let ctx = use_context::<Ctx>().expect("collections context");
    let now = player::use_playing();
    let selection = use_state(HashSet::<String>::new);
    // When the selection toolbar above the viewport changes height, browsers
    // without scroll anchoring would move the checkbox away from the pointer.
    let table = use_node_ref();
    let before_toggle = use_mut_ref(|| None::<f64>);
    {
        let (table, before_toggle) = (table.clone(), before_toggle.clone());
        use_effect(move || {
            if let Some(top) = before_toggle.borrow_mut().take()
                && let Some(frame) = table.cast::<Element>()
                && let Ok(Some(main)) = frame.closest("#main")
                && top < main.get_bounding_client_rect().top()
            {
                let delta = frame.get_bounding_client_rect().top() - top;
                if delta.abs() >= 1. {
                    main.set_scroll_top(main.scroll_top() + delta.round() as i32);
                }
            }
        });
    }
    let menu = use_state(|| None::<(Value, Anchor)>);
    let adding = use_state(|| None::<Rc<Vec<Value>>>);
    let metadata = use_state(|| false);
    let tracks = &props.tracks;
    let selected = tracks
        .iter()
        .filter(|track| selection.contains(text(track, "id")))
        .collect::<Vec<_>>();
    let too_many = selected.len() > 100;
    // Copied on demand only: this can be the whole list.
    let copies = {
        let (selection, tracks) = (selection.clone(), tracks.clone());
        move || {
            let chosen = |track: &&Value| selection.contains(text(track, "id"));
            tracks.iter().filter(chosen).cloned().collect::<Vec<_>>()
        }
    };

    let header = |sort: Sort, label: &str| {
        let current = props.sort == sort;
        let name = if current && props.descending {
            "down"
        } else {
            "up"
        };
        html! {
            <button type="button" class={classes!("sort", current.then_some("on"))}
                onclick={props.onsort.reform(move |_| sort)}>{label}{icon(name)}</button>
        }
    };
    let aria = |sort: Sort| {
        (props.sort == sort).then_some(if props.descending {
            "descending"
        } else {
            "ascending"
        })
    };
    let select_all = {
        let (selection, tracks) = (selection.clone(), tracks.clone());
        on_check(move |on| {
            let ids = tracks.iter().map(|track| text(track, "id").to_owned());
            selection.set(if on { ids.collect() } else { HashSet::new() });
        })
    };
    let pick = {
        let onsort = props.onsort.clone();
        Callback::from(move |value: String| {
            if let Some((sort, ..)) = SORTS.iter().find(|(_, key, _)| *key == value) {
                onsort.emit(*sort);
            }
        })
    };
    let key = SORTS
        .iter()
        .find(|(sort, ..)| *sort == props.sort)
        .map_or("", |(_, key, _)| key);
    let current_sort = props.sort;
    let row = {
        let table = table.clone();
        let (tracks, selection, menu) = (tracks.clone(), selection.clone(), menu.clone());
        Callback::from(move |index: usize| {
            let track = &tracks[index];
            let (id, title) = (
                text(track, "id").to_owned(),
                text(track, "title").to_owned(),
            );
            let checked = selection.contains(&id);
            let current = now.0 == id;
            let playing = current && now.1;
            let play = if current {
                Callback::from(|()| player::toggle())
            } else {
                let tracks = tracks.clone();
                Callback::from(move |()| player::play(tracks.to_vec(), index))
            };
            let toggle = {
                let (table, before_toggle) = (table.clone(), before_toggle.clone());
                let (selection, id) = (selection.clone(), id.clone());
                on_check(move |on| {
                    let mut next = (*selection).clone();
                    if on {
                        next.insert(id.clone());
                    } else {
                        next.remove(&id);
                    }
                    *before_toggle.borrow_mut() = table
                        .cast::<Element>()
                        .map(|frame| frame.get_bounding_client_rect().top());
                    selection.set(next);
                })
            };
            let open = {
                let (menu, track) = (menu.clone(), track.clone());
                Callback::from(move |anchor: Option<Anchor>| {
                    if let Some(anchor) = anchor {
                        menu.set(Some((track.clone(), anchor)));
                    }
                })
            };
            let position = num(track, "track_number");
            html! {
                <tr key={id.clone()} data-row={index.to_string()} aria-rowindex={(index + 2).to_string()} aria-current={current.then_some("true")} data-track-row="" class={classes!(checked.then_some("selected"))}
                    ondblclick={{ let play = play.clone(); move |event: MouseEvent| if is_row_gesture(&event) { play.emit(()) } }}
                    oncontextmenu={open.reform(|event: MouseEvent| context_anchor(&event))}>
                    <td class="select"><input type="checkbox" aria-label={format!("{title} auswählen")} {checked} onchange={toggle} /></td>
                    <td class="number"><span aria-hidden="true">{if position > 0. { position.to_string() } else { "–".into() }}</span>
                        <button type="button" class="icon" title={if playing {"Pause"}else{"Abspielen"}} aria-label={format!("{title} {}",if playing {"pausieren"}else{"abspielen"})}
                            onclick={play.reform(|_| ())}>{icon(if playing {"pause"}else{"play"})}</button></td>
                    <td class="name"><button type="button" class="title" title={title.clone()} onclick={play.reform(|_| ())}>{&title}</button></td>
                    <td class="artist">{artist_link(track)}</td>
                    <td class="album">{if text(track, "album").is_empty() { html! { "–" } } else { album_link(track) }}</td>
                    <td class="format">{codec_badge(track)}</td>
                    <td class="text">{lyrics_badge(text(track, "lyrics_state"))}</td>
                    <td class="time">{duration(num(track, "duration_ms"))}</td>
                    <td class="actions"><Heart id={id} title={title.clone()} />
                        <button type="button" class="icon" title="Weitere Aktionen" aria-haspopup="menu"
                            aria-label={format!("Weitere Aktionen für {title}")}
                            onclick={open.reform(|event: MouseEvent| button_anchor(&event))}>{icon("more")}</button></td>
                </tr>
            }
        })
    };
    let clear = {
        let selection = selection.clone();
        move |_| selection.set(HashSet::new())
    };
    let enqueue = {
        let copies = copies.clone();
        move |_| player::enqueue(copies())
    };
    let add_selected = {
        let adding = adding.clone();
        move |_| adding.set(Some(Rc::new(copies())))
    };
    html! {
        <>
            if !selected.is_empty() {
                <div class="bulk" role="region" aria-label="Ausgewählte Titel">
                    <span>{format!("{} ausgewählt", selected.len())}</span>
                    if too_many { <span class="muted">{"Für Playlist und Metadaten maximal 100 Titel auswählen."}</span> }
                    <button type="button" class="primary" onclick={enqueue}>{"Zur Warteschlange"}</button>
                    <button type="button" disabled={too_many} onclick={add_selected}>{"Zur Playlist"}</button>
                    if ctx.admin {
                        <button type="button" disabled={too_many}
                            onclick={{ let metadata = metadata.clone(); move |_| metadata.set(true) }}>{"Metadaten bearbeiten"}</button>
                    }
                    <button type="button" onclick={clear}>{"Auswahl aufheben"}</button>
                </div>
            }
            <div class="compact-sort">
                <Select label="Titel sortieren nach" value={key} onchange={pick}
                    options={SORTS.map(|(_, key, label)| (key.to_owned(), label.to_owned())).to_vec()} />
                <button type="button" class="icon" aria-label={if props.descending { "Aufsteigend sortieren" } else { "Absteigend sortieren" }}
                    onclick={props.onsort.reform(move |_| current_sort)}>{icon(if props.descending { "down" } else { "up" })}</button>
            </div>
            <div class="table" ref={table}>
                <table aria-rowcount={(tracks.len() + 1).to_string()}>
                    <thead><tr aria-rowindex="1">
                        <th scope="col" class="select"><input type="checkbox" aria-label="Alle angezeigten Titel auswählen"
                            checked={!tracks.is_empty() && selected.len() == tracks.len()} onchange={select_all} /></th>
                        <th scope="col" class="number" aria-sort={aria(Sort::Number)}>{header(Sort::Number, "#")}</th>
                        <th scope="col" class="name" aria-sort={aria(Sort::Title)}>{header(Sort::Title, "Titel")}</th>
                        <th scope="col" class="artist" aria-sort={aria(Sort::Artist)}>{header(Sort::Artist, "Künstler")}</th>
                        <th scope="col" class="album" aria-sort={aria(Sort::Album)}>{header(Sort::Album, "Album")}</th>
                        <th scope="col" class="format">{"Format"}</th>
                        <th scope="col" class="text">{"Songtext"}</th>
                        <th scope="col" class="time" aria-sort={aria(Sort::Duration)}>{header(Sort::Duration, "Dauer")}</th>
                        <th scope="col" class="actions" aria-label="Aktionen"></th>
                    </tr></thead>
                    <Rows tag="tbody" count={tracks.len()} {row} />
                </table>
            </div>
            if let Some((track, anchor)) = &*menu {
                <TrackMenu track={track.clone()} anchor={*anchor}
                    onclose={{ let menu = menu.clone(); move |()| menu.set(None) }}
                    onadd={{ let adding = adding.clone(); move |track| adding.set(Some(Rc::new(vec![track]))) }}
                    extras={vec![Extra { icon: "info", label: "Details anzeigen", danger: false, disabled: false,
                        run: { let id = text(track, "id").to_owned(); props.ondetails.reform(move |()| id.clone()) } }]} />
            }
            if let Some(tracks) = &*adding {
                <AddDialog tracks={tracks.clone()} onclose={{ let adding = adding.clone(); move |()| adding.set(None) }} />
            }
            if *metadata {
                <MetadataDialog ids={selected.iter().map(|track| text(track, "id").to_owned()).collect::<Vec<_>>()}
                    onsaved={props.onchanged.clone()} onclose={{ let metadata = metadata.clone(); move |()| metadata.set(false) }} />
            }
        </>
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn sorts_by_name_and_number_in_both_directions() {
        let tracks = vec![
            json!({"id":"1","title":"b","artists":["Z"],"duration_ms":10}),
            json!({"id":"2","title":"A","artists":[],"album_artist":"a","duration_ms":9}),
        ];
        let ids = |sort, down| {
            sorted(tracks.clone(), sort, down)
                .iter()
                .map(|track| text(track, "id").to_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(ids(Sort::Title, false), ["2", "1"]);
        assert_eq!(ids(Sort::Title, true), ["1", "2"]);
        assert_eq!(ids(Sort::Artist, true), ["1", "2"]);
        assert_eq!(ids(Sort::Duration, false), ["2", "1"]);
    }
}
