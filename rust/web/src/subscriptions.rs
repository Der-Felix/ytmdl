//! /subscriptions: the watched artists, their state and everything an
//! administrator can do with them. Others read, search and export.
mod ai;
mod import;
mod model;
mod row;
mod settings;
mod ui;

use crate::api;
use gloo_events::EventListener;
use gloo_timers::future::TimeoutFuture;
use js_sys::{Array, Promise};
use model::*;
use row::{OnOp, Op, Table};
use serde_json::{Value, json};
use std::{
    cell::{Cell, RefCell},
    collections::{BTreeSet, HashMap, HashSet},
    rc::Rc,
};
use ui::*;
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::{JsFuture, future_to_promise, spawn_local};
use web_sys::{EventSource, MessageEvent};
use yew::prelude::*;

/// The largest page GET /subscriptions hands out.
const PAGE: usize = 500;
/// The most ids one PATCH /subscriptions/batch accepts.
const BATCH: usize = 5000;

#[derive(Clone, PartialEq)]
enum Phase {
    Loading,
    Ready,
    Failed(String),
}

#[derive(Clone)]
struct State {
    phase: Phase,
    subs: Rc<Vec<Rc<Sub>>>,
    selected: Rc<HashSet<String>>,
    failures: Rc<HashMap<String, String>>,
}

enum Action {
    Loading,
    Loaded(Vec<Rc<Sub>>),
    LoadFailed(String),
    Syncing(String, bool),
    Patch(Sub),
    Enabled(Rc<HashSet<String>>, bool),
    Toggle(String),
    Select(HashSet<String>),
    Failure(String, Option<String>),
}

impl Reducible for State {
    type Action = Action;
    fn reduce(self: Rc<Self>, action: Action) -> Rc<Self> {
        let mut next = (*self).clone();
        match action {
            // A reload keeps the rows on screen, and with them the scroll position.
            Action::Loading if next.phase == Phase::Ready => return self,
            Action::Loading => next.phase = Phase::Loading,
            Action::Loaded(subs) => {
                // The batch request refuses a selection with ids that are gone.
                let known: HashSet<&str> = subs.iter().map(|s| s.id.as_str()).collect();
                Rc::make_mut(&mut next.selected).retain(|id| known.contains(id.as_str()));
                next.subs = Rc::new(subs);
                next.phase = Phase::Ready;
            }
            Action::LoadFailed(message) => next.phase = Phase::Failed(message),
            Action::Syncing(id, syncing) => {
                if let Some(at) = next.subs.iter().position(|s| s.id == id) {
                    Rc::make_mut(&mut Rc::make_mut(&mut next.subs)[at]).syncing = syncing;
                }
            }
            Action::Patch(mut sub) => {
                if let Some(at) = next.subs.iter().position(|s| s.id == sub.id) {
                    let subs = Rc::make_mut(&mut next.subs);
                    let renamed = subs[at].artist_name != sub.artist_name;
                    sub.rank = subs[at].rank;
                    subs[at] = Rc::new(sub);
                    if renamed {
                        rank(subs);
                    }
                }
            }
            Action::Enabled(ids, enabled) => {
                for sub in Rc::make_mut(&mut next.subs) {
                    if sub.enabled != enabled && ids.contains(&sub.id) {
                        Rc::make_mut(sub).enabled = enabled;
                    }
                }
            }
            Action::Toggle(id) => {
                let selected = Rc::make_mut(&mut next.selected);
                if !selected.remove(&id) {
                    selected.insert(id);
                }
            }
            Action::Select(ids) => next.selected = Rc::new(ids),
            Action::Failure(id, message) => {
                let failures = Rc::make_mut(&mut next.failures);
                match message {
                    Some(message) => failures.insert(id, message),
                    None => failures.remove(&id),
                };
            }
        }
        Rc::new(next)
    }
}

fn parse<T: serde::de::DeserializeOwned>(data: Value) -> Result<T, String> {
    serde_json::from_value(data).map_err(|_| "Ungültige Serverantwort.".into())
}

async fn load() -> Result<Vec<Rc<Sub>>, String> {
    let mut all: Vec<Rc<Sub>> = Vec::new();
    let mut offset = 0;
    loop {
        let path = format!("/subscriptions?limit={PAGE}&offset={offset}&include_total=1");
        let mut answer = api::envelope(&path).await?;
        let page: Vec<Rc<Sub>> = parse::<Vec<Sub>>(answer["data"].take())?
            .into_iter()
            .map(Rc::new)
            .collect();
        let count = page.len();
        offset += count;
        all.extend(page);
        let total = answer["meta"]["total"].as_u64();
        if count < PAGE || total.is_some_and(|total| offset as u64 >= total) {
            break;
        }
    }
    // A change between two pages can repeat a row.
    let mut seen = HashSet::new();
    all.retain(|s| seen.insert(s.id.clone()));
    rank(&mut all);
    Ok(all)
}

/// Sends one request per id, a few at a time, and returns the errors.
async fn each(ids: Vec<String>, method: &'static str, suffix: &'static str) -> Vec<String> {
    let queue = Rc::new(RefCell::new(ids.into_iter()));
    let errors = Rc::new(RefCell::new(Vec::new()));
    let workers: Array = (0..4)
        .map(|_| {
            let (queue, errors) = (queue.clone(), errors.clone());
            future_to_promise(async move {
                loop {
                    let Some(id) = queue.borrow_mut().next() else {
                        return Ok(JsValue::UNDEFINED);
                    };
                    let path = format!("/subscriptions/{}{suffix}", api::encode(&id));
                    if let Err(message) = api::request(method, &path, None).await {
                        errors.borrow_mut().push(message);
                    }
                }
            })
        })
        .collect();
    let _ = JsFuture::from(Promise::all(&workers)).await;
    errors.take()
}

/// Reports started and finished checks until the returned function is called.
fn watch(on: Callback<(String, bool)>) -> impl FnOnce() {
    let alive = Rc::new(Cell::new(true));
    let current = Rc::new(RefCell::new(None::<EventSource>));
    let stop = (alive.clone(), current.clone());
    spawn_local(async move {
        let mut delay = 3000;
        while alive.get() {
            let Ok(source) = EventSource::new("/api/v1/events") else {
                return;
            };
            let _listeners = [("started", true), ("completed", false), ("failed", false)].map(
                |(name, syncing)| {
                    let on = on.clone();
                    EventListener::new(&source, format!("subscription.sync.{name}"), move |event| {
                        let id = event
                            .dyn_ref::<MessageEvent>()
                            .and_then(|m| m.data().as_string())
                            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
                            .and_then(|v| v["subscription_id"].as_str().map(String::from));
                        if let Some(id) = id {
                            on.emit((id, syncing));
                        }
                    })
                },
            );
            current.replace(Some(source.clone()));
            // The browser reconnects by itself unless the server answered with an error.
            while alive.get() && source.ready_state() != EventSource::CLOSED {
                if source.ready_state() == EventSource::OPEN {
                    delay = 3000;
                }
                TimeoutFuture::new(3000).await;
            }
            source.close();
            if alive.get() {
                TimeoutFuture::new(delay).await;
                delay = (delay * 2).min(30_000);
            }
        }
    });
    move || {
        stop.0.set(false);
        if let Some(source) = stop.1.take() {
            source.close();
        }
    }
}

fn export(subs: &[Rc<Sub>], selected: &HashSet<String>) -> Value {
    let list: Vec<Value> = subs
        .iter()
        .filter(|s| selected.contains(&s.id))
        .map(|s| {
            let mut item = json!({
                "artist_name": s.artist_name,
                "provider": s.provider,
                "artist_source_id": s.artist_source_id,
                "enabled": s.enabled,
                "auto_download": s.auto_download,
                "release_filter": s.release_filter,
                "download_priority": s.download_priority,
            });
            if let Some(url) = &s.artist_image_url {
                item["artist_image_url"] = json!(url);
            }
            // Like the server export: the others keep following the setting.
            if let Some(own) = s.include_appearances {
                item["include_appearances"] = json!(own);
            }
            item
        })
        .collect();
    json!({"format": "ytmdl-subscriptions", "version": 1, "exported_at": now_iso(), "subscriptions": list})
}

#[derive(Clone, PartialEq)]
enum Open {
    None,
    Ai,
    Import,
    Delete,
    Settings(Rc<Sub>),
}

#[derive(Clone, Copy)]
enum Bulk {
    Enable(bool),
    Sync,
    Delete,
}

fn empty(symbol: &'static str, title: &'static str, text: &'static str, action: Html) -> Html {
    html! {
        <div class="sub-empty">{icon(symbol)}<strong>{title}</strong><p class="sub-muted">{text}</p><div class="sub-actions">{action}</div></div>
    }
}

#[component(Subscriptions)]
pub fn subscriptions(props: &crate::PageProps) -> Html {
    let admin = props.admin;
    let state = use_reducer(|| State {
        phase: Phase::Loading,
        subs: Rc::default(),
        selected: Rc::default(),
        failures: Rc::default(),
    });
    let query = use_state(Query::default);
    let expanded = use_state_eq(|| false);
    let actions = use_state_eq(|| false);
    let open = use_state(|| Open::None);
    let busy = use_state_eq(|| false);
    let notice = use_state_eq(|| None::<String>);

    let latest = use_mut_ref(|| 0u32);
    let reload = {
        let dispatch = state.dispatcher();
        use_callback((), move |(), _| {
            let (dispatch, latest) = (dispatch.clone(), latest.clone());
            *latest.borrow_mut() += 1;
            let own = *latest.borrow();
            dispatch.dispatch(Action::Loading);
            spawn_local(async move {
                let result = load().await;
                // Only the newest of overlapping reloads counts.
                if *latest.borrow() == own {
                    dispatch.dispatch(match result {
                        Ok(subs) => Action::Loaded(subs),
                        Err(message) => Action::LoadFailed(message),
                    });
                }
            });
        })
    };
    {
        let (reload, dispatch) = (reload.clone(), state.dispatcher());
        use_effect_with((), move |_| {
            reload.emit(());
            watch(Callback::from(move |(id, syncing): (String, bool)| {
                dispatch.dispatch(Action::Syncing(id.clone(), syncing));
                if !syncing {
                    let dispatch = dispatch.clone();
                    spawn_local(async move {
                        // A failed refresh in the background is not worth a message.
                        let path = format!("/subscriptions/{}", api::encode(&id));
                        if let Ok(mut data) = api::get(&path).await
                            && let Ok(sub) = parse(data["subscription"].take())
                        {
                            dispatch.dispatch(Action::Patch(sub));
                        }
                    });
                }
            }))
        });
    }

    let on: OnOp = {
        let (dispatch, open, reload) = (state.dispatcher(), open.setter(), reload.clone());
        use_callback((), move |(sub, op): (Rc<Sub>, Op), _| {
            let id = sub.id.clone();
            let (method, suffix, body) = match op {
                Op::Select => return dispatch.dispatch(Action::Toggle(id)),
                Op::Edit => return open.set(Open::Settings(sub)),
                Op::Sync => ("POST", "/sync", None),
                Op::Delete => ("DELETE", "", None),
                Op::Update(body) => ("PATCH", "", Some(body)),
            };
            let (dispatch, reload) = (dispatch.clone(), reload.clone());
            dispatch.dispatch(Action::Failure(id.clone(), None));
            spawn_local(async move {
                let path = format!("/subscriptions/{}{suffix}", api::encode(&id));
                match api::request(method, &path, body).await {
                    Ok(Value::Null) => reload.emit(()),
                    Ok(data) => match parse(data) {
                        Ok(sub) => dispatch.dispatch(Action::Patch(sub)),
                        Err(message) => dispatch.dispatch(Action::Failure(id, Some(message))),
                    },
                    Err(message) => dispatch.dispatch(Action::Failure(id, Some(message))),
                }
            });
        })
    };

    let view = use_memo((state.subs.clone(), (*query).clone()), |(subs, query)| {
        Rc::new(view(subs, query))
    });
    let providers = use_memo(state.subs.clone(), |subs| {
        subs.iter()
            .map(|s| s.provider.clone())
            .filter(|p| !p.is_empty())
            .collect::<BTreeSet<_>>()
    });

    let on_all = {
        let (dispatch, view, selected) = (state.dispatcher(), view.clone(), state.selected.clone());
        Callback::from(move |_: MouseEvent| {
            let mut next = (*selected).clone();
            next.extend(view.iter().map(|s| s.id.clone()));
            // Nothing was added, so everything shown was selected already.
            if next.len() == selected.len() {
                next.clear();
            }
            dispatch.dispatch(Action::Select(next));
        })
    };
    let clear = {
        let dispatch = state.dispatcher();
        move |_: MouseEvent| dispatch.dispatch(Action::Select(HashSet::new()))
    };
    let bulk = |action: Bulk| {
        let dispatch = state.dispatcher();
        let (busy, notice, open) = (busy.setter(), notice.setter(), open.setter());
        let (reload, selected) = (reload.clone(), state.selected.clone());
        move |_: MouseEvent| {
            let (busy, notice, open) = (busy.clone(), notice.clone(), open.clone());
            let reload = reload.clone();
            let selected = selected.clone();
            let dispatch = dispatch.clone();
            let ids: Vec<String> = selected.iter().cloned().collect();
            busy.set(true);
            notice.set(None);
            spawn_local(async move {
                let errors = match action {
                    Bulk::Enable(enabled) => {
                        let mut errors = Vec::new();
                        for ids in ids.chunks(BATCH) {
                            let body = json!({"ids": ids, "patch": {"enabled": enabled}});
                            match api::request("PATCH", "/subscriptions/batch", Some(body)).await {
                                Ok(data) if data["updated"] == ids.len() => {}
                                Ok(_) => {
                                    errors.push("Nicht alle Änderungen wurden bestätigt.".into())
                                }
                                Err(message) => errors.push(message),
                            }
                        }
                        errors
                    }
                    Bulk::Sync => each(ids, "POST", "/sync").await,
                    Bulk::Delete => each(ids, "DELETE", "").await,
                };
                notice.set(errors.first().map(|first| match errors.len() {
                    1 => first.clone(),
                    n => format!("{} Anfragen fehlgeschlagen: {first}", number(n)),
                }));
                if let Bulk::Delete = action {
                    open.set(Open::None);
                }
                busy.set(false);
                // Only change confirmed rows. Reconcile partial failures and other operations.
                if let Bulk::Enable(enabled) = action
                    && errors.is_empty()
                {
                    dispatch.dispatch(Action::Enabled(selected, enabled));
                } else {
                    reload.emit(());
                }
            });
        }
    };
    let save = |selected: Option<Rc<HashSet<String>>>| {
        let (notice, subs) = (notice.setter(), state.subs.clone());
        move |_: MouseEvent| {
            let (notice, subs, selected) = (notice.clone(), subs.clone(), selected.clone());
            notice.set(None);
            spawn_local(async move {
                let day = now_iso()[..10].to_owned();
                let result = match selected {
                    Some(ids) => download(
                        &export(&subs, &ids),
                        &format!("ytmdl-subscriptions-selected-{day}.json"),
                    ),
                    None => api::get("/subscriptions/export").await.and_then(|data| {
                        download(&data, &format!("ytmdl-subscriptions-{day}.json"))
                    }),
                };
                notice.set(result.err());
            });
        }
    };
    let show = |what: Open| {
        let open = open.setter();
        move |_: MouseEvent| open.set(what.clone())
    };
    let close = {
        let open = open.setter();
        Callback::from(move |()| open.set(Open::None))
    };
    let set = |change: fn(&mut Query, String)| {
        let query = query.clone();
        Callback::from(move |value: String| {
            let mut next = (*query).clone();
            change(&mut next, value);
            query.set(next);
        })
    };
    let reset = {
        let query = query.clone();
        move |_: MouseEvent| {
            query.set(Query {
                sort: query.sort.clone(),
                ..Default::default()
            })
        }
    };
    let oninput = set(|q, v| q.search = v).reform(|e: InputEvent| {
        e.target_unchecked_into::<web_sys::HtmlInputElement>()
            .value()
    });

    let total = state.subs.len();
    let running = use_memo(state.subs.clone(), |subs| {
        subs.iter().filter(|s| s.enabled).count()
    });
    let modes = [
        ("all", "Alle", total),
        ("enabled", "Aktiv", *running),
        ("disabled", "Pausiert", total - *running),
    ];
    let filtered = query.status != "all"
        || query.auto != "all"
        || query.provider != "all"
        || query.sort != "name_asc";
    let count = state.selected.len();
    let ready = state.phase == Phase::Ready;
    let import = || html! { <button type="button" class="sub-btn" onclick={show(Open::Import)}>{icon(UPLOAD)}{"Importieren"}</button> };
    let content = match &state.phase {
        Phase::Loading => html! {
            <div role="status" aria-busy="true"><span class="sub-sr">{"Abonnements werden geladen"}</span>{ for (0..4).map(|_| html! { <div class="sub-skeleton" /> }) }</div>
        },
        Phase::Failed(message) => html! {
            <div class="sub-empty" role="alert">
                <strong>{"Abonnements konnten nicht geladen werden"}</strong><p class="sub-muted">{message}</p>
                <button type="button" class="sub-btn" onclick={reload.reform(|_| ())}>{icon(REFRESH)}{"Erneut versuchen"}</button>
            </div>
        },
        Phase::Ready if total == 0 => empty(
            BELL,
            "Noch keine Abonnements",
            if admin {
                "Öffne einen Künstler über die Suche und abonniere ihn, um seine Diskografie im Blick zu behalten."
            } else {
                "Abonnements legt ein Administrator an. Über die Suche findest du Künstler und ihre Diskografie."
            },
            html! { <>if admin { {import()} }<a class="sub-btn main" href="/discover">{"Künstler entdecken"}</a></> },
        ),
        Phase::Ready => html! { <>
            <div class="sub-modes" role="group" aria-label="Abos nach Zustand">
                {for modes.into_iter().map(|(value,label,number)| html! {
                    <button type="button" data-mode={value} aria-pressed={(query.enabled == value).to_string()}
                        onclick={set(|q,v| q.enabled=v).reform(move |_| value.to_owned())}>
                        {label}<span>{number}</span>
                    </button>
                })}
            </div>
            <div class={classes!("sub-filters", (*expanded).then_some("expanded"))}>
                <div class="sub-search">
                    {icon(SEARCH)}
                    <input class="sub-input" aria-label="Künstler suchen" placeholder="Künstler suchen..." value={query.search.clone()} {oninput} />
                    if !query.search.is_empty() {
                        <button type="button" aria-label="Suche leeren" onclick={set(|q, _| q.search.clear()).reform(|_| String::new())}>{icon(CLOSE)}</button>
                    }
                </div>
                <button type="button" class="sub-btn sub-options" aria-expanded={expanded.to_string()}
                    onclick={{let expanded = expanded.clone(); move |_| expanded.set(!*expanded)}}>
                    {icon(SETTINGS)}{if filtered {"Filter aktiv"} else {"Filter & Details"}}
                </button>
                <Select label="Nach Status filtern" value={query.status.clone()} onchange={set(|q, v| q.status = v)}
                    options={options(&[("all", "Status: Alle"), ("success", "Status: Erfolgreich"), ("partial", "Status: Teilweise"), ("failed", "Status: Fehlgeschlagen"), ("pending", "Status: Noch nicht geprüft")])} />
                <Select label="Nach automatischen Downloads filtern" value={query.auto.clone()} onchange={set(|q, v| q.auto = v)}
                    options={options(&[("all", "Automatische Downloads: Alle"), ("on", "Automatische Downloads: Aktiviert"), ("off", "Automatische Downloads: Deaktiviert")])} />
                if providers.len() > 1 {
                    <Select label="Nach Provider filtern" value={query.provider.clone()} onchange={set(|q, v| q.provider = v)}
                        options={options(&[("all", "Provider: Alle")]).into_iter().chain(providers.iter().map(|p| (p.clone().into(), format!("Provider: {p}").into()))).collect::<Options>()} />
                }
                <Select label="Sortierung" value={query.sort.clone()} onchange={set(|q, v| q.sort = v)}
                    options={options(&[("name_asc", "Name (A–Z)"), ("name_desc", "Name (Z–A)"), ("last_sync_desc", "Zuletzt geprüft (Neueste)"), ("last_sync_asc", "Zuletzt geprüft (Älteste)"), ("next_sync_asc", "Nächste Prüfung"), ("created_desc", "Erstellt (Neueste)"), ("status", "Status")])} />
            </div>
            if admin && count > 0 {
                <div class="sub-toolbar" role="toolbar" aria-label="Aktionen für die Auswahl">
                    <strong>{format!("{count} von {} Abonnements ausgewählt", view.len())}</strong>
                    <button type="button" class="sub-btn small ghost" onclick={clear}>{"Auswahl aufheben"}</button>
                    <span class="sub-space" />
                    <button type="button" class="sub-btn small" disabled={*busy} onclick={bulk(Bulk::Enable(true))}>{"Aktivieren"}</button>
                    <button type="button" class="sub-btn small" disabled={*busy} onclick={bulk(Bulk::Enable(false))}>{"Pausieren"}</button>
                    <button type="button" class="sub-btn small" disabled={*busy} onclick={bulk(Bulk::Sync)}>{icon(REFRESH)}{"Jetzt prüfen"}</button>
                    <button type="button" class="sub-btn small" disabled={*busy} onclick={save(Some(state.selected.clone()))}>{icon(DOWNLOAD)}{"Exportieren"}</button>
                    <button type="button" class="sub-btn small bad" disabled={*busy} onclick={show(Open::Delete)}>{icon(TRASH)}{"Löschen"}</button>
                </div>
            }
            if view.is_empty() {
                {empty(SEARCH, "Keine passenden Abonnements",
                    "Keine Abonnements für die aktuellen Filterkriterien gefunden. Ändere die Suche oder setze die Filter zurück.",
                    html! { <button type="button" class="sub-btn" onclick={reset}>{"Filter zurücksetzen"}</button> })}
            } else {
                <Table subs={(*view).clone()} selected={state.selected.clone()} failures={state.failures.clone()} manage={admin} on={on.clone()} {on_all} />
            }
        </> },
    };
    let dialog = match &*open {
        Open::Ai => {
            html! { <ai::AiDialog subs={state.subs.clone()} on_close={close} on_subscribed={reload} /> }
        }
        Open::Import => html! { <import::ImportDialog on_close={close} on_success={reload} /> },
        Open::Settings(sub) => {
            let save = {
                let sub = sub.clone();
                on.reform(move |update| (sub.clone(), Op::Update(update)))
            };
            html! { <settings::SettingsDialog sub={sub.clone()} on_save={save} on_close={close} /> }
        }
        Open::Delete => html! {
            <Dialog title="Abonnements entfernen" on_close={close.clone()}
                text={format!("Möchtest du wirklich {count} ausgewählte Abonnements entfernen? Bereits heruntergeladene Titel verbleiben in der Bibliothek.")}
                footer={html! { <>
                    <button type="button" class="sub-btn" disabled={*busy} onclick={close.reform(|_| ())}>{"Abbrechen"}</button>
                    <button type="button" class="sub-btn bad" disabled={*busy || count == 0} onclick={bulk(Bulk::Delete)}>
                        {if *busy { "Wird gelöscht...".into() } else { format!("{count} Abonnements löschen") }}
                    </button>
                </> }} />
        },
        Open::None => Html::default(),
    };
    html! {
        <div class={classes!("page", "subs", (*expanded).then_some("detailed"))}>
            <header class="sub-head">
                <div>
                    <h1>{"Abonnements"}</h1>
                    <p class="sub-muted">
                        {if ready { format!("{} in deiner Sammlung", artists(total)) } else { "Künstler, die auf neue Veröffentlichungen geprüft werden.".into() }}
                        if !admin { {" Abonnements verwaltet ein Administrator."} }
                    </p>
                </div>
                if ready && total > 0 {
                    <button type="button" class="sub-btn sub-tools-toggle" aria-expanded={actions.to_string()} aria-controls="sub-tools"
                        onclick={{let actions=actions.clone(); move |_| actions.set(!*actions)}}>{"Aktionen"}</button>
                    <div id="sub-tools" class={classes!("sub-actions", (*actions).then_some("open"))}>
                        if admin {
                            <button type="button" class="sub-btn" onclick={show(Open::Ai)}>{icon(SPARKLES)}{"Mit KI ergänzen"}</button>
                            {import()}
                        }
                        <button type="button" class="sub-btn" onclick={save(None)}>{icon(DOWNLOAD)}{"Exportieren"}</button>
                        <a class="sub-btn main" href="/discover">{icon(PLUS)}{"Künstler entdecken"}</a>
                    </div>
                }
            </header>
            {alert(&notice)}
            {content}
            {dialog}
        </div>
    }
}
