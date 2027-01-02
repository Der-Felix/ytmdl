use super::{
    Ctx,
    rules::PlaylistForm,
    ui::{
        Load, Select, artwork, duration, empty, failure, icon, list, matches, num, number, on_text,
        pagination, preview, since, skeleton, text, use_load,
    },
};
use crate::{api, player};
use serde_json::Value;
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet, VecDeque},
    rc::Rc,
};
use wasm_bindgen_futures::spawn_local;
use yew::prelude::*;

const PAGE: usize = 12;

#[derive(Default)]
struct Previews(HashMap<String, Vec<Value>>);
impl Reducible for Previews {
    type Action = (String, Vec<Value>);
    fn reduce(self: Rc<Self>, (id, tracks): Self::Action) -> Rc<Self> {
        let mut next = self.0.clone();
        next.insert(id, tracks);
        Previews(next).into()
    }
}

fn by_name(a: &Value, b: &Value) -> std::cmp::Ordering {
    js_sys::JsString::from(text(a, "name"))
        .locale_compare(
            text(b, "name"),
            &js_sys::Array::of1(&"de".into()),
            &js_sys::Object::new(),
        )
        .cmp(&0)
}

#[component(Playlists)]
pub fn playlists() -> Html {
    let ctx = use_context::<Ctx>().expect("collections context");
    let (state, reload) = use_load("/playlists".into());
    let query = use_state(String::new);
    let sort = use_state(|| "recent".to_owned());
    let page = use_state(|| 1usize);
    let creating = use_state(|| false);
    let playing = use_state(|| None::<String>);
    let previews = use_reducer(Previews::default);
    let requested = use_mut_ref(HashSet::<String>::new);

    let value = state.value();
    let all = value.as_deref().map(list).unwrap_or_default();
    let mut found = all
        .iter()
        .filter(|playlist| {
            let words = format!(
                "{} {}",
                text(playlist, "name"),
                text(playlist, "description")
            );
            matches(&words, &query)
        })
        .collect::<Vec<_>>();
    if *sort == "name" {
        found.sort_by(|a, b| by_name(a, b));
    }
    let visible = found.iter().skip((*page - 1) * PAGE).take(PAGE);
    {
        // The list has no covers, so the shown playlists are read one by one: three at a
        // time, once per change of a playlist, and only four tracks are kept of each.
        let wanted = visible
            .clone()
            .filter(|playlist| num(playlist, "track_count") > 0.)
            .map(|playlist| {
                (
                    text(playlist, "id").to_owned(),
                    text(playlist, "updated_at").to_owned(),
                )
            })
            .collect::<Vec<_>>();
        let previews = previews.dispatcher();
        use_effect_with(wanted, move |wanted| {
            let queue = Rc::new(RefCell::new(VecDeque::from(wanted.clone())));
            let stopped = Rc::new(Cell::new(false));
            for _ in 0..3 {
                let (queue, stopped) = (queue.clone(), stopped.clone());
                let (requested, previews) = (requested.clone(), previews.clone());
                spawn_local(async move {
                    while !stopped.get() {
                        let Some(entry) = queue.borrow_mut().pop_front() else {
                            break;
                        };
                        let key = format!("{}:{}", entry.0, entry.1);
                        if !requested.borrow_mut().insert(key.clone()) {
                            continue;
                        }
                        match api::get(&format!("/playlists/{}", api::encode(&entry.0))).await {
                            Ok(detail) => {
                                previews.dispatch((entry.0, preview(list(&detail["tracks"]))))
                            }
                            // Retried later; the placeholder stays meanwhile.
                            Err(_) => {
                                requested.borrow_mut().remove(&key);
                            }
                        }
                    }
                });
            }
            move || stopped.set(true)
        });
    }

    let play = {
        let (ctx, playing) = (ctx.clone(), playing.clone());
        Callback::from(move |id: String| {
            let (ctx, playing) = (ctx.clone(), playing.clone());
            playing.set(Some(id.clone()));
            spawn_local(async move {
                match api::get(&format!("/playlists/{}", api::encode(&id))).await {
                    Ok(mut detail) => {
                        if let Value::Array(tracks) = detail["tracks"].take()
                            && !tracks.is_empty()
                        {
                            player::play(tracks, 0);
                        }
                    }
                    Err(error) => ctx.failure("Playlist konnte nicht geladen werden", error),
                }
                playing.set(None);
            });
        })
    };
    let create = {
        let creating = creating.clone();
        Callback::from(move |_: MouseEvent| creating.set(true))
    };
    let card = |playlist: &&Value| {
        let (id, name) = (
            text(playlist, "id").to_owned(),
            text(playlist, "name").to_owned(),
        );
        let href = format!("/playlists/{}", api::encode(&id));
        let count = num(playlist, "track_count");
        let covers = previews.0.get(&id).map(Vec::as_slice).unwrap_or_default();
        let busy = playing.as_deref() == Some(id.as_str());
        html! {
            <article key={id.clone()} class="tile">
                <a {href}>
                    {artwork(covers, format!("Cover der Playlist {name}"), "list")}
                    <h2>{&name}</h2>
                    <p class="muted">{format!("{count} Titel · {}", duration(num(playlist, "duration_ms")))}</p>
                    if !playlist["smart_rules"].is_null() { <span class="kind">{"Intelligente Playlist"}</span> }
                    if !text(playlist, "description").is_empty() { <p class="muted clamp">{text(playlist, "description")}</p> }
                </a>
                <footer>
                    <span class="muted">{since(text(playlist, "updated_at"))}</span>
                    <button type="button" aria-label={format!("{name} abspielen")} disabled={count == 0. || playing.is_some()}
                        onclick={play.reform(move |_| id.clone())}>{icon("play")}{if busy { "Lädt …" } else { "Abspielen" }}</button>
                </footer>
            </article>
        }
    };
    let set_query = |value: String| {
        let (query, page) = (query.clone(), page.clone());
        move || {
            query.set(value.clone());
            page.set(1);
        }
    };
    let on_query = {
        let (query, page) = (query.clone(), page.clone());
        on_text(move |value| {
            query.set(value);
            page.set(1);
        })
    };
    let on_sort = {
        let (sort, page) = (sort.clone(), page.clone());
        Callback::from(move |value| {
            sort.set(value);
            page.set(1);
        })
    };
    let count = found.len();
    html! {
        <>
            <header class="head">
                <div><h1>{icon("list")}{"Playlists"}</h1><p class="muted">{"Deine persönlichen Wiedergabelisten"}</p></div>
                <button type="button" class="primary" onclick={create.clone()}>{icon("plus")}{"Neue Playlist"}</button>
            </header>
            {match &*state {
                Load::Loading => skeleton("Playlists werden geladen", 8, "tiles"),
                Load::Failed(message) => failure(message, reload),
                Load::Ready(_) if all.is_empty() => empty(
                    "Keine Playlists vorhanden",
                    "Erstelle deine erste Playlist, um deine Lieblingstitel individuell zu organisieren.",
                    html! { <button type="button" class="primary" onclick={create}>{icon("plus")}{"Playlist erstellen"}</button> },
                ),
                Load::Ready(_) => html! {
                    <>
                        <div class="tools">
                            <input type="search" aria-label="Playlists durchsuchen" placeholder="Deine Playlists durchsuchen …"
                                value={(*query).clone()} oninput={on_query} />
                            <Select label="Playlists sortieren" value={(*sort).clone()} onchange={on_sort} options={vec![
                                ("recent".to_owned(), "Zuletzt geändert".to_owned()), ("name".to_owned(), "Name A–Z".to_owned())]} />
                            <span class="muted" aria-live="polite">{format!("{} {}", number(count), if count == 1 { "Playlist" } else { "Playlists" })}</span>
                        </div>
                        if count == 0 {
                            {empty("Keine passende Playlist", "Versuche einen anderen Namen oder setze die Suche zurück.", html! {
                                <button type="button" onclick={{ let reset = set_query(String::new()); move |_| reset() }}>{"Suche zurücksetzen"}</button> })}
                        }
                        <div class="tiles">{for visible.map(card)}</div>
                        {pagination(*page, PAGE, count, { let page = page.clone(); Callback::from(move |target| page.set(target)) })}
                    </>
                },
            }}
            if *creating {
                <PlaylistForm onclose={move |()| creating.set(false)}
                    onsaved={|created: Value| api::navigate(&format!("/playlists/{}", api::encode(text(&created, "id"))))} />
            }
        </>
    }
}
