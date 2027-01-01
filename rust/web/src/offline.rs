mod player;
mod store;

use crate::PageProps;
use gloo_events::EventListener;
use player::{Action, Player};
use serde_json::Value;
use std::{cell::Cell, rc::Rc};
use store::{BlobUrl, Playlist, blob_key};
pub use store::{save, save_with};
use wasm_bindgen::{JsCast, prelude::*};
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{HtmlAudioElement, HtmlInputElement, HtmlMediaElement};
use yew::prelude::*;

#[wasm_bindgen]
extern "C" {
    type Dialog;
    #[wasm_bindgen(method, catch, js_name = showModal)]
    fn show_modal(this: &Dialog) -> Result<(), JsValue>;
    #[wasm_bindgen(method)]
    fn close(this: &Dialog);
}

const PLAY: &str =
    "M5 5a2 2 0 0 1 3.008-1.728l11.997 6.998a2 2 0 0 1 .003 3.458l-12 7A2 2 0 0 1 5 19z";
const PAUSE: &str = "M15 3h3a1 1 0 0 1 1 1v16a1 1 0 0 1-1 1h-3a1 1 0 0 1-1-1V4a1 1 0 0 1 1-1zM6 3h3a1 1 0 0 1 1 1v16a1 1 0 0 1-1 1H6a1 1 0 0 1-1-1V4a1 1 0 0 1 1-1z";
const BACK: &str = "M20 5v14L8 12zM4 20V4";
const FORWARD: &str = "M4 5v14l12-7zM20 4v16";
const TRASH: &str = "M10 11v6M14 11v6M19 6v14a2 2 0 0 1-2 2H7a2 2 0 0 1-2-2V6M3 6h18M8 6V4a2 2 0 0 1 2-2h4a2 2 0 0 1 2 2v2";
const REFRESH: &str = "M3 12a9 9 0 0 1 9-9 9.75 9.75 0 0 1 6.74 2.74L21 8M21 3v5h-5M21 12a9 9 0 0 1-9 9 9.75 9.75 0 0 1-6.74-2.74L3 16M8 16H3v5";
const WIFI_OFF: &str = "M12 20h.01M8.5 16.429a5 5 0 0 1 7 0M5 12.859a10 10 0 0 1 5.17-2.69M19 12.859a10 10 0 0 0-2.007-1.523M2 8.82a15 15 0 0 1 4.177-2.643M22 8.82a15 15 0 0 0-11.288-3.764M2 2l20 20";
const DISC: &str = "M22 12a10 10 0 1 1-20 0 10 10 0 0 1 20 0zM14 12a2 2 0 1 1-4 0 2 2 0 0 1 4 0z";

fn icon(d: &'static str) -> Html {
    html! {<svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path {d}/></svg>}
}
fn clock(seconds: f64) -> String {
    let seconds = seconds.max(0.0) as u64;
    format!("{}:{:02}", seconds / 60, seconds % 60)
}
fn text(track: &Value, field: &str) -> String {
    track[field].as_str().unwrap_or_default().into()
}
fn artists(track: &Value) -> String {
    let names = track["artists"].as_array().into_iter().flatten();
    names
        .filter_map(Value::as_str)
        .collect::<Vec<_>>()
        .join(" · ")
}
fn local_date(iso: &str) -> String {
    js_sys::Date::new(&iso.into())
        .unchecked_ref::<js_sys::Object>()
        .to_locale_string()
        .into()
}
/// The volume the web player saved for this account, so a quiet setup stays quiet here.
fn stored_volume(owner: &str) -> Option<f64> {
    let storage = web_sys::window()?.local_storage().ok()??;
    let key = format!("ytmdl.player.v2.{owner}.state");
    let state: Value = serde_json::from_str(&storage.get_item(&key).ok()??).ok()?;
    if state["muted"] == true {
        return Some(0.0);
    }
    Some(state["volume"].as_f64()?.clamp(0.0, 1.0))
}
/// Players elsewhere in the document that are still running.
fn other_players(own: &NodeRef) -> Vec<HtmlMediaElement> {
    let own = own.cast::<HtmlMediaElement>();
    let Some(found) = web_sys::window()
        .and_then(|w| w.document())
        .and_then(|d| d.query_selector_all("audio").ok())
    else {
        return Vec::new();
    };
    (0..found.length())
        .filter_map(|i| found.item(i)?.dyn_into::<HtmlMediaElement>().ok())
        .filter(|el| !el.paused() && Some(el) != own.as_ref())
        .collect()
}
fn pause_others(own: &NodeRef) {
    for el in other_players(own) {
        let _ = el.pause();
    }
}

#[derive(Properties, PartialEq)]
struct CoverProps {
    blob: String,
}
#[component(Cover)]
fn cover(props: &CoverProps) -> Html {
    let image = use_state(|| None::<Rc<BlobUrl>>);
    {
        let image = image.clone();
        use_effect_with(props.blob.clone(), move |key| {
            let alive = Rc::new(Cell::new(true));
            let (key, active) = (key.clone(), alive.clone());
            image.set(None);
            spawn_local(async move {
                if let Ok(Some(url)) = store::cover_url(&key).await
                    && active.get()
                {
                    image.set(Some(Rc::new(url)));
                }
            });
            move || alive.set(false)
        });
    }
    let onerror = {
        let image = image.clone();
        Callback::from(move |_: Event| image.set(None))
    };
    html! {<div class="offline-cover">
        if let Some(url) = &*image {<img src={url.0.clone()} alt="" {onerror}/>} else {{icon(DISC)}}
    </div>}
}

#[component(Offline)]
pub fn offline(props: &PageProps) -> Html {
    let owner = props.user["id"].as_str().map(String::from);
    let copies = use_state(|| None::<Result<Vec<Playlist>, String>>);
    let refresh = use_state(|| 0u32);
    let player = use_reducer(Player::default);
    let loaded = use_state(|| 0u32);
    let time = use_state(|| 0.0f64);
    let duration = use_state(|| 0.0f64);
    let volume = use_state(|| 0.0f64);
    let volume_owner = use_mut_ref(|| None::<String>);
    let removing = use_state(|| None::<Playlist>);
    let busy = use_state(|| false);
    let error = use_state(String::new);
    let other = use_state(|| false);
    let audio = use_node_ref();
    let dialog = use_node_ref();
    let source = use_mut_ref(|| None::<BlobUrl>);

    {
        let copies = copies.clone();
        use_effect_with((owner.clone(), *refresh), move |(owner, _)| {
            let alive = Rc::new(Cell::new(true));
            let (owner, active) = (owner.clone(), alive.clone());
            spawn_local(async move {
                let found = store::list(owner.as_deref()).await;
                if active.get() {
                    copies.set(Some(found));
                }
            });
            move || alive.set(false)
        });
    }
    {
        let (audio, other) = (audio.clone(), other.clone());
        use_effect_with((), move |_| {
            other.set(!other_players(&audio).is_empty());
            let element = audio.cast::<HtmlAudioElement>();
            // Media events do not bubble, so they are heard while capturing.
            let listeners = web_sys::window()
                .and_then(|w| w.document())
                .map(|document| {
                    ["play", "pause"].map(|name| {
                        let (audio, other) = (audio.clone(), other.clone());
                        EventListener::new_with_options(
                            &document,
                            name,
                            gloo_events::EventListenerOptions::run_in_capture_phase(),
                            move |_| other.set(!other_players(&audio).is_empty()),
                        )
                    })
                });
            move || {
                drop(listeners);
                if let Some(element) = element {
                    let _ = element.pause();
                }
            }
        });
    }
    // Load the current track. The previous one keeps playing until its successor is ready.
    {
        let (audio, source) = (audio.clone(), source.clone());
        let (player_handle, loaded) = (player.clone(), loaded.clone());
        let (time, duration) = (time.clone(), duration.clone());
        let key = player.track().and_then(blob_key).map(String::from);
        use_effect_with(player.serial, move |serial| {
            let alive = Rc::new(Cell::new(true));
            let active = alive.clone();
            let serial = *serial;
            time.set(0.0);
            duration.set(0.0);
            if let Some(audio) = audio.cast::<HtmlAudioElement>() {
                match key {
                    Some(key) => spawn_local(async move {
                        let url = store::audio_url(&key).await;
                        if !active.get() {
                            return;
                        }
                        match url {
                            Ok(url) => {
                                audio.set_src(&url.0);
                                source.replace(Some(url));
                                loaded.set(serial);
                            }
                            Err(e) => player_handle.dispatch(Action::Error(e)),
                        }
                    }),
                    None if source.take().is_some() => {
                        let _ = audio.pause();
                        let _ = audio.remove_attribute("src");
                        audio.load();
                    }
                    None => {}
                }
            }
            move || alive.set(false)
        });
    }
    let ready = *loaded == player.serial;
    {
        let level = *volume;
        let (audio, player) = (audio.clone(), player.clone());
        use_effect_with(
            (player.playing, *loaded, ready),
            move |(playing, _, ready)| {
                let alive = Rc::new(Cell::new(true));
                if let Some(element) = audio.cast::<HtmlAudioElement>() {
                    if !playing {
                        let _ = element.pause();
                    } else if *ready {
                        // The media element can be replaced during offline
                        // navigation. Apply the level before asking it to play.
                        element.set_volume(level);
                        element.set_muted(level == 0.0);
                        pause_others(&audio);
                        let active = alive.clone();
                        let started = element.play();
                        spawn_local(async move {
                            let failed = match started {
                                Ok(promise) => JsFuture::from(promise).await.err(),
                                Err(e) => Some(e),
                            };
                            let Some(failed) = failed.filter(|_| active.get()) else {
                                return;
                            };
                            let name = js_sys::Reflect::get(&failed, &"name".into())
                                .ok()
                                .and_then(|n| n.as_string());
                            player.dispatch(match name.as_deref() {
                                Some("AbortError" | "NotAllowedError") => Action::Playing(false),
                                _ => Action::Error(
                                    "Wiedergabe konnte nicht gestartet werden.".into(),
                                ),
                            });
                        });
                    }
                }
                move || alive.set(false)
            },
        );
    }
    {
        let audio = audio.clone();
        use_effect_with(*volume, move |volume| {
            if let Some(audio) = audio.cast::<HtmlAudioElement>() {
                audio.set_volume(*volume);
                audio.set_muted(*volume == 0.0);
            }
        });
    }
    {
        let dialog = dialog.clone();
        use_effect_with(removing.is_some(), move |open| {
            if let Some(dialog) = dialog.get() {
                let dialog: Dialog = dialog.unchecked_into();
                if *open {
                    let _ = dialog.show_modal();
                } else {
                    dialog.close();
                }
            }
        });
    }

    let element = {
        let audio = audio.clone();
        move || audio.cast::<HtmlAudioElement>().filter(|_| ready)
    };
    let act = |action: fn() -> Action| {
        let player = player.clone();
        Callback::from(move |_: MouseEvent| player.dispatch(action()))
    };
    let next = {
        let (player, element) = (player.clone(), element.clone());
        Callback::from(move |()| {
            if player.is_last()
                && let Some(audio) = element()
            {
                audio.set_current_time(0.0);
            }
            player.dispatch(Action::Next);
        })
    };
    let previous = {
        let (player, element) = (player.clone(), element.clone());
        Callback::from(move |_: MouseEvent| match element() {
            Some(audio) if audio.current_time() > 3.0 => {
                audio.set_current_time(0.0);
                player.dispatch(Action::Restart);
            }
            _ => player.dispatch(Action::Previous),
        })
    };
    let seek = {
        let (element, time) = (element.clone(), time.clone());
        Callback::from(move |event: InputEvent| {
            let value = event
                .target_unchecked_into::<HtmlInputElement>()
                .value_as_number();
            if let Some(audio) = element()
                && value.is_finite()
            {
                audio.set_current_time(value);
                time.set(value);
            }
        })
    };
    let onvolume = {
        let volume = volume.clone();
        Callback::from(move |event: InputEvent| {
            let value = event
                .target_unchecked_into::<HtmlInputElement>()
                .value_as_number();
            if value.is_finite() {
                volume.set(value.clamp(0.0, 1.0));
            }
        })
    };
    let ontimeupdate = {
        let (element, time) = (element.clone(), time.clone());
        Callback::from(move |_: Event| {
            if let Some(audio) = element() {
                time.set(audio.current_time());
            }
        })
    };
    let ondurationchange = {
        let (element, duration) = (audio.clone(), duration.clone());
        Callback::from(move |_: Event| {
            if let Some(audio) = element.cast::<HtmlAudioElement>() {
                let value = audio.duration();
                duration.set(if value.is_finite() { value } else { 0.0 });
            }
        })
    };
    // Headsets and the system can pause or resume without this page's buttons.
    let onplay = {
        let (player, element) = (player.clone(), element.clone());
        Callback::from(move |_: Event| {
            if element().is_some_and(|audio| !audio.paused()) {
                player.dispatch(Action::Playing(true));
            }
        })
    };
    let onpause = {
        let (player, element) = (player.clone(), element.clone());
        Callback::from(move |_: Event| {
            if element().is_some_and(|audio| audio.paused() && !audio.ended()) {
                player.dispatch(Action::Playing(false));
            }
        })
    };
    let onerror = {
        let (player, element) = (player.clone(), element.clone());
        Callback::from(move |_: Event| {
            if element().is_some() {
                player.dispatch(Action::Error(
                    "Audiodatei konnte nicht geladen werden (inkompatibles Format).".into(),
                ));
            }
        })
    };
    let reload = {
        let refresh = refresh.clone();
        Callback::from(move |_: MouseEvent| refresh.set(*refresh + 1))
    };
    let pause_server = {
        let audio = audio.clone();
        Callback::from(move |_: MouseEvent| pause_others(&audio))
    };
    let dismiss = {
        let removing = removing.clone();
        Callback::from(move |_: MouseEvent| removing.set(None))
    };
    let onclose = {
        let removing = removing.clone();
        Callback::from(move |_: Event| removing.set(None))
    };
    let oncancel = {
        let busy = busy.clone();
        Callback::from(move |event: Event| {
            if *busy {
                event.prevent_default();
            }
        })
    };
    let confirm = {
        let (removing, busy, error) = (removing.clone(), busy.clone(), error.clone());
        let (player, refresh) = (player.clone(), refresh.clone());
        Callback::from(move |_: MouseEvent| {
            let Some(copy) = (*removing).clone().filter(|_| !*busy) else {
                return;
            };
            let (removing, busy, error) = (removing.clone(), busy.clone(), error.clone());
            let (player, refresh) = (player.clone(), refresh.clone());
            busy.set(true);
            error.set(String::new());
            spawn_local(async move {
                match store::remove(&copy.key).await {
                    Ok(()) => {
                        player.dispatch(Action::Forget(copy.tracks));
                        removing.set(None);
                        refresh.set(*refresh + 1);
                    }
                    Err(e) => error.set(e),
                }
                busy.set(false);
            });
        })
    };

    let card = |copy: &Playlist| {
        let play = {
            let (player, tracks) = (player.clone(), copy.tracks.clone());
            let (volume, volume_owner, owner) =
                (volume.clone(), volume_owner.clone(), copy.owner.clone());
            Callback::from(move |_: MouseEvent| {
                // A disconnected session has no user. The copy still identifies
                // whose settings to restore before the first track loads.
                if volume_owner.borrow().as_ref() != Some(&owner) {
                    volume.set(stored_volume(&owner).unwrap_or(0.0));
                    *volume_owner.borrow_mut() = Some(owner.clone());
                }
                player.dispatch(Action::Album(tracks.clone()))
            })
        };
        let ask = {
            let (removing, error, copy) = (removing.clone(), error.clone(), copy.clone());
            Callback::from(move |_: MouseEvent| {
                error.set(String::new());
                removing.set(Some(copy.clone()));
            })
        };
        html! {<article class="card" key={copy.key.clone()}>
            <h2>{&copy.name}</h2>
            <p class="muted">{format!("{} Titel · {:.1} MiB · {}", copy.tracks.len(), copy.bytes / 1024.0 / 1024.0, copy.owner_name)}</p>
            <p class="muted">{"Gespeichert "}{local_date(&copy.saved_at)}</p>
            <div class="row">
                <button type="button" class="primary" onclick={play}>{icon(PLAY)}{"Offline abspielen"}</button>
                <button type="button" disabled={*busy} onclick={ask}>{icon(TRASH)}{"Lokale Kopie entfernen"}</button>
            </div>
        </article>}
    };
    let list = match &*copies {
        None => html! {<p role="status">{"Lokale Musik wird geladen …"}</p>},
        Some(Err(e)) => html! {<div class="card error" role="alert">
            <p>{e}</p>
            <button type="button" onclick={reload.clone()}>{"Erneut versuchen"}</button>
        </div>},
        Some(Ok(found)) if found.is_empty() => html! {
            <p class="card muted">{"Noch keine Offline-Playlist in diesem Browser gespeichert. Öffne mit Serververbindung eine Playlist und wähle dort „Offline-Kopie speichern / erneuern“."}</p>
        },
        Some(Ok(found)) => html! {<div class="grid">{for found.iter().map(card)}</div>},
    };
    let controls = player.track().map(|track| {
        let length = track["duration_ms"].as_f64().filter(|ms| *ms > 0.)
            .map(|ms| ms / 1000.).unwrap_or(*duration);
        let max = if length > 0.0 { length } else { 1.0 };
        let entries = player.queue.iter().enumerate().map(|(i, track)| {
            let select = {
                let player = player.clone();
                Callback::from(move |_: MouseEvent| player.dispatch(Action::Index(i)))
            };
            html! {<li key={i}>
                <button type="button" aria-current={(i == player.index).then_some("true")} onclick={select}>
                    <span class="offline-number">{i + 1}</span>
                    <span class="offline-title">{text(track, "title")}</span>
                    {icon(PLAY)}
                </button>
            </li>}
        });
        html! {<section class="card offline-player" aria-label="Offline-Player">
            <div class="row offline-current">
                <Cover blob={blob_key(track).unwrap_or_default().to_owned()}/>
                <div>
                    <h2>{text(track, "title")}</h2>
                    <p class="muted">{artists(track)}</p>
                </div>
            </div>
            <input type="range" aria-label="Offline-Wiedergabeposition" aria-valuetext={format!("{} von {}", clock(*time), clock(length))}
                min="0" max={max.to_string()} step="0.1" value={time.min(max).to_string()} oninput={seek}/>
            <div class="offline-times muted"><span>{clock(*time)}</span><span>{clock(length)}</span></div>
            <div class="row">
                <button type="button" aria-label="Offline vorheriger Titel" onclick={previous}>{icon(BACK)}</button>
                <button type="button" class="primary" aria-label={if player.playing {"Offline pausieren"} else {"Offline wiedergeben"}}
                    onclick={act(|| Action::Toggle)}>{icon(if player.playing {PAUSE} else {PLAY})}</button>
                <button type="button" aria-label="Offline nächster Titel" onclick={next.reform(|_: MouseEvent| ())}>{icon(FORWARD)}</button>
                <label class="offline-volume muted">{"Lautstärke"}
                    <input type="range" aria-label="Offline-Lautstärke" min="0" max="1" step="0.01" value={volume.to_string()} oninput={onvolume}/>
                </label>
            </div>
            if let Some(e) = &player.error {<p class="error" role="alert">{e}</p>}
            <ol>{for entries}</ol>
        </section>}
    });
    let secure = web_sys::window().is_some_and(|w| w.is_secure_context());
    let name = removing.as_ref().map_or("", |p| &p.name);
    html! {<div class="page offline">
        <header class="card">
            <span class="offline-mark">{icon(WIFI_OFF)}</span>
            <h1>{"Deine Offline-Musik"}</h1>
            <p class="muted">{"Gespeicherte Musik aus diesem Browserprofil. Dafür ist keine Serveranmeldung erforderlich. Musik bleibt lokal; Favoriten, Songtexte, Radio und Hörverlauf auf dem Server sind hier nicht verfügbar."}</p>
            <div class="row">
                <a href="/library">{"Zur Online-Bibliothek"}</a>
                <button type="button" onclick={reload}>{icon(REFRESH)}{"Lokale Kopien aktualisieren"}</button>
            </div>
            if !secure {
                <p class="muted">{"Über HTTP funktioniert diese Ansicht in einer bereits geöffneten App. Zum Neustart ohne Serververbindung braucht die App HTTPS und eine vorbereitete App-Hülle."}</p>
            }
        </header>
        {list}
        if *other {
            <div class="row muted">
                {"Der aktuelle Titel läuft noch vom Server. Wähle oben eine gespeicherte Playlist für lokale Wiedergabe."}
                <button type="button" onclick={pause_server}>{"Server-Wiedergabe pausieren"}</button>
            </div>
        }
        <audio ref={audio} preload="auto" {ontimeupdate} {ondurationchange} {onplay} {onpause} {onerror} onended={next.reform(|_: Event| ())}/>
        {controls}
        <dialog ref={dialog} class="card" aria-labelledby="offline-remove-title" aria-describedby="offline-remove-text" {oncancel} {onclose}>
            <h2 id="offline-remove-title">{"Lokale Kopie entfernen?"}</h2>
            <p id="offline-remove-text" class="muted">{format!("„{name}“ wird nur aus diesem Browser entfernt. Titel auf dem Server und die ursprüngliche Playlist bleiben erhalten. Gerade abgespielte Titel dieser Kopie werden pausiert und aus der lokalen Warteschlange entfernt.")}</p>
            if !error.is_empty() {<p class="error" role="alert">{&*error}</p>}
            <div class="row">
                <button type="button" disabled={*busy} onclick={dismiss}>{"Abbrechen"}</button>
                <button type="button" class="danger" disabled={*busy} onclick={confirm}>{"Nur lokale Kopie entfernen"}</button>
            </div>
        </dialog>
    </div>}
}
