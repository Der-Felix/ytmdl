//! Icons, covers and the loading, empty and error states.
use super::format::s;
use crate::api::encode;
use serde_json::Value;
use wasm_bindgen::{JsCast, JsValue};
use yew::prelude::*;

/// Lucide outlines (ISC), drawn on a 24 px grid.
pub fn icon(name: &str) -> Html {
    let paths: &[&str] = match name {
        "play" => {
            &["M5 5a2 2 0 0 1 3.008-1.728l11.997 6.998a2 2 0 0 1 .003 3.458l-12 7A2 2 0 0 1 5 19z"]
        }
        "shuffle" => &[
            "m18 14 4 4-4 4",
            "m18 2 4 4-4 4",
            "M2 18h1.973a4 4 0 0 0 3.3-1.7l5.454-8.6a4 4 0 0 1 3.3-1.7H22",
            "M2 6h1.972a4 4 0 0 1 3.6 2.2",
            "M22 18h-6.041a4 4 0 0 1-3.3-1.8l-.359-.45",
        ],
        "pause" => &["M7 4h3v16H7z", "M14 4h3v16h-3z"],
        "next" => &[
            "M16 5H3",
            "M16 12H3",
            "M9 19H3",
            "m16 16-3 3 3 3",
            "M21 5v12a2 2 0 0 1-2 2h-6",
        ],
        "queue" => &["M16 5H3", "M11 12H3", "M16 19H3", "M18 9v6", "M21 12h-6"],
        "playlist" => &[
            "M16 5H3",
            "M11 12H3",
            "M11 19H3",
            "M21 16V5",
            "M21 16a3 3 0 1 1-6 0a3 3 0 1 1 6 0",
        ],
        "more" => &["M5 12h.01", "M12 12h.01", "M19 12h.01"],
        "heart" => &[
            "M2 9.5a5.5 5.5 0 0 1 9.591-3.676.56.56 0 0 0 .818 0A5.49 5.49 0 0 1 22 9.5c0 2.29-1.5 4-3 5.5l-5.492 5.313a2 2 0 0 1-3 .019L5 15c-1.5-1.5-3-3.2-3-5.5",
        ],
        "left" => &["m12 19-7-7 7-7", "M19 12H5"],
        "right" => &["M5 12h14", "m12 5 7 7-7 7"],
        "up" => &["m5 12 7-7 7 7", "M12 19V5"],
        "down" => &["M12 5v14", "m19 12-7 7-7-7"],
        "disc" => &[
            "M22 12a10 10 0 1 1-20 0a10 10 0 1 1 20 0",
            "M6 12c0-1.7.7-3.2 1.8-4.2",
            "M14 12a2 2 0 1 1-4 0a2 2 0 1 1 4 0",
            "M18 12c0 1.7-.7 3.2-1.8 4.2",
        ],
        "sparkles" => &[
            "M11.017 2.814a1 1 0 0 1 1.966 0l1.051 5.558a2 2 0 0 0 1.594 1.594l5.558 1.051a1 1 0 0 1 0 1.966l-5.558 1.051a2 2 0 0 0-1.594 1.594l-1.051 5.558a1 1 0 0 1-1.966 0l-1.051-5.558a2 2 0 0 0-1.594-1.594l-5.558-1.051a1 1 0 0 1 0-1.966l5.558-1.051a2 2 0 0 0 1.594-1.594z",
            "M20 2v4",
            "M22 4h-4",
        ],
        "headphones" => &[
            "M3 14h3a2 2 0 0 1 2 2v3a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-7a9 9 0 0 1 18 0v7a2 2 0 0 1-2 2h-1a2 2 0 0 1-2-2v-3a2 2 0 0 1 2-2h3",
        ],
        "radio" => &[
            "M16.247 7.761a6 6 0 0 1 0 8.478",
            "M19.075 4.933a10 10 0 0 1 0 14.134",
            "M4.925 19.067a10 10 0 0 1 0-14.134",
            "M7.753 16.239a6 6 0 0 1 0-8.478",
            "M14 12a2 2 0 1 1-4 0a2 2 0 1 1 4 0",
        ],
        "artist" => &[
            "M17 8a5 5 0 1 1-10 0a5 5 0 1 1 10 0",
            "M20 21a8 8 0 0 0-16 0",
        ],
        "info" => &[
            "M22 12a10 10 0 1 1-20 0a10 10 0 1 1 20 0",
            "M12 16v-4",
            "M12 8h.01",
        ],
        "download" => &[
            "M12 15V3",
            "M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4",
            "m7 10 5 5 5-5",
        ],
        "plus" => &["M5 12h14", "M12 5v14"],
        "busy" => &["M21 12a9 9 0 1 1-6.219-8.56"],
        _ => &[],
    };
    html! {
        <svg class={classes!("listen-icon", format!("i-{name}"))} viewBox="0 0 24 24" aria-hidden="true">
            { for paths.iter().map(|d| html! { <path d={*d} /> }) }
        </svg>
    }
}

pub fn release_cover(id: &str, hash: &str) -> String {
    let url = format!("/api/v1/library/releases/{}/cover/384", encode(id));
    if hash.is_empty() {
        url
    } else {
        format!("{url}?v={}", encode(hash))
    }
}
pub fn artwork(track_id: &str) -> String {
    format!("/api/v1/library/tracks/{}/artwork", encode(track_id))
}
/// A track shows its release's cover, so an album loads one image.
pub fn track_cover(track: &Value) -> String {
    match s(track, "release_id") {
        "" => artwork(s(track, "id")),
        release => release_cover(release, s(track, "cover_hash")),
    }
}

#[derive(Properties, PartialEq)]
pub struct CoverProps {
    pub src: String,
    /// Tried when the local cover is missing.
    #[prop_or_default]
    pub fallback: String,
}
#[component(Cover)]
pub fn cover(props: &CoverProps) -> Html {
    let failed = use_state(|| (String::new(), 0));
    let attempt = if failed.0 == props.src { failed.1 } else { 0 };
    let src = [&props.src, &props.fallback]
        .into_iter()
        .filter(|u| !u.is_empty())
        .nth(attempt)
        .cloned();
    let onerror = {
        let of = props.src.clone();
        Callback::from(move |_: Event| failed.set((of.clone(), attempt + 1)))
    };
    html! {
        <span class="listen-cover">
            if let Some(src) = src {
                <img {src} alt="" loading="lazy" decoding="async" {onerror} />
            } else {
                { icon("disc") }
            }
        </span>
    }
}

pub fn empty(name: &str, title: &str, text: &str, action: Html) -> Html {
    html! {
        <div class="card listen-empty">
            <span class="listen-badge">{ icon(name) }</span>
            <p class="listen-empty-title">{ title }</p>
            <p class="muted">{ text }</p>
            { action }
        </div>
    }
}

pub fn failure(title: &str, message: &str, retry: &Callback<()>) -> Html {
    let onclick = retry.reform(|_: MouseEvent| ());
    html! {
        <div class="card listen-failure" role="alert">
            <div>
                <p class="listen-empty-title">{ title }</p>
                <p class="muted">{ message }</p>
            </div>
            <button type="button" {onclick}>{ "Erneut versuchen" }</button>
        </div>
    }
}

/// Placeholder tiles or rows; `class` is the grid the content will use.
pub fn skeleton(label: &str, class: &'static str, count: usize) -> Html {
    html! {
        <div role="status">
            <span class="listen-sr">{ label }</span>
            <div class={classes!(class, "listen-skeleton")} aria-hidden="true">
                { for (0..count).map(|_| html! { <i /> }) }
            </div>
        </div>
    }
}

/// Calls a DOM method web-sys has no enabled binding for.
pub fn call(target: &JsValue, method: &str) {
    if let Ok(f) = js_sys::Reflect::get(target, &method.into())
        && let Some(f) = f.dyn_ref::<js_sys::Function>()
    {
        let _ = f.call0(target);
    }
}
