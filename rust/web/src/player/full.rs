//! The large player at `/player`.
use super::bar::{Heart, SeekBar, Transport, Volume};
use super::js;
use super::queue::QueuePanel;
use super::sound::{Audio, Equalizer, Visualizer};
use super::state::{Track, id, parse_lrc, text};
use super::ui::{
    Cover, IconButton, TrackActions, album_link, artist_link, chosen, cover_url, icon,
};
use super::{act, start_radio, use_player};
use crate::api;
use gloo_events::EventListener;
use gloo_timers::callback::Timeout;
use serde_json::Value;
use std::rc::Rc;
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::spawn_local;
use yew::prelude::*;

const PANELS: [(&str, &str); 4] = [
    ("lyrics", "Songtext"),
    ("queue", "Warteschlange"),
    ("equalizer", "Equalizer"),
    ("audio", "Audio"),
];
/// Longer than the drawer takes to slide shut.
const SLIDE: u32 = 400;
/// Titles from here on are set smaller.
const LONG: usize = 42;
const SPEEDS: [f64; 7] = [0.5, 0.75, 1., 1.25, 1.5, 1.75, 2.];
const SLEEP: [(&str, &str); 7] = [
    ("off", "Aus"),
    ("15", "15 Minuten"),
    ("30", "30 Minuten"),
    ("45", "45 Minuten"),
    ("60", "60 Minuten"),
    ("end_of_track", "Nach aktuellem Titel"),
    ("end_of_album", "Nach aktuellem Album"),
];
const HANDOFF: &str = "/library?view=tools&tool=handoff";

/// The panel an address opens, with the names older links use.
fn panel_of(query: &str) -> Option<usize> {
    match query.split('&').find_map(|p| p.strip_prefix("tab="))? {
        "lyrics" => Some(0),
        "queue" => Some(1),
        "eq" | "parametric" | "equalizer" => Some(2),
        "dsp" | "audio" => Some(3),
        _ => None,
    }
}
fn fullscreen() -> bool {
    js::document().is_some_and(|d| d.fullscreen_element().is_some())
}

#[derive(Properties, PartialEq)]
pub struct FullProps {
    pub query: String,
    /// The page the player was opened from.
    pub back: String,
}
#[component(Full)]
pub fn full(p: &FullProps) -> Html {
    let track = use_player(|s| s.current().cloned());
    let (speed, sleep) = (
        *use_player(|s| s.sound.playback_rate),
        use_player(|s| s.sleep.clone()),
    );
    let panel = use_state(|| panel_of(&p.query));
    // What the drawer shows. It outlives `panel` until the drawer has slid shut.
    let drawn = use_state(|| *panel);
    let dialog = use_state(|| None::<bool>);
    let wide = use_state_eq(fullscreen);
    {
        let panel = panel.setter();
        use_effect_with(p.query.clone(), move |query| panel.set(panel_of(query)));
    }
    {
        let drawn = drawn.setter();
        use_effect_with(*panel, move |panel| {
            let empty = if panel.is_some() {
                drawn.set(*panel);
                None
            } else {
                Some(Timeout::new(SLIDE, move || drawn.set(None)))
            };
            move || drop(empty)
        });
    }
    {
        let wide = wide.setter();
        use_effect_with((), move |()| {
            let listener = js::document().map(|d| {
                EventListener::new(&d, "fullscreenchange", move |_| wide.set(fullscreen()))
            });
            move || drop(listener)
        });
    }
    let close = {
        let panel = panel.clone();
        Callback::from(move |()| {
            // The focus must not stay in the hidden drawer.
            if let Some(i) = *panel
                && let Some(button) = js::document()
                    .and_then(|d| d.get_element_by_id(&format!("player-open-{}", PANELS[i].0)))
                && let Ok(button) = button.dyn_into::<web_sys::HtmlElement>()
            {
                let _ = button.focus();
            }
            panel.set(None);
        })
    };
    {
        let close = close.clone();
        use_effect_with((p.back.clone(), *panel), move |(back, panel)| {
            let (back, open) = (back.clone(), panel.is_some());
            let listener = web_sys::window().map(|w| {
                EventListener::new(&w, "keydown", move |e| {
                    if !e
                        .dyn_ref::<KeyboardEvent>()
                        .is_some_and(|e| e.key() == "Escape" && !e.default_prevented())
                    {
                        return;
                    }
                    let Some(page) = js::document() else { return };
                    // An open dialog or the full screen takes this Escape.
                    let dialog =
                        page.query_selector("dialog[open],[role=dialog],[role=alertdialog]");
                    if page.fullscreen_element().is_some() || !matches!(dialog, Ok(None)) {
                        return;
                    }
                    if open {
                        close.emit(());
                    } else {
                        api::navigate(&back);
                    }
                })
            });
            move || drop(listener)
        });
    }
    let leave = {
        let back = p.back.clone();
        move |_: MouseEvent| api::navigate(&back)
    };
    let Some(track) = (*track).clone() else {
        return html! {
            <section class="player-page player-idle">
                <button type="button" onclick={leave}>{"← Zurück"}</button>
                <h1>{"Kein Titel in Wiedergabe"}</h1>
                <p class="muted">{"Wähle einen Titel oder ein Album aus deiner Bibliothek, oder übernimm die Wiedergabe eines anderen Geräts."}</p>
                <p class="row"><a href="/library">{"Zur Musikbibliothek"}</a><a href={HANDOFF}>{"Geräteübergabe"}</a></p>
            </section>
        };
    };
    let radio = {
        let track = track.clone();
        move |()| start_radio(track.clone())
    };
    let ask = |what: Option<bool>| {
        let dialog = dialog.clone();
        Callback::from(move |()| dialog.set(what))
    };
    // The whole document, so that dialogs and notices stay visible; player.css hides the menu.
    let resize = |()| {
        let Some(page) = js::document() else { return };
        if page.fullscreen_element().is_some() {
            page.exit_fullscreen();
        } else if let Some(root) = page.document_element() {
            let _ = root.request_fullscreen();
        }
    };
    // iPhones have no full screen for pages.
    let resizable = js::document().is_some_and(|d| js::get(&d, "fullscreenEnabled") == true);
    let open = panel.is_some();
    let title = text(&track, "title").to_owned();
    html! {
        <section class="player-page" aria-label="Player">
            <Cover class="player-backdrop" track={track.clone()} size={128} key={cover_url(&track, 128)} />
            <button type="button" class="player-back" onclick={leave} title="Zurück (Esc)">{"← Zurück"}</button>
            <div class="player-dock" role="group" aria-label="Player-Bereiche">
                {for PANELS.iter().enumerate().map(|(i, (key, name))| {
                    let on = *panel == Some(i);
                    let (panel, close) = (panel.clone(), close.clone());
                    html! {
                        // Phones on their side show the icon alone.
                        <button type="button" id={format!("player-open-{key}")} aria-label={*name} title={*name} aria-controls="player-panel"
                            aria-expanded={if on { "true" } else { "false" }}
                            onclick={move |_| if on { close.emit(()) } else { panel.set(Some(i)) }}>{icon(key)}<span>{*name}</span></button>
                    }
                })}
            </div>
            <div class="player-tools">
                <IconButton icon="radio" label="Song-Radio starten" onclick={radio} />
                <a class="player-button" href={HANDOFF} title="Geräteübergabe" aria-label="Geräteübergabe">
                    {icon("device")}</a>
                if resizable {
                    <IconButton icon={if *wide { "shrink" } else { "expand" }}
                        label={if *wide { "Vollbild beenden" } else { "Vollbild" }} onclick={resize} />
                }
            </div>
            <div class={classes!("player-columns", open.then_some("open"))}>
                <div class="player-main">
                    <div class="player-art"><Cover track={track.clone()} size={800} /><Visualizer /></div>
                    <div class="player-info">
                        <div class="player-about">
                            <h1 class={(title.chars().count() >= LONG).then_some("long")} title={title.clone()}>{title}</h1>
                            <p>{artist_link(&track)}</p>
                            <p class="muted">
                                {album_link(&track)}
                                {track["year"].as_u64().filter(|y| *y > 0).map(|y| format!(" ({y})"))}
                                {track["codec"].as_str().filter(|c| !c.is_empty()).map(|c| format!(" · {}", c.to_uppercase()))}
                            </p>
                        </div>
                        <div class="player-controls">
                            <SeekBar />
                            <Transport />
                            <div class="player-tools">
                                <div>
                                    <Heart />
                                    <IconButton icon="add" label="Zur Playlist hinzufügen" onclick={ask(Some(true))} />
                                    <IconButton icon="more" label="Weitere Aktionen" onclick={ask(Some(false))} />
                                </div>
                                <Volume />
                                <div>
                                    <label class={classes!("player-pill", (speed != 1.).then_some("on"))} title="Geschwindigkeit">{icon("speed")}
                                        <select aria-label="Geschwindigkeit" onchange={|e: Event| act(|s| s.tune(|s| s.playback_rate = chosen(&e).parse().unwrap_or(1.)))}>
                                            {for SPEEDS.iter().map(|v| html! {
                                                <option value={v.to_string()} selected={*v == speed}>{format!("{v}×").replace('.', ",")}</option>
                                            })}
                                        </select></label>
                                    <label class={classes!("player-pill", (*sleep != "off").then_some("on"))} title="Sleep-Timer">{icon("sleep")}
                                        <select aria-label="Sleep-Timer" onchange={|e: Event| act(|s| s.sleep(&chosen(&e), js_sys::Date::now()))}>
                                            {for SLEEP.iter().map(|(v, name)| html! { <option value={*v} selected={**v == **sleep}>{*name}</option> })}
                                        </select></label>
                                </div>
                            </div>
                        </div>
                    </div>
                </div>
                <section class="player-panel" id="player-panel" aria-label={drawn.map(|i| PANELS[i].1)}>
                    if let Some((key, name)) = drawn.map(|i| PANELS[i]) {
                        <header>
                            <h2>{name}</h2>
                            <IconButton icon="close" label="Bereich schließen" onclick={close} />
                        </header>
                        // The plain text and the settings scroll here, by keyboard too.
                        <div class="player-panel-body" key={key} role="group" aria-label={name} tabindex="0">
                            {match key {
                                "queue" => html! { <QueuePanel /> },
                                "equalizer" => html! { <Equalizer /> },
                                "audio" => html! { <Audio /> },
                                _ => html! { <Lyrics key={id(&track).to_owned()} track={track.clone()} /> },
                            }}
                        </div>
                    }
                </section>
            </div>
            if let Some(playlists) = *dialog {
                <TrackActions {track} {playlists} onclose={ask(None)} />
            }
        </section>
    }
}

#[derive(Properties, PartialEq)]
struct LyricsProps {
    track: Track,
}
/// Mounted anew for each track, so an answer never lands on another one.
#[component(Lyrics)]
fn lyrics(p: &LyricsProps) -> Html {
    let found = use_state(|| None::<Value>);
    let busy = use_state(|| true);
    let error = use_state(String::new);
    let path = format!("/library/tracks/{}/lyrics", api::encode(id(&p.track)));
    {
        let (found, busy, path) = (found.setter(), busy.setter(), path.clone());
        use_effect_with((), move |()| {
            spawn_local(async move {
                found.set(api::get(&path).await.ok());
                busy.set(false);
            });
        });
    }
    let refresh = {
        let (found, busy, error) = (found.setter(), busy.setter(), error.setter());
        move |_: MouseEvent| {
            let (found, busy, error, path) = (
                found.clone(),
                busy.clone(),
                error.clone(),
                format!("{path}/refresh"),
            );
            busy.set(true);
            error.set(String::new());
            spawn_local(async move {
                match api::request("POST", &path, None).await {
                    Ok(data) => found.set(Some(data)),
                    Err(e) => error.set(e),
                }
                busy.set(false);
            });
        }
    };
    let content = found
        .as_ref()
        .map(|f| text(f, "content").to_owned())
        .unwrap_or_default();
    let synced = found.as_ref().is_some_and(|f| f["synced"] == true);
    let lines = use_memo((content.clone(), synced), |(content, synced)| {
        if *synced {
            parse_lrc(content)
        } else {
            Vec::new()
        }
    });
    if *busy {
        return html! { <p class="muted" role="status">{"Songtext wird geladen …"}</p> };
    }
    if !lines.is_empty() {
        return html! { <Lines key={content} {lines} /> };
    }
    if !content.is_empty() {
        let source = found
            .as_ref()
            .map(|f| text(f, "provider").to_owned())
            .filter(|s| !s.is_empty());
        return html! {<>
            <p class="player-text">{content}</p>
            if let Some(source) = source { <p class="muted">{format!("Quelle: {source}")}</p> }
        </>};
    }
    html! {<>
        <p>{"Kein Songtext verfügbar"}</p>
        <p class="muted">{"Für diesen Titel gibt es in der Bibliothek noch keinen Songtext."}</p>
        if !error.is_empty() { <p class="error" role="alert">{&*error}</p> }
        <button type="button" onclick={refresh}>{"Songtext nachladen"}</button>
    </>}
}

#[derive(Properties, PartialEq)]
struct LinesProps {
    lines: Rc<Vec<(f64, String)>>,
}
#[component(Lines)]
fn lines(p: &LinesProps) -> Html {
    let active = {
        let lines = p.lines.clone();
        *use_player(move |s| {
            lines
                .partition_point(|(at, _)| *at <= s.time)
                .checked_sub(1)
        })
    };
    let follow = use_state(|| true);
    let node = use_node_ref();
    {
        let node = node.clone();
        use_effect_with((active, *follow), move |(active, follow)| {
            // Only the panel scrolls; `scrollIntoView` would move the page too.
            let Some(list) = node.cast::<web_sys::Element>().filter(|_| *follow) else {
                return;
            };
            if let Some(line) = active.and_then(|i| list.children().item(i as u32)) {
                let (line, view) = (
                    line.get_bounding_client_rect(),
                    list.get_bounding_client_rect(),
                );
                let shift = line.top() - view.top() - (view.height() - line.height()) / 2.;
                list.set_scroll_top(list.scroll_top() + shift as i32);
            }
        });
    }
    let toggle = {
        let follow = follow.clone();
        move |_: MouseEvent| follow.set(!*follow)
    };
    let stop = follow.setter();
    let (wheel, touch) = (stop.clone(), stop);
    html! {<>
        <button type="button" aria-pressed={if *follow { "true" } else { "false" }} onclick={toggle}>{"Text folgen"}</button>
        <div ref={node} class="player-lines player-scroll" onwheel={move |_: WheelEvent| wheel.set(false)}
            ontouchmove={move |_: TouchEvent| touch.set(false)}>
            {for p.lines.iter().enumerate().map(|(i, (at, words))| {
                let (at, on) = (*at, active == Some(i));
                html! {
                    <button type="button" class={on.then_some("current")} aria-current={on.then_some("true")}
                        onclick={move |_| act(|s| s.seek(at))}>{if words.is_empty() { "♪" } else { words }}</button>
                }
            })}
        </div>
    </>}
}

#[cfg(test)]
mod tests {
    use super::panel_of;

    #[test]
    fn only_a_named_panel_opens() {
        assert_eq!(panel_of(""), None);
        assert_eq!(panel_of("tab=odd"), None);
        assert_eq!(panel_of("a=b&tab=queue"), Some(1));
        assert_eq!(
            (panel_of("tab=eq"), panel_of("tab=dsp")),
            (Some(2), Some(3))
        );
    }
}
