//! Small controls shared by the page, the rows and the dialogs.
use wasm_bindgen::{JsCast, prelude::wasm_bindgen};
use yew::prelude::*;

#[wasm_bindgen]
extern "C" {
    type Modal;
    #[wasm_bindgen(method, js_name = showModal)]
    fn show_modal(this: &Modal);
    #[wasm_bindgen(method)]
    fn close(this: &Modal);
}

// Lucide icons (ISC licence), circles written as arcs.
pub const SEARCH: &str = "m21 21-4.34-4.34M3 11a8 8 0 1 0 16 0 8 8 0 1 0-16 0";
pub const CLOSE: &str = "M18 6 6 18M6 6l12 12";
pub const REFRESH: &str = "M3 12a9 9 0 0 1 9-9 9.75 9.75 0 0 1 6.74 2.74L21 8M21 3v5h-5M21 12a9 9 0 0 1-9 9 9.75 9.75 0 0 1-6.74-2.74L3 16M8 16H3v5";
pub const SETTINGS: &str =
    "M14 17H5M19 7h-9M14 17a3 3 0 1 0 6 0 3 3 0 1 0-6 0M4 7a3 3 0 1 0 6 0 3 3 0 1 0-6 0";
pub const TRASH: &str = "M10 11v6M14 11v6M19 6v14a2 2 0 0 1-2 2H7a2 2 0 0 1-2-2V6M3 6h18M8 6V4a2 2 0 0 1 2-2h4a2 2 0 0 1 2 2v2";
pub const UPLOAD: &str = "M12 3v12M17 8l-5-5-5 5M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4";
pub const DOWNLOAD: &str = "M12 15V3M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4M7 10l5 5 5-5";
pub const SPARKLES: &str = "M11.017 2.814a1 1 0 0 1 1.966 0l1.051 5.558a2 2 0 0 0 1.594 1.594l5.558 1.051a1 1 0 0 1 0 1.966l-5.558 1.051a2 2 0 0 0-1.594 1.594l-1.051 5.558a1 1 0 0 1-1.966 0l-1.051-5.558a2 2 0 0 0-1.594-1.594l-5.558-1.051a1 1 0 0 1 0-1.966l5.558-1.051a2 2 0 0 0 1.594-1.594zM20 2v4M22 4h-4M2 20a2 2 0 1 0 4 0 2 2 0 1 0-4 0";
pub const PLUS: &str = "M5 12h14M12 5v14";
pub const CHECK: &str = "M20 6 9 17l-5-5";
pub const BELL: &str = "M10.268 21a2 2 0 0 0 3.464 0M3.262 15.326A1 1 0 0 0 4 17h16a1 1 0 0 0 .74-1.673C19.41 13.956 18 12.499 18 8A6 6 0 0 0 6 8c0 4.499-1.411 5.956-2.738 7.326";
const USER: &str = "M19 21v-2a4 4 0 0 0-4-4H9a4 4 0 0 0-4 4v2M8 7a4 4 0 1 0 8 0 4 4 0 1 0-8 0";

pub fn icon(d: &'static str) -> Html {
    html! {
        <svg class="sub-icon" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"
            stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path {d} /></svg>
    }
}

pub fn badge(tone: &'static str, text: impl Into<AttrValue>) -> Html {
    html! { <span class={classes!("sub-badge", tone)}>{text.into()}</span> }
}

pub fn alert(text: &Option<String>) -> Html {
    text.as_ref()
        .map(|t| html! { <p role="alert" class="sub-alert">{t}</p> })
        .unwrap_or_default()
}

/// A square button that is either on or off.
pub fn tick(label: String, on: bool, onclick: Callback<MouseEvent>) -> Html {
    html! {
        <button type="button" class="sub-tick" aria-label={label} aria-pressed={on.to_string()} {onclick}>
            if on { {icon(CHECK)} }
        </button>
    }
}

pub fn checkbox(label: &'static str, checked: bool, on: Callback<bool>) -> Html {
    let onchange = Callback::from(move |e: Event| {
        on.emit(
            e.target_unchecked_into::<web_sys::HtmlInputElement>()
                .checked(),
        )
    });
    html! { <label class="sub-check"><input type="checkbox" {checked} {onchange} />{label}</label> }
}

#[derive(Properties, PartialEq)]
pub struct CoverProps {
    #[prop_or_default]
    pub name: String,
    pub src: Option<String>,
}
/// An artist picture. Give it the source as key, so a new one is tried again.
#[component]
pub fn Cover(p: &CoverProps) -> Html {
    let failed = use_state_eq(|| false);
    let onerror = {
        let failed = failed.setter();
        move |_: Event| failed.set(true)
    };
    html! {
        <span class="sub-cover" aria-hidden="true" data-color={(p.name.bytes().fold(0u8, u8::wrapping_add) % 5).to_string()}>
            if let Some(src) = p.src.clone().filter(|s| !s.is_empty() && !*failed) {
                <img {src} alt="" loading="lazy" decoding="async" {onerror} />
            } else {
                if let Some(first) = p.name.trim().chars().next() {
                    {first.to_uppercase().to_string()}
                } else { {icon(USER)} }
            }
        </span>
    }
}

pub type Options = Vec<(AttrValue, AttrValue)>;
pub fn options(list: &[(&'static str, &'static str)]) -> Options {
    list.iter().map(|&(v, l)| (v.into(), l.into())).collect()
}

#[derive(Properties, PartialEq)]
pub struct SelectProps {
    #[prop_or_default]
    pub label: Option<AttrValue>,
    #[prop_or_default]
    pub describedby: Option<AttrValue>,
    pub value: AttrValue,
    pub options: Options,
    pub onchange: Callback<String>,
}
#[component]
pub fn Select(p: &SelectProps) -> Html {
    let node = use_node_ref();
    {
        // Yew has no value on <select>, and "selected" no longer applies once the user chose.
        let node = node.clone();
        use_effect_with((p.value.clone(), p.options.clone()), move |(value, _)| {
            if let Some(select) = node.cast::<web_sys::HtmlSelectElement>() {
                select.set_value(value);
            }
        });
    }
    let onchange = p.onchange.reform(|e: Event| {
        e.target_unchecked_into::<web_sys::HtmlSelectElement>()
            .value()
    });
    html! {
        <select ref={node} class="sub-select" aria-label={p.label.clone()} aria-describedby={p.describedby.clone()} {onchange}>
            <button type="button"><selectedcontent></selectedcontent></button>
            { for p.options.iter().map(|(value, label)| html! { <option value={value.clone()}>{label}</option> }) }
        </select>
    }
}

#[derive(Properties, PartialEq)]
pub struct DialogProps {
    pub title: AttrValue,
    pub text: AttrValue,
    pub on_close: Callback<()>,
    pub footer: Html,
    #[prop_or_default]
    pub children: Html,
}
/// A modal that is open for as long as it is mounted.
#[component]
pub fn Dialog(p: &DialogProps) -> Html {
    let node = use_node_ref();
    {
        let node = node.clone();
        use_effect_with((), move |_| {
            let before = web_sys::window()
                .and_then(|w| w.document())
                .and_then(|d| d.active_element())
                .and_then(|e| e.dyn_into::<web_sys::HtmlElement>().ok());
            let dialog = node.get().map(|n| n.unchecked_into::<Modal>());
            if let Some(dialog) = &dialog {
                dialog.show_modal();
            }
            // Removing an open dialog does not hand the focus back, and the
            // page cannot take it while the dialog is open.
            move || {
                if let Some(dialog) = dialog {
                    dialog.close();
                }
                if let Some(element) = before {
                    let _ = element.focus();
                }
            }
        });
    }
    let onclose = p.on_close.reform(|_: Event| ());
    let onmousedown = {
        let (node, close) = (node.clone(), p.on_close.clone());
        // Only the backdrop is the dialog itself. A click would also fire
        // when a text selection ends out there.
        move |e: MouseEvent| {
            if e.target().and_then(|t| t.dyn_into().ok()) == node.get() {
                close.emit(())
            }
        }
    };
    let close = p.on_close.reform(|_: MouseEvent| ());
    html! {
        <dialog ref={node} class="sub-dialog" aria-labelledby="sub-dialog-title" aria-describedby="sub-dialog-text" {onclose} {onmousedown}>
            <div class="sub-dialog-box">
                <header>
                    <h2 id="sub-dialog-title">{&p.title}</h2>
                    <p id="sub-dialog-text" class="sub-muted">{&p.text}</p>
                    <button type="button" class="sub-btn ghost sub-dialog-x" aria-label="Schließen" onclick={close}>{icon(CLOSE)}</button>
                </header>
                <div class="sub-dialog-body">{p.children.clone()}</div>
                <footer>{p.footer.clone()}</footer>
            </div>
        </dialog>
    }
}
