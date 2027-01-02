//! Small pieces the player's views share, and its dialogs.
use super::js;
use super::state::{self, State, Track, id, text};
use super::{act, read, start_radio, toggle_favorite, undo_clear, use_player};
use crate::api;
use gloo_timers::callback::Timeout;
use serde_json::{Value, json};
use std::rc::Rc;
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::spawn_local;
use yew::prelude::*;

/// Shapes from Lucide (ISC licence).
pub fn icon(name: &str) -> Html {
    let d = match name {
        "up" => "m6 15 6-6 6 6",
        "down" => "m6 9 6 6 6-6",
        "play" => "M6 4.5v15a1 1 0 0 0 1.5.9l12.4-7.5a1 1 0 0 0 0-1.8L7.5 3.6A1 1 0 0 0 6 4.5z",
        "pause" => {
            "M6 3h3a1 1 0 0 1 1 1v16a1 1 0 0 1-1 1H6a1 1 0 0 1-1-1V4a1 1 0 0 1 1-1zM15 3h3a1 1 0 0 1 1 1v16a1 1 0 0 1-1 1h-3a1 1 0 0 1-1-1V4a1 1 0 0 1 1-1z"
        }
        "previous" => "M19 5v14L8 12zM4 20V4",
        "next" => "M5 5v14l11-7zM20 4v16",
        "shuffle" => {
            "m18 14 4 4-4 4m0-20 4 4-4 4M2 18h1.97a4 4 0 0 0 3.3-1.7l5.46-8.6a4 4 0 0 1 3.3-1.7H22M2 6h1.97a4 4 0 0 1 3.6 2.2M22 18h-6.04a4 4 0 0 1-3.3-1.8l-.36-.45"
        }
        "repeat" => "m17 2 4 4-4 4M3 11v-1a4 4 0 0 1 4-4h14M7 22l-4-4 4-4M21 13v1a4 4 0 0 1-4 4H3",
        "repeat-one" => {
            "m17 2 4 4-4 4M3 11v-1a4 4 0 0 1 4-4h14M7 22l-4-4 4-4M21 13v1a4 4 0 0 1-4 4H3M11 10h1v4"
        }
        "volume" => "M11 5 6 9H3v6h3l5 4zM16 9a5 5 0 0 1 0 6M19.4 18.4a9 9 0 0 0 0-12.8",
        "muted" => "M11 5 6 9H3v6h3l5 4zM22 9l-6 6M16 9l6 6",
        "queue" => "M16 5H3M11 12H3M11 19H3M21 16V5M15 16a3 3 0 1 0 6 0 3 3 0 1 0-6 0",
        "expand" => "M15 3h6v6M21 3l-7 7M3 21l7-7M9 21H3v-6",
        "shrink" => "M4 14h6v6M20 10h-6V4M14 10l7-7M3 21l7-7",
        "lyrics" => {
            "M12 2a3 3 0 0 0-3 3v7a3 3 0 0 0 6 0V5a3 3 0 0 0-3-3zM19 10v2a7 7 0 0 1-14 0v-2M12 19v3"
        }
        "equalizer" => "M4 21v-7M4 10V3M12 21v-9M12 8V3M20 21v-5M20 12V3M2 14h4M10 8h4M18 16h4",
        "audio" => {
            "M3 14h3a2 2 0 0 1 2 2v3a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-7a9 9 0 0 1 18 0v7a2 2 0 0 1-2 2h-1a2 2 0 0 1-2-2v-3a2 2 0 0 1 2-2h3"
        }
        "speed" => "m12 14 4-4M3.34 19a10 10 0 1 1 17.32 0",
        "sleep" => "M12 3a6 6 0 0 0 9 9 9 9 0 1 1-9-9z",
        "heart" => "M12 20.5 4 12.6a5 5 0 0 1 7.1-7l.9.9.9-.9a5 5 0 0 1 7.1 7z",
        "close" => "M18 6 6 18M6 6l12 12",
        "grip" => "M9 5h.01M9 12h.01M9 19h.01M15 5h.01M15 12h.01M15 19h.01",
        "radio" => {
            "M16.2 7.8a6 6 0 0 1 0 8.4M19.1 4.9a10 10 0 0 1 0 14.2M4.9 19.1a10 10 0 0 1 0-14.2M7.8 16.2a6 6 0 0 1 0-8.4M12 12h.01"
        }
        "device" => {
            "M18 8V6a2 2 0 0 0-2-2H4a2 2 0 0 0-2 2v7a2 2 0 0 0 2 2h8M10 19v-4M7 19h5M18 12h2a2 2 0 0 1 2 2v6a2 2 0 0 1-2 2h-2a2 2 0 0 1-2-2v-6a2 2 0 0 1 2-2z"
        }
        "more" => "M5 12h.01M12 12h.01M19 12h.01",
        "add" => "M16 5H3M11 12H3M16 19H3M18 9v6M21 12h-6",
        _ => "",
    };
    html! { <svg class="player-icon" viewBox="0 0 24 24" aria-hidden="true"><path d={d} /></svg> }
}

#[derive(Properties, PartialEq)]
pub struct IconButtonProps {
    pub icon: &'static str,
    pub label: AttrValue,
    pub onclick: Callback<()>,
    #[prop_or_default]
    pub class: Classes,
    /// For buttons that stay on or off.
    #[prop_or_default]
    pub pressed: Option<bool>,
    #[prop_or_default]
    pub disabled: bool,
}
#[component(IconButton)]
pub fn icon_button(p: &IconButtonProps) -> Html {
    let pressed = p.pressed.map(|on| if on { "true" } else { "false" });
    html! {
        <button type="button" class={classes!("player-button", p.class.clone())} title={p.label.clone()}
            aria-label={p.label.clone()} aria-pressed={pressed} disabled={p.disabled}
            onclick={p.onclick.reform(|_| ())}>{icon(p.icon)}</button>
    }
}

/// "3:41", or a dash while the duration is unknown.
pub fn length(seconds: f64) -> String {
    if seconds > 0. {
        clock(seconds.round())
    } else {
        "—".into()
    }
}
pub fn clock(seconds: f64) -> String {
    let all = seconds.max(0.) as u64;
    let (hours, minutes, seconds) = (all / 3600, all / 60 % 60, all % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}
/// The local cover. That of the release, so an album loads one image.
pub fn cover_url(t: &Value, size: u32) -> String {
    match text(t, "release_id") {
        "" => format!("/api/v1/library/tracks/{}/artwork", api::encode(id(t))),
        release => {
            let hash = text(t, "cover_hash");
            let version = if hash.is_empty() {
                String::new()
            } else {
                format!("?v={}", api::encode(hash))
            };
            format!(
                "/api/v1/library/releases/{}/cover/{size}{version}",
                api::encode(release)
            )
        }
    }
}
pub fn provider_cover(t: &Value) -> Option<String> {
    Some(text(t, "cover_url"))
        .filter(|u| u.starts_with("https://"))
        .map(String::from)
}

#[derive(Properties, PartialEq)]
pub struct CoverProps {
    pub track: Track,
    pub size: u32,
    #[prop_or_default]
    pub class: Classes,
}
/// The local cover, else the provider's, else an empty tile.
#[component(Cover)]
pub fn cover(p: &CoverProps) -> Html {
    let (local, other) = (cover_url(&p.track, p.size), provider_cover(&p.track));
    let failed = use_state(Vec::<String>::new);
    let source = [Some(local), other]
        .into_iter()
        .flatten()
        .find(|s| !failed.contains(s));
    let onerror = {
        let (failed, source) = (failed.clone(), source.clone());
        Callback::from(move |_: Event| {
            failed.set(failed.iter().cloned().chain(source.clone()).collect());
        })
    };
    html! {
        <span class={classes!("player-cover", p.class.clone())}>
            if let Some(source) = source { <img src={source} alt="" loading="lazy" draggable="false" {onerror} /> }
        </span>
    }
}

pub fn artist_link(t: &Value) -> Html {
    link("/library/artists/", text(t, "artist_id"), state::artists(t))
}
pub fn album_link(t: &Value) -> Html {
    link(
        "/library/releases/",
        text(t, "release_id"),
        text(t, "album").to_owned(),
    )
}
fn link(base: &str, id: &str, name: String) -> Html {
    if id.is_empty() || name.is_empty() {
        html! { <span>{name}</span> }
    } else {
        html! { <a href={format!("{base}{}", api::encode(id))}>{name}</a> }
    }
}
pub fn number(event: &InputEvent) -> f64 {
    event
        .target_unchecked_into::<web_sys::HtmlInputElement>()
        .value()
        .parse()
        .unwrap_or(0.)
}
pub fn chosen(event: &Event) -> String {
    event
        .target_unchecked_into::<web_sys::HtmlSelectElement>()
        .value()
}

#[derive(Properties, PartialEq)]
pub struct ModalProps {
    pub title: AttrValue,
    pub onclose: Callback<()>,
    pub children: Html,
    #[prop_or_default]
    pub class: Classes,
}
/// A native modal dialog: it keeps the focus, and Escape closes it. Mounted means open.
#[component(Modal)]
pub fn modal(p: &ModalProps) -> Html {
    let node = use_node_ref();
    {
        let node = node.clone();
        use_effect_with((), move |()| {
            let dialog: Option<js::Dialog> = node.get().map(|n| n.unchecked_into());
            if let Some(dialog) = &dialog {
                let _ = dialog.show_modal();
            }
            // Closing hands the focus back to where it was.
            move || {
                if let Some(dialog) = dialog {
                    dialog.close()
                }
            }
        });
    }
    let backdrop = {
        let (node, onclose) = (node.clone(), p.onclose.clone());
        Callback::from(move |e: MouseEvent| {
            if e.target().and_then(|t| t.dyn_into::<web_sys::Node>().ok()) == node.get() {
                onclose.emit(());
            }
        })
    };
    html! {
        <dialog ref={node} class={classes!("player-dialog", p.class.clone())} aria-label={p.title.clone()}
            onclick={backdrop} onclose={p.onclose.reform(|_| ())}>
            <div class="player-dialog-body">
                <header class="row">
                    <h2>{&p.title}</h2>
                    <IconButton icon="close" label="Schließen" onclick={p.onclose.clone()} />
                </header>
                {p.children.clone()}
            </div>
        </dialog>
    }
}

/// Results of player actions, and failures of the playback.
#[component(Notices)]
pub fn notices() -> Html {
    let notice = use_player(|s| s.notice.clone());
    let failure = use_player(|s| {
        s.error
            .clone()
            .zip(s.current().map(|t| text(t, "title").to_owned()))
    });
    use_effect_with((*notice).clone(), |notice| {
        let hide = notice.as_ref().map(|shown| {
            let shown = shown.clone();
            let time = if shown.undo || shown.error || shown.link.is_some() {
                10_000
            } else {
                4_000
            };
            Timeout::new(time, move || {
                act(|s| {
                    if s.notice.as_ref() == Some(&shown) {
                        s.notice = None
                    }
                })
            })
        });
        move || drop(hide)
    });
    let dismiss = |_: MouseEvent| act(|s| s.notice = None);
    html! {
        <div class="player-notices">
            <div role="alert">
                if let Some((error, title)) = &*failure {
                    <p class="player-notice error">
                        <span>{format!("„{title}“: {error}")}</span>
                        <button type="button" onclick={|_| act(State::play)}>{"Erneut versuchen"}</button>
                    </p>
                }
                if let Some(n) = notice.as_ref().filter(|n| n.error) {
                    <p class="player-notice error"><span>{&n.text}</span>
                        <button type="button" onclick={dismiss}>{"Schließen"}</button></p>
                }
            </div>
            <div role="status">
                if let Some(n) = notice.as_ref().filter(|n| !n.error) {
                    <p class="player-notice">
                        <span>{&n.text}</span>
                        if n.undo { <button type="button" onclick={|_| undo_clear()}>{"Rückgängig"}</button> }
                        if let Some(to) = n.link.clone() { <a href={to} onclick={dismiss}>{"Öffnen"}</a> }
                    </p>
                }
            </div>
        </div>
    }
}

#[derive(Properties, PartialEq)]
pub struct CloseProps {
    pub onclose: Callback<()>,
}
#[component(Help)]
pub fn help(p: &CloseProps) -> Html {
    let rows = [
        ("Leertaste", "Wiedergabe / Pause"),
        ("← / →", "5 Sekunden zurück / vor"),
        ("Umschalt + ←", "Vorheriger Titel"),
        ("Umschalt + →", "Nächster Titel"),
        ("Umschalt + ↑", "Lauter"),
        ("Umschalt + ↓", "Leiser"),
        ("M", "Stummschalten"),
        ("S", "Zufallswiedergabe"),
        ("R", "Wiederholen: Aus, Warteschlange, Titel"),
        ("?", "Diese Übersicht"),
        ("Esc", "Seitenbereich, dann großen Player schließen"),
    ];
    html! {
        <Modal title="Tastenkürzel" onclose={p.onclose.clone()}>
            <p class="muted">{"Gelten überall in der App, solange kein Eingabefeld, Menü oder Knopf den Fokus hat."}</p>
            <dl class="player-keys">
                {for rows.iter().map(|(key, what)| html! {<><dt><kbd>{*key}</kbd></dt><dd>{*what}</dd></>})}
            </dl>
        </Modal>
    }
}

#[derive(Properties, PartialEq)]
pub struct ActionsProps {
    pub track: Track,
    /// Opens with the choice of a playlist.
    #[prop_or_default]
    pub playlists: bool,
    /// Entries only the caller can offer.
    #[prop_or_default]
    pub children: Html,
    pub onclose: Callback<()>,
}
/// What can be done with one track.
#[component(TrackActions)]
pub fn track_actions(p: &ActionsProps) -> Html {
    let choosing = use_state(|| p.playlists);
    let key = id(&p.track).to_owned();
    let favorite = {
        let key = key.clone();
        *use_player(move |s| s.favorites.contains(&key))
    };
    let close = p.onclose.clone();
    if *choosing {
        return html! { <AddToPlaylist track={p.track.clone()} onclose={close} /> };
    }
    let radio = {
        let (track, close) = (p.track.clone(), close.clone());
        Callback::from(move |_: MouseEvent| {
            start_radio(track.clone());
            close.emit(());
        })
    };
    let heart = {
        let close = close.clone();
        Callback::from(move |_: MouseEvent| {
            toggle_favorite(key.clone());
            close.emit(());
        })
    };
    let choose = {
        let choosing = choosing.clone();
        Callback::from(move |_: MouseEvent| choosing.set(true))
    };
    let go = close.reform(|_: MouseEvent| ());
    let (artist, album) = (text(&p.track, "artist_id"), text(&p.track, "release_id"));
    html! {
        <Modal title={text(&p.track, "title").to_owned()} onclose={close}>
            <div class="player-actions">
                {p.children.clone()}
                <button type="button" onclick={radio}>{"Song-Radio starten"}</button>
                <button type="button" onclick={choose}>{"Zu Playlist hinzufügen …"}</button>
                <button type="button" onclick={heart}>
                    {if favorite { "Aus Favoriten entfernen" } else { "Zu Favoriten hinzufügen" }}
                </button>
                if !artist.is_empty() {
                    <a href={format!("/library/artists/{}", api::encode(artist))} onclick={go.clone()}>{"Zum Künstler"}</a>
                }
                if !album.is_empty() {
                    <a href={format!("/library/releases/{}", api::encode(album))} onclick={go}>{"Zum Album"}</a>
                }
            </div>
        </Modal>
    }
}

/// Creates the playlist and fills it, at most 100 titles per request.
async fn create_playlist(name: &str, ids: &[String]) -> Result<Value, String> {
    let list = api::request("POST", "/playlists", Some(json!({"name": name}))).await?;
    let path = format!("/playlists/{}/tracks/bulk", api::encode(id(&list)));
    for (i, part) in ids.chunks(100).enumerate() {
        api::request("POST", &path, Some(json!({"track_ids": part}))).await.map_err(|error| {
            format!(
                "Die Playlist „{name}“ wurde angelegt, aber nur {} von {} Titeln hinzugefügt. {error}",
                i * 100,
                ids.len()
            )
        })?;
    }
    Ok(list)
}
fn saved(text: String, playlist: &str) {
    act(|s| {
        s.notify(text, false);
        if let Some(notice) = &mut s.notice {
            notice.link = Some(format!("/playlists/{}", api::encode(playlist)));
        }
    });
}

#[derive(Properties, PartialEq)]
struct AddProps {
    track: Track,
    onclose: Callback<()>,
}
#[component(AddToPlaylist)]
fn add_to_playlist(p: &AddProps) -> Html {
    let lists = use_state(|| None::<Rc<Vec<Value>>>);
    let error = use_state(String::new);
    let busy = use_state(|| false);
    {
        let (lists, error) = (lists.setter(), error.setter());
        use_effect_with((), move |()| {
            spawn_local(async move {
                match api::get("/playlists").await {
                    // Smart playlists fill themselves.
                    Ok(Value::Array(all)) => {
                        lists.set(Some(Rc::new(
                            all.into_iter()
                                .filter(|l| l["smart_rules"].is_null())
                                .collect(),
                        )));
                    }
                    Ok(_) => lists.set(Some(Rc::default())),
                    Err(e) => error.set(e),
                }
            });
        });
    }
    // An id, or nothing for a playlist of this name.
    let add = {
        let (track, close) = (id(&p.track).to_owned(), p.onclose.clone());
        let (error, busy) = (error.setter(), busy.clone());
        Callback::from(move |(list, name): (Option<String>, String)| {
            if *busy {
                return;
            }
            busy.set(true);
            let (track, close, error, busy) =
                (track.clone(), close.clone(), error.clone(), busy.clone());
            spawn_local(async move {
                let done = match list {
                    Some(list) => {
                        let path = format!("/playlists/{}/tracks", api::encode(&list));
                        api::request("POST", &path, Some(json!({"track_id": track})))
                            .await
                            .map(|_| list)
                    }
                    None => create_playlist(&name, &[track])
                        .await
                        .map(|l| id(&l).to_owned()),
                };
                busy.set(false);
                match done {
                    Ok(list) => {
                        saved(format!("Zu „{name}“ hinzugefügt."), &list);
                        close.emit(());
                    }
                    Err(e) => error.set(e),
                }
            });
        })
    };
    let create = add.reform(|name| (None, name));
    html! {
        <Modal title="Zur Playlist hinzufügen" onclose={p.onclose.clone()}>
            <p class="muted">{format!("„{}“", text(&p.track, "title"))}</p>
            if !error.is_empty() { <p class="error" role="alert">{&*error}</p> }
            <div class="player-actions">
                {match &*lists {
                    None if error.is_empty() => html! { <p class="muted" role="status">{"Playlists werden geladen …"}</p> },
                    None => Html::default(),
                    Some(all) if all.is_empty() => html! { <p class="muted">{"Du hast noch keine Playlists."}</p> },
                    Some(all) => all.iter().map(|l| {
                        let (list, name) = (id(l).to_owned(), text(l, "name").to_owned());
                        let onclick = add.reform(move |_: MouseEvent| (Some(list.clone()), name.clone()));
                        html! {
                            <button type="button" key={id(l).to_owned()} disabled={*busy} {onclick}>
                                {text(l, "name")}<small class="muted">{format!("{} Titel", l["track_count"].as_u64().unwrap_or(0))}</small>
                            </button>
                        }
                    }).collect::<Html>(),
                }}
            </div>
            <NameForm label="Neue Playlist" button="Anlegen und hinzufügen" busy={*busy} onsubmit={create} />
        </Modal>
    }
}

#[derive(Properties, PartialEq)]
pub struct NameProps {
    pub label: AttrValue,
    pub button: AttrValue,
    #[prop_or_default]
    pub value: String,
    #[prop_or_default]
    pub busy: bool,
    pub onsubmit: Callback<String>,
}
#[component(NameForm)]
pub fn name_form(p: &NameProps) -> Html {
    let field = use_node_ref();
    let error = use_state(|| "");
    let onsubmit = {
        let (field, error, done) = (field.clone(), error.setter(), p.onsubmit.clone());
        Callback::from(move |e: SubmitEvent| {
            e.prevent_default();
            let name = field
                .cast::<web_sys::HtmlInputElement>()
                .map(|i| i.value())
                .unwrap_or_default();
            // The server counts bytes, so umlauts count twice.
            match name.trim() {
                "" => error.set("Bitte gib einen Namen ein."),
                name if name.len() > 128 => error.set("Der Name ist zu lang."),
                name => {
                    error.set("");
                    done.emit(name.into());
                }
            }
        })
    };
    html! {
        <form class="player-name" {onsubmit}>
            <label>{&p.label}<input ref={field} type="text" value={p.value.clone()} maxlength="100" disabled={p.busy} /></label>
            <button class="primary" disabled={p.busy}>{&p.button}</button>
            if !error.is_empty() { <p class="error" role="alert">{*error}</p> }
        </form>
    }
}

#[component(SaveQueue)]
pub fn save_queue(p: &CloseProps) -> Html {
    let busy = use_state(|| false);
    let error = use_state(String::new);
    let name = use_memo((), |()| {
        let title = read(|s| s.context.as_ref().map(|c| text(c, "title").to_owned()));
        let now = js_sys::Date::new_0();
        let (day, month, year) = (now.get_date(), now.get_month() + 1, now.get_full_year());
        format!(
            "{} · {day:02}.{month:02}.{year}",
            title.as_deref().unwrap_or("Warteschlange")
        )
    });
    let onsubmit = {
        let (busy, error, close) = (busy.clone(), error.setter(), p.onclose.clone());
        Callback::from(move |name: String| {
            let mut ids: Vec<String> = Vec::new();
            let mut seen = std::collections::HashSet::new();
            read(|s| {
                ids.extend(
                    s.queue
                        .iter()
                        .map(|t| id(t).to_owned())
                        .filter(|i| seen.insert(i.clone())),
                )
            });
            if *busy || ids.is_empty() {
                return;
            }
            busy.set(true);
            let (busy, error, close) = (busy.clone(), error.clone(), close.clone());
            spawn_local(async move {
                let done = create_playlist(&name, &ids).await;
                busy.set(false);
                match done {
                    Ok(list) => {
                        saved(
                            format!("„{name}“ mit {} Titeln gespeichert.", ids.len()),
                            id(&list),
                        );
                        close.emit(());
                    }
                    Err(e) => error.set(e),
                }
            });
        })
    };
    html! {
        <Modal title="Warteschlange als Playlist speichern" onclose={p.onclose.clone()}>
            if !error.is_empty() { <p class="error" role="alert">{&*error}</p> }
            <NameForm label="Name" button="Speichern" value={(*name).clone()} busy={*busy} {onsubmit} />
        </Modal>
    }
}
