//! Loading over REST and keeping it current from the shared event stream.

use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    rc::Rc,
};

use gloo_events::EventListener;
use gloo_timers::future::TimeoutFuture;
use serde_json::{Value, json};
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::spawn_local;
use web_sys::{EventSource, MessageEvent};
use yew::prelude::*;

use super::util::{list, patch_job, s};
use crate::api;

/* ----------------------------------------------------------- event stream */

/// Refresh after a disconnect. The first connection already has a page load.
pub const CONNECTED: &str = "stream.connected";

const EVENTS: [&str; 15] = [
    "job.created",
    "job.status",
    "job.progress",
    "job.completed",
    "job.cancelled",
    "job.failed",
    "job.priority_changed",
    "job.paused",
    "job.resumed",
    "job.retried",
    "job.item",
    "subscription.sync.started",
    "subscription.sync.progress",
    "subscription.sync.completed",
    "subscription.sync.failed",
];

type Handler = Rc<dyn Fn(&Value)>;

#[derive(Default)]
struct Hub {
    next: u32,
    handlers: BTreeMap<u32, Handler>,
    source: Option<(EventSource, Vec<EventListener>)>,
    retry_ms: u32,
    connected_once: bool,
}

thread_local! {
    static HUB: RefCell<Hub> = RefCell::default();
}

fn emit(event: &Value) {
    // Cloned first: a handler may subscribe or unsubscribe.
    let handlers: Vec<_> = HUB.with_borrow(|hub| hub.handlers.values().cloned().collect());
    for handler in handlers {
        handler(event);
    }
}

fn connect() {
    let Ok(source) = EventSource::new("/api/v1/events") else {
        return;
    };
    let mut listeners = vec![
        EventListener::new(&source, "open", |_| {
            let reconnect = HUB.with_borrow_mut(|hub| {
                hub.retry_ms = 3000;
                std::mem::replace(&mut hub.connected_once, true)
            });
            if reconnect {
                emit(&json!({"type": CONNECTED}));
            }
        }),
        {
            let stream = source.clone();
            EventListener::new(&source, "error", move |_| {
                // EventSource reconnects by itself unless the server answered
                // with an error status; then it stays closed for good.
                if stream.ready_state() == EventSource::CLOSED {
                    retry_later(stream.clone());
                }
            })
        },
    ];
    listeners.extend(EVENTS.iter().map(|kind| {
        EventListener::new(&source, *kind, |message| {
            let data = message
                .dyn_ref::<MessageEvent>()
                .and_then(|m| m.data().as_string());
            // A malformed event is dropped; it must not take the stream down.
            if let Some(event) = data.and_then(|d| serde_json::from_str(&d).ok()) {
                emit(&event);
            }
        })
    }));
    HUB.with_borrow_mut(|hub| hub.source = Some((source, listeners)));
}

fn retry_later(failed: EventSource) {
    let delay = HUB.with_borrow_mut(|hub| {
        let delay = hub.retry_ms.max(3000);
        hub.retry_ms = (delay * 2).min(30_000);
        delay
    });
    spawn_local(async move {
        TimeoutFuture::new(delay).await;
        let current = HUB.with_borrow(|hub| {
            hub.source
                .as_ref()
                .is_some_and(|(source, _)| *source == failed)
        });
        if current {
            connect();
        }
    });
}

/// Keeps a handler registered; the stream closes with the last one.
struct Subscription(u32);

impl Drop for Subscription {
    fn drop(&mut self) {
        let closed = HUB.with_borrow_mut(|hub| {
            hub.handlers.remove(&self.0);
            if hub.handlers.is_empty() {
                hub.connected_once = false;
                hub.source.take()
            } else {
                None
            }
        });
        if let Some((source, _)) = closed {
            source.close();
        }
    }
}

fn subscribe(handler: impl Fn(&Value) + 'static) -> Subscription {
    let (id, first) = HUB.with_borrow_mut(|hub| {
        hub.next += 1;
        hub.handlers.insert(hub.next, Rc::new(handler));
        (hub.next, hub.source.is_none())
    });
    if first {
        connect();
    }
    Subscription(id)
}

/// Registers `handler` for as long as the component lives or `deps` stay equal.
#[hook]
pub fn use_events<D: PartialEq + 'static>(deps: D, handler: impl Fn(&Value) + 'static) {
    use_effect_with(deps, move |_| {
        let subscription = subscribe(handler);
        move || drop(subscription)
    });
}

/* ---------------------------------------------------------------- loading */

#[derive(Clone, Default, PartialEq)]
pub struct Loaded {
    /// The whole envelope; `data` and `meta` are inside.
    pub body: Option<Value>,
    pub error: Option<String>,
    /// A reload the user asked for is running.
    pub busy: bool,
    attempt: u32,
    quiet: bool,
    fetching: bool,
    refresh_pending: bool,
}

/// A change to the loaded envelope.
pub type Patch = Box<dyn FnOnce(&mut Value)>;

pub enum Act {
    Start { same: bool },
    Done(Result<Value, String>),
    Reload { quiet: bool },
    Patch(Patch),
}

impl Reducible for Loaded {
    type Action = Act;

    fn reduce(self: Rc<Self>, action: Act) -> Rc<Self> {
        // Keep the first response even when the stream is busier than the API.
        if self.fetching && self.refresh_pending && matches!(action, Act::Reload { quiet: true }) {
            return self;
        }
        let mut next = (*self).clone();
        match action {
            Act::Start { same: false } => {
                next = Self {
                    attempt: next.attempt,
                    fetching: true,
                    ..Self::default()
                };
            }
            Act::Start { same: true } => next.fetching = true,
            Act::Done(Ok(body)) => {
                next.fetching = false;
                next.body = Some(body);
                next.error = None;
                next.busy = false;
            }
            Act::Done(Err(error)) => {
                next.fetching = false;
                // A failed background refresh keeps what is on screen.
                if !next.quiet || next.body.is_none() {
                    next.error = Some(error);
                }
                next.busy = false;
            }
            Act::Reload { quiet: true } if next.fetching => next.refresh_pending = true,
            Act::Reload { quiet } => {
                next.refresh_pending = false;
                next.attempt += 1;
                next.quiet = quiet;
                next.busy |= !quiet;
                if !quiet && next.body.is_none() {
                    next.error = None;
                }
            }
            Act::Patch(patch) => {
                if let Some(body) = &mut next.body {
                    patch(body);
                }
            }
        }
        if !next.fetching && std::mem::take(&mut next.refresh_pending) {
            next.attempt += 1;
            next.quiet = true;
        }
        next.into()
    }
}

#[derive(Clone, PartialEq)]
pub struct Fetch(UseReducerHandle<Loaded>);

impl std::ops::Deref for Fetch {
    type Target = Loaded;
    fn deref(&self) -> &Loaded {
        &self.0
    }
}

impl Fetch {
    pub fn loading(&self) -> bool {
        self.body.is_none() && self.error.is_none()
    }
    pub fn data(&self) -> Option<&Value> {
        self.body.as_ref().map(|body| &body["data"])
    }
    pub fn reload(&self) -> Callback<()> {
        let store = self.0.dispatcher();
        Callback::from(move |()| store.dispatch(Act::Reload { quiet: false }))
    }
    /// Changes the loaded envelope without a request.
    pub fn patch(&self) -> Callback<Patch> {
        let store = self.0.dispatcher();
        Callback::from(move |patch| store.dispatch(Act::Patch(patch)))
    }
}

/// False once the component is gone, so a late answer does not move the user
/// to another page.
#[hook]
pub fn use_alive() -> Rc<Cell<bool>> {
    let alive = (*use_memo((), |()| Rc::new(Cell::new(true)))).clone();
    let flag = alive.clone();
    use_effect_with((), move |()| move || flag.set(false));
    alive
}

/// GETs `path` and again whenever it changes or a reload is asked for.
#[hook]
pub fn use_fetch(path: String) -> Fetch {
    let store = use_reducer_eq(Loaded::default);
    let last = use_mut_ref(String::new);
    let dispatch = store.dispatcher();
    use_effect_with((path, store.attempt), move |(path, _)| {
        let same = last.replace(path.clone()) == *path;
        dispatch.dispatch(Act::Start { same });
        let alive = Rc::new(Cell::new(true));
        let (path, current) = (path.clone(), alive.clone());
        spawn_local(async move {
            let result = api::envelope(&path).await;
            // An answer to a query the page has already left is dropped.
            if current.get() {
                dispatch.dispatch(Act::Done(result));
            }
        });
        move || alive.set(false)
    });
    Fetch(store)
}

/* ------------------------------------------------------------------- jobs */

/// The jobs of a list envelope, or the one job of a detail envelope.
pub fn jobs_of(body: &Value) -> Vec<Value> {
    match &body["data"] {
        Value::Array(jobs) => jobs.clone(),
        detail if detail["job"].is_object() => vec![detail["job"].clone()],
        _ => vec![],
    }
}

fn for_each_job(body: &mut Value, mut change: impl FnMut(&mut Value)) {
    match &mut body["data"] {
        Value::Array(jobs) => jobs.iter_mut().for_each(change),
        detail if detail["job"].is_object() => change(&mut detail["job"]),
        _ => {}
    }
}

/// Replaces one job by the version an action returned.
pub fn replace_job(body: &mut Value, job: &Value) {
    for_each_job(body, |old| {
        if old["id"] == job["id"] {
            *old = job.clone();
        }
    });
}

/// A job list (or one job, when `id` is set) that follows the event stream.
#[hook]
pub fn use_jobs(path: String, id: Option<String>, filtered: bool) -> Fetch {
    let fetch = use_fetch(path.clone());
    let store = fetch.0.dispatcher();
    let planned = use_mut_ref(|| false);
    use_events((path, id.clone()), move |event| {
        let kind = s(event, "type");
        if kind == CONNECTED {
            store.dispatch(Act::Reload { quiet: true });
            return;
        }
        let job_id = s(event, "job_id");
        if job_id.is_empty() || id.as_deref().is_some_and(|id| id != job_id) {
            return;
        }
        // A new job brings its label, providers and options only by reload.
        if kind == "job.created" {
            store.dispatch(Act::Reload { quiet: true });
            return;
        }
        // A status change can move a job in or out of a filtered list.
        let moved = event["status"].is_string() || event["paused"].is_boolean();
        if id.is_none() && filtered && moved && !planned.replace(true) {
            let (store, planned) = (store.clone(), planned.clone());
            spawn_local(async move {
                TimeoutFuture::new(300).await;
                planned.replace(false);
                store.dispatch(Act::Reload { quiet: true });
            });
        }
        let event = event.clone();
        store.dispatch(Act::Patch(Box::new(move |body| {
            for_each_job(body, |job| {
                if job["id"] == event["job_id"] {
                    patch_job(job, &event);
                }
            });
        })));
    });
    fetch
}

#[derive(Default, PartialEq)]
pub struct Tracks(BTreeMap<String, String>);

impl Tracks {
    pub fn of(&self, job: &Value) -> Option<String> {
        self.0.get(s(job, "id")).cloned()
    }
}

impl Reducible for Tracks {
    type Action = (String, Option<String>);
    fn reduce(self: Rc<Self>, (job, track): Self::Action) -> Rc<Self> {
        let mut next = self.0.clone();
        match track {
            Some(track) => next.insert(job, track),
            None => next.remove(&job),
        };
        Self(next).into()
    }
}

/// The track each job is working on. Only the event stream reports it.
#[hook]
pub fn use_current_tracks() -> UseReducerHandle<Tracks> {
    let tracks = use_reducer_eq(Tracks::default);
    let store = tracks.dispatcher();
    use_events((), move |event| {
        let (job, track) = (s(event, "job_id").to_owned(), s(event, "track"));
        match s(event, "type") {
            "job.item"
                if !track.is_empty()
                    && matches!(
                        s(event, "item_status"),
                        "matching" | "downloading" | "tagging"
                    ) =>
            {
                store.dispatch((job, Some(track.to_owned())));
            }
            "job.completed" | "job.failed" | "job.cancelled" => store.dispatch((job, None)),
            _ => {}
        }
    });
    tracks
}

/* ---------------------------------------------------------- queue summary */

/// Minimum time between two summary requests caused by events.
const THROTTLE_MS: f64 = 3000.0;

struct Gate {
    last: f64,
    planned: bool,
}

fn hidden() -> bool {
    web_sys::window()
        .and_then(|w| w.document())
        .is_some_and(|d| d.hidden())
}

/// The queue summary. Job events ask for a refresh, at most once per window
/// and not while the tab is hidden; progress only moves the worker's bar.
#[hook]
pub fn use_summary() -> Fetch {
    let fetch = use_fetch("/jobs/summary".into());
    let store = fetch.0.dispatcher();
    let gate = use_mut_ref(|| Gate {
        last: js_sys::Date::now(),
        planned: false,
    });
    let refresh: Rc<dyn Fn()> = {
        let store = store.clone();
        Rc::new(move || {
            if gate.borrow().planned {
                return;
            }
            let wait = (gate.borrow().last + THROTTLE_MS - js_sys::Date::now()).max(0.0);
            gate.borrow_mut().planned = true;
            let (gate, store) = (gate.clone(), store.clone());
            spawn_local(async move {
                TimeoutFuture::new(wait as u32).await;
                let mut gate = gate.borrow_mut();
                gate.planned = false;
                if !hidden() {
                    gate.last = js_sys::Date::now();
                    store.dispatch(Act::Reload { quiet: true });
                }
            });
        })
    };
    {
        let refresh = refresh.clone();
        use_events((), move |event| match s(event, "type") {
            "job.progress" => {
                let (item, percent) = (event["item_id"].clone(), event["download_percent"].clone());
                if item.is_string() && percent.is_number() {
                    store.dispatch(Act::Patch(Box::new(move |body| {
                        if let Some(workers) = body["data"]["current"].as_array_mut() {
                            for worker in workers.iter_mut().filter(|w| w["item_id"] == item) {
                                worker["progress_percent"] = percent.clone();
                            }
                        }
                    })));
                }
            }
            "job.priority_changed" => {}
            kind if kind == CONNECTED || kind.starts_with("job.") => refresh(),
            _ => {}
        });
    }
    use_effect_with((), move |()| {
        let listener = web_sys::window()
            .and_then(|w| w.document())
            .map(|document| {
                // Whatever changed while the tab was hidden was skipped above.
                EventListener::new(&document, "visibilitychange", move |_| {
                    if !hidden() {
                        refresh();
                    }
                })
            });
        move || drop(listener)
    });
    fetch
}

/// The summary's workers and next jobs, tolerating null lists.
pub fn preview<'a>(summary: &'a Value, key: &str) -> &'a [Value] {
    list(&summary[key])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn event_bursts_keep_first_page_and_schedule_one_refresh() {
        let mut state = Rc::new(Loaded::default()).reduce(Act::Start { same: false });
        for _ in 0..50 {
            state = state.reduce(Act::Reload { quiet: true });
        }
        assert_eq!(state.attempt, 0);
        state = state.reduce(Act::Done(Ok(json!({"data": [1]}))));
        assert_eq!(state.attempt, 1);
        assert!(state.body.is_some());
        state = state.reduce(Act::Start { same: true });
        state = state.reduce(Act::Done(Err("offline".into())));
        assert!(state.body.is_some() && state.error.is_none());
        assert_eq!(state.attempt, 1);
    }
}
