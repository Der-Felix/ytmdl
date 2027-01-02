//! Loading, formatting and the small shared elements of the settings screens.
use super::http::{self, ApiError, Body};
use super::problems;
use gloo_net::http::Method;
use serde_json::Value;
use std::{cell::Cell, rc::Rc};
use wasm_bindgen::prelude::*;
use yew::prelude::*;

#[wasm_bindgen]
extern "C" {
    /// `HTMLDialogElement` and `AbortController` are not among the crate's web-sys features.
    type NativeDialog;
    #[wasm_bindgen(method, js_name = showModal)]
    fn show_modal(this: &NativeDialog);
    #[wasm_bindgen(js_name = AbortController)]
    pub type Aborter;
    #[wasm_bindgen(constructor, js_class = "AbortController")]
    pub fn new() -> Aborter;
    #[wasm_bindgen(method)]
    pub fn abort(this: &Aborter);
    #[wasm_bindgen(method, getter)]
    pub fn signal(this: &Aborter) -> web_sys::AbortSignal;

    #[wasm_bindgen(js_namespace = Intl, js_name = RelativeTimeFormat)]
    type RelativeFormat;
    #[wasm_bindgen(constructor, js_namespace = Intl, js_class = "RelativeTimeFormat")]
    fn new(locale: &str, options: &JsValue) -> RelativeFormat;
    #[wasm_bindgen(method)]
    fn format(this: &RelativeFormat, value: f64, unit: &str) -> String;
}

// ---------------------------------------------------------------- values

pub fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().unwrap_or_default()
}
pub fn num(value: &Value, key: &str) -> f64 {
    value[key].as_f64().unwrap_or_default()
}
pub fn flag(value: &Value, key: &str) -> bool {
    value[key].as_bool().unwrap_or_default()
}
/// A missing or null list counts as empty: older servers answer `null`.
pub fn items(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

// ------------------------------------------------------------ formatting

pub fn number(value: f64) -> String {
    js_sys::Number::from(value).to_locale_string("de-DE").into()
}

pub fn plural(count: f64, one: &str, many: &str) -> String {
    format!(
        "{} {}",
        number(count),
        if count == 1.0 { one } else { many }
    )
}

pub fn bytes(value: f64) -> String {
    if !value.is_finite() || value <= 0.0 {
        return "0 B".into();
    }
    const UNITS: [&str; 5] = ["B", "kB", "MB", "GB", "TB"];
    let (mut value, mut unit) = (value, 0);
    while value >= 1000.0 && unit < UNITS.len() - 1 {
        value /= 1000.0;
        unit += 1;
    }
    let digits = usize::from(unit > 0 && value < 100.0);
    format!("{value:.digits$} {}", UNITS[unit]).replace('.', ",")
}

fn parse_date(iso: &str) -> Option<js_sys::Date> {
    let date = js_sys::Date::new(&iso.into());
    (!iso.is_empty() && !date.get_time().is_nan()).then_some(date)
}

fn options(pairs: &[(&str, &str)]) -> JsValue {
    let object = js_sys::Object::new();
    for (key, value) in pairs {
        let _ = js_sys::Reflect::set(&object, &(*key).into(), &(*value).into());
    }
    object.into()
}

pub fn date_time(iso: &str) -> String {
    parse_date(iso).map_or_else(String::new, |date| {
        date.to_locale_string(
            "de-DE",
            &options(&[("dateStyle", "long"), ("timeStyle", "short")]),
        )
        .into()
    })
}

pub fn relative(iso: &str) -> String {
    let Some(date) = parse_date(iso) else {
        return String::new();
    };
    let seconds = ((date.get_time() - js_sys::Date::now()) / 1000.0).round();
    let (divisor, unit) = match seconds.abs() {
        s if s < 60.0 => (1.0, "second"),
        s if s < 3600.0 => (60.0, "minute"),
        s if s < 86_400.0 => (3600.0, "hour"),
        s if s < 2_592_000.0 => (86_400.0, "day"),
        s if s < 31_536_000.0 => (2_592_000.0, "month"),
        _ => (31_536_000.0, "year"),
    };
    RelativeFormat::new("de-DE", &options(&[("numeric", "auto")]))
        .format((seconds / divisor).round(), unit)
}

/// Milliseconds until `iso`, or `None` when it has passed or is missing.
pub fn until(iso: &str, now: f64) -> Option<f64> {
    parse_date(iso)
        .map(|date| date.get_time() - now)
        .filter(|left| *left > 0.0)
}

// --------------------------------------------------------------- loading

#[derive(Clone, PartialEq)]
pub enum Load {
    Loading,
    Ready(Value),
    Failed(ApiError),
}

#[derive(Default, PartialEq)]
struct Attempt(u32);
impl Reducible for Attempt {
    type Action = ();
    fn reduce(self: Rc<Self>, _: ()) -> Rc<Self> {
        Self(self.0 + 1).into()
    }
}

/// Loads the full `{data, meta}` answer of `path`. `keep` leaves the last answer on screen
/// while the same path loads again.
#[hook]
pub fn use_load(path: String, keep: bool) -> (Load, Callback<()>) {
    let state = use_state(|| Load::Loading);
    let attempt = use_reducer(Attempt::default);
    let shown = use_mut_ref(String::new);
    let reload = {
        let attempt = attempt.dispatcher();
        use_callback((), move |(), _| attempt.dispatch(()))
    };
    {
        let state = state.clone();
        use_effect_with((path, attempt.0), move |(path, _)| {
            let path = path.clone();
            if !(keep && *shown.borrow() == path && matches!(*state, Load::Ready(_))) {
                state.set(Load::Loading);
            }
            shown.replace(path.clone());
            let active = Rc::new(Cell::new(true));
            let alive = active.clone();
            wasm_bindgen_futures::spawn_local(async move {
                let result = http::send(Method::GET, &path, Body::None, None).await;
                if alive.get() {
                    state.set(match result {
                        Ok(answer) if answer.get("data").is_some() => Load::Ready(answer),
                        Ok(_) => Load::Failed(ApiError {
                            code: "INTERNAL_ERROR".into(),
                            status: 200,
                            ..Default::default()
                        }),
                        Err(error) => Load::Failed(error),
                    });
                }
            });
            move || active.set(false)
        });
    }
    ((*state).clone(), reload)
}

/// Runs `reload` every `millis` while `active`.
#[hook]
pub fn use_poll(active: bool, millis: u32, reload: Callback<()>) {
    use_effect_with(active, move |active| {
        let timer =
            active.then(|| gloo_timers::callback::Interval::new(millis, move || reload.emit(())));
        move || drop(timer)
    });
}

/// Renders loading and failure the same way everywhere and `view` with the loaded `data`.
pub fn region(
    load: &Load,
    label: &str,
    reload: &Callback<()>,
    view: impl FnOnce(&Value) -> Html,
) -> Html {
    match load {
        Load::Loading => skeleton(label),
        Load::Failed(error) => problem(error, Some(reload.clone())),
        Load::Ready(answer) => view(&answer["data"]),
    }
}

// -------------------------------------------------------------- elements

pub fn skeleton(label: &str) -> Html {
    html! { <div class="st-skeleton" role="status" aria-busy="true"><span class="st-sr">{label.to_owned()}</span></div> }
}

pub fn problem(error: &ApiError, retry: Option<Callback<()>>) -> Html {
    let info = problems::explain(&error.code, Some(error.status));
    let safe = |value: &str, max: usize| {
        !value.is_empty()
            && value.len() <= max
            && value
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "_-".contains(c))
    };
    let (code, id) = (safe(&error.code, 64), safe(&error.request_id, 128));
    html! {
        <div role="alert" class={classes!("st-note", if problems::waiting(&error.code) { "warning" } else { "bad" })}>
            <strong>{info.title}</strong>
            <p>{info.explanation}</p>
            <p>{info.next_step}</p>
            if let Some(retry) = retry.filter(|_| info.retryable) {
                <button type="button" onclick={click(retry)}>{"Erneut versuchen"}</button>
            }
            if code || id {
                <details>
                    <summary>{"Technische Details"}</summary>
                    if code { <p class="st-mono">{format!("Fehlercode: {}", error.code)}</p> }
                    if id { <p class="st-mono">{format!("Anfrage-ID: {}", error.request_id)}</p> }
                </details>
            }
        </div>
    }
}

/// `tone` is one of accent, good, warning, bad or empty.
pub fn badge(tone: &'static str, label: impl Into<AttrValue>) -> Html {
    html! { <span class={classes!("st-badge", tone)}>{label.into()}</span> }
}

pub fn heading(id: &str, title: &str, description: &str) -> Html {
    html! {
        <div class="st-heading">
            <h2 id={format!("{id}-heading")}>{title.to_owned()}</h2>
            <p class="muted">{description.to_owned()}</p>
        </div>
    }
}

/// `None` renders an indeterminate bar.
pub fn progress(label: &str, percent: Option<f64>) -> Html {
    html! { <progress aria-label={label.to_owned()} max="100" value={percent.map(|p| p.clamp(0.0, 100.0).to_string())} /> }
}

pub fn figure(label: &str, value: String, tone: &'static str) -> Html {
    html! { <div class={classes!("st-figure", tone)}><dt>{label.to_owned()}</dt><dd>{value}</dd></div> }
}

pub fn click(callback: Callback<()>) -> Callback<MouseEvent> {
    callback.reform(|_| ())
}

/// A short result line that stays until the next action.
#[derive(Clone, PartialEq)]
pub struct Notice {
    pub tone: &'static str,
    pub message: String,
}
impl Notice {
    pub fn new(tone: &'static str, message: impl Into<String>) -> Option<Self> {
        Some(Self {
            tone,
            message: message.into(),
        })
    }
}
pub fn notice(value: &Option<Notice>) -> Html {
    value.as_ref().map_or_else(Html::default, |notice| {
        let role = if notice.tone == "bad" {
            "alert"
        } else {
            "status"
        };
        html! { <p {role} class={classes!("st-note", notice.tone)}>{&notice.message}</p> }
    })
}

#[derive(Properties, PartialEq)]
pub struct SelectProps {
    pub value: AttrValue,
    /// Value and label of each option.
    pub options: Vec<(AttrValue, AttrValue)>,
    pub onchange: Callback<String>,
    #[prop_or_default]
    pub disabled: bool,
}

/// The `selected` attribute loses to an earlier choice of the user, so the value is set after
/// every render instead.
#[component]
pub fn Select(props: &SelectProps) -> Html {
    let node = use_node_ref();
    {
        let (node, value) = (node.clone(), props.value.clone());
        use_effect(move || {
            if let Some(select) = node.cast::<web_sys::HtmlSelectElement>() {
                select.set_value(&value);
            }
        });
    }
    let onchange = props.onchange.reform(|event: Event| {
        event
            .target_unchecked_into::<web_sys::HtmlSelectElement>()
            .value()
    });
    html! {
        <select ref={node} disabled={props.disabled} {onchange}>
            <button type="button"><selectedcontent></selectedcontent></button>
            { for props.options.iter().map(|(value, label)| html! { <option value={value.clone()}>{label}</option> }) }
        </select>
    }
}

/// Options from literal value and label pairs.
pub fn choices(pairs: &[(&'static str, &'static str)]) -> Vec<(AttrValue, AttrValue)> {
    pairs
        .iter()
        .map(|(value, label)| ((*value).into(), (*label).into()))
        .collect()
}

#[derive(Properties, PartialEq)]
pub struct DialogProps {
    pub title: AttrValue,
    /// While true, neither Escape nor the close button ends the dialog.
    #[prop_or_default]
    pub busy: bool,
    pub onclose: Callback<()>,
    pub children: Html,
}

/// A native modal dialog: focus trap, Escape and backdrop come from the browser.
#[component]
pub fn Dialog(props: &DialogProps) -> Html {
    let node = use_node_ref();
    {
        let node = node.clone();
        use_effect_with((), move |()| {
            if let Some(element) = node.get() {
                element.unchecked_into::<NativeDialog>().show_modal();
            }
        });
    }
    let oncancel = {
        let (busy, onclose) = (props.busy, props.onclose.clone());
        move |event: Event| {
            event.prevent_default();
            if !busy {
                onclose.emit(())
            }
        }
    };
    html! {
        <dialog ref={node} class="st-dialog" aria-label={props.title.clone()} {oncancel}>
            <header class="row">
                <h2>{&props.title}</h2>
                <button type="button" aria-label="Schließen" disabled={props.busy} onclick={click(props.onclose.clone())}>{"✕"}</button>
            </header>
            {props.children.clone()}
        </dialog>
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn bytes_use_german_decimals() {
        for (value, want) in [
            (0.0, "0 B"),
            (999.0, "999 B"),
            (1500.0, "1,5 kB"),
            (250_000_000.0, "250 MB"),
            (1.4e9, "1,4 GB"),
            (5e15, "5000 TB"),
        ] {
            assert_eq!(super::bytes(value), want);
        }
    }
}
