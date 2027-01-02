//! The listening start page, the personal mixes and one mix with its tracks.
mod dialogs;
mod format;
mod home;
mod mixes;
mod tracks;
mod ui;

use crate::api;
use dialogs::{MetadataDialog, PlaylistDialog, SaveDialog, TrackMenu};
use format::{s, station, tracks_of};
use gloo_events::EventListener;
use serde_json::{Value, json};
use std::{
    cell::Cell,
    collections::{HashMap, HashSet},
    rc::Rc,
};
use wasm_bindgen_futures::spawn_local;
use yew::prelude::*;

pub(crate) fn forget_preview() {
    if let Some(store) = web_sys::window().and_then(|w| w.session_storage().ok().flatten()) {
        let _ = store.remove_item(home::PREVIEW);
    }
}

/// What a card, row or dialog asks the page to do.
enum Act {
    Notify(String),
    Play(Vec<Value>, usize),
    Shuffle(Vec<Value>),
    /// A row of a list: goes on with its track when that is the current one.
    Row(Vec<Value>, usize),
    PlayNext(Vec<Value>),
    Enqueue(Vec<Value>),
    PlayMix(Value),
    PlayRelease(Value),
    Radio(Value),
    Favorite(String),
    Open(Overlay),
    Close,
    /// Metadata saved for these tracks.
    Patched(Vec<String>, Value),
}

#[derive(Clone, PartialEq)]
enum Overlay {
    /// A track's menu and the viewport position it opens at.
    Menu(Value, f64, f64),
    AddTo(Vec<Value>),
    /// A mix title and the track ids in the order shown.
    Save(String, Vec<String>),
    Metadata(Vec<String>),
}

#[derive(Clone, PartialEq)]
struct Page {
    admin: bool,
    user: String,
    favorites: Rc<HashSet<String>>,
    patches: Rc<HashMap<String, Value>>,
    /// The player's current track and whether it plays.
    now: (String, bool),
    /// Id of the mix or release whose tracks are being fetched.
    busy: Option<String>,
    /// The mix whose tracks could not be fetched, as shown above the cards.
    play_error: String,
    act: Callback<Act>,
}

thread_local! {
    /// Only the newest play request may start playback; leaving the page or
    /// starting anything else makes the older ones stale.
    static REQUEST: Cell<u32> = const { Cell::new(0) };
}
fn supersede() -> u32 {
    REQUEST.with(|r| {
        r.set(r.get().wrapping_add(1));
        r.get()
    })
}
fn is_current(request: u32) -> bool {
    REQUEST.with(|r| r.get() == request)
}

fn playing_now() -> (String, bool) {
    let now = crate::player::now_playing();
    (s(&now, "track_id").into(), now["playing"] == true)
}

#[derive(Clone, PartialEq)]
enum Load {
    Loading,
    Ready(Value),
    Failed(String),
}
impl Load {
    fn is_empty(&self) -> bool {
        matches!(self, Load::Ready(v) if v.as_array().is_none_or(Vec::is_empty))
    }
}

/// Loads an API path; the callback loads it again.
#[hook]
fn use_load(path: String) -> (Load, Callback<()>) {
    let state = use_state(|| Load::Loading);
    let round = use_state(|| 0u32);
    {
        let state = state.clone();
        use_effect_with((path, *round), move |(path, _)| {
            let alive = Rc::new(Cell::new(true));
            let (path, live) = (path.clone(), alive.clone());
            state.set(Load::Loading);
            spawn_local(async move {
                let result = api::get(&path).await;
                if live.get() {
                    state.set(result.map_or_else(Load::Failed, Load::Ready));
                }
            });
            move || alive.set(false)
        });
    }
    let reload = Callback::from(move |()| round.set(*round + 1));
    ((*state).clone(), reload)
}

#[component(Listen)]
pub fn listen(props: &crate::PageProps) -> Html {
    let path = props.path.split('?').next().unwrap_or_default();
    let segments: Vec<&str> = path.split('/').filter(|p| !p.is_empty()).collect();

    let favorites = use_mut_ref(HashSet::<String>::new);
    let patches = use_mut_ref(HashMap::<String, Value>::new);
    let busy = use_state(|| None::<String>);
    let play_error = use_state(String::new);
    let overlay = use_state(|| None::<Overlay>);
    let notice = use_state(String::new);
    let notice_round = use_mut_ref(|| 0u32);
    let redraw = use_force_update();
    let now = use_state_eq(playing_now);
    {
        let now = now.clone();
        use_effect_with((), move |()| {
            let listener = web_sys::window().map(|window| {
                EventListener::new(&window, "player-change", move |_| now.set(playing_now()))
            });
            move || drop(listener)
        });
    }

    {
        let (set, refresh) = (favorites.clone(), redraw.clone());
        use_effect_with((), move |_| {
            let listener = api::favorite_updates(move |id, on| {
                let mut set = set.borrow_mut();
                let changed = if on { set.insert(id) } else { set.remove(&id) };
                if changed {
                    refresh.force_update();
                }
            });
            move || drop(listener)
        });
        let (favorites, redraw) = (favorites.clone(), redraw.clone());
        use_effect_with((), move |()| {
            spawn_local(async move {
                // Without the list the hearts stay empty; nothing else depends on it.
                if let Ok(ids) = api::get("/favorites/ids").await {
                    *favorites.borrow_mut() = serde_json::from_value(ids).unwrap_or_default();
                    redraw.force_update();
                }
            });
        });
    }
    {
        let (busy, play_error, overlay) = (busy.clone(), play_error.clone(), overlay.clone());
        use_effect_with(path.to_owned(), move |_| {
            busy.set(None);
            play_error.set(String::new());
            overlay.set(None);
            || {
                supersede();
            }
        });
    }

    let notify = {
        let notice = notice.clone();
        Callback::from(move |text: String| {
            *notice_round.borrow_mut() += 1;
            let (round, shown) = (notice_round.clone(), *notice_round.borrow());
            let notice = notice.clone();
            notice.set(text);
            spawn_local(async move {
                gloo_timers::future::TimeoutFuture::new(5000).await;
                if *round.borrow() == shown {
                    notice.set(String::new());
                }
            });
        })
    };

    let act = {
        let (favorites, patches) = (favorites.clone(), patches.clone());
        let (busy, play_error, overlay) = (busy.clone(), play_error.clone(), overlay.clone());
        let (notify, redraw) = (notify.clone(), redraw.clone());
        Callback::from(move |act: Act| match act {
            Act::Notify(text) => notify.emit(text),
            Act::Open(next) => overlay.set(Some(next)),
            Act::Close => overlay.set(None),
            Act::Shuffle(tracks) => {
                supersede();
                busy.set(None);
                crate::player::play_shuffled(tracks);
            }
            Act::Play(tracks, index) => {
                supersede();
                busy.set(None);
                crate::player::play(tracks, index);
            }
            Act::Row(tracks, index) => {
                supersede();
                busy.set(None);
                let now = crate::player::now_playing();
                if s(&now, "track_id") != s(&tracks[index], "id") {
                    crate::player::play(tracks, index);
                } else if now["playing"] != true {
                    crate::player::toggle();
                }
            }
            // The player confirms what it queued.
            Act::PlayNext(tracks) => crate::player::play_next(tracks),
            Act::Enqueue(tracks) => crate::player::enqueue(tracks),
            Act::PlayMix(mix) => {
                let request = supersede();
                busy.set(Some(s(&mix, "id").into()));
                play_error.set(String::new());
                let (busy, play_error) = (busy.clone(), play_error.clone());
                spawn_local(async move {
                    let path = format!("/library/mixes/{}", api::encode(s(&mix, "id")));
                    let result = api::get(&path).await;
                    if !is_current(request) {
                        return;
                    }
                    busy.set(None);
                    match result.map(|d| tracks_of(&d)) {
                        Ok(tracks) if tracks.is_empty() => play_error.set(format!(
                            "Die Titel aus „{}“ sind nicht mehr in der Mediathek.",
                            s(&mix, "title")
                        )),
                        Ok(tracks) => crate::player::play(tracks, 0),
                        Err(error) => play_error.set(error),
                    }
                });
            }
            Act::PlayRelease(release) => {
                let request = supersede();
                busy.set(Some(s(&release, "id").into()));
                let (busy, notify) = (busy.clone(), notify.clone());
                spawn_local(async move {
                    let path = format!("/library/releases/{}", api::encode(s(&release, "id")));
                    let result = api::get(&path).await;
                    if !is_current(request) {
                        return;
                    }
                    busy.set(None);
                    let title = s(&release, "title");
                    match result.map(|d| format::release_order(tracks_of(&d))) {
                        Ok(tracks) if tracks.is_empty() => notify.emit(format!(
                            "In „{title}“ liegt noch kein Titel in der Mediathek."
                        )),
                        Ok(tracks) => crate::player::play(tracks, 0),
                        Err(error) => notify
                            .emit(format!("„{title}“ konnte nicht abgespielt werden: {error}")),
                    }
                });
            }
            Act::Radio(seed) => {
                let request = supersede();
                busy.set(None);
                let notify = notify.clone();
                notify.emit(format!(
                    "Radio zu „{}“ wird zusammengestellt …",
                    s(&seed, "title")
                ));
                spawn_local(async move {
                    let path = format!(
                        "/library/radio?seed={}&nonce={}",
                        api::encode(s(&seed, "id")),
                        // A new nonce gives a new selection for the same seed.
                        js_sys::Math::random().to_bits()
                    );
                    let result = api::get(&path).await;
                    if !is_current(request) {
                        return;
                    }
                    match result.map(|found| station(&seed, found)) {
                        Ok(tracks) if tracks.len() < 2 => notify.emit(
                            "Kein Radio möglich: In deiner Bibliothek gibt es noch keine weiteren Titel, die dazu passen."
                                .into(),
                        ),
                        Ok(tracks) => {
                            notify.emit(format!(
                                "Radio: {} · {} ähnliche Titel aus deiner Bibliothek",
                                s(&seed, "title"),
                                tracks.len() - 1
                            ));
                            crate::player::play(tracks, 0);
                        }
                        Err(error) => {
                            notify.emit(format!("Radio konnte nicht gestartet werden: {error}"))
                        }
                    }
                });
            }
            Act::Favorite(id) => {
                let flip = {
                    let favorites = favorites.clone();
                    let redraw = redraw.clone();
                    move |id: &str| {
                        let mut set = favorites.borrow_mut();
                        let added = !set.remove(id) && set.insert(id.to_owned());
                        redraw.force_update();
                        added
                    }
                };
                // Shown at once, taken back if the server refuses.
                let added = flip(&id);
                let notify = notify.clone();
                spawn_local(async move {
                    let method = if added { "PUT" } else { "DELETE" };
                    let path = format!("/favorites/{}", api::encode(&id));
                    if let Err(error) = api::request(method, &path, None).await {
                        flip(&id);
                        notify.emit(format!(
                            "Favorit konnte nicht {} werden: {error}",
                            if added { "gespeichert" } else { "entfernt" }
                        ));
                    }
                });
            }
            Act::Patched(ids, patch) => {
                let mut all = patches.borrow_mut();
                for id in ids {
                    let entry = all.entry(id).or_insert_with(|| json!({}));
                    for (key, value) in patch.as_object().into_iter().flatten() {
                        entry[key.as_str()] = value.clone();
                    }
                }
                overlay.set(None);
                redraw.force_update();
            }
        })
    };

    let page = Page {
        admin: props.admin,
        user: s(&props.user, "id").into(),
        favorites: Rc::new(favorites.borrow().clone()),
        patches: Rc::new(patches.borrow().clone()),
        now: (*now).clone(),
        busy: (*busy).clone(),
        play_error: (*play_error).clone(),
        act,
    };
    let content = match segments.as_slice() {
        ["mixes"] => html! { <mixes::Overview /> },
        ["mixes", id] => {
            let id = js_sys::decode_uri_component(id).map_or_else(|_| (*id).into(), String::from);
            html! { <mixes::Detail key={id.clone()} id={id.clone()} /> }
        }
        _ => html! { <home::Home /> },
    };
    let dialog = match (*overlay).clone() {
        Some(Overlay::Menu(track, x, y)) => html! { <TrackMenu {track} {x} {y} /> },
        Some(Overlay::AddTo(tracks)) => html! { <PlaylistDialog {tracks} /> },
        Some(Overlay::Save(title, ids)) => html! { <SaveDialog {title} {ids} /> },
        Some(Overlay::Metadata(ids)) => html! { <MetadataDialog {ids} /> },
        None => html! {},
    };
    html! {
        <ContextProvider<Page> context={page}>
            <div class="page listen">
                { content }
                { dialog }
                <p class={classes!("listen-toast", (!notice.is_empty()).then_some("show"))} role="status">{ &*notice }</p>
            </div>
        </ContextProvider<Page>>
    }
}
