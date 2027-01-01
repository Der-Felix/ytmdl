//! The library's search field with live results.
use super::{ui::*, util::*};
use crate::api;
use gloo_events::EventListener;
use gloo_timers::callback::Timeout;
use serde_json::Value;
use std::rc::Rc;
use web_sys::Element;
use yew::prelude::*;

#[derive(Properties, PartialEq)]
pub struct SearchProps {
    pub value: String,
    pub search: Callback<String>,
    pub clear: Callback<()>,
}

#[component(SearchField)]
pub fn search_field(p: &SearchProps) -> Html {
    let ctx = use_ctx();
    let text = use_state(|| p.value.clone());
    let found = use_state(|| None::<Rc<Value>>);
    let failed = use_state(String::new);
    let loading = use_state_eq(|| false);
    let open = use_state_eq(|| false);
    let node = use_node_ref();
    // The newest request; answers to older ones are dropped.
    let serial = use_mut_ref(|| 0u32);
    let timer = use_mut_ref(|| None::<Timeout>);
    {
        let text = text.clone();
        use_effect_with(p.value.clone(), move |value| text.set(value.clone()));
    }
    {
        let (node, open) = (node.clone(), open.setter());
        use_effect_with((), move |_| {
            let doc = win().document();
            let listener = doc.map(|doc| {
                EventListener::new(&doc, "mousedown", move |e| {
                    if let (Some(node), Some(at)) = (node.cast::<Element>(), target(e))
                        && !node.contains(Some(&at))
                    {
                        open.set(false);
                    }
                })
            });
            move || drop(listener)
        });
    }
    let stop = {
        let (serial, timer, loading) = (serial.clone(), timer.clone(), loading.clone());
        Rc::new(move || {
            *serial.borrow_mut() += 1;
            timer.borrow_mut().take();
            loading.set(false);
        })
    };
    let input = {
        let (text, found, failed, loading, open) = (
            text.clone(),
            found.clone(),
            failed.clone(),
            loading.clone(),
            open.clone(),
        );
        let (serial, timer, stop) = (serial.clone(), timer.clone(), stop.clone());
        move |e: InputEvent| {
            let value = input_value(&e);
            text.set(value.clone());
            stop();
            let q = value.trim().to_owned();
            if q.is_empty() {
                found.set(None);
                open.set(false);
                return;
            }
            let number = *serial.borrow();
            let (found, failed, loading, open, serial) = (
                found.clone(),
                failed.clone(),
                loading.clone(),
                open.clone(),
                serial.clone(),
            );
            *timer.borrow_mut() = Some(Timeout::new(250, move || {
                loading.set(true);
                wasm_bindgen_futures::spawn_local(async move {
                    let result = api::get(
                        &Params::default()
                            .with("q", &q)
                            .with("limit", "5")
                            .to("/library/search"),
                    )
                    .await;
                    if *serial.borrow() != number {
                        return;
                    }
                    loading.set(false);
                    match result {
                        Ok(v) => {
                            found.set(Some(Rc::new(v)));
                            failed.set(String::new());
                        }
                        Err(e) => {
                            found.set(None);
                            failed.set(e);
                        }
                    }
                    open.set(true);
                });
            }));
        }
    };
    let submit = {
        let (text, open, search, stop) =
            (text.clone(), open.clone(), p.search.clone(), stop.clone());
        Callback::from(move |()| {
            stop();
            open.set(false);
            search.emit(text.trim().to_owned());
        })
    };
    let reset = {
        let (text, found, open, clear) =
            (text.clone(), found.clone(), open.clone(), p.clear.clone());
        click(move || {
            stop();
            text.set(String::new());
            found.set(None);
            open.set(false);
            clear.emit(());
        })
    };
    let keydown = {
        let open = open.clone();
        move |e: KeyboardEvent| {
            if e.key() == "Escape" {
                open.set(false);
            }
        }
    };
    let leave = {
        let open = open.clone();
        click(move || open.set(false))
    };
    let heading = |label: &str, kind: &str, rows: usize| {
        let more = found.as_ref().is_some_and(|v| b(&v["has_more"], kind));
        html! {<h3>{format!("{label} ({rows}{})", if more {"+"} else {""})}</h3>}
    };
    let results = found.as_ref().map(|v| {
        let (artist_rows, releases) = (arr(v, "artists"), arr(v, "releases"));
        let tracks: Rc<Vec<Item>> = Rc::new(arr(v, "tracks").iter().cloned().map(Rc::new).collect());
        if artist_rows.is_empty() && releases.is_empty() && tracks.is_empty() {
            return html! {<p class="muted lib-center">{format!("Keine Treffer für „{}“ in der lokalen Bibliothek.", text.trim())}</p>};
        }
        html! {<>
            if !artist_rows.is_empty() {{heading("Künstler", "artists", artist_rows.len())}
                {for artist_rows.iter().map(|x| html!{<a class="lib-hit" href={artist_href(s(x, "id"))} onclick={leave.clone()}>
                    <Cover round={true} src={s(x, "image_url").to_owned()} fallback={cover("artists", s(x, "id"), 128, s(x, "cover_hash"))}/>
                    <span>{s(x, "name")}<small class="muted">{format!("{} · {}", albums(n(x, "release_count")), titles(n(x, "track_count")))}</small></span></a>})}}
            if !releases.is_empty() {{heading("Alben", "releases", releases.len())}
                {for releases.iter().map(|x| html!{<a class="lib-hit" href={release_href(s(x, "id"))} onclick={leave.clone()}>
                    <Cover src={cover("releases", s(x, "id"), 128, s(x, "cover_hash"))} fallback={s(x, "cover_url").to_owned()}/>
                    <span>{s(x, "title")}<small class="muted">{or(s(x, "album_artist"), &artists(x))}{if i(x, "year") > 0 {format!(" · {}", i(x, "year"))} else {String::new()}}</small></span></a>})}}
            if !tracks.is_empty() {{heading("Titel", "tracks", tracks.len())}
                {for tracks.iter().enumerate().map(|(at, x)| {
                    let (queue, ctx2) = (tracks.clone(), ctx.clone());
                    let (next, add) = (x.clone(), x.clone());
                    let playing = ctx.is_playing(x);
                    html! {<div class="lib-hit">
                        <button type="button" class={classes!("lib-hit-main", ctx.is_current(x).then_some("on"))} aria-label={format!("{} {}", s(x, "title"), if playing {"pausieren"} else {"abspielen"})} onclick={click(move || toggle(&ctx2, &queue, at))}>
                            <Cover src={track_cover(x)} fallback={s(x, "cover_url").to_owned()}/>{icon(if playing {"pause"} else {"play"})}
                            <span>{s(x, "title")}<small class="muted">{artists(x)}{if s(x, "album").is_empty() {String::new()} else {format!(" · {}", s(x, "album"))}}</small></span>
                            <small class="muted">{duration(n(x, "duration_ms"))}</small></button>
                        <button type="button" class="lib-b icon quiet" title="Als Nächstes abspielen" aria-label="Als Nächstes abspielen" onclick={click(move || crate::player::play_next(vec![(*next).clone()]))}>{icon("next")}</button>
                        <button type="button" class="lib-b icon quiet" title="Zur Warteschlange hinzufügen" aria-label="Zur Warteschlange hinzufügen" onclick={click(move || enqueue(std::slice::from_ref(&add)))}>{icon("queue")}</button>
                    </div>}
                })}}
            <button type="button" class="lib-b quiet" onclick={submit.reform(|_| ())}>{"Alle Ergebnisse in Titeln anzeigen"}</button>
        </>}
    });
    let refocus = {
        let (open, any) = (open.clone(), found.is_some());
        move |_: FocusEvent| {
            if any {
                open.set(true)
            }
        }
    };
    html! {<div ref={node} class="lib-search" onkeydown={keydown}>
        <form role="search" onsubmit={let submit = submit.clone(); move |e: SubmitEvent| {e.prevent_default(); submit.emit(())}}>
            {icon("search")}
            <input type="search" name="library-search" value={(*text).clone()} placeholder="Bibliothek durchsuchen" aria-label="Bibliothek durchsuchen"
                aria-describedby="library-search-hint" aria-expanded={open.to_string()} autocomplete="off" oninput={input} onfocus={refocus}/>
            if !text.is_empty() {<button type="button" class="lib-b icon quiet" aria-label="Suche löschen" onclick={reset}>{icon("x")}</button>}
        </form>
        <p id="library-search-hint" class="muted">{if *loading {"Suche in der Bibliothek …"} else {"Nach Künstler, Album, Titel oder ISRC suchen"}}</p>
        if *open {<div class="lib-flyout">{alert(&failed)}{results}</div>}
    </div>}
}
