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
use serde_json::Value;
use std::rc::Rc;
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::spawn_local;
use yew::prelude::*;

const TABS: [(&str, &str); 4] = [
    ("lyrics", "Songtext"),
    ("queue", "Warteschlange"),
    ("equalizer", "Equalizer"),
    ("audio", "Audio"),
];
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

/// The tab an address asks for, with the names older links use.
fn tab_of(query: &str) -> usize {
    let tab = query
        .split('&')
        .find_map(|p| p.strip_prefix("tab="))
        .unwrap_or_default();
    match tab {
        "queue" => 1,
        "eq" | "parametric" | "equalizer" => 2,
        "dsp" | "audio" => 3,
        _ => 0,
    }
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
    let tab = use_state(|| tab_of(&p.query));
    let dialog = use_state(|| None::<bool>);
    {
        let tab = tab.setter();
        use_effect_with(p.query.clone(), move |query| tab.set(tab_of(query)));
    }
    use_effect_with(p.back.clone(), |back| {
        let back = back.clone();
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
                let open = page.query_selector("dialog[open],[role=dialog],[role=alertdialog]");
                if page.fullscreen_element().is_none() && matches!(open, Ok(None)) {
                    api::navigate(&back);
                }
            })
        });
        move || drop(listener)
    });
    let leave = {
        let back = p.back.clone();
        move |_: MouseEvent| api::navigate(&back)
    };
    let Some(track) = (*track).clone() else {
        return html! {
            <section class="player-page">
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
    let fullscreen = |()| {
        let Some(page) = js::document() else { return };
        if page.fullscreen_element().is_some() {
            page.exit_fullscreen();
        } else if let Some(root) = page.document_element() {
            let _ = root.request_fullscreen();
        }
    };
    let onkeydown = {
        let tab = tab.clone();
        Callback::from(move |e: KeyboardEvent| {
            let to = match &*e.key() {
                "ArrowRight" => (*tab + 1) % TABS.len(),
                "ArrowLeft" => (*tab + TABS.len() - 1) % TABS.len(),
                "Home" => 0,
                "End" => TABS.len() - 1,
                _ => return,
            };
            e.prevent_default();
            tab.set(to);
            if let Some(button) = js::document()
                .and_then(|d| d.get_element_by_id(&format!("player-tab-{}", TABS[to].0)))
                && let Ok(button) = button.dyn_into::<web_sys::HtmlElement>()
            {
                let _ = button.focus();
            }
        })
    };
    let name = TABS[*tab].0;
    html! {
        <section class="player-page" aria-label="Player">
            <img class="player-backdrop" src={cover_url(&track, 384)} key={cover_url(&track, 384)} alt="" />
            <header class="row">
                <button type="button" onclick={leave} title="Zurück (Esc)">{"← Zurück"}</button>
                <div class="player-tools">
                    <IconButton icon="radio" label="Song-Radio starten" onclick={radio} />
                    <a class="player-button" href={HANDOFF} title="Geräteübergabe" aria-label="Geräteübergabe">
                        {icon("device")}</a>
                    <IconButton icon="expand" label="Vollbild" onclick={fullscreen} />
                </div>
            </header>
            <div class="player-columns">
                <div class="player-main">
                    <div class="player-art"><Cover track={track.clone()} size={800} /><Visualizer /></div>
                    <h1>{text(&track, "title")}</h1>
                    <p>{artist_link(&track)}</p>
                    <p class="muted">
                        {album_link(&track)}
                        {track["year"].as_u64().filter(|y| *y > 0).map(|y| format!(" ({y})"))}
                        {track["codec"].as_str().filter(|c| !c.is_empty()).map(|c| format!(" · {}", c.to_uppercase()))}
                    </p>
                    <SeekBar />
                    <Transport />
                    <div class="player-tools">
                        <Volume />
                        <Heart />
                        <IconButton icon="add" label="Zur Playlist hinzufügen" onclick={ask(Some(true))} />
                        <IconButton icon="more" label="Weitere Aktionen" onclick={ask(Some(false))} />
                    </div>
                    <div class="player-tools">
                        <label>{"Geschwindigkeit"}
                            <select onchange={|e: Event| act(|s| s.tune(|s| s.playback_rate = chosen(&e).parse().unwrap_or(1.)))}>
                                {for SPEEDS.iter().map(|v| html! {
                                    <option value={v.to_string()} selected={*v == speed}>{format!("{v}×").replace('.', ",")}</option>
                                })}
                            </select></label>
                        <label>{"Sleep-Timer"}
                            <select onchange={|e: Event| act(|s| s.sleep(&chosen(&e), js_sys::Date::now()))}>
                                {for SLEEP.iter().map(|(v, name)| html! { <option value={*v} selected={**v == **sleep}>{*name}</option> })}
                            </select></label>
                    </div>
                </div>
                <div class="player-panel">
                    <div role="tablist" aria-label="Player-Bereiche" {onkeydown}>
                        {for TABS.iter().enumerate().map(|(i, (key, name))| {
                            let on = i == *tab;
                            let tab = tab.clone();
                            html! {
                                <button type="button" role="tab" id={format!("player-tab-{key}")} aria-controls="player-tabpanel"
                                    aria-selected={if on { "true" } else { "false" }} tabindex={if on { "0" } else { "-1" }}
                                    onclick={move |_| tab.set(i)}>{*name}</button>
                            }
                        })}
                    </div>
                    <div role="tabpanel" id="player-tabpanel" aria-labelledby={format!("player-tab-{name}")} tabindex="0">
                        {match name {
                            "queue" => html! { <QueuePanel /> },
                            "equalizer" => html! { <Equalizer /> },
                            "audio" => html! { <Audio /> },
                            _ => html! { <Lyrics key={id(&track).to_owned()} track={track.clone()} /> },
                        }}
                    </div>
                </div>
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
