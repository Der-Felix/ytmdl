//! The download area: /search, /discover, /artists/:id, /releases/:id and
//! /downloads, ported from frontend/src/pages.

mod catalog;
mod home;
mod icons;
mod jobs;
mod live;
mod problems;
mod ui;
mod util;

use gloo_timers::callback::Timeout;
use wasm_bindgen::JsValue;
use yew::prelude::*;

use catalog::{Artist, Discover, Release};
use home::DownloadHome;
use jobs::JobsPage;
use ui::Toast;

/// Like api::navigate, but without a history entry of its own.
fn replace(to: &str) {
    if let Some(window) = web_sys::window()
        && let Ok(history) = window.history()
    {
        let state = history.state().unwrap_or(JsValue::NULL);
        if history.replace_state_with_url(&state, "", Some(to)).is_ok()
            && let Ok(event) = web_sys::Event::new("popstate")
        {
            let _ = window.dispatch_event(&event);
        }
    }
}

/// Names the tab after the artist or release once it is known.
fn set_title(name: Option<&str>) {
    if let Some(name) = name.filter(|name| !name.trim().is_empty())
        && let Some(document) = web_sys::window().and_then(|window| window.document())
    {
        document.set_title(&format!("{} · YTMDL", name.trim()));
    }
}

fn decode(segment: &str) -> String {
    js_sys::decode_uri_component(segment).map_or_else(|_| segment.to_owned(), String::from)
}

#[component(Downloads)]
pub fn downloads(props: &crate::PageProps) -> Html {
    let toast = use_state_eq(|| None::<(String, String)>);
    let show = {
        let toast = toast.setter();
        use_memo((), move |()| {
            Toast(Callback::from(move |message| toast.set(Some(message))))
        })
    };
    {
        let hide = toast.setter();
        use_effect_with((*toast).clone(), move |message| {
            let timer = message
                .is_some()
                .then(|| Timeout::new(8000, move || hide.set(None)));
            move || drop(timer)
        });
    }

    let (path, query) = props.path.split_once('?').unwrap_or((&props.path, ""));
    let param = |name: &str| {
        url::form_urlencoded::parse(query.as_bytes())
            .find(|(key, _)| key == name)
            .map_or_else(String::new, |(_, value)| value.into_owned())
    };
    let segments: Vec<_> = path
        .split('/')
        .filter(|segment| !segment.is_empty())
        .collect();
    let admin = props.admin;
    // Keyed by address, so one artist's state never shows up under the next.
    let page = match segments[..] {
        ["search" | "dashboard"] => html! { <DownloadHome /> },
        ["discover"] => html! { <Discover query={param("q")} /> },
        ["artists", id] => html! {
            <Artist key={format!("{id}?{query}")} id={decode(id)} provider={param("provider")} {admin} />
        },
        ["releases", id] => html! {
            <Release key={format!("{id}?{query}")} id={decode(id)} provider={param("provider")} {admin} />
        },
        ["downloads"] | ["downloads", _] => html! {
            <JobsPage id={segments.get(1).map(|id| decode(id))} view={param("view")} priority={param("priority")}
                page={param("page").parse().unwrap_or(1)} {admin} />
        },
        _ => html! { <crate::errors::Fault failure={crate::errors::missing_page()}/> },
    };
    let close = {
        let toast = toast.setter();
        move |_: MouseEvent| toast.set(None)
    };
    html! {
        <ContextProvider<Toast> context={(*show).clone()}>
            <div class="page dl">
                {page}
                if let Some((title, text)) = &*toast {
                    <div class="dl-toast" role="alert">
                        <div class="dl-grow"><b>{title.clone()}</b><p>{text.clone()}</p></div>
                        <button type="button" class="dl-btn icon small" aria-label="Meldung schließen" onclick={close}>{icons::icon("x")}</button>
                    </div>
                }
            </div>
        </ContextProvider<Toast>>
    }
}
