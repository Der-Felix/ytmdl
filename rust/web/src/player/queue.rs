//! The queue and the tracks played before, in the drawer and the large player.
use super::js;
use super::state::{State, Status, Track, id, origin, seconds, text};
use super::ui::{Cover, IconButton, SaveQueue, TrackActions, artist_link, icon, length};
use super::{act, clear, leave, play, use_player};
use crate::collections::rows::Rows;
use std::{collections::HashMap, rc::Rc};
use wasm_bindgen::JsCast;
use yew::prelude::*;

#[derive(Clone, Copy, PartialEq)]
enum Section {
    Played,
    Current,
    User,
    List,
    Similar,
}
fn section(track: &Track, at: usize, current: usize) -> Section {
    match (at.cmp(&current), origin(track)) {
        (std::cmp::Ordering::Less, _) => Section::Played,
        (std::cmp::Ordering::Equal, _) => Section::Current,
        (_, "user") => Section::User,
        (_, "autoplay") => Section::Similar,
        _ => Section::List,
    }
}

/// The entries a new section starts with.
fn headings(queue: &[Track], current: usize) -> Vec<usize> {
    let part = |at: usize| section(&queue[at], at, current);
    (0..queue.len())
        .filter(|at| *at == 0 || part(at - 1) != part(*at))
        .collect()
}

#[component(QueuePanel)]
pub fn queue_panel() -> Html {
    let place = use_player(|s| (s.queue.clone(), s.index));
    let (count, more) = (place.0.len(), place.1 + 1 < place.0.len());
    // Not on every tick of the playback: the queue can be long.
    let left = *use_memo((*place).clone(), |(queue, index)| {
        queue.iter().skip(*index).map(|t| seconds(t)).sum::<f64>()
    });
    let autoplay = *use_player(|s| s.autoplay);
    let played = *use_player(|s| s.history.len());
    let history = use_state(|| false);
    let saving = use_state(|| false);
    let show = |to: bool| {
        let history = history.clone();
        Callback::from(move |_: MouseEvent| history.set(to))
    };
    let save = |to: bool| {
        let saving = saving.clone();
        Callback::from(move |()| saving.set(to))
    };
    let pressed = |on: bool| if on { "true" } else { "false" };
    html! {
        <div class="player-queue">
            <div class="row">
                <button type="button" aria-pressed={pressed(!*history)} onclick={show(false)}>{format!("Titel ({count})")}</button>
                <button type="button" aria-pressed={pressed(*history)} onclick={show(true)}>{format!("Verlauf ({played})")}</button>
                if !*history && more {
                    <button type="button" onclick={|_| act(State::clear_upcoming)}>{"Nächste leeren"}</button>
                }
                if !*history && count > 0 {
                    <button type="button" class="danger" onclick={|_| clear()}>{"Leeren"}</button>
                }
            </div>
            if *history {
                <History />
            } else if count == 0 {
                <p class="muted">{"Die Warteschlange ist leer. Spiele einen Titel oder ein Album aus deiner Bibliothek ab."}</p>
            } else {
                <div class="row">
                    <label title="Spielt am Ende der Warteschlange ähnliche Titel aus deiner Bibliothek">
                        <input type="checkbox" role="switch" checked={autoplay} onchange={|_| act(|s| s.autoplay = !s.autoplay)} />
                        {" Automatisch weiterspielen"}
                    </label>
                    <button type="button" onclick={save(true).reform(|_| ())}>{"Als Playlist speichern"}</button>
                </div>
                <List />
                <p class="muted">{format!("Verbleibend: {}", length(left))}</p>
            }
            if *saving { <SaveQueue onclose={save(false)} /> }
        </div>
    }
}

/// The entry under the pointer, and how far its list has to scroll for more.
fn entry_at(event: &PointerEvent) -> Option<usize> {
    let (x, y) = (event.client_x() as f32, event.client_y() as f32);
    let target = js::document()?
        .element_from_point(x, y)?
        .closest("[data-row]")
        .ok()??;
    if let Some(list) = target.closest(".player-scroll").ok().flatten() {
        let edges = list.get_bounding_client_rect();
        let step = if f64::from(y) < edges.top() + 48. {
            -16
        } else if f64::from(y) > edges.bottom() - 48. {
            16
        } else {
            0
        };
        list.set_scroll_top(list.scroll_top() + step);
    }
    target.get_attribute("data-row")?.parse().ok()
}

#[component(List)]
fn list() -> Html {
    let state = use_player(|s| (s.queue.clone(), s.index, s.context.clone()));
    let playing = *use_player(|s| s.status == Status::Playing);
    let drag = use_state(|| None::<(usize, usize)>);
    let menu = use_state(|| None::<usize>);
    let said = use_state(String::new);
    // The entry whose grip gets the focus back after it moved.
    let moved = use_mut_ref(|| None::<usize>);
    let node = use_node_ref();
    let (queue, current, _) = &*state;
    {
        let (moved, node) = (moved.clone(), node.clone());
        use_effect(move || {
            if let Some(at) = moved.take()
                && let Some(list) = node.cast::<web_sys::Element>()
                && let Ok(Some(grip)) =
                    list.query_selector(&format!("[data-row=\"{at}\"] .player-grip"))
                && let Ok(grip) = grip.dyn_into::<web_sys::HtmlElement>()
            {
                let _ = grip.focus();
                // A grip that kept the focus while it moved does not scroll.
                let (entry, view) = (
                    grip.get_bounding_client_rect(),
                    list.get_bounding_client_rect(),
                );
                let by =
                    (entry.top() - view.top()).min(0.) + (entry.bottom() - view.bottom()).max(0.);
                if by != 0. {
                    list.set_scroll_top(list.scroll_top() + by as i32);
                }
            }
        });
    }
    let reorder = {
        let said = said.setter();
        Callback::from(move |(from, to): (usize, usize)| {
            act(|s| s.reorder(from, to));
            said.set(format!("Titel an Position {} verschoben.", to + 1));
        })
    };
    let onpointerdown = {
        let drag = drag.setter();
        Callback::from(move |e: PointerEvent| {
            if e.button() == 0
                && let Some(grip) = js::closest(e.target(), ".player-grip")
                && let Some(at) = entry_at(&e)
            {
                let _ = grip.set_pointer_capture(e.pointer_id());
                drag.set(Some((at, at)));
            }
        })
    };
    let onpointermove = {
        let drag = drag.clone();
        Callback::from(move |e: PointerEvent| {
            if let Some((from, to)) = *drag
                && let Some(at) = entry_at(&e)
                && at != to
            {
                drag.set(Some((from, at)));
            }
        })
    };
    let onpointerup = {
        let (drag, reorder) = (drag.clone(), reorder.clone());
        Callback::from(move |_: PointerEvent| {
            if let Some((from, to)) = *drag {
                drag.set(None);
                if from != to {
                    reorder.emit((from, to));
                }
            }
        })
    };
    let onpointercancel = {
        let drag = drag.setter();
        Callback::from(move |_: PointerEvent| drag.set(None))
    };
    let onkeydown = {
        let (moved, count, reorder) = (moved.clone(), queue.len(), reorder.clone());
        Callback::from(move |e: KeyboardEvent| {
            let step: isize = match &*e.key() {
                "ArrowUp" => -1,
                "ArrowDown" => 1,
                _ => return,
            };
            let Some(entry) = js::closest(e.target(), ".player-grip")
                .and_then(|g| js::closest(Some(g.into()), "[data-row]"))
            else {
                return;
            };
            let Some(from) = entry
                .get_attribute("data-row")
                .and_then(|a| a.parse::<usize>().ok())
            else {
                return;
            };
            e.prevent_default();
            if let Some(to) = from.checked_add_signed(step).filter(|to| *to < count) {
                moved.replace(Some(to));
                reorder.emit((from, to));
            }
        })
    };
    let open = {
        let menu = menu.setter();
        Callback::from(move |at| menu.set(Some(at)))
    };
    // The same track can be queued twice: how often it came before each entry.
    let repeats = use_memo(queue.clone(), |queue| {
        let mut seen = HashMap::<&str, usize>::new();
        queue
            .iter()
            .map(|t| *seen.entry(id(t)).and_modify(|n| *n += 1).or_insert(0))
            .collect::<Vec<_>>()
    });
    let headings = use_memo((queue.clone(), *current), |(queue, current)| {
        Rc::new(headings(queue, *current))
    });
    let row = {
        let (state, repeats, headings) = (state.clone(), repeats.clone(), headings.clone());
        let (drag, open) = (*drag, open.clone());
        Callback::from(move |at: usize| {
            let (queue, current, context) = &*state;
            let track = &queue[at];
            let part = section(track, at, *current);
            let heading = headings.binary_search(&at).is_ok().then(|| match part {
                Section::Played => "Zuvor gespielt".into(),
                Section::Current => "Aktueller Titel".into(),
                Section::User => "Als Nächstes".into(),
                Section::Similar => "Ähnliche Titel".into(),
                Section::List => context.as_ref().map_or_else(
                    || "Weiter in der Warteschlange".into(),
                    |c| format!("Weiter aus: {}", text(c, "title")),
                ),
            });
            let mark = drag.and_then(|(from, to)| match at {
                _ if at == from => Some("dragged"),
                _ if at == to => Some(if to < from { "before" } else { "after" }),
                _ => None,
            });
            html! {<Row key={format!("{}#{}", id(track), repeats[at])} {at} count={queue.len()} track={track.clone()} {part} {heading} {mark}
            playing={playing && part == Section::Current} menu={open.clone()} />}
        })
    };
    let chosen = menu.and_then(|at| queue.get(at).map(|t| (at, t.clone())));
    let close = {
        let menu = menu.setter();
        Callback::from(move |()| menu.set(None))
    };
    html! {<>
        <div ref={node} class="player-scroll" {onpointerdown} {onpointermove} {onpointerup} {onpointercancel} {onkeydown}>
            <Rows tag="ol" label="Titel in der Warteschlange" count={queue.len()} {row} headings={(*headings).clone()}
                keep={drag.map(|(from, _)| from)} />
        </div>
        <p class="player-hidden" role="status">{&*said}</p>
        if let Some((at, track)) = chosen {
            <TrackActions {track} onclose={close.clone()}>
                if at > 0 { <button type="button" onclick={step(&reorder, &close, at, at - 1)}>{"Nach oben verschieben"}</button> }
                if at + 1 < queue.len() {
                    <button type="button" onclick={step(&reorder, &close, at, at + 1)}>{"Nach unten verschieben"}</button>
                }
                <button type="button" class="danger" onclick={close.reform(move |_: MouseEvent| act(|s| s.remove(at)))}>
                    {"Aus Warteschlange entfernen"}</button>
            </TrackActions>
        }
    </>}
}
fn step(
    reorder: &Callback<(usize, usize)>,
    close: &Callback<()>,
    from: usize,
    to: usize,
) -> Callback<MouseEvent> {
    let (reorder, close) = (reorder.clone(), close.clone());
    Callback::from(move |_| {
        reorder.emit((from, to));
        close.emit(());
    })
}

#[derive(Properties, PartialEq)]
struct RowProps {
    at: usize,
    count: usize,
    track: Track,
    part: Section,
    playing: bool,
    heading: Option<String>,
    /// How the entry looks while one is dragged.
    mark: Option<&'static str>,
    menu: Callback<usize>,
}
#[component(Row)]
fn row(p: &RowProps) -> Html {
    let (at, title) = (p.at, text(&p.track, "title"));
    let current = p.part == Section::Current;
    let quiet = matches!(p.part, Section::Played | Section::Similar);
    html! {
        <li data-row={at.to_string()} aria-posinset={(at + 1).to_string()} aria-setsize={p.count.to_string()}
            class={classes!("player-entry", p.mark, current.then_some("current"), quiet.then_some("quiet"))}>
            if let Some(heading) = &p.heading { <h3 title={heading.clone()}>{heading}</h3> }
            <div class="player-line">
                <button type="button" class="player-button player-grip" aria-label={format!("{title} verschieben")}
                    title="Ziehen oder mit ↑ und ↓ verschieben">{icon("grip")}</button>
                <Cover track={p.track.clone()} size={128} />
                <div class="player-names">
                    <button type="button" class="player-title" aria-current={current.then_some("true")}
                        aria-label={format!("{title} abspielen")} onclick={move |_| leave(|s| s.go(at))}>{title}</button>
                    <span class="muted">{artist_link(&p.track)}{p.playing.then_some(" · läuft")}</span>
                </div>
                <span class="muted player-length">{length(seconds(&p.track))}</span>
                <IconButton icon="close" class="player-remove" label={format!("{title} aus Warteschlange entfernen")}
                    onclick={move |()| act(|s| s.remove(at))} />
                <IconButton icon="more" label={format!("Weitere Aktionen für {title}")} onclick={p.menu.reform(move |()| at)} />
            </div>
        </li>
    }
}

#[component(History)]
fn history() -> Html {
    let history = use_player(|s| s.history.clone());
    let menu = use_state(|| None::<Track>);
    if history.is_empty() {
        return html! { <p class="muted">{"Noch nichts gespielt."}</p> };
    }
    let close = {
        let menu = menu.setter();
        Callback::from(move |()| menu.set(None))
    };
    html! {<>
        <ol class="player-scroll" aria-label="Zuletzt gespielte Titel">{for history.iter().map(|h| {
            let track = Track::new(h["track"].clone());
            let (title, again) = (text(&track, "title").to_owned(), track.clone());
            let open = {
                let (menu, track) = (menu.setter(), track.clone());
                Callback::from(move |()| menu.set(Some(track.clone())))
            };
            html! {
                <li key={id(&track).to_owned()} class="player-entry"><div class="player-line">
                    <Cover track={track.clone()} size={128} />
                    <div class="player-names">
                        <button type="button" class="player-title" aria-label={format!("{title} abspielen")}
                            onclick={move |_| play(vec![(*again).clone()], 0)}>{&title}</button>
                        <span class="muted">{artist_link(&track)}</span>
                    </div>
                    <span class="muted player-length">{length(seconds(&track))}</span>
                    <IconButton icon="more" label={format!("Weitere Aktionen für {title}")} onclick={open} />
                </div></li>
            }
        })}</ol>
        if let Some(track) = (*menu).clone() {
            <TrackActions track={track.clone()} onclose={close.clone()}>
                <button type="button" onclick={queue(&track, &close, super::play_next)}>{"Als Nächstes abspielen"}</button>
                <button type="button" onclick={queue(&track, &close, super::enqueue)}>{"Zur Warteschlange hinzufügen"}</button>
            </TrackActions>
        }
    </>}
}
fn queue(
    track: &Track,
    close: &Callback<()>,
    run: fn(Vec<serde_json::Value>),
) -> Callback<MouseEvent> {
    let (track, close) = (track.clone(), close.clone());
    Callback::from(move |_| {
        run(vec![(*track).clone()]);
        close.emit(());
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_heading_starts_every_section() {
        let queue: Vec<Track> = ["", "", "", "user", "user", "", "autoplay", "user"]
            .map(|origin| Rc::new(json!({"id": "a", "queueOrigin": origin})))
            .into();
        assert_eq!(headings(&queue, 1), [0, 1, 2, 3, 5, 6, 7]);
        assert_eq!(headings(&queue, 7), [0, 7]);
        assert!(headings(&[], 0).is_empty());
    }
}
