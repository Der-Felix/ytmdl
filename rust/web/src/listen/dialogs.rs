//! The track menu and the dialogs it and the mix page open.
use super::{
    Act, Load, Overlay, Page,
    format::{list, n, name_error, s},
    tracks::{BULK_LIMIT, arrow_keys},
    ui::{call, icon},
    use_load,
};
use crate::api::{self, encode};
use serde_json::{Value, json};
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::spawn_local;
use web_sys::{HtmlElement, HtmlInputElement};
use yew::prelude::*;

#[derive(Properties, PartialEq)]
struct DialogProps {
    label: String,
    #[prop_or_default]
    class: Classes,
    /// Viewport position of a menu; other dialogs are centred.
    #[prop_or_default]
    at: Option<(f64, f64)>,
    /// A request is running: Escape and the backdrop do nothing.
    #[prop_or_default]
    busy: bool,
    children: Html,
}

/// A native modal dialog: the browser keeps the focus inside, handles Escape
/// and gives the focus back to the button that opened it.
#[component(Dialog)]
fn dialog(props: &DialogProps) -> Html {
    let page = use_context::<Page>().expect("listen page");
    let node = use_node_ref();
    {
        let node = node.clone();
        use_effect_with(props.at, move |at| {
            let element = node.cast::<HtmlElement>().expect("dialog element");
            call(&element, "showModal");
            if let Some((x, y)) = *at {
                place(&element, x, y);
            }
            move || call(&element, "close")
        });
    }
    let close = page.act.reform(|_| Act::Close);
    let onclick = {
        let (node, close, busy) = (node.clone(), close.clone(), props.busy);
        Callback::from(move |event: MouseEvent| {
            // The content fills the dialog, so only the backdrop hits it directly.
            if !busy && event.target().map(JsCast::unchecked_into) == node.get() {
                close.emit(());
            }
        })
    };
    let oncancel = {
        let busy = props.busy;
        Callback::from(move |event: Event| {
            if busy {
                event.prevent_default();
            }
        })
    };
    html! {
        <dialog ref={node} class={classes!("listen-dialog", props.class.clone())} aria-label={props.label.clone()}
            {onclick} {oncancel} onclose={close.reform(|_: Event| ())}>
            <div>{ props.children.clone() }</div>
        </dialog>
    }
}

/// Keeps the menu inside the viewport. Set through the CSSOM, because the
/// content policy blocks style attributes.
fn place(element: &HtmlElement, x: f64, y: f64) {
    let Some(window) = web_sys::window() else {
        return;
    };
    let size = |v: Result<wasm_bindgen::JsValue, _>| v.ok().and_then(|v| v.as_f64()).unwrap_or(0.0);
    let rect = element.get_bounding_client_rect();
    let fit = |at: f64, length: f64, room: f64| at.min(room - length - 8.0).max(8.0);
    let style = js_sys::Reflect::get(element, &"style".into()).unwrap_or_default();
    for (side, value) in [
        ("left", fit(x, rect.width(), size(window.inner_width()))),
        ("top", fit(y, rect.height(), size(window.inner_height()))),
    ] {
        let _ = js_sys::Reflect::set(&style, &side.into(), &format!("{value}px").into());
    }
}

#[derive(Properties, PartialEq)]
pub struct MenuProps {
    pub track: Value,
    pub x: f64,
    pub y: f64,
}

#[component(TrackMenu)]
pub fn track_menu(props: &MenuProps) -> Html {
    let page = use_context::<Page>().expect("listen page");
    let track = &props.track;
    let id = s(track, "id");
    let favorite = page.favorites.contains(id);
    let item = |name: &str, label: &str, make: fn(Value) -> Act| {
        let (act, track) = (page.act.clone(), track.clone());
        let onclick = Callback::from(move |_: MouseEvent| {
            act.emit(Act::Close);
            act.emit(make(track.clone()));
        });
        html! { <button type="button" {onclick}>{ icon(name) }{ label }</button> }
    };
    let link = |name: &str, label: &str, href: String| {
        let onclick = page.act.reform(|_: MouseEvent| Act::Close);
        html! { <a {href} {onclick}>{ icon(name) }{ label }</a> }
    };
    let (artist, release) = (s(track, "artist_id"), s(track, "release_id"));
    html! {
        <Dialog label={format!("Aktionen für {}", s(track, "title"))} class="listen-menu" at={(props.x, props.y)}>
            <p class="muted">{ s(track, "title") }</p>
            <div onkeydown={Callback::from(arrow_keys)}>
                { item("next", "Als Nächstes abspielen", |t| Act::PlayNext(vec![t])) }
                { item("queue", "Zur Warteschlange hinzufügen", |t| Act::Enqueue(vec![t])) }
                { item("radio", "Song-Radio starten", Act::Radio) }
                { item("playlist", "Zu Playlist hinzufügen …", |t| Act::Open(Overlay::AddTo(vec![t]))) }
                { item("heart", if favorite { "Aus Favoriten entfernen" } else { "Zu Favoriten hinzufügen" }, |t| Act::Favorite(s(&t, "id").into())) }
                if !artist.is_empty() { { link("artist", "Zum Künstler", format!("/library/artists/{}", encode(artist))) } }
                if !release.is_empty() { { link("disc", "Zum Album", format!("/library/releases/{}", encode(release))) } }
                // The library opens the details dialog for this address.
                { link("info", "Details anzeigen", format!("/library?track={}", encode(id))) }
            </div>
        </Dialog>
    }
}

async fn add(playlist: &str, ids: &[String]) -> Result<(), String> {
    let path = format!("/playlists/{}/tracks/bulk", encode(playlist));
    api::request("POST", &path, Some(json!({"track_ids": ids})))
        .await
        .map(|_| ())
}

fn head(title: &str, text: &str) -> Html {
    html! { <header><h2>{ title }</h2><p class="muted">{ text }</p></header> }
}
fn alert(message: &str) -> Html {
    html! { if !message.is_empty() { <p class="error" role="alert">{ message }</p> } }
}

#[derive(Properties, PartialEq)]
pub struct AddProps {
    pub tracks: Vec<Value>,
}

/// Adds tracks to an existing or a new playlist.
#[component(PlaylistDialog)]
pub fn playlist_dialog(props: &AddProps) -> Html {
    let page = use_context::<Page>().expect("listen page");
    let (state, retry) = use_load("/playlists".into());
    let busy = use_state(|| false);
    let error = use_state(String::new);
    let name = use_node_ref();
    let ids: Vec<String> = props.tracks.iter().map(|t| s(t, "id").into()).collect();

    // An id adds to that playlist, None creates one with the typed name first.
    let submit = {
        let (act, busy, error, name) =
            (page.act.clone(), busy.clone(), error.clone(), name.clone());
        let retry = retry.clone();
        Callback::from(move |target: Option<(String, String)>| {
            let typed = name
                .cast::<HtmlInputElement>()
                .map(|i| i.value())
                .unwrap_or_default();
            let problem = if target.is_none() {
                name_error(&typed)
            } else {
                ""
            };
            error.set(problem.into());
            if *busy || !problem.is_empty() {
                return;
            }
            busy.set(true);
            let (act, busy, error, retry, ids) = (
                act.clone(),
                busy.clone(),
                error.clone(),
                retry.clone(),
                ids.clone(),
            );
            spawn_local(async move {
                let created = target.is_none();
                let result = match target {
                    Some(playlist) => Ok(playlist),
                    None => api::request("POST", "/playlists", Some(json!({"name": typed.trim()})))
                        .await
                        .map(|p| (s(&p, "id").to_owned(), s(&p, "name").to_owned())),
                };
                let result = match result {
                    Ok((id, name)) => match add(&id, &ids).await {
                        Ok(()) => Ok(name),
                        Err(reason) if created => {
                            // The new playlist exists now; listing it avoids a second one.
                            retry.emit(());
                            Err(format!(
                                "„{name}“ wurde angelegt, aber ohne Titel: {reason}"
                            ))
                        }
                        Err(reason) => Err(reason),
                    },
                    Err(reason) => Err(reason),
                };
                busy.set(false);
                match result {
                    Ok(name) => {
                        act.emit(Act::Close);
                        act.emit(Act::Notify(match ids.len() {
                            1 => format!("Zu „{name}“ hinzugefügt"),
                            count => format!("{count} Titel zu „{name}“ hinzugefügt"),
                        }));
                    }
                    Err(reason) => error.set(reason),
                }
            });
        })
    };
    let about = match props.tracks.as_slice() {
        [one] => format!("„{}“", s(one, "title")),
        many => format!("{} Titel", many.len()),
    };
    let onsubmit = submit.reform(|event: SubmitEvent| {
        event.prevent_default();
        None
    });
    html! {
        <Dialog label="Zur Playlist hinzufügen" busy={*busy}>
            { head("Zur Playlist hinzufügen", &about) }
            { alert(&error) }
            <div class="listen-playlists">
                { match &state {
                    Load::Loading => html! { <p class="muted" role="status">{ "Playlists werden geladen …" }</p> },
                    Load::Failed(reason) => html! { <>{ alert(reason) }<button type="button" onclick={retry.reform(|_: MouseEvent| ())}>{ "Erneut versuchen" }</button></> },
                    Load::Ready(all) => {
                        // Smart playlists fill themselves.
                        let all: Vec<Value> = list(all).into_iter().filter(|p| p["smart_rules"].is_null()).collect();
                        html! {
                            <>
                                if all.is_empty() { <p class="muted">{ "Du hast noch keine Playlists." }</p> }
                                { for all.into_iter().map(|playlist| {
                                    let target = (s(&playlist, "id").to_owned(), s(&playlist, "name").to_owned());
                                    html! {
                                        <button type="button" disabled={*busy} onclick={submit.reform(move |_: MouseEvent| Some(target.clone()))}>
                                            <span><strong>{ s(&playlist, "name") }</strong><small class="muted">{ format!("{} Titel", n(&playlist, "track_count")) }</small></span>
                                            { icon("plus") }
                                        </button>
                                    }
                                }) }
                            </>
                        }
                    }
                } }
            </div>
            <form class="listen-new-playlist" {onsubmit}>
                <input ref={name} aria-label="Name der neuen Playlist" placeholder="Neue Playlist" maxlength="100" disabled={*busy} />
                <button disabled={*busy}>{ "Erstellen" }</button>
            </form>
            // Focused first, so the input opens no keyboard on phones.
            <footer><button type="button" autofocus=true disabled={*busy} onclick={page.act.reform(|_: MouseEvent| Act::Close)}>{ "Abbrechen" }</button></footer>
        </Dialog>
    }
}

#[derive(Properties, PartialEq)]
pub struct SaveProps {
    pub title: String,
    pub ids: Vec<String>,
}

/// Saves a mix as a new playlist in the order shown.
#[component(SaveDialog)]
pub fn save_dialog(props: &SaveProps) -> Html {
    let page = use_context::<Page>().expect("listen page");
    let suggested = use_memo(props.title.clone(), |title| {
        let now = js_sys::Date::new_0();
        format!(
            "{title} · {:02}.{:02}.{}",
            now.get_date(),
            now.get_month() + 1,
            now.get_full_year()
        )
    });
    let busy = use_state(|| false);
    let error = use_state(String::new);
    let saved = use_state(|| None::<(String, String)>);
    let name = use_node_ref();

    let onsubmit = {
        let (busy, error, saved, name) = (busy.clone(), error.clone(), saved.clone(), name.clone());
        let ids = props.ids.clone();
        Callback::from(move |event: SubmitEvent| {
            event.prevent_default();
            let typed = name
                .cast::<HtmlInputElement>()
                .map(|i| i.value())
                .unwrap_or_default();
            error.set(name_error(&typed).into());
            if *busy || !name_error(&typed).is_empty() {
                return;
            }
            busy.set(true);
            let (busy, error, saved, ids) =
                (busy.clone(), error.clone(), saved.clone(), ids.clone());
            spawn_local(async move {
                let result = async {
                    let body = json!({"name": typed.trim()});
                    let playlist = api::request("POST", "/playlists", Some(body)).await?;
                    let id = s(&playlist, "id");
                    for (done, chunk) in ids.chunks(BULK_LIMIT).enumerate() {
                        add(id, chunk).await.map_err(|reason| {
                            format!(
                                "Die Playlist „{}“ wurde angelegt, aber nur {} von {} Titeln hinzugefügt. {reason}",
                                typed.trim(), done * BULK_LIMIT, ids.len()
                            )
                        })?;
                    }
                    Ok::<_, String>((id.to_owned(), typed.trim().to_owned()))
                };
                match result.await {
                    Ok(playlist) => saved.set(Some(playlist)),
                    Err(reason) => error.set(reason),
                }
                busy.set(false);
            });
        })
    };
    let close = page.act.reform(|_: MouseEvent| Act::Close);
    let count = format!("{} Titel", props.ids.len());
    html! {
        <Dialog label="Mix als Playlist speichern" busy={*busy}>
            if let Some((id, name)) = &*saved {
                <div role="status">{ head("Als Playlist gespeichert", &format!("{name} · {count}")) }</div>
                <footer>
                    <button type="button" onclick={close}>{ "Schließen" }</button>
                    <a class="listen-button primary" href={format!("/playlists/{}", encode(id))}>{ "Playlist öffnen" }</a>
                </footer>
            } else {
                { head("Mix als Playlist speichern", &format!("{count} in der angezeigten Reihenfolge.")) }
                <form {onsubmit}>
                    <label>{ "Name" }<input ref={name} value={(*suggested).clone()} maxlength="100" disabled={*busy} /></label>
                    { alert(&error) }
                    <footer>
                        <button type="button" disabled={*busy} onclick={close}>{ "Abbrechen" }</button>
                        <button class="primary" disabled={*busy}>{ if *busy { "Wird gespeichert …" } else { "Speichern" } }</button>
                    </footer>
                </form>
            }
        </Dialog>
    }
}

#[derive(Properties, PartialEq)]
pub struct MetadataProps {
    pub ids: Vec<String>,
}

const FIELDS: [(&str, &str); 4] = [
    ("album", "Album"),
    ("album_artist", "Album-Künstler"),
    ("artists", "Künstler (mit Kommas trennen)"),
    ("year", "Jahr"),
];

/// Changes the ticked fields of several tracks (administrators).
#[component(MetadataDialog)]
pub fn metadata_dialog(props: &MetadataProps) -> Html {
    let page = use_context::<Page>().expect("listen page");
    let fields = use_state(|| [None::<String>, None, None, None]);
    let busy = use_state(|| false);
    let error = use_state(String::new);
    let onsubmit = {
        let (fields, busy, error) = (fields.clone(), busy.clone(), error.clone());
        let (act, ids) = (page.act.clone(), props.ids.clone());
        Callback::from(move |event: SubmitEvent| {
            event.prevent_default();
            let mut patch = json!({});
            for ((key, _), value) in FIELDS.iter().zip(&*fields) {
                let Some(value) = value else { continue };
                patch[*key] = match *key {
                    "artists" => value
                        .split(',')
                        .map(str::trim)
                        .filter(|a| !a.is_empty())
                        .collect(),
                    "year" => json!(value.parse::<u32>().unwrap_or(0)),
                    _ => json!(value),
                };
            }
            busy.set(true);
            error.set(String::new());
            let (act, busy, error, ids) = (act.clone(), busy.clone(), error.clone(), ids.clone());
            spawn_local(async move {
                let body = json!({"track_ids": ids, "patch": patch});
                match api::request("PATCH", "/library/tracks/metadata", Some(body)).await {
                    Ok(_) => act.emit(Act::Patched(ids, patch)),
                    Err(reason) => {
                        error.set(reason);
                        busy.set(false);
                    }
                }
            });
        })
    };
    let change = |index: usize, value: fn(&HtmlInputElement) -> Option<String>| {
        let fields = fields.clone();
        move |input: HtmlInputElement| {
            let mut next = (*fields).clone();
            next[index] = value(&input);
            fields.set(next);
        }
    };
    html! {
        <Dialog label="Metadaten bearbeiten" busy={*busy}>
            { head(&format!("Metadaten für {} Titel", props.ids.len()),
                "Nur angehakte Felder werden geändert. Ein leeres Feld löscht seinen Wert. Die Änderungen gelten in der Bibliothek; Audiodateien und Ordner bleiben unverändert.") }
            <form {onsubmit}>
                { for FIELDS.iter().enumerate().map(|(index, (key, label))| {
                    let value = &fields[index];
                    let tick = change(index, |i| i.checked().then(String::new));
                    let edit = change(index, |i| Some(i.value()));
                    html! {
                        <div class="listen-field">
                            <label><input type="checkbox" checked={value.is_some()} disabled={*busy}
                                onchange={Callback::from(move |e: Event| tick(e.target_unchecked_into()))} />{ *label }</label>
                            <input aria-label={*label} type={if *key == "year" { "number" } else { "text" }} min="0" max="9999"
                                disabled={value.is_none() || *busy} value={value.clone().unwrap_or_default()}
                                oninput={Callback::from(move |e: InputEvent| edit(e.target_unchecked_into()))} />
                        </div>
                    }
                }) }
                { alert(&error) }
                <footer>
                    <button type="button" disabled={*busy} onclick={page.act.reform(|_: MouseEvent| Act::Close)}>{ "Abbrechen" }</button>
                    <button class="primary" disabled={*busy || fields.iter().all(Option::is_none)}>{ if *busy { "Speichere …" } else { "Änderungen speichern" } }</button>
                </footer>
            </form>
        </Dialog>
    }
}
