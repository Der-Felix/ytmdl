//! Playlists, playlist details and favourites.
mod detail;
mod dialogs;
mod favorites;
mod playlists;
pub mod rows;
mod rules;
mod tracks;
mod ui;

use crate::api;
use gloo_timers::callback::Timeout;
use serde_json::Value;
use std::{collections::HashSet, rc::Rc};
use wasm_bindgen_futures::spawn_local;
use yew::prelude::*;

/// Favourite track ids. `loaded` stays false while the server list is unknown.
#[derive(Default, PartialEq, Clone)]
struct Favorites {
    ids: HashSet<String>,
    loaded: bool,
}
enum FavoriteAction {
    Load(HashSet<String>),
    Set(String, bool),
}
impl Reducible for Favorites {
    type Action = FavoriteAction;
    fn reduce(self: Rc<Self>, action: FavoriteAction) -> Rc<Self> {
        let mut next = (*self).clone();
        match action {
            FavoriteAction::Load(ids) => next = Favorites { ids, loaded: true },
            FavoriteAction::Set(id, true) => {
                next.ids.insert(id);
            }
            FavoriteAction::Set(id, false) => {
                next.ids.remove(&id);
            }
        }
        next.into()
    }
}

#[derive(Clone, PartialEq)]
struct Notice {
    error: bool,
    title: String,
    text: String,
}

/// What every collection view shares.
#[derive(Clone, PartialEq)]
struct Ctx {
    user: Value,
    admin: bool,
    favorites: UseReducerHandle<Favorites>,
    notice: Callback<Notice>,
}
impl Ctx {
    fn success(&self, title: &str, text: impl Into<String>) {
        self.notice.emit(Notice {
            error: false,
            title: title.into(),
            text: text.into(),
        });
    }
    fn failure(&self, title: &str, text: impl Into<String>) {
        self.notice.emit(Notice {
            error: true,
            title: title.into(),
            text: text.into(),
        });
    }
    fn is_favorite(&self, id: &str) -> bool {
        self.favorites.ids.contains(id)
    }
    /// Shows the change at once and takes it back when the server refuses it.
    fn toggle_favorite(&self, id: &str) {
        let (ctx, id, on) = (self.clone(), id.to_owned(), !self.is_favorite(id));
        ctx.favorites.dispatch(FavoriteAction::Set(id.clone(), on));
        spawn_local(async move {
            let method = if on { "PUT" } else { "DELETE" };
            let path = format!("/favorites/{}", api::encode(&id));
            if let Err(error) = api::request(method, &path, None).await {
                ctx.favorites.dispatch(FavoriteAction::Set(id, !on));
                ctx.failure(
                    if on {
                        "Favorit konnte nicht gespeichert werden"
                    } else {
                        "Favorit konnte nicht entfernt werden"
                    },
                    error,
                );
            }
        });
    }
}

#[component(Collections)]
pub fn collections(props: &crate::PageProps) -> Html {
    let favorites = use_reducer_eq(Favorites::default);
    let notice = use_state(|| None::<Notice>);
    {
        let sink = favorites.dispatcher();
        use_effect_with((), move |_| {
            let listener =
                api::favorite_updates(move |id, on| sink.dispatch(FavoriteAction::Set(id, on)));
            move || drop(listener)
        });
        let favorites = favorites.dispatcher();
        use_effect_with(ui::text(&props.user, "id").to_owned(), move |_| {
            spawn_local(async move {
                // A failed background refresh leaves `loaded` false; lists then stay unfiltered.
                if let Ok(ids) = api::get("/favorites/ids").await
                    && let Ok(ids) = serde_json::from_value(ids)
                {
                    favorites.dispatch(FavoriteAction::Load(ids));
                }
            });
        });
    }
    {
        let state = notice.clone();
        use_effect_with((*notice).clone(), move |current| {
            let timer = current.as_ref().map(|current| {
                Timeout::new(if current.error { 8000 } else { 5000 }, move || {
                    state.set(None)
                })
            });
            move || drop(timer)
        });
    }
    let ctx = Ctx {
        user: props.user.clone(),
        admin: props.admin,
        favorites,
        notice: {
            let notice = notice.clone();
            Callback::from(move |value| notice.set(Some(value)))
        },
    };
    let path = props.path.split(['?', '#']).next().unwrap_or_default();
    let page = match path.trim_end_matches('/') {
        "/favorites" => html! { <favorites::FavoritesPage /> },
        "/playlists" => html! { <playlists::Playlists /> },
        other => match other.strip_prefix("/playlists/") {
            // The segment is already percent-encoded and goes back to the API unchanged.
            Some(id) if !id.is_empty() && !id.contains('/') => {
                html! { <detail::PlaylistDetail key={id.to_owned()} id={id.to_owned()} /> }
            }
            _ => html! { <crate::errors::Fault failure={crate::errors::missing_page()}/> },
        },
    };
    html! {
        <ContextProvider<Ctx> context={ctx}>
            <div class="page collections">{page}</div>
            <div class="collections-notices" aria-live="polite">
                if let Some(current) = &*notice {
                    <div class={classes!("collections-notice", current.error.then_some("failed"))}
                        role={if current.error { "alert" } else { "status" }}>
                        <div><strong>{&current.title}</strong>
                            if !current.text.is_empty() { <p>{&current.text}</p> }</div>
                        <button type="button" class="icon" aria-label="Meldung schließen"
                            onclick={move |_| notice.set(None)}>{ui::icon("close")}</button>
                    </div>
                }
            </div>
        </ContextProvider<Ctx>>
    }
}
