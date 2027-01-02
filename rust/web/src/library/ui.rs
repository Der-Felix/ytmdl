//! Building blocks shared by the library pages.
use super::util::*;
use crate::api;
use serde_json::{Value, json};
use std::{cell::Cell, collections::HashSet, future::Future, rc::Rc};
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::spawn_local;
use web_sys::{Element, HtmlElement};
use yew::prelude::*;

pub fn win() -> web_sys::Window {
    web_sys::window().expect("browser window")
}
pub fn click(f: impl Fn() + 'static) -> Callback<MouseEvent> {
    Callback::from(move |_| f())
}
pub fn input_value(e: &impl AsRef<web_sys::Event>) -> String {
    let target = e.as_ref().target();
    let Some(target) = target else {
        return String::new();
    };
    match target.dyn_into::<web_sys::HtmlInputElement>() {
        Ok(input) => input.value(),
        Err(other) => other
            .dyn_into::<web_sys::HtmlSelectElement>()
            .map(|x| x.value())
            .unwrap_or_default(),
    }
}
pub fn checked(e: &Event) -> bool {
    e.target_dyn_into::<web_sys::HtmlInputElement>()
        .is_some_and(|x| x.checked())
}
pub fn target(e: &Event) -> Option<Element> {
    e.target()?.dyn_into().ok()
}

pub fn icon(name: &str) -> Html {
    let d = match name {
        "play" => "M7 4V20L20 12Z",
        "pause" => "M8 5V19M16 5V19",
        "heart" => "M12 21 4 13C-2 6 6 0 12 7 18 0 26 6 20 13Z",
        "more" => "M5 12H5.01M12 12H12.01M19 12H19.01",
        "x" => "M6 6 18 18M18 6 6 18",
        "back" => "M19 12H5M11 6 5 12 11 18",
        "down" => "M6 9 12 15 18 9",
        "sort" => "M8 4V20M4 8 8 4 12 8M16 20V4M12 16 16 20 20 16",
        "asc" => "M12 20V5M6 11 12 5 18 11",
        "desc" => "M12 4V19M6 13 12 19 18 13",
        "search" => "M17 10A7 7 0 1 1 3 10 7 7 0 1 1 17 10M15 15 21 21",
        "shuffle" => {
            "M3 6H7L17 18H21M18 15 21 18 18 21M3 18H7L10 14.5M14 9.5 17 6H21M18 3 21 6 18 9"
        }
        "queue" => "M3 6H21M3 12H13M3 18H13M18 12V20M14 16H22",
        "next" => "M3 6H21M3 12H21M3 18H12M17 15V21L22 18Z",
        "radio" => {
            "M5 5C1 9 1 15 5 19M19 5C23 9 23 15 19 19M8.5 8.5C6.5 10.5 6.5 13.5 8.5 15.5M15.5 8.5C17.5 10.5 17.5 13.5 15.5 15.5M12 12H12.01"
        }
        "list" => "M3 5H21M3 11H13M3 17H10M17 11V20L22 15Z",
        "user" => "M16 7A4 4 0 1 1 8 7 4 4 0 1 1 16 7M4 21C4 11 20 11 20 21",
        "disc" => "M21 12A9 9 0 1 1 3 12 9 9 0 1 1 21 12M14 12A2 2 0 1 1 10 12 2 2 0 1 1 14 12",
        "info" => "M21 12A9 9 0 1 1 3 12 9 9 0 1 1 21 12M12 11V16M12 8H12.01",
        "undo" => "M4 4V10H10M4 10C8 3 20 4 20 13 20 20 11 22 7 18",
        "check" => "M4 12 10 18 20 6",
        "filter" => "M3 7H9M13 7H21M3 17H14M18 17H21M9 4V10M15 14V20",
        _ => "",
    };
    let fill = if matches!(name, "play" | "heart-on") {
        "currentColor"
    } else {
        "none"
    };
    html! {<svg class="lib-icon" viewBox="0 0 24 24" {fill} stroke="currentColor" stroke-width={if name == "more" {"3.5"} else {"2"}} stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path {d}/></svg>}
}

/* -------------------------------------------------------------- context */

#[derive(Clone, PartialEq)]
pub struct MenuRequest {
    pub track: Item,
    pub x: f64,
    pub y: f64,
    pub details: Callback<Item>,
}

/// What every library page can use: rights, favourites and the page's single
/// menu, playlist dialog and message, so rows stay plain elements.
#[derive(Clone, PartialEq)]
pub struct Ctx {
    pub admin: bool,
    pub user: AttrValue,
    pub favorites: Rc<HashSet<String>>,
    pub favorite: Callback<String>,
    pub menu: Callback<MenuRequest>,
    pub playlist: Callback<Vec<Item>>,
    /// (failed, text)
    pub toast: Callback<(bool, String)>,
    /// What plays; renewed with every "player-change".
    pub player: Rc<Value>,
}

#[hook]
pub fn use_ctx() -> Ctx {
    use_context::<Ctx>().expect("library context")
}

impl Ctx {
    pub fn is_current(&self, track: &Value) -> bool {
        !s(track, "id").is_empty() && s(&self.player, "track_id") == s(track, "id")
    }
    pub fn is_playing(&self, track: &Value) -> bool {
        self.is_current(track) && b(&self.player, "playing")
    }
}

/* -------------------------------------------------------------- loading */

#[derive(Clone, PartialEq)]
pub enum Load {
    Loading,
    Failed(String),
    Ready(Rc<Value>),
}

#[derive(Clone, PartialEq)]
pub struct Fetched {
    pub state: UseStateHandle<Load>,
    pub reload: Callback<()>,
}

impl Fetched {
    /// The whole answer: {data, meta}.
    pub fn answer(&self) -> Option<Rc<Value>> {
        if let Load::Ready(v) = &*self.state {
            Some(v.clone())
        } else {
            None
        }
    }
    pub fn set(&self, data: Value) {
        self.state
            .set(Load::Ready(Rc::new(json!({ "data": data }))));
    }
    /// Placeholder while loading, or the failure with a retry.
    pub fn status(&self) -> Html {
        match &*self.state {
            Load::Loading => skeleton(3),
            Load::Failed(e) => failure(e, self.reload.reform(|_| ())),
            Load::Ready(_) => Html::default(),
        }
    }
}

/// GET `path`; a reload keeps what is shown, another path starts anew.
#[hook]
pub fn use_get(path: String) -> Fetched {
    let state = use_state_eq(|| Load::Loading);
    let tick = use_state(|| 0u32);
    let shown = use_mut_ref(String::new);
    {
        let state = state.clone();
        use_effect_with((path, *tick), move |(path, _)| {
            if *shown.borrow() != *path {
                *shown.borrow_mut() = path.clone();
                state.set(Load::Loading);
            }
            let alive = Rc::new(Cell::new(true));
            let (still, path) = (alive.clone(), path.clone());
            spawn_local(async move {
                let result = api::envelope(&path).await;
                if still.get() {
                    state.set(result.map_or_else(Load::Failed, |v| Load::Ready(Rc::new(v))));
                }
            });
            move || alive.set(false)
        });
    }
    // The tick is read when it is used, so that two reloads in a row both count.
    let next = use_mut_ref(|| 0u32);
    let reload = use_callback((), move |_: (), ()| {
        *next.borrow_mut() += 1;
        tick.set(*next.borrow());
    });
    Fetched { state, reload }
}

/// One action at a time, with its failure.
#[derive(Clone, PartialEq)]
pub struct Task {
    pub busy: UseStateHandle<bool>,
    pub error: UseStateHandle<String>,
    lock: Rc<std::cell::RefCell<bool>>,
}

#[hook]
pub fn use_task() -> Task {
    Task {
        busy: use_state_eq(|| false),
        error: use_state_eq(String::new),
        lock: use_mut_ref(|| false),
    }
}

impl Task {
    pub fn run(
        &self,
        work: impl Future<Output = Result<Value, String>> + 'static,
        done: impl FnOnce(Value) + 'static,
    ) {
        if self.lock.replace(true) {
            return;
        }
        self.busy.set(true);
        self.error.set(String::new());
        let task = self.clone();
        spawn_local(async move {
            let result = work.await;
            task.lock.replace(false);
            task.busy.set(false);
            match result {
                Ok(v) => done(v),
                Err(e) => task.error.set(e),
            }
        });
    }
    pub fn send(
        &self,
        method: &'static str,
        path: String,
        body: Option<Value>,
        done: impl FnOnce(Value) + 'static,
    ) {
        self.run(async move { api::request(method, &path, body).await }, done);
    }
    pub fn alert(&self) -> Html {
        alert(&self.error)
    }
}

pub fn alert(text: &str) -> Html {
    if text.is_empty() {
        Html::default()
    } else {
        html! {<p class="error" role="alert">{text}</p>}
    }
}
pub fn note(text: &str) -> Html {
    if text.is_empty() {
        Html::default()
    } else {
        html! {<p class="lib-note" role="status">{text}</p>}
    }
}
pub fn skeleton(rows: usize) -> Html {
    html! {<div class="lib-stack" role="status" aria-label="Wird geladen">{for (0..rows).map(|_| html!{<div class="lib-skeleton"/>})}</div>}
}
pub fn failure(text: &str, retry: Callback<MouseEvent>) -> Html {
    html! {<div class="card lib-empty" role="alert">
        <h3>{"Das hat nicht geklappt"}</h3><p class="muted">{text}</p>
        <button type="button" class="lib-b" onclick={retry}>{"Erneut versuchen"}</button>
    </div>}
}
pub fn empty(symbol: &str, title: &str, text: &str, action: Html) -> Html {
    html! {<div class="card lib-empty">{icon(symbol)}<h3>{title}</h3><p class="muted">{text}</p>{action}</div>}
}
pub fn badge(tone: &'static str, text: impl ToString) -> Html {
    html! {<span class={classes!("lib-badge", tone)}>{text.to_string()}</span>}
}
/// A button whose pressed state is part of a choice.
pub fn choice(label: &str, on: bool, pick: Callback<MouseEvent>) -> Html {
    html! {<button type="button" class={classes!("lib-b", "small", on.then_some("on"))} aria-pressed={on.to_string()} onclick={pick}>{label}</button>}
}
pub fn figures(values: &[(&str, String)]) -> Html {
    html! {<dl class="lib-figures">{for values.iter().map(|(label,value)| html!{<div><dt>{*label}</dt><dd>{value}</dd></div>})}</dl>}
}

/// Sets single style properties: the server's CSP forbids style attributes.
pub fn set_styles(el: &Element, styles: &[(&str, String)]) {
    if let Some(el) = el.dyn_ref::<HtmlElement>() {
        for (name, value) in styles {
            let _ = el.style().set_property(name, value);
        }
    }
}
/// The same for one element, before effects that follow in the component.
#[hook]
pub fn use_styles(node: &NodeRef, styles: Vec<(&'static str, String)>) {
    let node = node.clone();
    // Every time: the element may be a new one.
    use_effect(move || {
        if let Some(el) = node.cast::<Element>() {
            set_styles(&el, &styles);
        }
    });
}

/* --------------------------------------------------------------- pieces */

#[derive(Properties, PartialEq)]
pub struct CoverProps {
    pub src: String,
    #[prop_or_default]
    pub fallback: String,
    #[prop_or_default]
    pub alt: String,
    #[prop_or_default]
    pub round: bool,
    #[prop_or_default]
    pub class: Classes,
}

/// Artwork with a fallback: a missing image is a normal case.
#[component(Cover)]
pub fn cover_image(p: &CoverProps) -> Html {
    let key = (p.src.clone(), p.fallback.clone());
    let failed = use_state_eq(|| (key.clone(), 0));
    let attempt = if failed.0 == key { failed.1 } else { 0 };
    let src = [&p.src, &p.fallback]
        .into_iter()
        .filter(|x| !x.is_empty())
        .nth(attempt)
        .cloned();
    let class = classes!("lib-cover", p.round.then_some("round"), p.class.clone());
    html! {<div {class}>
        if let Some(src) = src {
            <img {src} alt={p.alt.clone()} loading="lazy" decoding="async" draggable="false"
                onerror={let failed=failed.clone(); move |_| failed.set((key.clone(), attempt + 1))}/>
        } else {
            <span aria-hidden="true">{icon(if p.round {"user"} else {"disc"})}</span>
        }
    </div>}
}

#[derive(Properties, PartialEq)]
pub struct DialogProps {
    pub title: String,
    #[prop_or_default]
    pub text: String,
    pub close: Callback<()>,
    /// While something runs the dialog stays.
    #[prop_or_default]
    pub busy: bool,
    #[prop_or_default]
    pub wide: bool,
    #[prop_or_default]
    pub children: Html,
    /// The buttons at the bottom.
    #[prop_or_default]
    pub actions: Html,
}

/// The browser's modal dialog: it keeps the focus inside and gives it back.
#[component(Dialog)]
pub fn dialog(p: &DialogProps) -> Html {
    let node = use_node_ref();
    {
        let node = node.clone();
        use_effect_with((), move |_| {
            // web-sys has HtmlDialogElement behind a feature this crate does not enable.
            let call = |el: &Element, name: &str| {
                if let Ok(f) = js_sys::Reflect::get(el, &name.into())
                    && let Ok(f) = f.dyn_into::<js_sys::Function>()
                {
                    let _ = f.call0(el);
                }
            };
            let el = node.cast::<Element>();
            let before = win().document().and_then(|d| d.active_element());
            if let Some(el) = &el {
                call(el, "showModal");
            }
            move || {
                if let Some(el) = &el {
                    call(el, "close");
                }
                if let Some(before) = before.and_then(|x| x.dyn_into::<HtmlElement>().ok()) {
                    let _ = before.focus();
                }
            }
        });
    }
    let (close, busy) = (p.close.clone(), p.busy);
    let leave = Callback::from(move |()| {
        if !busy {
            close.emit(());
        }
    });
    let cancel = {
        let leave = leave.clone();
        move |e: Event| {
            e.prevent_default();
            leave.emit(());
        }
    };
    let backdrop = {
        let (leave, node) = (leave.clone(), node.clone());
        move |e: MouseEvent| {
            if target(&e) == node.cast::<Element>() {
                leave.emit(());
            }
        }
    };
    html! {<dialog ref={node} class={classes!("lib-dialog", p.wide.then_some("wide"))} aria-label={p.title.clone()} oncancel={cancel} onmousedown={backdrop}>
        <div class="lib-dialog-body">
            <header><h2>{&p.title}</h2>
                <button type="button" class="lib-b icon quiet" aria-label="Dialog schließen" disabled={p.busy} onclick={leave.reform(|_| ())}>{icon("x")}</button></header>
            if !p.text.is_empty() {<p class="muted">{&p.text}</p>}
            <div class="lib-dialog-content">{p.children.clone()}</div>
            <footer>{p.actions.clone()}</footer>
        </div>
    </dialog>}
}

/// Opens the question below without the error of an earlier action.
pub fn ask_delete(asking: &UseStateHandle<bool>, task: &Task) -> Callback<MouseEvent> {
    let (asking, task) = (asking.clone(), task.clone());
    click(move || {
        task.error.set(String::new());
        asking.set(true);
    })
}
/// Asks before something is deleted. The question stays until the server has answered.
pub fn confirm_delete(
    asking: &UseStateHandle<bool>,
    task: &Task,
    title: &str,
    text: String,
    delete: Callback<MouseEvent>,
) -> Html {
    if !**asking {
        return Html::default();
    }
    let close = {
        let asking = asking.clone();
        Callback::from(move |()| asking.set(false))
    };
    let busy = *task.busy;
    html! {<Dialog title={title.to_owned()} {text} close={close.clone()} {busy} actions={html!{<>
    <button type="button" class="lib-b" disabled={busy} onclick={close.reform(|_| ())}>{"Abbrechen"}</button>
    <button type="button" class="lib-b danger" disabled={busy} onclick={delete}>{if busy {"Wird gelöscht …"} else {"Endgültig löschen"}}</button></>}}>{task.alert()}</Dialog>}
}

pub fn track_href(id: &str) -> String {
    format!("/library?view=tracks&track={}", api::encode(id))
}
pub fn artist_link(track: &Value) -> Html {
    let (id, text) = (s(track, "artist_id"), artists(track));
    if id.is_empty() || text.is_empty() {
        return html! {<span>{text}</span>};
    }
    html! {<a href={artist_href(id)}>{text}</a>}
}
pub fn album_link(track: &Value) -> Html {
    let (id, text) = (s(track, "release_id"), s(track, "album"));
    if text.is_empty() {
        return html! {"–"};
    }
    if id.is_empty() {
        return html! {<span>{text}</span>};
    }
    html! {<a href={release_href(id)}>{text}</a>}
}
pub fn lyrics_badge(state: &str) -> Html {
    match state {
        "available_synced" => badge("good", "Synchron"),
        "available_plain" => badge("accent", "Text"),
        "instrumental" => badge("", "Instrumental"),
        _ => Html::default(),
    }
}

/// Plays the list from `index`, or pauses it when that title is playing.
pub fn toggle(ctx: &Ctx, tracks: &[Item], index: usize) {
    if tracks.get(index).is_some_and(|t| ctx.is_playing(t)) {
        crate::player::pause()
    } else {
        start(tracks, index)
    }
}

/// The button that opens the page's track menu under itself.
pub fn menu_button(ctx: &Ctx, track: &Item, details: &Callback<Item>) -> Html {
    let (menu, track, details) = (ctx.menu.clone(), track.clone(), details.clone());
    let label = format!("Weitere Aktionen für {}", s(&track, "title"));
    let open = move |e: MouseEvent| {
        if let Some(rect) = e
            .target_dyn_into::<Element>()
            .and_then(|x| x.closest("button").ok().flatten())
        {
            let rect = rect.get_bounding_client_rect();
            menu.emit(MenuRequest {
                track: track.clone(),
                x: rect.right() - 288.0,
                y: rect.bottom() + 6.0,
                details: details.clone(),
            });
        }
    };
    html! {<button type="button" class="lib-b icon quiet" aria-haspopup="menu" aria-label={label} title="Weitere Aktionen" onclick={open}>{icon("more")}</button>}
}
/// Opens the same menu at the pointer; links and fields keep the browser's own.
pub fn context_menu(ctx: &Ctx, track: &Item, details: &Callback<Item>) -> Callback<MouseEvent> {
    let (menu, track, details) = (ctx.menu.clone(), track.clone(), details.clone());
    Callback::from(move |e: MouseEvent| {
        let Some(at) = target(&e) else { return };
        if at
            .closest("a[href],input,textarea,select")
            .ok()
            .flatten()
            .is_some()
        {
            return;
        }
        e.prevent_default();
        let (mut x, mut y) = (f64::from(e.client_x()), f64::from(e.client_y()));
        if e.button() != 2 || (x == 0.0 && y == 0.0) {
            let rect = at.get_bounding_client_rect();
            (x, y) = (rect.left(), rect.bottom());
        }
        menu.emit(MenuRequest {
            track: track.clone(),
            x,
            y,
            details: details.clone(),
        });
    })
}
/// True on a row itself, not on a control in it.
pub fn is_row_gesture(e: &MouseEvent) -> bool {
    target(e).is_some_and(|x| {
        x.closest("button,a,input,label,select,textarea")
            .ok()
            .flatten()
            .is_none()
    })
}

/* -------------------------------------------------- history and storage */

fn history_state() -> js_sys::Object {
    win()
        .history()
        .and_then(|h| h.state())
        .ok()
        .and_then(|x| x.dyn_into::<js_sys::Object>().ok())
        .unwrap_or_default()
}
/// Names this entry of the browser's history, so Back finds its list again.
fn entry_id() -> String {
    let state = history_state();
    let key = JsValue::from_str("libraryEntry");
    if let Some(id) = js_sys::Reflect::get(&state, &key)
        .ok()
        .and_then(|x| x.as_string())
    {
        return id;
    }
    let id = nonce();
    let _ = js_sys::Reflect::set(&state, &key, &JsValue::from_str(&id));
    if let Ok(history) = win().history() {
        let _ = history.replace_state_with_url(&state, "", None);
    }
    id
}
/// Changes the address without a new entry and without telling the router,
/// which would scroll the page to its top.
pub fn replace_address(to: &str) {
    if let Ok(history) = win().history() {
        let _ = history.replace_state_with_url(&history_state(), "", Some(to));
    }
}
pub fn location() -> (String, Params) {
    let l = win().location();
    (
        l.pathname().unwrap_or_default(),
        Params::of(&l.search().unwrap_or_default()),
    )
}

const POSITIONS: &str = "ytmdl:library-positions";
fn positions() -> Vec<Value> {
    win()
        .session_storage()
        .ok()
        .flatten()
        .and_then(|x| x.get_item(POSITIONS).ok().flatten())
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default()
}
/// The first visible entry of a list and the pixels of its row above the view.
pub fn read_position(key: &str) -> Option<(usize, f64)> {
    let name = format!("{} {key}", entry_id());
    let all = positions();
    let found = all.iter().find(|x| s(x, "key") == name)?;
    Some((
        n(found, "item").max(0.0) as usize,
        n(found, "offset").max(0.0),
    ))
}
pub fn save_position(key: &str, position: Option<(usize, f64)>) {
    let name = format!("{} {key}", entry_id());
    let mut all = positions();
    all.retain(|x| s(x, "key") != name);
    if let Some((item, offset)) = position {
        all.push(json!({"key": name, "item": item, "offset": offset}));
    }
    let extra = all.len().saturating_sub(20);
    all.drain(..extra);
    if let Some(store) = win().session_storage().ok().flatten() {
        let _ = store.set_item(POSITIONS, &Value::Array(all).to_string());
    }
}
