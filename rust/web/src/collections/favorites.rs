use super::{
    Ctx,
    dialogs::TrackDialog,
    tracks::{Sort, TracksTable, sorted},
    ui::{Load, artwork, duration, empty, failure, icon, list, num, skeleton, text, use_load},
};
use crate::player;
use std::rc::Rc;
use yew::prelude::*;

#[component(FavoritesPage)]
pub fn favorites_page() -> Html {
    let ctx = use_context::<Ctx>().expect("collections context");
    let (state, reload) = use_load("/favorites".into());
    {
        let reload = reload.clone();
        use_effect_with((), move |_| {
            let listener = crate::api::favorite_updates(move |_, on| {
                if on {
                    reload.emit(())
                }
            });
            move || drop(listener)
        });
    }
    let sort = use_state(|| (Sort::Title, false));
    let detail = use_state(|| None::<String>);
    let value = state.value();
    // Titles whose heart was removed here disappear at once.
    let tracks = use_memo(
        (value, ctx.favorites.clone(), *sort),
        |(value, favorites, (sort, descending))| {
            let all = value.as_deref().map(list).unwrap_or_default();
            let kept = all
                .iter()
                .filter(|track| !favorites.loaded || favorites.ids.contains(text(track, "id")))
                .cloned()
                .collect::<Vec<_>>();
            Rc::new(sorted(kept, *sort, *descending))
        },
    );
    let tracks = (*tracks).clone();
    let total = tracks.iter().map(|track| num(track, "duration_ms")).sum();
    let onsort = {
        let sort = sort.clone();
        Callback::from(move |field| sort.set((field, sort.0 == field && !sort.1)))
    };
    let (play, shuffle, queue) = (tracks.clone(), tracks.clone(), tracks.clone());
    html! {
        <>
            <header class="hero favorites">
                {artwork(&tracks, "Cover deiner Lieblingstitel".into(), "heart")}
                <div>
                    <span class="kind">{"Playlist · immer dabei"}</span>
                    <h1>{"Lieblingstitel"}</h1>
                    <p>{"Deine persönlich markierten Favoriten auf einen Blick."}</p>
                    if state.value().is_some() {
                        <p class="muted">{format!("{} Titel", tracks.len())}
                            if !tracks.is_empty() { {format!(" · {}", duration(total))} }</p>
                    }
                    if !tracks.is_empty() {
                        <div class="buttons">
                            <button type="button" class="primary" onclick={move |_| player::play(play.to_vec(), 0)}>
                                {icon("play")}{"Favoriten abspielen"}</button>
                            <button type="button" onclick={move |_| player::play_shuffled(shuffle.to_vec())}>{icon("shuffle")}{"Zufall"}</button>
                            <button type="button" onclick={move |_| player::enqueue(queue.to_vec())}>{icon("queue")}{"Zur Warteschlange"}</button>
                        </div>
                    }
                </div>
            </header>
            {match &*state {
                Load::Loading => skeleton("Favoriten werden geladen", 5, "lines"),
                Load::Failed(message) => failure(message, reload.clone()),
                Load::Ready(_) if tracks.is_empty() => empty(
                    "Noch keine Favoriten vorhanden",
                    "Klicke auf das Herz-Symbol bei Titeln in der Bibliothek oder im Player, um sie hier zu sammeln.",
                    html! { <a class="button" href="/library">{"Zur Bibliothek"}</a> },
                ),
                Load::Ready(_) => html! {
                    <TracksTable tracks={tracks.clone()} sort={sort.0} descending={sort.1} {onsort} onchanged={reload.clone()}
                        ondetails={{ let detail = detail.clone(); move |id| detail.set(Some(id)) }} />
                },
            }}
            if let Some(id) = &*detail {
                <TrackDialog id={id.clone()} onclose={{ let detail = detail.clone(); move |()| detail.set(None) }} />
            }
        </>
    }
}
