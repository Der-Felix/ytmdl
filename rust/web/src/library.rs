//! The library: lists of albums, titles and artists, their detail pages and
//! the tools and maintenance around them.
mod detail;
mod duplicates;
mod lists;
mod maintenance;
mod search;
mod tools;
mod tracks;
mod ui;
mod util;
mod virtual_list;
mod windowed;

use crate::api;
use gloo_events::EventListener;
use gloo_timers::callback::Timeout;
use serde_json::Value;
use std::{collections::HashSet, rc::Rc};
use ui::*;
use util::*;
use yew::prelude::*;

#[component(Library)]
pub fn library(props: &crate::PageProps) -> Html {
    let favorites = use_state(|| Rc::new(HashSet::<String>::new()));
    // Changes are made here, so that two quick clicks both count.
    let marked = use_mut_ref(HashSet::<String>::new);
    {
        let (marked, favorites) = (marked.clone(), favorites.clone());
        use_effect_with((), move |_| {
            let listener = api::favorite_updates(move |id, on| {
                let mut set = marked.borrow_mut();
                let changed = if on { set.insert(id) } else { set.remove(&id) };
                if changed {
                    favorites.set(Rc::new(set.clone()));
                }
            });
            move || drop(listener)
        });
    }
    let menu = use_state(|| None::<MenuRequest>);
    let playlist = use_state(|| None::<Vec<Item>>);
    let toast = use_state(|| None::<(bool, String)>);
    let player = use_state_eq(|| Rc::new(crate::player::now_playing()));
    {
        let (player, favorites, marked) = (player.clone(), favorites.clone(), marked.clone());
        use_effect_with((), move |_| {
            let listener = EventListener::new(&win(), "player-change", move |_| {
                player.set(Rc::new(crate::player::now_playing()))
            });
            wasm_bindgen_futures::spawn_local(async move {
                if let Ok(ids) = api::get("/favorites/ids").await {
                    let ids: HashSet<String> = ids
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_str)
                        .map(String::from)
                        .collect();
                    marked.replace(ids.clone());
                    favorites.set(Rc::new(ids));
                }
            });
            move || drop(listener)
        });
    }
    {
        let toast = toast.clone();
        use_effect_with((*toast).clone(), move |text| {
            let timer = text.as_ref().map(|(failed, _)| {
                Timeout::new(if *failed { 9000 } else { 5000 }, move || toast.set(None))
            });
            move || drop(timer)
        });
    }
    let say = use_callback((), {
        let toast = toast.setter();
        move |text: (bool, String), ()| toast.set(Some(text))
    });
    let favorite = use_callback((), {
        let (favorites, marked, say) = (favorites.setter(), marked.clone(), say.clone());
        move |id: String, ()| {
            let flip = {
                let (favorites, marked) = (favorites.clone(), marked.clone());
                move |id: &str, on: bool| {
                    let mut all = marked.borrow_mut();
                    if on {
                        all.insert(id.to_owned())
                    } else {
                        all.remove(id)
                    };
                    favorites.set(Rc::new(all.clone()));
                }
            };
            let on = !marked.borrow().contains(&id);
            flip(&id, on);
            let say = say.clone();
            wasm_bindgen_futures::spawn_local(async move {
                let method = if on { "PUT" } else { "DELETE" };
                if let Err(e) =
                    api::request(method, &format!("/favorites/{}", api::encode(&id)), None).await
                {
                    flip(&id, !on);
                    say.emit((
                        true,
                        format!(
                            "Favorit konnte nicht {} werden: {e}",
                            if on { "gespeichert" } else { "entfernt" }
                        ),
                    ));
                }
            });
        }
    });
    let ctx = Ctx {
        admin: props.admin,
        user: or(s(&props.user, "id"), "default").to_owned().into(),
        favorites: (*favorites).clone(),
        favorite,
        menu: use_callback((), {
            let menu = menu.setter();
            move |x, ()| menu.set(Some(x))
        }),
        playlist: use_callback((), {
            let playlist = playlist.setter();
            move |x, ()| playlist.set(Some(x))
        }),
        toast: say,
        player: (*player).clone(),
    };
    let path = props.path.split(['?', '#']).next().unwrap_or_default();
    let decode = |id: &str| {
        let id = id.trim_end_matches('/');
        js_sys::decode_uri_component(id).map_or_else(|_| id.to_owned(), String::from)
    };
    let page = if let Some(id) = path.strip_prefix("/library/artists/") {
        let id = decode(id);
        html! {<detail::ArtistPage key={format!("artist-{id}")} id={id.clone()}/>}
    } else if let Some(id) = path.strip_prefix("/library/releases/") {
        let id = decode(id);
        html! {<detail::ReleasePage key={format!("release-{id}")} id={id.clone()}/>}
    } else {
        html! {<lists::ListPage key="lists" path={props.path.clone()}/>}
    };
    html! {<ContextProvider<Ctx> context={ctx}><div class="page lib">
        {page}
        if let Some(request) = &*menu {<tracks::TrackMenu request={request.clone()} close={let m = menu.clone(); Callback::from(move |()| m.set(None))}/>}
        if let Some(chosen) = &*playlist {<tracks::PlaylistDialog tracks={chosen.clone()} close={let p = playlist.clone(); Callback::from(move |()| p.set(None))}/>}
        <div class="lib-toast" role="status" aria-live="polite">if let Some((failed, text)) = &*toast {
            <div class={failed.then_some("failed")}><span>{text}</span><button type="button" class="lib-b icon quiet" aria-label="Meldung schließen" onclick={let t = toast.clone(); click(move || t.set(None))}>{icon("x")}</button></div>
        }</div>
    </div></ContextProvider<Ctx>>}
}
