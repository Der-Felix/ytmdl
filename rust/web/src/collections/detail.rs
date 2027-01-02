use super::{
    Ctx,
    dialogs::{AddDialog, codec_badge},
    rows::Rows,
    rules::PlaylistForm,
    tracks::{
        Extra, Heart, TrackMenu, album_link, artist_link, button_anchor, context_anchor,
        is_row_gesture,
    },
    ui::{
        Anchor, Cover, Dialog, Load, artists, artwork, cover_url, duration, empty, failure, icon,
        list, matches, num, number, on_check, on_text, skeleton, text, use_load,
    },
};
use crate::{api, player};
use js_sys::{Function, Promise, Reflect};
use serde_json::{Value, json};
use std::rc::Rc;
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::{JsFuture, spawn_local};
use yew::prelude::*;

/// The playlist after its tracks changed, with positions and count to match.
fn with_tracks(playlist: &Value, mut tracks: Vec<Value>) -> Value {
    for (index, track) in tracks.iter_mut().enumerate() {
        track["position"] = json!(index + 1);
    }
    let mut next = playlist.clone();
    next["track_count"] = json!(tracks.len());
    next["tracks"] = tracks.into();
    next
}
fn moved(tracks: &[Value], from: usize, to: usize) -> Option<Vec<Value>> {
    if from == to || from >= tracks.len() || to >= tracks.len() {
        return None;
    }
    let mut tracks = tracks.to_vec();
    let track = tracks.remove(from);
    tracks.insert(to, track);
    Some(tracks)
}

#[derive(PartialEq, Clone)]
enum Open {
    Menu(usize, Anchor),
    Add(Rc<Vec<Value>>),
    Remove(Value),
    Edit,
    Delete,
}

#[derive(Properties, PartialEq)]
pub struct DetailProps {
    /// The id as it stands in the address, percent-encoded.
    pub id: String,
}
#[component(PlaylistDetail)]
pub fn playlist_detail(props: &DetailProps) -> Html {
    let ctx = use_context::<Ctx>().expect("collections context");
    let now = player::use_playing();
    let path = format!("/playlists/{}", props.id);
    let (state, reload) = use_load(path.clone());
    let query = use_state(String::new);
    let open = use_state(|| None::<Open>);
    // One change at a time: each one builds on the order the server confirmed.
    let busy = use_state(|| false);
    // The places of the tracks that match the search.
    let visible = use_memo((state.value(), (*query).clone()), |(playlist, query)| {
        let tracks = playlist.as_deref().map_or(&[][..], |p| list(&p["tracks"]));
        let found = |track: &Value| {
            let words = format!(
                "{} {} {}",
                text(track, "title"),
                artists(track),
                text(track, "album")
            );
            matches(&words, query)
        };
        (0..tracks.len())
            .filter(|index| query.trim().is_empty() || found(&tracks[*index]))
            .collect::<Vec<_>>()
    });
    let close = {
        let open = open.clone();
        Callback::from(move |()| open.set(None))
    };
    let back =
        html! { <a class="back" href="/playlists">{icon("back")}{"Zurück zu Playlists"}</a> };
    let playlist = match &*state {
        Load::Loading => {
            return html! { <>{back}{skeleton("Playlist wird geladen", 6, "lines detail")}</> };
        }
        Load::Failed(message) => return html! { <>{back}{failure(message, reload)}</> },
        Load::Ready(playlist) => playlist.clone(),
    };
    let tracks = list(&playlist["tracks"]);
    let name = text(&playlist, "name");
    let smart = !playlist["smart_rules"].is_null();
    let total = tracks.iter().map(|track| num(track, "duration_ms")).sum();

    // Shows the change at once; a refused one is replaced by the server's state.
    let change = {
        let (ctx, state, busy, reload) = (ctx.clone(), state.clone(), busy.clone(), reload.clone());
        let playlist = playlist.clone();
        Callback::from(
            move |(tracks, method, path, body, problem): (
                Vec<Value>,
                &'static str,
                String,
                Option<Value>,
                &'static str,
            )| {
                if *busy {
                    return;
                }
                let (ctx, busy, reload) = (ctx.clone(), busy.clone(), reload.clone());
                busy.set(true);
                state.set(Load::Ready(with_tracks(&playlist, tracks).into()));
                spawn_local(async move {
                    if let Err(error) = api::request(method, &path, body).await {
                        ctx.failure(problem, error);
                        reload.emit(());
                    }
                    busy.set(false);
                });
            },
        )
    };
    let shift = |index: usize, to: Option<usize>| {
        let (playlist, path) = (playlist.clone(), format!("{path}/tracks/reorder"));
        let to = to.unwrap_or(usize::MAX);
        let change = change.clone();
        Callback::from(move |()| {
            if let Some(tracks) = moved(list(&playlist["tracks"]), index, to) {
                let ids = tracks.iter().map(|t| &t["id"]).collect::<Vec<_>>();
                let body = json!({"track_ids": ids});
                change.emit((
                    tracks,
                    "PUT",
                    path.clone(),
                    Some(body),
                    "Reihenfolge konnte nicht gespeichert werden",
                ));
            }
        })
    };
    let play_from = {
        let playlist = playlist.clone();
        Callback::from(move |index: usize| player::play(list(&playlist["tracks"]).to_vec(), index))
    };
    let shuffle = {
        let playlist = playlist.clone();
        move |_| player::play_shuffled(list(&playlist["tracks"]).to_vec())
    };
    let show = |target: Open| {
        let open = open.clone();
        Callback::from(move |_: MouseEvent| open.set(Some(target.clone())))
    };

    let row = {
        let (playlist, visible, open) = (playlist.clone(), visible.clone(), open.clone());
        let play_from = play_from.clone();
        Callback::from(move |at: usize| {
            let index = visible[at];
            let track = &playlist["tracks"][index];
            let (id, title) = (
                text(track, "id").to_owned(),
                text(track, "title").to_owned(),
            );
            let current = now.0 == id;
            let playing = current && now.1;
            let play = if current {
                Callback::from(|_: MouseEvent| player::toggle())
            } else {
                play_from.reform(move |_: MouseEvent| index)
            };
            let menu = {
                let open = open.clone();
                Callback::from(move |anchor: Option<Anchor>| {
                    if let Some(anchor) = anchor {
                        open.set(Some(Open::Menu(index, anchor)));
                    }
                })
            };
            let cover = cover_url(track, 128);
            html! {
                <li key={id.clone()} data-row={at.to_string()} aria-posinset={(at + 1).to_string()} aria-setsize={visible.len().to_string()}
                    aria-current={current.then_some("true")} data-track-row="" oncontextmenu={menu.reform(|event: MouseEvent| context_anchor(&event))}
                    ondblclick={{ let play = play.clone(); move |event: MouseEvent| if is_row_gesture(&event) { play.emit(event) } }}>
                    <button type="button" class="icon" aria-label={format!("{title} {}",if playing {"pausieren"}else{"abspielen"})} onclick={play.clone()}>{icon(if playing {"pause"}else{"play"})}</button>
                    <Cover key={cover.clone()} src={cover.clone()} alt="" />
                    <div class="what">
                        <button type="button" class="title" onclick={play}>{&title}</button>
                        <span class="muted">{artist_link(track)}<span class="album">{" · "}
                            {if text(track, "album").is_empty() { html! { "Ohne Album" } } else { album_link(track) }}</span></span>
                    </div>
                    {codec_badge(track)}
                    <span class="time muted">{duration(num(track, "duration_ms"))}</span>
                    <Heart {id} title={title.clone()} />
                    <button type="button" class="icon" title="Weitere Aktionen" aria-haspopup="menu"
                        aria-label={format!("Weitere Aktionen für {title}")}
                        onclick={menu.reform(|event: MouseEvent| button_anchor(&event))}>{icon("more")}</button>
                </li>
            }
        })
    };
    let overlay = match &*open {
        None => html! {},
        Some(Open::Menu(index, anchor)) if *index < tracks.len() => {
            let (index, track) = (*index, tracks[*index].clone());
            let extra = |icon, label, danger, disabled, run| Extra {
                icon,
                label,
                danger,
                disabled,
                run,
            };
            let remove = {
                let (open, track) = (open.clone(), track.clone());
                Callback::from(move |()| open.set(Some(Open::Remove(track.clone()))))
            };
            let extras = if smart {
                Vec::new()
            } else {
                vec![
                    extra(
                        "up",
                        "Nach oben verschieben",
                        false,
                        *busy || index == 0,
                        shift(index, index.checked_sub(1)),
                    ),
                    extra(
                        "down",
                        "Nach unten verschieben",
                        false,
                        *busy || index + 1 == tracks.len(),
                        shift(index, Some(index + 1)),
                    ),
                    extra("trash", "Aus Playlist entfernen", true, *busy, remove),
                ]
            };
            let onadd = {
                let open = open.clone();
                Callback::from(move |track| open.set(Some(Open::Add(Rc::new(vec![track])))))
            };
            html! { <TrackMenu {track} anchor={*anchor} onclose={close.clone()} {onadd} {extras} /> }
        }
        // The list got shorter while the menu was open.
        Some(Open::Menu(..)) => html! {},
        Some(Open::Add(tracks)) => {
            html! { <AddDialog tracks={tracks.clone()} onclose={close.clone()} /> }
        }
        Some(Open::Edit) => html! {
            <PlaylistForm playlist={playlist.clone()} onsaved={reload.reform(|_| ())} onclose={close.clone()} />
        },
        Some(Open::Delete) => html! {
            <DeleteDialog name={name.to_owned()} path={path.clone()} onclose={close.clone()} />
        },
        Some(Open::Remove(track)) => {
            let onclick = {
                let (playlist, close, change) = (playlist.clone(), close.clone(), change.clone());
                let id = text(track, "id").to_owned();
                let path = format!("{path}/tracks/{}", api::encode(&id));
                Callback::from(move |_: MouseEvent| {
                    let rest = list(&playlist["tracks"])
                        .iter()
                        .filter(|track| text(track, "id") != id)
                        .cloned()
                        .collect();
                    change.emit((
                        rest,
                        "DELETE",
                        path.clone(),
                        None,
                        "Titel konnte nicht entfernt werden",
                    ));
                    close.emit(());
                })
            };
            html! {
                <Dialog title="Titel aus Playlist entfernen?" onclose={close.clone()}
                    description={format!("{} bleibt in deiner Bibliothek. Nur der Eintrag in dieser Playlist wird entfernt.", text(track, "title"))}>
                    <footer><button type="button" onclick={close.reform(|_| ())}>{"Abbrechen"}</button>
                        <button type="button" class="danger" disabled={*busy} {onclick}>{"Aus Playlist entfernen"}</button></footer>
                </Dialog>
            }
        }
    };
    html! {
        <>
            {back}
            <header class="hero">
                {artwork(tracks, format!("Cover der Playlist {name}"), "list")}
                <div>
                    <span class="kind">{if smart { "Intelligente Playlist" } else { "Playlist" }}</span>
                    <h1>{name}</h1>
                    if !text(&playlist, "description").is_empty() { <p>{text(&playlist, "description")}</p> }
                    <p class="muted">{format!("{} Titel · {}", number(tracks.len()), duration(total))}</p>
                    <div class="buttons">
                        <button type="button" class="primary" disabled={tracks.is_empty()} onclick={play_from.reform(|_| 0)}>{icon("play")}{"Playlist abspielen"}</button>
                        <button type="button" disabled={tracks.is_empty()} onclick={shuffle}>{icon("shuffle")}{"Zufall"}</button>
                        <button type="button" onclick={show(Open::Edit)}>{icon("edit")}{"Bearbeiten"}</button>
                        <button type="button" class="icon" title="Playlist löschen" aria-label="Playlist löschen" onclick={show(Open::Delete)}>{icon("trash")}</button>
                    </div>
                </div>
            </header>
            <details class="download">
                <summary>{"Offline mitnehmen · Download-Optionen"}</summary>
                <OfflinePanel playlist={playlist.clone()} />
            </details>
            <section class="tracks" aria-label="Titel dieser Playlist">
                <header>
                    <div><h2>{"Titel"}</h2><p class="muted" aria-live="polite">{format!("{} von {} · Reihenfolge der Playlist", visible.len(), tracks.len())}</p></div>
                    <input type="search" aria-label="In dieser Playlist suchen" placeholder="Titel, Künstler oder Album suchen …"
                        value={(*query).clone()} oninput={on_text({ let query = query.clone(); move |value| query.set(value) })} />
                </header>
                if tracks.is_empty() && smart {
                    {empty("Noch keine passenden Titel", "Neue Titel erscheinen hier, sobald sie zu allen Regeln passen. Du kannst die Regeln jederzeit lockern.",
                        html! { <button type="button" onclick={show(Open::Edit)}>{"Regeln bearbeiten"}</button> })}
                } else if tracks.is_empty() {
                    {empty("Noch keine Titel", "Füge Musik aus der Bibliothek über „Zur Playlist hinzufügen“ hinzu.",
                        html! { <a href="/library">{"Bibliothek öffnen"}</a> })}
                } else if visible.is_empty() {
                    {empty("Keine passenden Titel", "Versuche einen anderen Suchbegriff oder setze die Suche zurück.",
                        html! { <button type="button" onclick={{ let query = query.clone(); move |_| query.set(String::new()) }}>{"Suche zurücksetzen"}</button> })}
                } else {
                    <Rows tag="ol" count={visible.len()} {row} />
                }
            </section>
            {overlay}
        </>
    }
}

#[derive(Properties, PartialEq)]
struct DeleteProps {
    name: String,
    path: String,
    onclose: Callback<()>,
}
#[component(DeleteDialog)]
fn delete_dialog(props: &DeleteProps) -> Html {
    let busy = use_state(|| false);
    let error = use_state(|| None::<String>);
    let onclick = {
        let (busy, error, path) = (busy.clone(), error.clone(), props.path.clone());
        move |_| {
            let (busy, error, path) = (busy.clone(), error.clone(), path.clone());
            busy.set(true);
            error.set(None);
            spawn_local(async move {
                match api::request("DELETE", &path, None).await {
                    Ok(_) => api::navigate("/playlists"),
                    Err(message) => {
                        error.set(Some(message));
                        busy.set(false);
                    }
                }
            });
        }
    };
    html! {
        <Dialog title="Playlist wirklich löschen?" error={(*error).clone()} busy={*busy} onclose={props.onclose.clone()}
            description={format!("Möchtest du die Playlist „{}“ wirklich löschen? Die Titel in deiner Bibliothek bleiben davon unberührt.", props.name)}>
            <footer><button type="button" disabled={*busy} onclick={props.onclose.reform(|_| ())}>{"Abbrechen"}</button>
                <button type="button" class="danger" disabled={*busy} {onclick}>{if *busy { "Lösche …" } else { "Endgültig löschen" }}</button></footer>
        </Dialog>
    }
}

fn storage() -> Option<(JsValue, Function)> {
    let navigator = web_sys::window()?.navigator();
    let storage = Reflect::get(&navigator, &"storage".into()).ok()?;
    let persist = Reflect::get(&storage, &"persist".into()).ok()?;
    Some((storage, persist.dyn_into().ok()?))
}
async fn protect_storage() -> Option<bool> {
    let (storage, persist) = storage()?;
    let promise = persist.call0(&storage).ok()?.dyn_into::<Promise>().ok()?;
    JsFuture::from(promise).await.ok()?.as_bool()
}

#[derive(Properties, PartialEq)]
struct OfflineProps {
    playlist: Rc<Value>,
}
#[component(OfflinePanel)]
fn offline_panel(props: &OfflineProps) -> Html {
    let ctx = use_context::<Ctx>().expect("collections context");
    let agreed = use_state(|| false);
    let cancel = use_mut_ref(|| None::<web_sys::AbortController>);
    let progress = use_state(|| 0usize);
    {
        let cancel = cancel.clone();
        use_effect_with((), move |_| {
            move || {
                if let Some(controller) = cancel.borrow_mut().take() {
                    controller.abort();
                }
            }
        });
    }
    let stop = {
        let cancel = cancel.clone();
        move |_| {
            if let Some(controller) = cancel.borrow().as_ref() {
                controller.abort();
            }
        }
    };
    let busy = use_state(|| false);
    let result = use_state(|| None::<Result<&'static str, String>>);
    let count = list(&props.playlist["tracks"]).len();
    let save = {
        let cancel = cancel.clone();
        let progress = progress.clone();
        let (busy, result, playlist) = (busy.clone(), result.clone(), props.playlist.clone());
        move |_| {
            let (busy, result) = (busy.clone(), result.clone());
            let cancel = cancel.clone();
            let progress = progress.clone();
            let Ok(controller) = web_sys::AbortController::new() else {
                result.set(Some(Err(
                    "Offline-Speicherung wird nicht unterstützt.".into()
                )));
                return;
            };
            let signal = controller.signal();
            *cancel.borrow_mut() = Some(controller);
            progress.set(0);
            let (user, playlist) = (ctx.user.clone(), playlist.clone());
            busy.set(true);
            result.set(None);
            spawn_local(async move {
                let saved =
                    crate::offline::save_with(&user, &playlist, Some(&signal), |done, _| {
                        progress.set(done)
                    })
                    .await;
                cancel.borrow_mut().take();
                result.set(Some(saved.map(|()| "Musik in diesem Browser gespeichert.")));
                busy.set(false);
            });
        }
    };
    let protect = {
        let result = result.clone();
        move |_| {
            let result = result.clone();
            spawn_local(async move {
                result.set(Some(match protect_storage().await {
                    Some(true) => Ok("Browser bevorzugt dauerhafte Aufbewahrung. Backups auf dem Server bleiben wichtig."),
                    Some(false) => Ok("Der Browser garantiert keine dauerhafte Aufbewahrung."),
                    None => Err("Dauerhafte Aufbewahrung konnte nicht angefragt werden.".into()),
                }));
            });
        }
    };
    html! {
        <div class="fields">
            <p class="muted">{"Eine lokale Kopie für dieses Browserprofil, bis zu 200 Titel und 512 MiB. Audio und verfügbare lokale Cover bleiben auch nach dem Abmelden zugänglich. Der Server und die Playlist werden nicht verändert. Der Browser kann Speicher bei Platzmangel entfernen."}</p>
            <label class="check"><input type="checkbox" checked={*agreed} disabled={*busy}
                onchange={on_check({ let agreed = agreed.clone(); move |on| agreed.set(on) })} />
                {"Musik und Metadaten in diesem Browserprofil aufbewahren."}</label>
            <div class="buttons">
                <button type="button" disabled={*busy || !*agreed || count == 0 || count > 200} onclick={save}>
                    {if *busy { "Wird gespeichert …" } else { "Offline-Kopie speichern / erneuern" }}</button>
                if *busy {
                    <span role="status">{format!("{} von {} Titeln", *progress, count)}</span>
                    <button type="button" onclick={stop}>{"Abbrechen"}</button>
                }
                <button type="button" disabled={*busy || storage().is_none()} onclick={protect}>{"Browserspeicher schützen"}</button>
                <a class="button" href="/offline">{"Offline-Musik öffnen"}</a>
            </div>
            {match &*result {
                Some(Ok(message)) => html! { <p role="status">{*message}</p> },
                Some(Err(message)) => html! { <p class="error" role="alert">{message}</p> },
                None => html! {},
            }}
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moves_within_bounds_and_renumbers() {
        let tracks = ["a", "b", "c"].map(|id| json!({"id":id,"position":9}));
        assert!(moved(&tracks, 0, usize::MAX).is_none());
        assert!(moved(&tracks, 2, 3).is_none());
        let next = with_tracks(&json!({"name":"x"}), moved(&tracks, 2, 1).unwrap());
        assert_eq!(next["track_count"], 3);
        assert_eq!(
            next["tracks"],
            json!([{"id":"a","position":1},{"id":"c","position":2},{"id":"b","position":3}])
        );
    }
}
