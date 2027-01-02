use super::{
    Ctx,
    rules::PlaylistForm,
    ui::{
        Load, Select, artwork, duration, empty, failure, icon, list, matches, num, number, on_text,
        pagination, since, skeleton, text, use_load,
    },
};
use crate::{api, player};
use serde_json::Value;
use wasm_bindgen_futures::spawn_local;
use yew::prelude::*;

const PAGE: usize = 12;

fn is_favorites(playlist: &Value) -> bool {
    playlist["kind"] == "favorites"
}
/// The address of a playlist, in the page and in the API.
fn path(playlist: &Value) -> String {
    if is_favorites(playlist) {
        "/favorites".into()
    } else {
        format!("/playlists/{}", api::encode(text(playlist, "id")))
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
    let (state, reload) = use_load("/playlists?covers=1".into());
    {
        // A heart changes the favorites and every playlist that is built from them.
        let reload = reload.clone();
        use_effect_with((), move |_| {
            let listener = api::favorite_updates(move |_, _| reload.emit(()));
            move || drop(listener)
        });
    }
    let query = use_state(String::new);
    let sort = use_state(|| "recent".to_owned());
    let page = use_state(|| 1usize);
    let creating = use_state(|| false);
    let playing = use_state(|| None::<String>);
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
        // The favorites stay in front.
        found.sort_by(|a, b| {
            is_favorites(b)
                .cmp(&is_favorites(a))
                .then_with(|| by_name(a, b))
        });
    }
    let visible = found.iter().skip((*page - 1) * PAGE).take(PAGE);
    let play = {
        let (ctx, playing) = (ctx.clone(), playing.clone());
        Callback::from(move |(path, run): (String, fn(Vec<Value>))| {
            let (ctx, playing) = (ctx.clone(), playing.clone());
            playing.set(Some(path.clone()));
            spawn_local(async move {
                match api::get(&path).await {
                    Ok(mut detail) => {
                        // The favorites answer with the titles alone.
                        let tracks = if detail.is_array() {
                            detail
                        } else {
                            detail["tracks"].take()
                        };
                        if let Value::Array(tracks) = tracks
                            && !tracks.is_empty()
                        {
                            run(tracks);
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
        let (href, favorites) = (path(playlist), is_favorites(playlist));
        let count = num(playlist, "track_count");
        let covers = list(&playlist["covers"]);
        let busy = playing.as_deref() == Some(href.as_str());
        let run = |run: fn(Vec<Value>)| {
            let path = href.clone();
            play.reform(move |_: MouseEvent| (path.clone(), run))
        };
        let blocked = count == 0. || playing.is_some();
        html! {
            <article key={id} class={classes!("tile", favorites.then_some("favorites"))}>
                <a href={href.clone()}>
                    {artwork(covers, format!("Cover der Playlist {name}"), if favorites { "heart" } else { "list" })}
                    <h2>{&name}</h2>
                    <p class="muted">{format!("{count} Titel · {}", duration(num(playlist, "duration_ms")))}</p>
                    if favorites { <span class="kind">{"Immer dabei"}</span> }
                    if !playlist["smart_rules"].is_null() { <span class="kind">{"Intelligente Playlist"}</span> }
                    if !text(playlist, "description").is_empty() { <p class="muted clamp">{text(playlist, "description")}</p> }
                </a>
                <footer>
                    if favorites {
                        <span class="buttons">
                            <button type="button" class="icon" title="Zufall" aria-label={format!("{name} zufällig abspielen")} disabled={blocked}
                                onclick={run(player::play_shuffled)}>{icon("shuffle")}</button>
                            <button type="button" class="icon" title="Zur Warteschlange" aria-label={format!("{name} zur Warteschlange hinzufügen")} disabled={blocked}
                                onclick={run(player::enqueue)}>{icon("queue")}</button>
                        </span>
                    } else {
                        <span class="muted">{since(text(playlist, "updated_at"))}</span>
                    }
                    <button type="button" aria-label={format!("{name} abspielen")} disabled={blocked}
                        onclick={run(|tracks| player::play(tracks, 0))}>{icon("play")}{if busy { "Lädt …" } else { "Abspielen" }}</button>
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
                <button type="button" class="primary" onclick={create}>{icon("plus")}{"Neue Playlist"}</button>
            </header>
            {match &*state {
                Load::Loading => skeleton("Playlists werden geladen", 8, "tiles"),
                Load::Failed(message) => failure(message, reload),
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn favorites_have_their_own_address() {
        assert_eq!(
            path(&json!({"id":"favorites","kind":"favorites"})),
            "/favorites"
        );
        assert!(!is_favorites(&json!({"id":"a"})));
    }
}
