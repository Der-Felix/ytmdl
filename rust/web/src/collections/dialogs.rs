use super::{
    Ctx,
    ui::{
        Dialog, Load, artists, bytes, duration, failure, list, num, on_check, on_text, skeleton,
        text, use_load,
    },
};
use crate::api;
use serde_json::{Value, json};
use std::{collections::HashMap, rc::Rc};
use wasm_bindgen_futures::spawn_local;
use yew::prelude::*;

#[derive(Properties, PartialEq)]
pub struct AddProps {
    pub tracks: Rc<Vec<Value>>,
    pub onclose: Callback<()>,
}
async fn add(playlist: &str, tracks: &[Value]) -> Result<(), String> {
    let path = format!("/playlists/{}/tracks", api::encode(playlist));
    // Only the single call reports a title the playlist already has.
    let (path, body) = match tracks {
        [track] => (path, json!({"track_id": track["id"]})),
        _ => {
            let ids = tracks.iter().map(|t| &t["id"]).collect::<Vec<_>>();
            (format!("{path}/bulk"), json!({"track_ids": ids}))
        }
    };
    api::request("POST", &path, Some(body)).await.map(drop)
}
#[component(AddDialog)]
pub fn add_dialog(props: &AddProps) -> Html {
    let ctx = use_context::<Ctx>().expect("collections context");
    let (playlists, reload) = use_load("/playlists".into());
    let name = use_state(|| None::<String>);
    let busy = use_state(|| false);
    let error = use_state(|| None::<String>);
    // Adds to an existing playlist, or to a new one that is created first.
    let submit = {
        let (tracks, onclose) = (props.tracks.clone(), props.onclose.clone());
        let (name, busy, error) = (name.clone(), busy.clone(), error.clone());
        Callback::from(move |(id, title): (Option<String>, String)| {
            if *busy {
                return;
            }
            let (tracks, onclose, ctx) = (tracks.clone(), onclose.clone(), ctx.clone());
            let (name, busy, error) = (name.clone(), busy.clone(), error.clone());
            let reload = reload.clone();
            busy.set(true);
            error.set(None);
            spawn_local(async move {
                let result = async {
                    let id = match id {
                        Some(id) => id,
                        None => {
                            let body = json!({"name": title});
                            let created = api::request("POST", "/playlists", Some(body)).await?;
                            // A failed add below must not create the playlist a second time.
                            name.set(None);
                            reload.emit(());
                            text(&created, "id").to_owned()
                        }
                    };
                    add(&id, &tracks).await
                }
                .await;
                busy.set(false);
                match result {
                    Ok(()) => {
                        let message = if tracks.len() > 1 {
                            format!("{} Titel zur Playlist hinzugefügt", tracks.len())
                        } else {
                            "Zur Playlist hinzugefügt".into()
                        };
                        ctx.success(&message, title);
                        onclose.emit(());
                    }
                    Err(message) => error.set(Some(message)),
                }
            });
        })
    };
    let description = match props.tracks.as_slice() {
        [track] => format!("„{}“ auswählen", text(track, "title")),
        tracks => format!("{} Titel hinzufügen", tracks.len()),
    };
    let choices = |all: &Value| {
        let manual = list(all)
            .iter()
            .filter(|p| p["smart_rules"].is_null())
            .collect::<Vec<_>>();
        if manual.is_empty() {
            return html! { <p class="muted">{"Du hast noch keine Playlists."}</p> };
        }
        manual.into_iter().map(|playlist| {
            let (id, title) = (text(playlist, "id").to_owned(), text(playlist, "name").to_owned());
            let count = num(playlist, "track_count");
            html! {
                <button key={id.clone()} type="button" class="choice" disabled={*busy}
                    onclick={submit.reform({ let title = title.clone(); move |_| (Some(id.clone()), title.clone()) })}>
                    <strong>{title}</strong>
                    <span class="muted">{format!("{count} {}", if count == 1. { "Track" } else { "Tracks" })}</span>
                </button>
            }
        }).collect::<Html>()
    };
    html! {
        <Dialog title="Zur Playlist hinzufügen" {description} error={(*error).clone()} busy={*busy} onclose={props.onclose.clone()}>
            <div class="fields choices">
                {match &*playlists {
                    Load::Loading => skeleton("Playlists werden geladen", 3, "lines"),
                    Load::Failed(message) => html! { <p class="error" role="alert">{message}</p> },
                    Load::Ready(all) => choices(all),
                }}
            </div>
            if let Some(value) = &*name {
                <form onsubmit={{
                    let value = value.trim().to_owned();
                    submit.reform(move |event: SubmitEvent| { event.prevent_default(); (None, value.clone()) })
                }}>
                    <input type="text" aria-label="Name der neuen Playlist" placeholder="Playlist-Name..." autofocus=true
                        required=true maxlength="100" disabled={*busy} value={value.clone()}
                        oninput={on_text({ let name = name.clone(); move |value| name.set(Some(value)) })} />
                    <footer>
                        <button type="button" disabled={*busy} onclick={{ let name = name.clone(); move |_| name.set(None) }}>{"Abbrechen"}</button>
                        <button type="submit" class="primary" disabled={*busy || value.trim().is_empty()}>{"Erstellen & Hinzufügen"}</button>
                    </footer>
                </form>
            } else {
                <button type="button" disabled={*busy} onclick={{ let name = name.clone(); move |_| name.set(Some(String::new())) }}>
                    {"Neue Playlist erstellen"}</button>
            }
        </Dialog>
    }
}

/// Turns the ticked fields into the metadata patch; an empty field clears its value.
fn metadata_patch(fields: &HashMap<&'static str, String>) -> Value {
    fields
        .iter()
        .map(|(key, value)| {
            let value = match *key {
                "artists" => json!(
                    value
                        .split(',')
                        .map(str::trim)
                        .filter(|name| !name.is_empty())
                        .collect::<Vec<_>>()
                ),
                "year" => json!(value.trim().parse::<u32>().unwrap_or(0)),
                _ => json!(value),
            };
            ((*key).to_owned(), value)
        })
        .collect::<serde_json::Map<_, _>>()
        .into()
}
#[derive(Properties, PartialEq)]
pub struct MetadataProps {
    pub ids: Vec<String>,
    pub onsaved: Callback<()>,
    pub onclose: Callback<()>,
}
#[component(MetadataDialog)]
pub fn metadata_dialog(props: &MetadataProps) -> Html {
    let fields = use_state(HashMap::<&'static str, String>::new);
    let busy = use_state(|| false);
    let error = use_state(|| None::<String>);
    let onsubmit = {
        let (fields, busy, error) = (fields.clone(), busy.clone(), error.clone());
        let (ids, onsaved, onclose) = (
            props.ids.clone(),
            props.onsaved.clone(),
            props.onclose.clone(),
        );
        Callback::from(move |event: SubmitEvent| {
            event.prevent_default();
            if *busy || fields.is_empty() {
                return;
            }
            let body = json!({"track_ids": ids, "patch": metadata_patch(&fields)});
            let (busy, error) = (busy.clone(), error.clone());
            let (onsaved, onclose) = (onsaved.clone(), onclose.clone());
            busy.set(true);
            error.set(None);
            spawn_local(async move {
                let result = api::request("PATCH", "/library/tracks/metadata", Some(body)).await;
                busy.set(false);
                match result {
                    Ok(_) => {
                        onsaved.emit(());
                        onclose.emit(());
                    }
                    Err(message) => error.set(Some(message)),
                }
            });
        })
    };
    let change = |key: &'static str, value: Option<String>| {
        let mut next = (*fields).clone();
        match value {
            Some(value) => next.insert(key, value),
            None => next.remove(key),
        };
        next
    };
    html! {
        <Dialog title={format!("Metadaten für {} Titel", props.ids.len())} error={(*error).clone()} busy={*busy}
            onclose={props.onclose.clone()}
            description="Nur angehakte Felder werden geändert. Ein leeres Feld löscht seinen Wert. Die Änderungen gelten in der Bibliothek; Audiodateien und Ordner bleiben unverändert.">
            <form {onsubmit}>
                <div class="fields">
                    {for [("album", "Album"), ("album_artist", "Album-Künstler"),
                        ("artists", "Künstler (mit Kommas trennen)"), ("year", "Jahr")].map(|(key, label)| {
                        let value = fields.get(key).cloned();
                        let on = change(key, Some(String::new()));
                        let off = change(key, None);
                        let (toggle, edit, current) = (fields.clone(), fields.clone(), (*fields).clone());
                        html! {
                            <div key={key} class="field">
                                <label class="check"><input type="checkbox" checked={value.is_some()} disabled={*busy}
                                    onchange={on_check(move |ticked| toggle.set(if ticked { on.clone() } else { off.clone() }))} />{label}</label>
                                <input aria-label={label} disabled={value.is_none() || *busy}
                                    type={if key == "year" { "number" } else { "text" }}
                                    min={(key == "year").then_some("0")} max={(key == "year").then_some("9999")}
                                    value={value.clone().unwrap_or_default()}
                                    oninput={on_text(move |value| { let mut next = current.clone(); next.insert(key, value); edit.set(next) })} />
                            </div>
                        }
                    })}
                </div>
                <footer><button type="submit" class="primary" disabled={*busy || fields.is_empty()}>
                    {if *busy { "Speichere …" } else { "Änderungen speichern" }}</button></footer>
            </form>
        </Dialog>
    }
}

fn lyrics_state(state: &str) -> &'static str {
    match state {
        "available_synced" => "Synchronisierter Songtext im LRC-Format gespeichert.",
        "available_plain" => "Songtext ohne Zeitmarken gespeichert.",
        "instrumental" => "Als rein instrumental markiert.",
        "not_found" => "Kein Songtext bei den Anbietern gefunden.",
        _ => "Noch nicht gesucht.",
    }
}
pub fn lyrics_badge(state: &str) -> Html {
    let label = match state {
        "available_synced" => "Synchron",
        "available_plain" => "Text",
        "instrumental" => "Inst.",
        _ => return html! {},
    };
    html! { <span class="badge">{label}</span> }
}
pub fn codec_badge(track: &Value) -> Html {
    let codec = text(track, "codec");
    if codec.is_empty() {
        return html! {};
    }
    let rate = num(track, "bitrate_kbps").round();
    html! { <span class="badge">{codec.to_uppercase()}{if rate > 0. { format!(" {rate}k") } else { String::new() }}</span> }
}

#[derive(Properties, PartialEq)]
pub struct TrackProps {
    pub id: String,
    pub onclose: Callback<()>,
}
#[component(TrackDialog)]
pub fn track_dialog(props: &TrackProps) -> Html {
    let path = format!("/library/tracks/{}", api::encode(&props.id));
    let (state, reload) = use_load(path.clone());
    let busy = use_state(|| false);
    let error = use_state(|| None::<String>);
    let lyrics = use_state(|| false);
    if *lyrics && let Some(detail) = state.value() {
        return html! {
            <LyricsDialog track={detail["track"].clone()} onchanged={reload}
                onclose={Callback::from(move |()| lyrics.set(false))} />
        };
    }
    let act = |action: &'static str| {
        let (path, busy, error) = (format!("{path}/{action}"), busy.clone(), error.clone());
        Callback::from(move |_: MouseEvent| {
            let (path, busy, error) = (path.clone(), busy.clone(), error.clone());
            busy.set(true);
            error.set(None);
            spawn_local(async move {
                if let Err(message) = api::request("POST", &path, None).await {
                    error.set(Some(message));
                }
                busy.set(false);
            });
        })
    };
    let (title, description, body) = match &*state {
        Load::Loading => (
            "Track-Details".to_owned(),
            String::new(),
            skeleton("Details werden geladen", 3, "lines"),
        ),
        Load::Failed(message) => (
            "Track-Details".to_owned(),
            String::new(),
            failure(message, reload),
        ),
        Load::Ready(detail) => {
            let (track, file) = (&detail["track"], &detail["file"]);
            let album = text(track, "album");
            let description = if album.is_empty() {
                artists(track)
            } else {
                format!("{} · {album}", artists(track))
            };
            let of = |value: &str, total: &str, missing: &str| {
                let (value, total) = (num(track, value), num(track, total));
                let value = if value > 0. {
                    value.to_string()
                } else {
                    missing.into()
                };
                if total > 0. {
                    format!("{value} / {total}")
                } else {
                    value
                }
            };
            let known = |value: &str| if value.is_empty() { "–" } else { value }.to_owned();
            let fact =
                |label: &str, value: String| html! { <div><dt>{label}</dt><dd>{value}</dd></div> };
            let rate = num(file, "sample_rate");
            let format = [text(file, "container"), text(file, "codec")]
                .into_iter()
                .find(|value| !value.is_empty());
            let body = html! {
                <>
                    <dl class="facts">
                        {fact("Track", of("track_number", "track_total", "–"))}
                        {fact("Disc", of("disc_number", "disc_total", "1"))}
                        {fact("Jahr", of("year", "", "–"))}
                        {fact("Dauer", duration(num(track, "duration_ms")))}
                    </dl>
                    <h3>{"Audiodatei"}</h3>
                    if file.is_object() {
                        <code>{text(file, "path")}</code>
                        <dl class="facts">
                            {fact("Größe", bytes(num(file, "size_bytes")))}
                            {fact("Format", known(format.unwrap_or_default()))}
                            {fact("Rate", if rate > 0. { format!("{:.1} kHz", rate / 1000.) } else { "–".into() })}
                            {fact("Kanäle", match num(file, "channels") as u32 { 0 => "–".into(), 2 => "Stereo".into(), n => format!("{n}ch") })}
                        </dl>
                    } else {
                        <p class="muted">{"Keine Datei mit diesem Track verknüpft."}</p>
                    }
                    <h3>{"Identifikatoren"}</h3>
                    <dl class="facts">
                        {fact("ISRC", known(text(track, "isrc")))}
                        {fact("Quelle", known(text(track, "source_provider")))}
                        if !text(&detail["release"], "release_type").is_empty() {
                            {fact("Albumtyp", text(&detail["release"], "release_type").to_uppercase())}
                        }
                    </dl>
                    <h3>{"Songtext-Status"}</h3>
                    <p>{lyrics_state(text(track, "lyrics_state"))}
                        if !text(track, "lyrics_provider").is_empty() {
                            <span class="muted">{format!(" Quelle: {}", text(track, "lyrics_provider").to_uppercase())}</span>
                        }</p>
                    if !text(detail, "lyrics_path").is_empty() { <code>{text(detail, "lyrics_path")}</code> }
                    <button type="button" onclick={move |_| lyrics.set(true)}>{"Songtext ansehen und verwalten"}</button>
                </>
            };
            (text(track, "title").to_owned(), description, body)
        }
    };
    let blocked = *busy || state.value().is_none();
    html! {
        <Dialog {title} {description} wide=true error={(*error).clone()} onclose={props.onclose.clone()}>
            <div class="fields">{body}</div>
            <footer>
                <button type="button" disabled={blocked} onclick={act("retag")}>{"Retag"}</button>
                <button type="button" disabled={blocked} onclick={act("redownload")}>{"Neu laden"}</button>
                <button type="button" onclick={props.onclose.reform(|_| ())}>{"Schließen"}</button>
            </footer>
        </Dialog>
    }
}

/// Lines of an LRC text as (seconds, "mm:ss", text), in time order.
fn parse_lrc(raw: &str) -> Vec<(f64, String, String)> {
    let mut lines = Vec::new();
    for raw in raw.lines() {
        let (mut rest, mut times) = (raw.trim(), Vec::new());
        while let Some((stamp, after)) = rest.strip_prefix('[').and_then(|r| r.split_once(']')) {
            let Some((minutes, seconds)) = stamp.split_once(':') else {
                break;
            };
            let (Ok(minutes), Ok(seconds)) = (minutes.parse::<u32>(), seconds.parse::<f64>())
            else {
                break;
            };
            times.push((f64::from(minutes) * 60. + seconds, minutes, seconds as u32));
            rest = after.trim_start();
        }
        lines.extend(
            times
                .into_iter()
                .map(|(at, m, s)| (at, format!("{m:02}:{s:02}"), rest.to_owned())),
        );
    }
    lines.sort_by(|a, b| a.0.total_cmp(&b.0));
    lines
}

#[derive(Properties, PartialEq)]
struct LyricsProps {
    track: Value,
    onchanged: Callback<()>,
    onclose: Callback<()>,
}
#[component(LyricsDialog)]
fn lyrics_dialog(props: &LyricsProps) -> Html {
    let track = &props.track;
    let path = format!("/library/tracks/{}/lyrics", api::encode(text(track, "id")));
    let (state, _) = use_load(path.clone());
    let busy = use_state(|| false);
    let error = use_state(|| None::<String>);
    let stamps = use_state(|| false);
    let act = |method: &'static str, path: String| {
        let (state, busy, error) = (state.clone(), busy.clone(), error.clone());
        let onchanged = props.onchanged.clone();
        Callback::from(move |_: MouseEvent| {
            let (path, state, busy, error) =
                (path.clone(), state.clone(), busy.clone(), error.clone());
            let onchanged = onchanged.clone();
            busy.set(true);
            error.set(None);
            spawn_local(async move {
                match api::request(method, &path, None).await {
                    Ok(lyrics) => {
                        state.set(Load::Ready(lyrics.into()));
                        onchanged.emit(());
                    }
                    Err(message) => error.set(Some(message)),
                }
                busy.set(false);
            });
        })
    };
    let refresh = act("POST", format!("{path}/refresh"));
    let lyrics = state.value().unwrap_or_default();
    let (kind, content) = (text(&lyrics, "state"), text(&lyrics, "content"));
    let synced = kind == "available_synced" || lyrics["synced"] == true;
    let lines = if synced {
        parse_lrc(content)
    } else {
        Vec::new()
    };
    let mut description = artists(track);
    for part in [
        text(track, "album").to_owned(),
        match text(&lyrics, "provider") {
            "" => String::new(),
            provider => format!("Quelle: {}", provider.to_uppercase()),
        },
    ] {
        if !part.is_empty() {
            description = format!("{description} · {part}");
        }
    }
    let note = |title: &str, body: &str| html! { <div class="blank"><strong>{title}</strong><p class="muted">{body}</p></div> };
    let body = match &*state {
        Load::Loading => skeleton("Songtext wird geladen", 4, "lines"),
        Load::Failed(message) => html! { <p class="error" role="alert">{message}</p> },
        Load::Ready(_) if !lines.is_empty() => lines
            .iter()
            .map(|(_, stamp, line)| html! {
                <p class="lyric">if *stamps { <span class="muted">{stamp}</span> }<span>{line}</span></p>
            })
            .collect(),
        Load::Ready(_) if !content.is_empty() => html! { <p class="plain">{content}</p> },
        Load::Ready(_) if kind == "instrumental" => note(
            "Instrumentaler Titel",
            "Für diesen Track ist hinterlegt, dass kein Gesang vorhanden ist.",
        ),
        Load::Ready(_) if kind == "not_found" => note(
            "Kein Songtext gefunden",
            "Bei den konfigurierten Providern (LRCLIB, YouTube Music) wurden keine Texte gefunden.",
        ),
        Load::Ready(_) => note(
            "Kein Songtext vorhanden",
            "Über „Aktualisieren“ wird nach einem Songtext gesucht.",
        ),
    };
    let blocked = *busy || matches!(&*state, Load::Loading);
    html! {
        <Dialog title={text(track, "title").to_owned()} {description} wide=true error={(*error).clone()} onclose={props.onclose.clone()}>
            if !lines.is_empty() {
                <label class="check"><input type="checkbox" checked={*stamps}
                    onchange={on_check({ let stamps = stamps.clone(); move |on| stamps.set(on) })} />{"Zeitstempel"}</label>
            }
            <div class="fields lyrics">{body}</div>
            <footer>
                <button type="button" disabled={blocked} onclick={refresh}>{"Aktualisieren"}</button>
                if !content.is_empty() {
                    <button type="button" class="danger" disabled={blocked} onclick={act("DELETE", path)}>{"Löschen"}</button>
                }
                <button type="button" onclick={props.onclose.reform(|_| ())}>{"Schließen"}</button>
            </footer>
        </Dialog>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_repeated_timestamps_in_order() {
        let lines = parse_lrc("[ar:Jemand]\n[00:12.50][00:02]Hallo\nohne Zeit\n[01:05.1]Ende");
        let seen = lines
            .iter()
            .map(|(_, stamp, line)| (stamp.as_str(), line.as_str()))
            .collect::<Vec<_>>();
        assert_eq!(
            seen,
            [("00:02", "Hallo"), ("00:12", "Hallo"), ("01:05", "Ende")]
        );
    }

    #[test]
    fn patches_only_ticked_fields() {
        let fields = HashMap::from([
            ("album", String::new()),
            ("artists", "A, ,B".into()),
            ("year", "1999".into()),
        ]);
        assert_eq!(
            metadata_patch(&fields),
            json!({"album":"","artists":["A","B"],"year":1999})
        );
    }
}
