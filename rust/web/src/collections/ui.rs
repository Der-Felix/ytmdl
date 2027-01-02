use crate::api;
use gloo_events::{EventListener, EventListenerOptions};
use js_sys::{Function, Reflect};
use serde_json::Value;
use std::{cell::Cell, collections::HashSet, rc::Rc};
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::spawn_local;
use web_sys::{Element, HtmlElement, HtmlInputElement, HtmlSelectElement};
use yew::prelude::*;

pub fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().unwrap_or_default()
}
pub fn num(value: &Value, key: &str) -> f64 {
    value[key].as_f64().unwrap_or_default()
}
pub fn list(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}
/// The credited artists, or the album artist.
pub fn artists(track: &Value) -> String {
    let names = list(&track["artists"])
        .iter()
        .filter_map(Value::as_str)
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .collect::<Vec<_>>();
    if names.is_empty() {
        text(track, "album_artist").into()
    } else {
        names.join(" · ")
    }
}
pub fn matches(haystack: &str, query: &str) -> bool {
    haystack
        .to_lowercase()
        .contains(&query.trim().to_lowercase())
}

pub fn duration(ms: f64) -> String {
    if !ms.is_finite() || ms <= 0. {
        return "—".into();
    }
    let total = (ms / 1000.).round() as u64;
    let (hours, minutes, seconds) = (total / 3600, total % 3600 / 60, total % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}
/// "1.234" with German grouping.
pub fn number(value: usize) -> String {
    let digits = value.to_string();
    let mut out = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push('.');
        }
        out.push(digit);
    }
    out
}
pub fn bytes(size: f64) -> String {
    let (mut size, mut unit) = (size.max(0.), 0);
    while size >= 1000. && unit < 4 {
        size /= 1000.;
        unit += 1;
    }
    let digits = usize::from(unit > 0 && size < 100.);
    format!(
        "{} {}",
        format!("{size:.digits$}").replace('.', ","),
        ["B", "kB", "MB", "GB", "TB"][unit]
    )
}
/// "vor 5 Minuten" for an age in seconds.
pub fn age(seconds: f64) -> String {
    let seconds = seconds.round();
    if seconds.is_nan() {
        return String::new();
    }
    if seconds < 1. {
        return "jetzt".into();
    }
    for (limit, divisor, one, many) in [
        (60., 1., "Sekunde", "Sekunden"),
        (3600., 60., "Minute", "Minuten"),
        (86400., 3600., "Stunde", "Stunden"),
        (2592000., 86400., "Tag", "Tagen"),
        (31536000., 2592000., "Monat", "Monaten"),
        (f64::INFINITY, 31536000., "Jahr", "Jahren"),
    ] {
        if seconds < limit {
            return match ((seconds / divisor).round() as u64, one) {
                (1, "Tag") => "gestern".into(),
                (2, "Tag") => "vorgestern".into(),
                (1, "Monat") => "letzten Monat".into(),
                (1, "Jahr") => "letztes Jahr".into(),
                (1, _) => format!("vor 1 {one}"),
                (count, _) => format!("vor {count} {many}"),
            };
        }
    }
    String::new()
}
pub fn since(iso: &str) -> String {
    age((js_sys::Date::now() - js_sys::Date::parse(iso)) / 1000.)
}

/// The cover of a track is that of its release, so an album loads one image.
pub fn cover_url(track: &Value, size: u16) -> String {
    let release = text(track, "release_id");
    if release.is_empty() {
        return format!(
            "/api/v1/library/tracks/{}/artwork",
            api::encode(text(track, "id"))
        );
    }
    let hash = text(track, "cover_hash");
    let version = if hash.is_empty() {
        String::new()
    } else {
        format!("?v={}", api::encode(hash))
    };
    format!(
        "/api/v1/library/releases/{}/cover/{size}{version}",
        api::encode(release)
    )
}
/// Up to four tracks with different covers.
pub fn preview(tracks: &[Value]) -> Vec<Value> {
    let mut seen = HashSet::new();
    tracks
        .iter()
        .filter(|track| {
            let key = ["release_id", "cover_url", "id"]
                .into_iter()
                .map(|key| text(track, key))
                .find(|value| !value.is_empty());
            seen.insert(key)
        })
        .take(4)
        .cloned()
        .collect()
}
#[derive(Properties, PartialEq)]
pub struct CoverProps {
    pub src: String,
    #[prop_or_default]
    pub fallback: String,
    pub alt: String,
}
/// Artwork that falls back to a placeholder: missing covers are normal.
#[component(Cover)]
pub fn cover(props: &CoverProps) -> Html {
    let failed = use_state(HashSet::<String>::new);
    let src = [&props.src, &props.fallback]
        .into_iter()
        .find(|src| !src.is_empty() && !failed.contains(*src))
        .cloned();
    html! {
        <span class="cover">
            if let Some(src) = src {
                <img key={src.clone()} src={src.clone()} alt={props.alt.clone()} loading="lazy" decoding="async"
                    onerror={Callback::from(move |_| {
                        let mut next = (*failed).clone();
                        next.insert(src.clone());
                        failed.set(next);
                    })} />
            } else {
                {icon("disc")}
            }
        </span>
    }
}
pub fn artwork(tracks: &[Value], label: String, empty: &'static str) -> Html {
    let tracks = preview(tracks);
    let count = if tracks.len() > 1 { 4 } else { tracks.len() };
    html! {
        <div class={classes!("artwork", (count > 1).then_some("mosaic"))} role="img" aria-label={label}>
            if count == 0 { {icon(empty)} }
            {for (0..count).map(|index| {
                let track = &tracks[index % tracks.len()];
                html! { <Cover key={index} src={cover_url(track, 384)}
                    fallback={text(track, "cover_url").to_owned()} alt="" /> }
            })}
        </div>
    }
}

pub fn icon(name: &str) -> Html {
    let path = match name {
        "pause" => "M8 5v14M16 5v14",
        "play" => "M6 4l14 8-14 8z",
        "shuffle" => {
            "M2 18h2c3 0 5-2 7-6s4-6 7-6h4M18 2l4 4-4 4M2 6h2c2 0 3.5 1 5 3M14 15c1.5 2 3 3 4 3h4M18 14l4 4-4 4"
        }
        "plus" => "M12 5v14M5 12h14",
        "edit" => "M4 20l1-5L16 4l4 4L9 19zM14 6l4 4",
        "trash" => "M4 6h16M9 6V4h6v2M6 6l1 14h10l1-14M10 10v6M14 10v6",
        "heart" => {
            "M12 20.5C7 16.5 3 13 3 8.700A4.700 4.700 0 0 1 12 6.5a4.700 4.700 0 0 1 9 2.200C21 13 17 16.5 12 20.5z"
        }
        "more" => "M5 12h.01M12 12h.01M19 12h.01",
        "up" => "M12 19V5M5 12l7-7 7 7",
        "down" => "M12 5v14M5 12l7 7 7-7",
        "back" => "M19 12H5M12 5l-7 7 7 7",
        "close" => "M6 6l12 12M18 6L6 18",
        "next" => "M3 6h18M3 12h9M3 18h9M17 11v9M13.5 16.5L17 20l3.5-3.5",
        "queue" => "M3 6h18M3 12h12M3 18h9M19 14v6M16 17h6",
        "radio" => {
            "M12 12h.01M8 16a6 6 0 0 1 0-8M16 8a6 6 0 0 1 0 8M5 19a10 10 0 0 1 0-14M19 5a10 10 0 0 1 0 14"
        }
        "person" => "M12 12a4 4 0 1 0 0-8 4 4 0 0 0 0 8zM4 21c0-4 3.5-6 8-6s8 2 8 6",
        "info" => "M12 21a9 9 0 1 0 0-18 9 9 0 0 0 0 18zM12 11v5M12 8h.01",
        "disc" => "M12 21a9 9 0 1 0 0-18 9 9 0 0 0 0 18zM12 14a2 2 0 1 0 0-4 2 2 0 0 0 0 4z",
        // A list with a note.
        _ => {
            "M3 6h18M3 12h9M3 18h7M16 18V11l5-1v7M16 18a2 2 0 1 1-4 0 2 2 0 0 1 4 0zM21 17a2 2 0 1 1-4 0"
        }
    };
    html! { <svg class={classes!("glyph", name.to_owned())} viewBox="0 0 24 24" aria-hidden="true"><path d={path} /></svg> }
}

pub fn empty(title: &str, description: &str, action: Html) -> Html {
    html! { <div class="blank"><strong>{title}</strong><p class="muted">{description}</p>{action}</div> }
}
pub fn failure(message: &str, retry: Callback<()>) -> Html {
    html! {
        <div class="blank" role="alert"><p class="error">{message}</p>
            <button type="button" onclick={retry.reform(|_| ())}>{"Erneut versuchen"}</button></div>
    }
}
pub fn skeleton(label: &'static str, rows: usize, class: &'static str) -> Html {
    html! {
        <div class={classes!("loading", class)} role="status" aria-label={label}>
            {for (0..rows).map(|index| html! { <span key={index} class="bone" aria-hidden="true" /> })}
        </div>
    }
}

pub enum Load {
    Loading,
    Failed(String),
    Ready(Rc<Value>),
}
impl Load {
    pub fn value(&self) -> Option<Rc<Value>> {
        match self {
            Load::Ready(value) => Some(value.clone()),
            _ => None,
        }
    }
}
/// Loads an API path. A reload keeps the shown data; an answer that was
/// overtaken by a newer request is dropped.
#[hook]
pub fn use_load(path: String) -> (UseStateHandle<Load>, Callback<()>) {
    let state = use_state(|| Load::Loading);
    let tick = use_state(|| 0u32);
    let count = use_mut_ref(|| 0u32);
    let shown = use_mut_ref(String::new);
    {
        let state = state.clone();
        use_effect_with((path, *tick), move |(path, _)| {
            if *shown.borrow() != *path || state.value().is_none() {
                state.set(Load::Loading);
            }
            *shown.borrow_mut() = path.clone();
            let path = path.clone();
            let cancelled = Rc::new(Cell::new(false));
            let stop = cancelled.clone();
            spawn_local(async move {
                let result = api::get(&path).await;
                if !cancelled.get() {
                    state.set(match result {
                        Ok(value) => Load::Ready(value.into()),
                        Err(error) => Load::Failed(error),
                    });
                }
            });
            move || stop.set(true)
        });
    }
    let reload = use_callback((), move |(), ()| {
        *count.borrow_mut() += 1;
        tick.set(*count.borrow());
    });
    (state, reload)
}

fn call(element: &HtmlElement, name: &str) {
    if let Ok(method) = Reflect::get(element, &name.into())
        && let Some(method) = method.dyn_ref::<Function>()
    {
        let _ = method.call0(element);
    }
}
/// Sets a style through the CSSOM: the document policy blocks style attributes.
pub fn style(element: &HtmlElement, name: &str, value: f64) {
    if let Ok(style) = Reflect::get(element, &"style".into()) {
        let _ = Reflect::set(&style, &name.into(), &format!("{value}px").into());
    }
}

/// Where a menu opens; `end` aligns its right edge with the point.
#[derive(Clone, Copy, PartialEq)]
pub struct Anchor {
    pub x: f64,
    pub y: f64,
    pub end: bool,
}
fn place(element: &HtmlElement, anchor: Anchor) {
    let size = |value: Result<JsValue, JsValue>| value.ok().and_then(|v| v.as_f64());
    let Some((width, height)) = web_sys::window()
        .and_then(|window| Some((size(window.inner_width())?, size(window.inner_height())?)))
    else {
        return;
    };
    let rect = element.get_bounding_client_rect();
    let left = if anchor.end {
        anchor.x - rect.width()
    } else {
        anchor.x
    };
    style(element, "left", left.min(width - rect.width() - 8.).max(8.));
    style(
        element,
        "top",
        anchor.y.min(height - rect.height() - 8.).max(8.),
    );
}

#[derive(Properties, PartialEq)]
pub struct ModalProps {
    pub label: String,
    #[prop_or_default]
    pub class: Classes,
    /// Escape, backdrop and close button do nothing while a request runs.
    #[prop_or_default]
    pub busy: bool,
    #[prop_or_default]
    pub anchor: Option<Anchor>,
    pub onclose: Callback<()>,
    pub children: Html,
}
/// A native modal dialog: the browser keeps the focus inside and gives it back.
#[component(Modal)]
pub fn modal(props: &ModalProps) -> Html {
    let node = use_node_ref();
    {
        let (node, anchor) = (node.clone(), props.anchor);
        use_effect_with((), move |_| {
            let element = node.cast::<HtmlElement>();
            if let Some(element) = &element {
                call(element, "showModal");
                if let Some(anchor) = anchor {
                    place(element, anchor);
                }
            }
            move || {
                if let Some(element) = element {
                    call(&element, "close");
                }
            }
        });
    }
    {
        // `cancel` and `close` do not bubble, so they are bound to the element itself.
        let (node, busy, onclose) = (node.clone(), props.busy, props.onclose.clone());
        use_effect(move || {
            let listeners = node.cast::<HtmlElement>().map(|element| {
                let close = onclose.clone();
                (
                    EventListener::new_with_options(
                        &element,
                        "cancel",
                        EventListenerOptions::enable_prevent_default(),
                        move |event| {
                            event.prevent_default();
                            if !busy {
                                onclose.emit(());
                            }
                        },
                    ),
                    EventListener::new(&element, "close", move |_| close.emit(())),
                )
            });
            move || drop(listeners)
        });
    }
    let onmousedown = {
        let (node, busy, onclose) = (node.clone(), props.busy, props.onclose.clone());
        Callback::from(move |event: MouseEvent| {
            if !busy && event.target_dyn_into::<Element>() == node.cast::<Element>() {
                event.prevent_default();
                onclose.emit(());
            }
        })
    };
    html! {
        <dialog ref={node} class={classes!("collections-modal", props.class.clone())}
            aria-label={props.label.clone()} {onmousedown}>
            <div class="modal-body">{props.children.clone()}</div>
        </dialog>
    }
}

#[derive(Properties, PartialEq)]
pub struct DialogProps {
    pub title: String,
    #[prop_or_default]
    pub description: String,
    #[prop_or_default]
    pub error: Option<String>,
    #[prop_or_default]
    pub busy: bool,
    #[prop_or_default]
    pub wide: bool,
    pub onclose: Callback<()>,
    pub children: Html,
}
#[component(Dialog)]
pub fn dialog(props: &DialogProps) -> Html {
    html! {
        <Modal label={props.title.clone()} busy={props.busy} onclose={props.onclose.clone()}
            class={classes!(props.wide.then_some("wide"))}>
            <header>
                <div><h2>{&props.title}</h2>
                    if !props.description.is_empty() { <p class="muted">{&props.description}</p> }</div>
                <button type="button" class="icon" aria-label="Schließen" disabled={props.busy}
                    onclick={props.onclose.reform(|_| ())}>{icon("close")}</button>
            </header>
            if let Some(error) = &props.error { <p class="error" role="alert">{error}</p> }
            {props.children.clone()}
        </Modal>
    }
}

#[derive(Properties, PartialEq)]
pub struct SelectProps {
    pub label: String,
    pub value: String,
    pub options: Vec<(String, String)>,
    pub onchange: Callback<String>,
}
/// A select that always shows `value`, even when it changes elsewhere.
#[component(Select)]
pub fn select(props: &SelectProps) -> Html {
    let node = use_node_ref();
    {
        let (node, value) = (node.clone(), props.value.clone());
        use_effect(move || {
            if let Some(select) = node.cast::<HtmlSelectElement>() {
                select.set_value(&value);
            }
        });
    }
    html! {
        <select ref={node} aria-label={props.label.clone()}
            onchange={props.onchange.reform(|event: Event| event.target_unchecked_into::<HtmlSelectElement>().value())}>
            {for props.options.iter().map(|(value, label)| html! {
                <option key={value.clone()} value={value.clone()}>{label}</option>
            })}
        </select>
    }
}
pub fn on_text(callback: impl Fn(String) + 'static) -> Callback<InputEvent> {
    Callback::from(move |event: InputEvent| {
        callback(event.target_unchecked_into::<HtmlInputElement>().value())
    })
}
pub fn on_check(callback: impl Fn(bool) + 'static) -> Callback<Event> {
    Callback::from(move |event: Event| {
        callback(event.target_unchecked_into::<HtmlInputElement>().checked())
    })
}

/// Page numbers to offer; `None` is a gap.
pub fn page_numbers(page: usize, pages: usize) -> Vec<Option<usize>> {
    if pages <= 7 {
        return (1..=pages).map(Some).collect();
    }
    let mut result = vec![Some(1)];
    if page > 3 {
        result.push(None);
    }
    result.extend((page.saturating_sub(1).max(2)..=(page + 1).min(pages - 1)).map(Some));
    if page < pages - 2 {
        result.push(None);
    }
    result.push(Some(pages));
    result
}
pub fn pagination(page: usize, size: usize, total: usize, go: Callback<usize>) -> Html {
    let pages = total.div_ceil(size);
    if pages <= 1 {
        return html! {};
    }
    html! {
        <nav class="pages" aria-label="Seiten">
            <span class="muted">{format!("Zeige {}–{} von {}", (page - 1) * size + 1, (page * size).min(total), number(total))}</span>
            <span class="buttons">
                <button type="button" disabled={page <= 1} onclick={go.reform(move |_| page - 1)}>{"Zurück"}</button>
                {for page_numbers(page, pages).into_iter().map(|entry| match entry {
                    Some(target) => html! {
                        <button type="button" class={classes!((target == page).then_some("primary"))}
                            aria-label={format!("Seite {target}")} aria-current={(target == page).then_some("page")}
                            onclick={go.reform(move |_| target)}>{target}</button>
                    },
                    None => html! { <span class="muted">{"…"}</span> },
                })}
                <button type="button" disabled={page >= pages} onclick={go.reform(move |_| page + 1)}>{"Weiter"}</button>
            </span>
        </nav>
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn formats_like_the_previous_interface() {
        assert_eq!(duration(0.), "—");
        assert_eq!(duration(221_000.), "3:41");
        assert_eq!(duration(3_725_000.), "1:02:05");
        assert_eq!(
            (number(7), number(1234567)),
            ("7".into(), "1.234.567".into())
        );
        assert_eq!((bytes(0.), bytes(1.44e9)), ("0 B".into(), "1,4 GB".into()));
        assert_eq!(
            (age(-5.), age(300.)),
            ("jetzt".into(), "vor 5 Minuten".into())
        );
        assert_eq!(
            (age(86400.), age(f64::NAN)),
            ("gestern".into(), String::new())
        );
    }

    #[test]
    fn previews_distinct_covers_only() {
        let tracks = [
            json!({"id":"1","release_id":"a"}),
            json!({"id":"2","release_id":"a"}),
            json!({"id":"3","release_id":""}),
            json!({"id":"4","release_id":"","cover_url":"c"}),
            json!({"id":"5","release_id":"","cover_url":"c"}),
        ];
        let ids = preview(&tracks);
        assert_eq!(
            ids.iter().map(|t| text(t, "id")).collect::<Vec<_>>(),
            ["1", "3", "4"]
        );
    }

    #[test]
    fn names_artists_and_pages() {
        assert_eq!(artists(&json!({"artists":[" A ","","B"]})), "A · B");
        assert_eq!(artists(&json!({"artists":null,"album_artist":"C"})), "C");
        assert_eq!(page_numbers(1, 3), [Some(1), Some(2), Some(3)]);
        assert_eq!(
            page_numbers(5, 9),
            [Some(1), None, Some(4), Some(5), Some(6), None, Some(9)]
        );
    }
}
