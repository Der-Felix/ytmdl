//! The small pieces every page of the download area is built from.

use gloo_events::EventListener;
use gloo_timers::callback::Timeout;
use serde_json::Value;
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::spawn_local;
use web_sys::{HtmlElement, HtmlInputElement, HtmlSelectElement};
use yew::prelude::*;

use super::{icons::icon, live::use_alive, problems::explain};
use crate::api;

/// Reports a failed action that has no place of its own: (title, message).
#[derive(Clone, PartialEq)]
pub struct Toast(pub Callback<(String, String)>);

/// The icon of a button, or a spinner while its request runs.
pub fn busy_icon(busy: bool, name: &str) -> Html {
    icon(if busy { "loader-circle" } else { name })
}

pub fn badge(tone: &'static str, text: impl Into<AttrValue>) -> Html {
    html! { <span class={classes!("dl-badge", tone)}>{text.into()}</span> }
}

pub fn empty(name: &str, title: &str, text: &str, action: Html) -> Html {
    html! {
        <div class="dl-empty">
            <span class="dl-tile">{icon(name)}</span>
            <strong>{title.to_owned()}</strong>
            <p class="muted">{text.to_owned()}</p>
            {action}
        </div>
    }
}

pub fn failure(message: &str, retry: Callback<()>) -> Html {
    html! {
        <div class="dl-notice bad" role="alert">
            {icon("circle-alert")}
            <div>
                <strong>{"Das hat nicht geklappt"}</strong>
                <p>{message.to_owned()}</p>
                <button type="button" class="dl-btn small" onclick={retry.reform(|_| ())}>
                    {icon("rotate-ccw")}{"Erneut versuchen"}
                </button>
            </div>
        </div>
    }
}

/// A stored job error by its code. Raw provider output is never shown.
pub fn problem(code: &str, waiting: bool, compact: bool, next: Option<String>) -> Html {
    let [title, text, step] = explain(code);
    let safe = !code.is_empty()
        && code.len() <= 64
        && code
            .bytes()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == b'_');
    html! {
        <div class={classes!("dl-notice", if waiting { "warn" } else { "bad" }, compact.then_some("compact"))}>
            {icon("circle-alert")}
            <div>
                <strong>{title}</strong>
                if !compact { <p class="muted">{text}</p> }
                <p>{step}</p>
                if let Some(next) = next { <p class="dl-warn">{next}</p> }
                if safe {
                    <details>
                        <summary>{"Technische Details"}</summary>
                        <code>{"Fehlercode: "}{code.to_owned()}</code>
                    </details>
                }
            </div>
        </div>
    }
}

pub fn rows(label: &'static str, count: usize) -> Html {
    html! {
        <div role="status" aria-busy="true" class="dl-stack">
            <span class="dl-sr">{label}</span>
            {for (0..count).map(|_| html! { <div class="dl-skeleton" aria-hidden="true" /> })}
        </div>
    }
}

pub fn tiles(label: &'static str, count: usize) -> Html {
    html! {
        <div role="status" aria-busy="true" class="dl-tiles">
            <span class="dl-sr">{label}</span>
            {for (0..count).map(|_| html! { <div class="dl-skeleton square" aria-hidden="true" /> })}
        </div>
    }
}

/// A progress bar; without a value the total is not known yet. Native, because
/// the page's policy blocks inline styles and with them a width in percent.
pub fn progress(value: Option<i64>, label: &'static str) -> Html {
    html! {
        <progress class="dl-progress" max="100" value={value.map(|v| v.to_string())} aria-label={label} />
    }
}

#[derive(Properties, PartialEq)]
pub struct CoverProps {
    pub src: String,
    #[prop_or_default]
    pub round: bool,
    #[prop_or_default]
    pub class: Classes,
}

/// Artwork. Provider addresses go stale, so a missing image is a normal case.
#[component(Cover)]
pub fn cover(props: &CoverProps) -> Html {
    let broken = use_state(String::new);
    let show = !props.src.is_empty() && *broken != props.src;
    let onerror = {
        let (broken, src) = (broken.clone(), props.src.clone());
        Callback::from(move |_: Event| broken.set(src.clone()))
    };
    html! {
        <div class={classes!("dl-cover", props.round.then_some("round"), props.class.clone())}>
            if show {
                <img src={props.src.clone()} alt="" loading="lazy" decoding="async" {onerror} />
            } else {
                {icon(if props.round { "user" } else { "disc" })}
            }
        </div>
    }
}

#[derive(Properties, PartialEq)]
pub struct SelectProps {
    pub value: String,
    pub options: Vec<(String, String)>,
    pub onchange: Callback<String>,
    pub label: AttrValue,
    #[prop_or_default]
    pub disabled: bool,
}

#[component(Select)]
pub fn select(props: &SelectProps) -> Html {
    let node = use_node_ref();
    {
        // After every render, so a refused change falls back to the real value.
        let (node, value) = (node.clone(), props.value.clone());
        use_effect(move || {
            if let Some(select) = node.cast::<HtmlSelectElement>() {
                select.set_value(&value);
            }
        });
    }
    let onchange = props
        .onchange
        .reform(|e: Event| e.target_unchecked_into::<HtmlSelectElement>().value());
    html! {
        <label class="dl-select">
            <span>{props.label.clone()}</span>
            <select ref={node} {onchange} disabled={props.disabled}>
                <button type="button"><selectedcontent></selectedcontent></button>
                {for props.options.iter().map(|(value, label)| html! {
                    <option value={value.clone()}>{label.clone()}</option>
                })}
            </select>
        </label>
    }
}

pub fn checkbox(checked: bool, disabled: bool, onchange: Callback<bool>, body: Html) -> Html {
    let onchange =
        onchange.reform(|e: Event| e.target_unchecked_into::<HtmlInputElement>().checked());
    html! {
        <label class="dl-check">
            <input type="checkbox" {checked} {disabled} {onchange} />
            {body}
        </label>
    }
}

#[derive(Properties, PartialEq)]
pub struct ModalProps {
    pub title: String,
    pub text: String,
    pub on_close: Callback<()>,
    pub children: Children,
}

/// A native modal dialog: the browser keeps the focus inside, closes it on
/// Escape and returns the focus afterwards.
#[component(Modal)]
pub fn modal(props: &ModalProps) -> Html {
    let node = use_node_ref();
    {
        let (node, on_close) = (node.clone(), props.on_close.clone());
        use_effect_with((), move |()| {
            let dialog = node.cast::<HtmlElement>();
            // Called by name: web-sys' HtmlDialogElement is not among our features.
            let call = |dialog: &HtmlElement, name: &str| {
                if let Ok(method) = js_sys::Reflect::get(dialog, &JsValue::from_str(name))
                    && let Some(method) = method.dyn_ref::<js_sys::Function>()
                {
                    let _ = method.call0(dialog);
                }
            };
            let cancel = dialog.as_ref().map(|dialog| {
                call(dialog, "showModal");
                EventListener::new(dialog, "close", move |_| on_close.emit(()))
            });
            move || {
                drop(cancel);
                if let Some(dialog) = dialog {
                    call(&dialog, "close");
                }
            }
        });
    }
    let onclick = {
        let (node, on_close) = (node.clone(), props.on_close.clone());
        Callback::from(move |e: MouseEvent| {
            // Only the backdrop has the dialog itself as its target.
            if e.target().and_then(|t| t.dyn_into::<HtmlElement>().ok()) == node.cast() {
                on_close.emit(());
            }
        })
    };
    html! {
        <dialog ref={node} class="dl-dialog" aria-label={props.title.clone()} {onclick}>
            <div class="dl-stack">
                <header>
                    <h2>{props.title.clone()}</h2>
                    <p class="muted">{props.text.clone()}</p>
                </header>
                {props.children.clone()}
            </div>
        </dialog>
    }
}

#[derive(Clone, PartialEq)]
enum Start {
    Idle,
    Pending,
    Started,
    Failed(String),
}

#[derive(Properties, PartialEq)]
pub struct DownloadProps {
    /// "artist", "release" or "track".
    pub kind: &'static str,
    pub body: Value,
    pub label: String,
    /// Shows the icon only, with the label as the accessible name.
    #[prop_or_default]
    pub compact: bool,
    #[prop_or_default]
    pub on_started: Callback<()>,
}

/// Starts a job. The server answers once the job exists, not once the music
/// is there, so "gestartet" is the honest end state.
#[component(DownloadButton)]
pub fn download_button(props: &DownloadProps) -> Html {
    let state = use_state_eq(|| Start::Idle);
    let toast = use_context::<Toast>();
    let alive = use_alive();
    {
        let reset = state.setter();
        use_effect_with((*state).clone(), move |now| {
            let after = match now {
                Start::Started => 3000,
                Start::Failed(_) => 6000,
                _ => 0,
            };
            let timer = (after > 0).then(|| Timeout::new(after, move || reset.set(Start::Idle)));
            move || drop(timer)
        });
    }
    let onclick = {
        let (state, toast) = (state.setter(), toast);
        let (kind, body) = (props.kind, props.body.clone());
        let (compact, on_started) = (props.compact, props.on_started.clone());
        Callback::from(move |_: MouseEvent| {
            let (state, toast, body) = (state.clone(), toast.clone(), body.clone());
            let (on_started, alive) = (on_started.clone(), alive.clone());
            state.set(Start::Pending);
            spawn_local(async move {
                match api::request("POST", &format!("/downloads/{kind}"), Some(body)).await {
                    Ok(_) => {
                        state.set(Start::Started);
                        if alive.get() {
                            on_started.emit(());
                        }
                    }
                    Err(error) => {
                        // An icon has no room for the reason, such as the job limit.
                        if let (true, Some(toast)) = (compact, toast) {
                            toast
                                .0
                                .emit(("Auftrag nicht gestartet".into(), error.clone()));
                        }
                        state.set(Start::Failed(error));
                    }
                }
            });
        })
    };
    let (name, text, tone) = match &*state {
        Start::Idle => ("download", props.label.clone(), None),
        Start::Pending => ("loader-circle", "Startet …".into(), None),
        Start::Started => ("check", "Download gestartet".into(), Some("good")),
        Start::Failed(_) => ("circle-alert", "Fehlgeschlagen".into(), Some("danger")),
    };
    html! {
        <div class="dl-download">
            <button type="button" {onclick} disabled={*state == Start::Pending}
                class={classes!("dl-btn", if props.compact { "icon" } else { "primary" }, tone)}
                aria-label={props.compact.then(|| props.label.clone())}
                title={props.compact.then(|| props.label.clone())}>
                {icon(name)}
                if !props.compact { {text} }
            </button>
            if let (false, Start::Failed(error)) = (props.compact, &*state) {
                <p role="alert" class="error">{error.clone()}</p>
            }
        </div>
    }
}

#[derive(Properties, PartialEq)]
pub struct SearchProps {
    #[prop_or_default]
    pub query: String,
    #[prop_or_default]
    pub focus: bool,
}

/// A name or a link; /discover decides which of the two it is.
#[component(SearchField)]
pub fn search_field(props: &SearchProps) -> Html {
    let value = use_state_eq(|| props.query.clone());
    let node = use_node_ref();
    {
        let value = value.setter();
        use_effect_with(props.query.clone(), move |query| value.set(query.clone()));
    }
    {
        let node = node.clone();
        use_effect_with(props.focus, move |focus| {
            if let (true, Some(input)) = (*focus, node.cast::<HtmlElement>()) {
                let _ = input.focus();
            }
        });
    }
    let oninput = {
        let value = value.setter();
        Callback::from(move |e: InputEvent| {
            value.set(e.target_unchecked_into::<HtmlInputElement>().value());
        })
    };
    let onsubmit = {
        let value = value.clone();
        Callback::from(move |e: SubmitEvent| {
            e.prevent_default();
            if !value.trim().is_empty() {
                api::navigate(&format!("/discover?q={}", api::encode(value.trim())));
            }
        })
    };
    html! {
        <form role="search" class="dl-search" {onsubmit}>
            {icon("search")}
            <input ref={node} type="search" name="q" value={(*value).clone()} {oninput}
                aria-label="Name oder Link – Künstler, Album oder URL suchen" placeholder="Name oder Link" />
            <button type="submit" class="dl-btn primary" disabled={value.trim().is_empty()}>{"Suchen"}</button>
        </form>
    }
}
