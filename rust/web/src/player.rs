//! The audio player: one queue and one engine for the whole app, kept outside
//! the component tree so any page can play. Nothing starts without the user:
//! a restored or taken-away session always comes back paused.
mod bar;
mod engine;
mod full;
mod js;
mod queue;
mod sound;
mod state;
mod ui;

use crate::api;
use engine::Engine;
use gloo_events::{EventListener, EventListenerOptions};
use gloo_timers::callback::{Interval, Timeout};
use serde_json::{Value, json};
use state::{Cmd, Key, Repeat, State, Status, Track, Tracker, id};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::spawn_local;
use yew::prelude::*;

/// Recently played tracks that similar ones must not repeat.
const PLAYED: usize = 200;
const SAVE_EVERY: u32 = 5;

#[derive(Default)]
struct Core {
    user: String,
    state: State,
    engine: Option<Engine>,
    /// The track on the engine's active deck.
    loaded: Option<String>,
    tracker: Tracker,
    applied: Option<state::Sound>,
    /// Current track of the last sync.
    shown: Option<Track>,
    measured: String,
    played: Vec<String>,
    continued: String,
    cleared: Option<Box<State>>,
    unsaved: bool,
}
type Subscribers = RefCell<Vec<(u32, Callback<()>)>>;
thread_local! {
    static PLAYER: RefCell<Core> = RefCell::default();
    static SUBSCRIBERS: Subscribers = const { RefCell::new(Vec::new()) };
    static SUBSCRIPTIONS: Cell<u32> = const { Cell::new(0) };
}

fn read<T>(f: impl FnOnce(&State) -> T) -> T {
    PLAYER.with(|p| f(&p.borrow().state))
}
/// Changes the player, carries the change out and tells everyone who watches.
fn update<T>(f: impl FnOnce(&mut Core) -> T) -> T {
    let (result, changed) = PLAYER.with(|p| {
        let p = &mut *p.borrow_mut();
        let before = (p.state.queue.clone(), p.state.index, p.state.active());
        let result = f(p);
        p.sync();
        p.unsaved = true;
        let same = Rc::ptr_eq(&before.0, &p.state.queue)
            && before.1 == p.state.index
            && before.2 == p.state.active();
        (result, !same)
    });
    notify();
    if changed
        && let Some(window) = web_sys::window()
        && let Ok(event) = web_sys::Event::new("player-change")
    {
        let _ = window.dispatch_event(&event);
    }
    result
}
/// Changes only the state.
fn act(f: impl FnOnce(&mut State)) {
    update(|p| f(&mut p.state));
}
/// An action of the user that may leave the current track, which can be a skip.
fn leave(f: impl FnOnce(&mut State)) {
    update(|p| {
        let before = p.state.current().cloned();
        let (playing, failed) = (
            p.state.status == Status::Playing,
            p.state.status == Status::Error,
        );
        f(&mut p.state);
        if let (Some(from), Some(to)) = (before, p.state.current())
            && id(&from) != id(to)
            && !failed
            && p.tracker.skip(id(&from), playing, js::ticks())
        {
            record("/history/skips", id(&from));
        }
    });
}
fn notify() {
    let all: Vec<_> = SUBSCRIBERS.with(|s| s.borrow().iter().map(|(_, c)| c.clone()).collect());
    for callback in all {
        callback.emit(());
    }
}
/// A value taken from the state; the component redraws only when it changes.
#[hook]
fn use_player<T: PartialEq + 'static>(select: impl Fn(&State) -> T + 'static) -> UseStateHandle<T> {
    let select = Rc::new(select);
    let value = use_state_eq(|| read(&*select));
    let set = value.setter();
    use_effect_with((), move |()| {
        let number = SUBSCRIPTIONS.replace(SUBSCRIPTIONS.get() + 1);
        let changed = Callback::from(move |()| set.set(read(&*select)));
        changed.emit(());
        SUBSCRIBERS.with(|s| s.borrow_mut().push((number, changed)));
        move || SUBSCRIBERS.with(|s| s.borrow_mut().retain(|(n, _)| *n != number))
    });
    value
}

fn stream(t: &Value) -> String {
    format!("/api/v1/library/tracks/{}/stream", api::encode(id(t)))
}
/// Reports a play or a skip; the second attempt carries the same event.
fn record(path: &'static str, track: &str) {
    let body = json!({"track_id": track, "event_id": js::event_id()});
    spawn_local(async move {
        if api::request("POST", path, Some(body.clone()))
            .await
            .is_err()
        {
            let _ = api::request("POST", path, Some(body)).await;
        }
    });
}
fn tracks(data: &Value) -> Vec<Track> {
    data.as_array()
        .into_iter()
        .flatten()
        .filter(|t| !id(t).is_empty())
        .cloned()
        .map(Rc::new)
        .collect()
}

impl Core {
    fn is_loaded(&self) -> bool {
        self.state
            .current()
            .is_some_and(|t| self.loaded.as_deref() == Some(id(t)))
    }
    /// Carries the last change out: engine, next track, media session, server.
    fn sync(&mut self) {
        let Some(engine) = &mut self.engine else {
            return;
        };
        if self.applied.as_ref() != Some(&self.state.sound) {
            engine.apply(Some(&self.state.sound));
            self.applied = Some(self.state.sound.clone());
        }
        let loaded = self.is_loaded();
        let Some(engine) = &mut self.engine else {
            return;
        };
        let command = std::mem::take(&mut self.state.cmd);
        // Selecting the same recording again is a new play. A seek or a
        // resume, however, must preserve time already heard.
        if matches!(command, Cmd::Load | Cmd::Restart) {
            self.tracker = Tracker::default();
        }
        match command {
            Cmd::None => {}
            Cmd::Pause => {
                engine.pause();
                if loaded && self.state.time == 0. {
                    engine.seek(0.);
                }
            }
            Cmd::Seek if loaded => engine.seek(self.state.time),
            Cmd::Seek => {}
            Cmd::Play if loaded => engine.play(),
            Cmd::Restart if loaded => {
                engine.seek(0.);
                engine.play();
            }
            Cmd::Load | Cmd::Play | Cmd::Restart => {
                self.loaded = None;
                engine.pause();
                engine.cancel_fade();
            }
        }
        self.load();
        self.prepare_next();
        self.measure();
        self.continue_similar();
        self.announce();
    }
    fn load(&mut self) {
        let Some(track) = self.state.current().cloned() else {
            self.loaded = None;
            return;
        };
        if self.is_loaded() || !self.state.active() {
            return;
        }
        self.loaded = Some(id(&track).into());
        if let Some(engine) = &mut self.engine {
            engine.load(&stream(&track), self.state.time);
        }
    }
    fn prepare_next(&mut self) {
        let next = self
            .state
            .upcoming()
            .filter(|i| *i != self.state.index && self.is_loaded())
            .and_then(|i| self.state.queue.get(i).cloned());
        let Some(engine) = &mut self.engine else {
            return;
        };
        let gapless = self.state.sound.smart_album_transition
            && next
                .as_ref()
                .zip(self.state.current())
                .is_some_and(|(n, t)| state::consecutive(t, n));
        engine.set_crossfade(if gapless {
            0.
        } else {
            self.state.sound.crossfade_seconds
        });
        engine.preload(next.as_deref().map(stream));
    }
    /// Asks for the loudness of this and the next track, if they are to match.
    fn measure(&mut self) {
        if !self.state.sound.normalization_enabled {
            self.measured.clear();
            self.state.loudness.clear();
            return;
        }
        let Some(current) = self.state.current().cloned().filter(|_| self.is_loaded()) else {
            return;
        };
        let next = self.state.queue.get(self.state.index + 1).cloned();
        let key = format!(
            "{}|{}",
            id(&current),
            next.as_deref().map(id).unwrap_or_default()
        );
        if key == self.measured {
            return;
        }
        self.measured.clone_from(&key);
        self.state.loudness = "Lautstärke wird gemessen …".into();
        spawn_local(async move {
            let current = id(&current).to_owned();
            for track in [Some(current.clone()), next.map(|t| id(&t).to_owned())]
                .into_iter()
                .flatten()
            {
                if PLAYER.with(|p| p.borrow().measured != key) {
                    return;
                }
                let encoded = api::encode(&track);
                let found =
                    api::request("POST", &format!("/library/tracks/{encoded}/loudness"), None)
                        .await;
                update(|p| {
                    if p.measured != key {
                        return;
                    }
                    let gain = found.as_ref().ok().and_then(|d| d["gain_db"].as_f64());
                    if let (Some(gain), Some(engine)) = (gain, &mut p.engine) {
                        engine
                            .set_loudness(format!("/api/v1/library/tracks/{encoded}/stream"), gain);
                    }
                    if track == current {
                        p.state.loudness = match (gain, found) {
                            (Some(gain), _) => {
                                format!("Aktueller Titel: {gain:.1} dB").replace('.', ",")
                            }
                            (None, Err(error)) => error,
                            _ => "Analyse fehlgeschlagen.".into(),
                        };
                    }
                });
            }
        });
    }
    /// Near the end of the queue, similar tracks follow: one request per end.
    fn continue_similar(&mut self) {
        let online = web_sys::window().is_none_or(|w| w.navigator().on_line());
        if !online || !self.state.wants_autoplay() {
            return;
        }
        let (Some(seed), Some(last)) = (self.state.autoplay_seed(), self.state.queue.last()) else {
            return;
        };
        let key = format!(
            "{}:{}:{}:{}",
            self.user,
            self.state.queue.len(),
            id(last),
            id(seed)
        );
        if key == self.continued {
            return;
        }
        self.continued.clone_from(&key);
        let path = format!(
            "/library/radio?seed={}&nonce={}",
            api::encode(id(seed)),
            js::event_id()
        );
        let (length, last) = (self.state.queue.len(), id(last).to_owned());
        spawn_local(async move {
            let Ok(found) = api::get(&path).await else {
                return;
            };
            update(|p| {
                let same = p.state.queue.len() == length
                    && p.state.queue.last().is_some_and(|t| id(t) == last);
                if p.continued == key && same && p.state.autoplay {
                    p.state.append_autoplay(&tracks(&found), &p.played);
                }
            });
        });
    }
    /// The system's now-playing display, and what a new track means for the app.
    fn announce(&mut self) {
        let current = self.state.current().cloned();
        let changed = match (&current, &self.shown) {
            (Some(a), Some(b)) => id(a) != id(b),
            (None, None) => false,
            _ => true,
        };
        if let Some(session) = js::media_session() {
            if changed {
                show_metadata(&session, current.as_deref());
            }
            session.set_state(match (&current, self.state.active()) {
                (None, _) => "none",
                (_, true) => "playing",
                _ => "paused",
            });
            self.show_position(&session);
        }
        if changed {
            if let Some(track) = &current {
                self.played.retain(|t| t != id(track));
                self.played.push(id(track).into());
                let extra = self.played.len().saturating_sub(PLAYED);
                self.played.drain(..extra);
                load_favorites(self.user.clone());
            }
            self.shown = current;
        }
    }
    fn show_position(&self, session: &js::MediaSession) {
        let s = &self.state;
        if s.duration > 0. {
            let _ = session.set_position(&js::object(&[
                ("duration", s.duration.into()),
                ("playbackRate", s.sound.playback_rate.into()),
                ("position", s.time.clamp(0., s.duration).into()),
            ]));
        }
    }

    fn save(&mut self) {
        if self.user.is_empty() || !std::mem::take(&mut self.unsaved) {
            return;
        }
        let Some(store) = storage() else { return };
        // A full or blocked store only costs the next session its queue.
        let write = |key: String, value: Result<String, serde_json::Error>| {
            if let Ok(value) = value {
                let _ = store.set_item(&key, &value);
            }
        };
        write(key(&self.user, "state"), serde_json::to_string(&self.state));
        write(
            key(&self.user, "history"),
            serde_json::to_string(&*self.state.history),
        );
        write(
            PRESET_KEY.into(),
            serde_json::to_string(&*self.state.presets),
        );
    }
    /// Ends the session of one user and brings back the last one of another.
    fn open(&mut self, user: &str) {
        self.save();
        if let Some(engine) = &mut self.engine {
            engine.stop();
        }
        *self = Self {
            user: user.into(),
            engine: self.engine.take(),
            ..Self::default()
        };
        if user.is_empty() {
            return;
        }
        let load = |key: &str| {
            let text = storage()?.get_item(key).ok()??;
            serde_json::from_str::<Value>(&text).ok()
        };
        let either = |new: &str, old: &str| load(new).or_else(|| load(old)).unwrap_or_default();
        let history = either(
            &key(user, "history"),
            &format!("ytmdl.player.{user}.history"),
        );
        let history = history
            .as_array()
            .into_iter()
            .flatten()
            .filter(|h| !id(&h["track"]).is_empty());
        let presets = either(PRESET_KEY, "ytmdl.player.custom_presets");
        self.state = State::restore(
            &either(&key(user, "state"), &format!("ytmdl.player.{user}.state")),
            history.take(100).cloned().collect(),
            presets
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|p| serde_json::from_value(p.clone()).ok())
                .collect(),
        );
    }
}
const PRESET_KEY: &str = "ytmdl.player.v2.custom_presets";
fn key(user: &str, kind: &str) -> String {
    format!("ytmdl.player.v2.{user}.{kind}")
}
fn storage() -> Option<web_sys::Storage> {
    web_sys::window()?.local_storage().ok()?
}

fn load_favorites(user: String) {
    spawn_local(async move {
        if let Ok(ids) = api::get("/favorites/ids").await {
            let ids = ids
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|i| i.as_str().map(String::from))
                .collect();
            update(|p| {
                if p.user == user {
                    p.state.favorites = Rc::new(ids);
                }
            });
        }
    });
}
fn toggle_favorite(track: String) {
    let flip = |s: &mut State| {
        let mut all = (*s.favorites).clone();
        let added = !all.remove(&track) && all.insert(track.clone());
        s.favorites = Rc::new(all);
        added
    };
    let add = update(|p| flip(&mut p.state));
    spawn_local(async move {
        let path = format!("/favorites/{}", api::encode(&track));
        if let Err(error) = api::request(if add { "PUT" } else { "DELETE" }, &path, None).await {
            act(|s| {
                if s.favorites.contains(&track) == add {
                    let mut all = (*s.favorites).clone();
                    if add {
                        all.remove(&track)
                    } else {
                        all.insert(track)
                    };
                    s.favorites = Rc::new(all);
                }
                s.notify(
                    format!("Favorit konnte nicht geändert werden. {error}"),
                    true,
                );
            });
        }
    });
}

fn show_metadata(session: &js::MediaSession, track: Option<&Value>) {
    let Some(track) = track else {
        return session.set_metadata(None);
    };
    let show = {
        let (title, artist, album) = (
            state::text(track, "title").to_owned(),
            state::artists(track),
            state::text(track, "album").to_owned(),
        );
        move |session: &js::MediaSession, cover: &str| {
            let init = js::object(&[
                ("title", (&title).into()),
                ("artist", (&artist).into()),
                ("album", (&album).into()),
                (
                    "artwork",
                    js_sys::Array::of1(&js::object(&[("src", cover.into())])).into(),
                ),
            ]);
            if let Ok(data) = js::MediaMetadata::describe(&init) {
                session.set_metadata(Some(&data));
            }
        }
    };
    let cover = ui::cover_url(track, 800);
    show(session, &cover);
    // The provider's picture stands in only when the library has none.
    let Some(other) = ui::provider_cover(track) else {
        return;
    };
    let key = id(track).to_owned();
    spawn_local(async move {
        let check =
            gloo_net::http::RequestBuilder::new(&cover).method(gloo_net::http::Method::HEAD);
        let missing = !check.send().await.is_ok_and(|r| r.ok());
        let current = read(|s| s.current().is_some_and(|t| id(t) == key));
        if missing
            && current
            && let Some(session) = js::media_session()
        {
            show(&session, &other);
        }
    });
}

fn on_media(deck: usize, kind: &str) {
    let relevant = PLAYER.with(|p| {
        let p = p.borrow();
        p.is_loaded() && p.engine.as_ref().is_some_and(|e| e.is_active(deck))
    });
    if !relevant {
        return;
    }
    match kind {
        "loadedmetadata" | "durationchange" | "timeupdate" => on_progress(),
        // These arrive late: what counts is how the deck stands by now.
        "play" | "playing" | "pause" | "waiting" => update(|p| {
            let Some(engine) = &p.engine else { return };
            match (kind, engine.paused()) {
                ("pause", true) if !engine.ended() && p.state.active() => {
                    p.state.status = Status::Paused
                }
                ("waiting", false) => p.state.status = Status::Buffering,
                ("play" | "playing", false) => p.state.status = Status::Playing,
                _ => {}
            }
        }),
        "ended" => update(|p| {
            if let Some(engine) = &mut p.engine {
                engine.cancel_fade();
            }
            p.tracker = Tracker::default();
            p.state.next(false);
        }),
        "error" => act(|s| s.fail("Audiodatei konnte nicht geladen werden.")),
        _ => {}
    }
}
/// A step of the position. It happens several times a second, so it does
/// without `sync` and tells only those who watch the position.
fn on_progress() {
    PLAYER.with(|p| {
        let p = &mut *p.borrow_mut();
        let Some(engine) = &mut p.engine else { return };
        let Some((time, duration)) = engine.progress() else {
            return;
        };
        // WebKit can estimate Opus length from the byte count, even for
        // variable bitrate recordings. Use the measured library duration.
        let duration = p
            .state
            .current()
            .map(|t| state::seconds(t))
            .filter(|seconds| *seconds > 0.)
            .unwrap_or(duration);
        // A late waiting event can outlive the actual buffering period.
        if p.state.status == Status::Buffering && engine.advancing_past(p.state.time) {
            p.state.status = Status::Playing;
        }
        engine.fade_if_due(duration);
        p.state.progress(time, duration);
        p.unsaved = true;
        if let Some(track) = p.state.current() {
            let playing = p.state.status == Status::Playing;
            if p.tracker.tick(
                id(track),
                playing,
                js::ticks(),
                duration,
                p.state.sound.playback_rate,
            ) {
                record("/history", id(track));
            }
        }
        if let Some(session) = js::media_session() {
            p.show_position(&session);
        }
    });
    notify();
}
fn on_played(play: u32, result: Result<(), String>) {
    update(|p| {
        if !p.is_loaded() || !p.engine.as_ref().is_some_and(|e| e.is_latest(play)) {
            return;
        }
        match result.as_ref().map_err(String::as_str) {
            Ok(()) => p.state.status = Status::Playing,
            // The browser or a pause stopped it; that is no failure of the file.
            Err("AbortError" | "NotAllowedError") => p.state.status = Status::Paused,
            Err(_) if p.state.status != Status::Error => {
                p.state.fail("Wiedergabe konnte nicht gestartet werden.")
            }
            Err(_) => {}
        }
    });
}
fn on_faded(fade: u32, started: bool) {
    update(|p| {
        let Some(url) = p
            .engine
            .as_mut()
            .and_then(|e| e.begin_fade(fade, started, p.state.duration))
        else {
            return;
        };
        p.tracker = Tracker::default();
        let next = p
            .state
            .upcoming()
            .and_then(|i| p.state.queue.get(i))
            .cloned();
        p.state.next(false);
        // The queue may have changed while the deck started; then it loads anew.
        if let Some(track) = next.filter(|t| stream(t) == url) {
            p.state.cmd = Cmd::None;
            p.state.status = Status::Playing;
            p.loaded = Some(id(&track).into());
        } else {
            p.loaded = None;
            if let Some(engine) = &mut p.engine {
                engine.pause();
            }
        }
    });
}
fn on_fade_end(fade: u32) {
    update(|p| {
        if let Some(engine) = &mut p.engine {
            engine.finish_fade(fade);
        }
    });
}

/// Replaces the queue and plays it from `index`. Call it for a click of the user.
pub fn play(list: Vec<Value>, index: usize) {
    let list: Vec<Track> = list.into_iter().map(Rc::new).collect();
    play_tracks(&list, index);
}
pub(crate) fn play_tracks(list: &[Track], index: usize) {
    leave(|s| s.start(list, index, None));
}
/// Start at a random track while preserving the original order for unshuffle.
pub fn play_shuffled(list: Vec<Value>) {
    let tracks: Vec<Track> = list.into_iter().map(Rc::new).collect();
    shuffle_tracks(&tracks);
}
pub(crate) fn shuffle_tracks(tracks: &[Track]) {
    if tracks.is_empty() {
        return;
    }
    let index = (js_sys::Math::random() * tracks.len() as f64) as usize;
    leave(|s| {
        s.start(tracks, index, None);
        s.set_shuffle(true, js_sys::Math::random);
    });
}
#[hook]
pub fn use_playing() -> UseStateHandle<(String, bool)> {
    use_player(|s| {
        (
            s.current().map(|t| id(t)).unwrap_or_default().to_owned(),
            s.active(),
        )
    })
}
pub(crate) fn play_collection(tracks: &[Track], context: Value) {
    leave(|s| s.start(tracks, 0, Some(context)));
}
pub(crate) fn queue_identity() -> std::rc::Weak<Vec<Track>> {
    read(|s| Rc::downgrade(&s.queue))
}
pub(crate) fn extend_list(queue: &std::rc::Weak<Vec<Track>>, rest: &[Track]) {
    act(|s| s.extend_list(queue, rest));
}
/// Queues tracks behind those the user queued before. Never starts playback.
pub fn enqueue(list: Vec<Value>) {
    queue_with(list, "zur Warteschlange hinzugefügt", State::enqueue);
}
/// Queues tracks directly behind the current one. Never starts playback.
pub fn play_next(list: Vec<Value>) {
    queue_with(list, "als Nächstes eingereiht", State::play_next);
}
fn queue_with(list: Vec<Value>, done: &str, queue: impl FnOnce(&mut State, &[Track])) {
    let list: Vec<Track> = list.into_iter().map(Rc::new).collect();
    let what = match &list[..] {
        [] => return,
        [one] => format!("„{}“", state::text(one, "title")),
        many => format!("{} Titel", many.len()),
    };
    act(|s| {
        queue(s, &list);
        s.notify(format!("{what} {done}."), false);
    });
}
pub fn pause() {
    act(State::pause);
}
/// Plays or pauses the current track. Does nothing while the queue is empty.
pub fn toggle() {
    act(State::toggle);
}
/// Takes over a queue from another device and plays it from its position.
pub fn resume(queue: Vec<Value>, index: usize, position_seconds: f64, repeat_mode: String) {
    let list: Vec<Track> = queue.into_iter().map(Rc::new).collect();
    act(|s| s.resume(&list, index, position_seconds, Repeat::parse(&repeat_mode)));
}
/// Frequent UI updates only need the current track, not a copy of every queue ID.
pub(crate) fn now_playing() -> Value {
    read(|s| {
        json!({
            "track_id": s.current().map(|t| id(t)).unwrap_or_default(),
            "playing": s.active(),
            "queue_length": s.queue.len(),
            "context": s.context,
        })
    })
}
/// What plays now, in the form a playback handoff needs.
pub fn snapshot() -> Value {
    read(|s| {
        json!({
            "track_id": s.current().map(|t| id(t)).unwrap_or_default(),
            "playing": s.active(),
            "queue_ids": s.queue.iter().map(|t| id(t)).collect::<Vec<_>>(),
            "index": s.index,
            "position_seconds": s.time,
            "repeat_mode": s.repeat.name(),
            "context":s.context,
        })
    })
}

/// Plays similar tracks from the library, the seed first.
fn start_radio(seed: Track) {
    let path = format!(
        "/library/radio?seed={}&nonce={}",
        api::encode(id(&seed)),
        js::event_id()
    );
    let user = PLAYER.with(|p| p.borrow().user.clone());
    spawn_local(async move {
        let found = api::get(&path).await;
        if PLAYER.with(|p| p.borrow().user != user) {
            return;
        }
        let list = match found {
            Ok(data) => tracks(&data),
            Err(error) => {
                return act(|s| {
                    s.notify(
                        format!("Radio konnte nicht gestartet werden. {error}"),
                        true,
                    )
                });
            }
        };
        let similar = list.iter().filter(|t| id(t) != id(&seed)).count();
        if similar == 0 {
            return act(|s| {
                s.notify(
                    "In deiner Bibliothek gibt es noch keine weiteren Titel, die dazu passen.",
                    true,
                )
            });
        }
        leave(|s| {
            s.radio(Some(&seed), &list, state::text(&seed, "title"));
            s.notify(
                format!("Radio mit {similar} ähnlichen Titeln aus deiner Bibliothek."),
                false,
            );
        });
    });
}
fn clear() {
    update(|p| {
        let count = p.state.queue.len();
        p.cleared = Some(Box::new(p.state.clone()));
        p.state.clear();
        p.state.notify(
            format!("Warteschlange geleert, {count} Titel entfernt."),
            false,
        );
        if let Some(notice) = &mut p.state.notice {
            notice.undo = true;
        }
    });
}
fn undo_clear() {
    update(|p| {
        p.state.notice = None;
        if let Some(before) = p.cleared.take() {
            p.state.undo_clear(&before);
        }
    });
}

fn control(key: Key) {
    match key {
        Key::Toggle => act(State::toggle),
        Key::Back => act(|s| s.seek(s.time - 5.)),
        Key::Forward => act(|s| s.seek(s.time + 5.)),
        Key::Previous => leave(State::previous),
        Key::Next => leave(|s| s.next(true)),
        Key::Louder => act(|s| s.tune(|s| s.volume += 0.05)),
        Key::Quieter => act(|s| s.tune(|s| s.volume -= 0.05)),
        Key::Mute => act(|s| s.tune(|s| s.muted = !s.muted)),
        Key::Shuffle => act(|s| s.set_shuffle(!s.shuffle, js_sys::Math::random)),
        Key::Repeat => act(|s| {
            s.repeat = match s.repeat {
                Repeat::Off => Repeat::Queue,
                Repeat::Queue => Repeat::Track,
                Repeat::Track => Repeat::Off,
            }
        }),
        Key::Help => {}
    }
}
/// Controls that use the shortcut keys themselves while they have the focus.
const OWN_KEYS: &str = "input,textarea,select,button,a[href],summary,dialog,[contenteditable]:not([contenteditable=false]),\
[role=button],[role=menu],[role=menuitem],[role=listbox],[role=option],[role=slider],[role=tab],[role=tablist],\
[role=dialog],[role=alertdialog],[role=combobox]";

fn on_key(event: &KeyboardEvent) -> Option<Key> {
    if event.default_prevented() || event.ctrl_key() || event.meta_key() || event.alt_key() {
        return None;
    }
    if js::closest(event.target(), OWN_KEYS).is_some() {
        return None;
    }
    let key = state::shortcut(&event.key(), event.shift_key(), event.repeat())?;
    event.prevent_default();
    Some(key)
}

type Handler = Closure<dyn FnMut(JsValue)>;
/// Keys on headphones, keyboards and lock screens.
fn media_keys() -> Vec<(&'static str, Handler)> {
    fn step(details: &JsValue, fallback: f64) -> f64 {
        js::get(details, "seekOffset")
            .as_f64()
            .filter(|s| *s > 0.)
            .unwrap_or(fallback)
    }
    let Some(session) = js::media_session() else {
        return Vec::new();
    };
    type Action = (&'static str, fn(JsValue));
    let actions: [Action; 8] = [
        ("play", |_| act(State::play)),
        ("pause", |_| act(State::pause)),
        ("stop", |_| act(State::pause)),
        ("previoustrack", |_| control(Key::Previous)),
        ("nexttrack", |_| control(Key::Next)),
        ("seekto", |d| {
            if let Some(to) = js::get(&d, "seekTime").as_f64() {
                act(|s| s.seek(to));
            }
        }),
        ("seekbackward", |d| act(|s| s.seek(s.time - step(&d, 5.)))),
        ("seekforward", |d| act(|s| s.seek(s.time + step(&d, 5.)))),
    ];
    actions
        .into_iter()
        .map(|(name, run)| {
            let handler = Handler::new(run);
            // Browsers refuse the actions they do not know.
            let _ = session.on(name, Some(handler.as_ref().unchecked_ref()));
            (name, handler)
        })
        .collect()
}

/// The player bar, and the large player while the path is `/player`. Mounted
/// once for as long as somebody is signed in.
#[component(Player)]
pub fn player(props: &crate::PageProps) -> Html {
    let help = use_state(|| false);
    let user = props.user["id"].as_str().unwrap_or_default().to_owned();
    use_effect_with(user, |user| {
        update(|p| {
            if p.engine.is_none() {
                p.engine = Engine::new();
            }
            p.open(user);
        });
        // Signing out takes this component away; the music ends with it.
        || update(|p| p.open(""))
    });
    {
        let help = help.setter();
        use_effect_with((), move |()| {
            let handlers = media_keys();
            let mut listeners = vec![api::favorite_updates(|id, on| {
                if read(|s| s.favorites.contains(&id)) != on {
                    act(|s| {
                        let set = Rc::make_mut(&mut s.favorites);
                        if on {
                            set.insert(id);
                        } else {
                            set.remove(&id);
                        }
                    });
                }
            })];
            if let Some(window) = web_sys::window() {
                let active = EventListenerOptions::enable_prevent_default();
                listeners.push(EventListener::new_with_options(
                    &window,
                    "keydown",
                    active,
                    move |event| match event.dyn_ref::<KeyboardEvent>().and_then(on_key) {
                        Some(Key::Help) => help.set(true),
                        Some(key) => control(key),
                        None => {}
                    },
                ));
                listeners.push(EventListener::new(&window, "pagehide", |_| {
                    PLAYER.with(|p| p.borrow_mut().save())
                }));
            }
            let seconds = Cell::new(0u32);
            let clock = Interval::new(1000, move || {
                // WebKit can throttle timeupdate even while audio keeps playing.
                // Reuse the sleep timer and the same tracker, never a second counter.
                let missed_progress = PLAYER.with(|p| {
                    let p = p.borrow();
                    p.state.active()
                        && p.is_loaded()
                        && p.engine.as_ref().is_some_and(|engine| {
                            engine.advancing_past(p.state.time + 0.4 * p.state.sound.playback_rate)
                        })
                });
                if missed_progress {
                    on_progress();
                }
                seconds.set(seconds.get() + 1);
                let now = js_sys::Date::now();
                if read(|s| s.sleep_ends > 0. && now >= s.sleep_ends) {
                    act(|s| {
                        s.check_sleep(now);
                    });
                }
                if seconds.get().is_multiple_of(SAVE_EVERY) {
                    PLAYER.with(|p| p.borrow_mut().save());
                }
            });
            move || {
                drop((listeners, clock));
                if let Some(session) = js::media_session() {
                    for (name, _) in &handlers {
                        let _ = session.on(name, None);
                    }
                }
            }
        });
    }

    let (path, query) = props.path.split_once('?').unwrap_or((&props.path, ""));
    let large = path == "/player";
    // Where the large player's back button leads.
    let origin = use_mut_ref(|| "/".to_owned());
    if !large {
        origin.replace(props.path.clone());
    }
    let place = use_state_eq(|| None::<web_sys::Element>);
    {
        let place = place.setter();
        use_effect_with((large, props.path.clone()), move |(large, _)| {
            let find = || js::document()?.get_element_by_id("now-playing");
            place.set(if *large { find() } else { None });
            // The page may be drawn a little after this component.
            let search = Interval::new(50, move || {
                if let Some(found) = find() {
                    place.set(Some(found))
                }
            });
            let end = Timeout::new(if *large { 3000 } else { 0 }, move || drop(search));
            move || drop(end)
        });
    }
    let close_help = {
        let help = help.clone();
        Callback::from(move |()| help.set(false))
    };
    html! {<>
        if large {
            if let Some(place) = (*place).clone() {
                {create_portal(html! {
                    <full::Full query={query.to_owned()} back={origin.borrow().clone()} />
                }, place)}
            }
        } else {
            <bar::Bar />
        }
        <ui::Notices />
        if *help { <ui::Help onclose={close_help} /> }
    </>}
}
