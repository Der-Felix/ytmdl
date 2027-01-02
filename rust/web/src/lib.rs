pub mod api;
use yew::prelude::*;
#[derive(Properties, Clone, PartialEq)]
pub struct PageProps {
    pub path: String,
    pub user: serde_json::Value,
    pub admin: bool,
}
mod account;
mod collections;
mod downloads;
pub mod errors;
mod library;
mod listen;
mod login;
pub mod offline;
pub mod player;
mod range;
mod settings;
mod subscriptions;

use gloo_events::EventListener;
use serde_json::{Value, json};
use wasm_bindgen::{JsCast, prelude::*};
use wasm_bindgen_futures::spawn_local;
use web_sys::{Element, Window};

fn window() -> Window {
    web_sys::window().expect("browser window")
}
fn location() -> String {
    let l = window().location();
    format!(
        "{}{}",
        l.pathname().unwrap_or_default(),
        l.search().unwrap_or_default()
    )
}
fn area(path: &str) -> Option<&'static str> {
    match path.split('/').nth(1)? {
        "listen" | "player" | "library" | "playlists" | "mixes" | "favorites" | "offline" => {
            Some("listen")
        }
        "search" | "discover" | "artists" | "releases" | "downloads" | "subscriptions" => {
            Some("download")
        }
        _ => None,
    }
}
/// The title of an address without its own navigation entry.
fn untitled(path: &str) -> &'static str {
    match path.split('/').nth(1) {
        Some("" | "login" | "dashboard" | "settings") => "Musik",
        Some("error") => "Fehler",
        _ if area(path).is_some() => "Musik",
        _ => "Seite nicht gefunden",
    }
}
fn section(path: &str) -> &str {
    path.split('?').next().unwrap_or("/")
}
fn start() -> String {
    let saved = window()
        .local_storage()
        .ok()
        .flatten()
        .and_then(|s| s.get_item("ytmdl.area").ok().flatten());
    if saved.as_deref() == Some("download") {
        "/search"
    } else {
        "/listen"
    }
    .into()
}
fn on_link(event: MouseEvent) {
    if event.default_prevented()
        || event.button() != 0
        || event.meta_key()
        || event.ctrl_key()
        || event.shift_key()
        || event.alt_key()
    {
        return;
    }
    let Some(node) = event
        .target()
        .and_then(|target| target.dyn_into::<Element>().ok())
    else {
        return;
    };
    let Ok(Some(link)) = node.closest("a[href]") else {
        return;
    };
    if link.has_attribute("target") || link.has_attribute("download") {
        return;
    }
    if let Some(path) = link.get_attribute("href")
        && path.starts_with('/')
        && !path.starts_with("//")
        && !path.starts_with("/api/")
        && !path.contains('#')
    {
        event.prevent_default();
        api::navigate(&path);
    }
}
#[derive(Clone, PartialEq)]
enum Session {
    Loading,
    Ready(Value),
    Failed(errors::Failure),
}
#[component(App)]
fn app() -> Html {
    let path = use_state_eq(location);
    let session = use_state_eq(|| Session::Loading);
    let generation = use_mut_ref(|| 0u64);
    let refresh = {
        let generation = generation.clone();
        let session = session.clone();
        Callback::from(move |_: ()| {
            *generation.borrow_mut() += 1;
            let number = *generation.borrow();
            let (generation, session) = (generation.clone(), session.clone());
            spawn_local(async move {
                let result = api::session().await;
                if *generation.borrow() == number {
                    session.set(match result {
                        Ok(data) => Session::Ready(data),
                        Err(e) => Session::Failed(e),
                    });
                }
            });
        })
    };
    {
        let path = path.clone();
        let refresh = refresh.clone();
        let session = session.clone();
        let generation = generation.clone();
        use_effect_with((), move |_| {
            let w = window();
            refresh.emit(());
            let listeners = [
                EventListener::new(&w, "popstate", move |_| path.set(location())),
                EventListener::new(&w, "refresh-user", move |_| refresh.emit(())),
                EventListener::new(&w, "signed-out", move |_| {
                    *generation.borrow_mut() += 1;
                    session.set(Session::Ready(json!({"authenticated":false})));
                }),
            ];
            move || drop(listeners)
        });
    }
    let status = match &*session {
        Session::Ready(value) => value,
        _ => &Value::Null,
    };
    let user = status["user"].clone();
    let admin = user["role"] == "admin";
    let signed =
        status["authenticated"] == true && user.is_object() && status["setup_required"] != true;
    let requested = section(&path);
    let route = if signed && matches!(requested, "/" | "/login") {
        start()
    } else {
        (*path).clone()
    };
    {
        use_effect_with(section(&route).to_owned(), move |route| {
            let w = window();
            if let Some(s) = w.local_storage().ok().flatten()
                && let Some(a) = area(section(route))
            {
                let _ = s.set_item("ytmdl.area", a);
            }
            if let Some(doc) = w.document() {
                if let Some(el) = doc.get_element_by_id("main") {
                    el.set_scroll_top(0);
                }
                let title = nav()
                    .find(|(to, _)| active(section(route), to))
                    .map_or_else(|| untitled(section(route)), |(_, label)| label);
                doc.set_title(&format!("{title} · YTMDL"));
            }
        });
    }
    let retry = {
        let (refresh, session) = (refresh.clone(), session.clone());
        Callback::from(move |_: ()| {
            // Otherwise a repeated failure would look as if nothing had happened.
            session.set(Session::Loading);
            refresh.emit(());
        })
    };
    let done = {
        let session = session.clone();
        Callback::from(move |user: Value| {
            if user["id"].is_string() {
                session.set(Session::Ready(json!({"authenticated":true,"user":user})))
            } else {
                refresh.emit(())
            }
        })
    };
    let view = if let Some(failure) = errors::route(requested) {
        html! {<main class="entry"><errors::Fault {failure}/></main>}
    } else if requested == "/offline" {
        html! {<main id="main"><offline::Offline path={route} {admin} {user}/></main>}
    } else if signed {
        html! {<Shell path={route} {admin} {user}/>}
    } else {
        match &*session {
            Session::Ready(state) => {
                html! {<login::Login setup={state["setup_required"]==true} {done}/>}
            }
            Session::Loading => {
                html! {<main class="entry" role="status">{"Bibliothek wird geladen …"}</main>}
            }
            Session::Failed(failure) => {
                html! {<main class="entry"><errors::Fault failure={failure.clone()} {retry}/></main>}
            }
        }
    };
    html! {<div id="app" onclick={on_link}>{view}</div>}
}

fn nav() -> impl Iterator<Item = (&'static str, &'static str)> {
    [
        ("/listen", "Startseite"),
        ("/mixes", "Für dich"),
        ("/library", "Bibliothek"),
        ("/favorites", "Favoriten"),
        ("/playlists", "Playlists"),
        ("/player", "Wiedergabe"),
        ("/offline", "Offline"),
        ("/search", "Suche"),
        ("/downloads", "Downloads"),
        ("/subscriptions", "Abonnements"),
        ("/settings/server", "Einstellungen"),
        ("/users", "Benutzer"),
        ("/profile", "Profil"),
    ]
    .into_iter()
}
fn active(route: &str, to: &str) -> bool {
    route == to
        || route.strip_prefix(to).is_some_and(|s| s.starts_with('/'))
        || to == "/search"
            && matches!(
                route.split('/').nth(1),
                Some("artists" | "releases" | "discover")
            )
}
#[component(Shell)]
fn shell(props: &PageProps) -> Html {
    let error = use_state(String::new);
    let logout = {
        let error = error.clone();
        Callback::from(move |_: MouseEvent| {
            let error = error.clone();
            spawn_local(async move {
                match api::request("POST", "/auth/logout", None).await {
                    Ok(_) => {
                        let _ = window().location().replace("/login");
                    }
                    Err(e) => error.set(e),
                }
            });
        })
    };
    let route = section(&props.path);
    let menu = use_state_eq(|| false);
    let menu_button = use_node_ref();
    let toggle = {
        let menu = menu.clone();
        let button = menu_button.clone();
        Callback::from(move |_| {
            // WebKit does not focus a button on pointer activation. Keep Escape
            // and the next Tab inside the newly opened navigation.
            if !*menu && let Some(el) = button.cast::<web_sys::HtmlElement>() {
                let _ = el.focus();
            }
            menu.set(!*menu)
        })
    };
    let close = {
        let menu = menu.clone();
        Callback::from(move |_: MouseEvent| menu.set(false))
    };
    let escape = {
        let menu = menu.clone();
        let button = menu_button.clone();
        Callback::from(move |e: KeyboardEvent| {
            if *menu && e.key() == "Escape" {
                menu.set(false);
                if let Some(button) = button.cast::<web_sys::HtmlElement>() {
                    let _ = button.focus();
                }
            }
        })
    };
    {
        let menu = menu.clone();
        use_effect_with(route.to_owned(), move |_| menu.set(false));
    }
    let username = props.user["display_name"]
        .as_str()
        .filter(|v| !v.is_empty())
        .or_else(|| props.user["username"].as_str())
        .unwrap_or("Profil");
    let links = |tools: bool| {
        nav().enumerate()
        .filter(move |(i, _)| matches!(i, 5 | 6 | 10 | 11) == tools && *i != 12)
        .filter(|(_, (to, _))| props.admin || !matches!(*to, "/users" | "/settings/server"))
        .map(move |(i, (to, label))| html! {<>
            if i == 7 { <span class="nav-group">{"Verwalten"}</span> }
            <a href={to} title={label} aria-label={label} aria-current={active(route,to).then_some("page")}>
                {icon(i)}<span>{label}</span>
            </a>
        </>})
    };
    let player_back = use_mut_ref(|| "/".to_owned());
    if route != "/player" {
        player_back.replace(props.path.clone());
    }
    let screen = match route.split('/').nth(1).unwrap_or_default() {
        "subscriptions" => html! {<subscriptions::Subscriptions ..props.clone()/>},
        "users" if props.admin => html! {<account::Account ..props.clone()/>},
        "profile" => html! {<account::Account ..props.clone()/>},

        "settings" if props.admin => html! {<settings::Settings ..props.clone()/>},
        "dashboard" | "search" | "downloads" | "discover" | "artists" | "releases" => {
            html! {<downloads::Downloads ..props.clone()/>}
        }
        "library" => html! {<library::Library ..props.clone()/>},
        "playlists" | "favorites" => html! {<collections::Collections ..props.clone()/>},
        "listen" | "mixes" => html! {<listen::Listen ..props.clone()/>},
        "player" => {
            let query = props.path.split_once('?').map_or("", |(_, query)| query);
            html! {<player::full::Full query={query.to_owned()} back={player_back.borrow().clone()} />}
        }
        _ => {
            html! {<div class="page"><errors::Fault failure={errors::missing_page()}/></div>}
        }
    };
    html! {<div class="shell">
        <aside class="rail" onkeydown={escape}>
            <a href="/" class="brand" onclick={close.clone()}><img src="/logo-mark.png" alt=""/>{"YTMDL"}</a>
            <div class="rail-shortcuts">
                {for [2,8,9].into_iter().map(|i| {
                    let (to,label) = nav().nth(i).unwrap();
                    html! {<a href={to} aria-label={label} title={label} onclick={close.clone()} aria-current={active(route,to).then_some("page")}>{icon(i)}</a>}
                })}
            </div>
            <button type="button" class="rail-toggle" ref={menu_button} aria-controls="navigation" aria-expanded={menu.to_string()} onclick={toggle}>
                {if *menu { "Schließen" } else { "Menü" }}
                <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" aria-hidden="true">
                    <path d={if *menu {"M6 6L18 18M6 18L18 6"} else {"M3 5H21M3 12H21M3 19H21"}}/>
                </svg>
            </button>
            <nav id="navigation" class={classes!((*menu).then_some("open"))} aria-label="Hauptmenü" onclick={close}>
                <div class="rail-main">{for links(false)}</div>
                <div class="rail-tools">{for links(true)}</div>
                <div class="identity"><a href="/profile" title="Profil" aria-current={active(route,"/profile").then_some("page")}>{icon(12)}<span>{username}</span></a><button type="button" title="Abmelden" aria-label="Abmelden" onclick={logout}>{icon(13)}</button></div>
            </nav>
        </aside>
        <main id="main" tabindex="-1">
            if !error.is_empty(){<div class="error" role="alert">{(*error).clone()}</div>}
            {screen}
        </main>
        <player::Player ..props.clone()/>
    </div>}
}
fn icon(i: usize) -> Html {
    let d = [
        "M3 10 12 3 21 10V21H15V14H9V21H3Z",
        "M3 12H5M8 6V18M12 3V21M16 7V17M19 12H21",
        "M4 4V20M9 4V20M14 4L20 20",
        "M12 21 4 13C-2 6 6 0 12 7 18 0 26 6 20 13Z",
        "M3 5H21M3 11H13M3 17H10M17 11V20L22 15Z",
        "M6 3V21L21 12Z",
        "M5 3H19V21H5ZM10 17H14",
        "M17 10A7 7 0 1 1 3 10 7 7 0 1 1 17 10M15 15 21 21",
        "M12 3V16M6 10 12 16 18 10M4 18V21H20V18",
        "M3 3H18V18H3ZM7 7H14M7 11H12M7 21H21V7",
        "M3 7H9M13 7H21M3 17H14M18 17H21M9 4V10M15 14V20",
        "M15 7A4 4 0 1 1 7 7 4 4 0 1 1 15 7M3 21C3 11 19 11 19 21M18 4Q23 8 18 11",
        "M16 7A4 4 0 1 1 8 7 4 4 0 1 1 16 7M4 21C4 11 20 11 20 21",
        "M10 4H4V20H10M9 12H22M17 7 22 12 17 17",
    ][i];
    html! {<svg width="19" height="19" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path {d}/></svg>}
}
#[wasm_bindgen(start)]
pub fn start_app() {
    yew::Renderer::<App>::new().render();
}
