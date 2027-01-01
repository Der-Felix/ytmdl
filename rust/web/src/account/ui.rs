use serde_json::Value;
use wasm_bindgen::prelude::*;
use web_sys::{HtmlInputElement, MouseEvent};
use yew::prelude::*;

/// Lucide outlines as path data; circles, lines and rects are written as paths.
pub fn icon(name: &str) -> Html {
    const SHIELD: &str = "M20 13c0 5-3.5 7.5-7.66 8.95a1 1 0 0 1-.67-.01C7.5 20.5 4 18 4 13V6a1 1 0 0 1 1-1c2 0 4.5-1.2 6.24-2.72a1.17 1.17 0 0 1 1.52 0C14.51 3.81 17 5 19 5a1 1 0 0 1 1 1z";
    const PERSON: &str =
        "M16 21v-2a4 4 0 0 0-4-4H6a4 4 0 0 0-4 4v2M5 7a4 4 0 1 0 8 0a4 4 0 1 0-8 0";
    let paths: &[&str] = match name {
        "key" => &[
            "m15.5 7.5 2.3 2.3a1 1 0 0 0 1.4 0l2.1-2.1a1 1 0 0 0 0-1.4L19 4",
            "m21 2-9.6 9.6",
            "M2 15.5a5.5 5.5 0 1 0 11 0a5.5 5.5 0 1 0-11 0",
        ],
        "shield" => &[SHIELD],
        "shield-alert" => &[SHIELD, "M12 8v4M12 16h.01"],
        "trash" => &[
            "M10 11v6M14 11v6M19 6v14a2 2 0 0 1-2 2H7a2 2 0 0 1-2-2V6M3 6h18M8 6V4a2 2 0 0 1 2-2h4a2 2 0 0 1 2 2v2",
        ],
        "user-check" => &[PERSON, "m16 11 2 2 4-4"],
        "user-x" => &[PERSON, "M17 8l5 5M22 8l-5 5"],
        "plus" => &["M5 12h14M12 5v14"],
        "x" => &["M18 6 6 18M6 6l12 12"],
        "tv" => &[
            "m17 2-5 5-5-5",
            "M4 7h16a2 2 0 0 1 2 2v11a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2V9a2 2 0 0 1 2-2z",
        ],
        "laptop" => &[
            "M18 5a2 2 0 0 1 2 2v8.526a2 2 0 0 0 .212.897l1.068 2.127a1 1 0 0 1-.9 1.45H3.62a1 1 0 0 1-.9-1.45l1.068-2.127A2 2 0 0 0 4 15.526V7a2 2 0 0 1 2-2z",
            "M20.054 15.987H3.946",
        ],
        "log-out" => &[
            "m16 17 5-5-5-5",
            "M21 12H9M9 21H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h4",
        ],
        "save" => &[
            "M15.2 3a2 2 0 0 1 1.4.6l3.8 3.8a2 2 0 0 1 .6 1.4V19a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2z",
            "M17 21v-7a1 1 0 0 0-1-1H8a1 1 0 0 0-1 1v7M7 3v4a1 1 0 0 0 1 1h7",
        ],
        "check" => &["M2 12a10 10 0 1 0 20 0a10 10 0 1 0-20 0", "m9 12 2 2 4-4"],
        _ => &[],
    };
    html! {
        <svg class="account-icon" viewBox="0 0 24 24" aria-hidden="true">
            { for paths.iter().map(|d| html! { <path d={*d} /> }) }
        </svg>
    }
}

pub fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().unwrap_or_default()
}

/// Length as the browser counts it, so the checks match the input fields.
pub fn length(value: &str) -> usize {
    value.encode_utf16().count()
}

pub fn date(raw: &str, time: &str) -> String {
    let options = js_sys::Object::new();
    for (key, value) in [("dateStyle", "short"), ("timeStyle", time)] {
        let _ = js_sys::Reflect::set(&options, &key.into(), &value.into());
    }
    js_sys::Date::new(&raw.into())
        .to_locale_string("de-DE", &options)
        .into()
}

/// Tells the shell that the signed-in account may have changed or ended.
pub fn refresh_user() {
    if let Some(window) = web_sys::window()
        && let Ok(event) = web_sys::Event::new("refresh-user")
    {
        let _ = window.dispatch_event(&event);
    }
}

pub fn failure(message: &Option<String>) -> Html {
    html! { if let Some(message) = message { <p role="alert" class="error account-message">{message}</p> } }
}

pub fn success(message: &Option<String>) -> Html {
    html! { if let Some(message) = message { <p role="status" class="account-message account-ok">{icon("check")}{message}</p> } }
}

pub fn role_badge(user: &Value) -> Html {
    if user["role"] == "admin" {
        html! { <span class="account-badge account-accent">{"Administrator"}</span> }
    } else {
        html! { <span class="account-badge">{"Benutzer"}</span> }
    }
}

#[derive(Properties, PartialEq)]
pub struct FieldProps {
    pub id: &'static str,
    pub label: &'static str,
    pub value: String,
    pub on_change: Callback<String>,
    pub disabled: bool,
    #[prop_or("text")]
    pub kind: &'static str,
    #[prop_or_default]
    pub placeholder: &'static str,
    #[prop_or_default]
    pub autocomplete: Option<&'static str>,
    #[prop_or_default]
    pub required: bool,
}

#[component(Field)]
pub fn field(props: &FieldProps) -> Html {
    let on_change = props.on_change.clone();
    let oninput = move |e: InputEvent| {
        on_change.emit(e.target_unchecked_into::<HtmlInputElement>().value());
    };
    html! {
        <div class="account-field">
            <label for={props.id}>{props.label}</label>
            <input
                id={props.id}
                type={props.kind}
                value={props.value.clone()}
                placeholder={props.placeholder}
                autocomplete={props.autocomplete}
                required={props.required}
                disabled={props.disabled}
                {oninput}
            />
        </div>
    }
}

// web-sys' HtmlDialogElement is not among the crate's enabled features.
#[wasm_bindgen]
extern "C" {
    type Dialog;
    #[wasm_bindgen(method, js_name = showModal)]
    fn show_modal(this: &Dialog);
    #[wasm_bindgen(method)]
    fn close(this: &Dialog);
}

/// Closing goes through the element: the browser then returns the focus, and a
/// late answer for a dialog that is already gone cannot close the next one.
pub fn close(dialog: &NodeRef) {
    if let Some(node) = dialog.get() {
        node.unchecked_into::<Dialog>().close();
    }
}

#[derive(Properties, PartialEq)]
pub struct ModalProps {
    pub dialog: NodeRef,
    pub title: &'static str,
    pub description: Html,
    pub on_close: Callback<()>,
    pub children: Html,
}

#[component(Modal)]
pub fn modal(props: &ModalProps) -> Html {
    use_effect_with(props.dialog.clone(), |dialog| {
        if let Some(node) = dialog.get() {
            node.unchecked_into::<Dialog>().show_modal();
        }
    });
    let dismiss = {
        let dialog = props.dialog.clone();
        move |_: MouseEvent| close(&dialog)
    };
    let onmousedown = {
        let dialog = props.dialog.clone();
        // The body fills the dialog, so only its backdrop hits the element itself.
        move |e: MouseEvent| {
            if e.target().and_then(|t| t.dyn_into().ok()) == dialog.get() {
                close(&dialog);
            }
        }
    };
    let on_close = props.on_close.clone();
    html! {
        <dialog
            ref={props.dialog.clone()}
            class="account-dialog"
            aria-labelledby="account-dialog-title"
            aria-describedby="account-dialog-description"
            onclose={move |_| on_close.emit(())}
            {onmousedown}
        >
            <div class="account-dialog-body">
                <h2 id="account-dialog-title">{props.title}</h2>
                <p id="account-dialog-description" class="muted">{props.description.clone()}</p>
                {props.children.clone()}
                <button type="button" class="account-ghost account-dialog-x" aria-label="Schließen" onclick={dismiss}>{icon("x")}</button>
            </div>
        </dialog>
    }
}
