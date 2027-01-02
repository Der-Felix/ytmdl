//! History, radio, handoff, covers, trash and audio recognition.
use super::{detail::ArtworkEditor, duplicates::DuplicatePanel, ui::*, util::*};
use crate::api;
use serde_json::{Value, json};
use std::{cell::Cell, rc::Rc};
use wasm_bindgen::JsValue;
use yew::prelude::*;

#[derive(Properties, PartialEq)]
pub struct ToolsProps {
    /// The tool an address names.
    pub tool: String,
}

const TOOLS: [(&str, &str); 7] = [
    ("history", "Hörverlauf"),
    ("radio", "Song-Radio"),
    ("handoff", "Geräteübergabe"),
    ("duplicates", "Mögliche Duplikate"),
    ("artwork", "Cover verwalten"),
    ("trash", "Papierkorb"),
    ("audio", "Audioerkennung"),
];

#[component(ToolsPanel)]
pub fn tools_panel(p: &ToolsProps) -> Html {
    let ctx = use_ctx();
    let allowed = move |tool: &str| ctx.admin || !matches!(tool, "trash" | "audio");
    let open = TOOLS
        .iter()
        .find(|x| x.0 == p.tool && allowed(x.0))
        .map_or("history", |x| x.0);
    html! {<section class="card lib-stack">
        <div class="lib-tools small">{for TOOLS.into_iter().filter(|x| allowed(x.0)).map(|(id, label)| {
            choice(label, open == id, click(move || super::lists::update(&[("tool", id)])))
        })}</div>
        {match open {
            "radio" => html! {<RadioPanel/>},
            "handoff" => html! {<HandoffPanel/>},
            "duplicates" => html! {<DuplicatePanel/>},
            "artwork" => html! {<ArtworkPanel/>},
            "trash" => html! {<TrashPanel/>},
            "audio" => html! {<AudioPanel/>},
            _ => html! {<HistoryPanel/>},
        }}
    </section>}
}

/// A short list of tracks with cover, title and the track menu.
fn track_lines(ctx: &Ctx, tracks: &Rc<Vec<Item>>, text: impl Fn(&Value) -> String) -> Html {
    let details = Callback::from(|t: Item| api::navigate(&track_href(s(&t, "id"))));
    html! {<ul class="lib-lines">{for tracks.iter().enumerate().map(|(at, t)| {
        let (queue, double) = (tracks.clone(), tracks.clone());
        let begin = move |e: MouseEvent| if is_row_gesture(&e) {start(&double, at)};
        html! {<li key={at} class={ctx.is_current(t).then_some("on")} ondblclick={begin} oncontextmenu={context_menu(ctx, t, &details)}>
            <Cover src={track_cover(t)} fallback={s(t, "cover_url").to_owned()}/>
            <div class="lib-name"><button type="button" class="lib-title" aria-label={format!("{} abspielen", s(t, "title"))} onclick={click(move || start(&queue, at))}>{s(t, "title")}</button>
                <small class="muted">{artist_link(t)}{text(t)}</small></div>
            {menu_button(ctx, t, &details)}</li>}
    })}</ul>}
}

#[component(HistoryPanel)]
fn history_panel() -> Html {
    let ctx = use_ctx();
    let sort = use_state(|| "recent");
    let fetched = use_get(format!("/history?sort={}", *sort));
    let task = use_task();
    let asking = use_state(|| false);
    let answer = fetched.answer();
    let tracks: Rc<Vec<Item>> = Rc::new(
        answer
            .as_ref()
            .map(|a| arr(a, "data").iter().cloned().map(Rc::new).collect())
            .unwrap_or_default(),
    );
    let pick = |to: &'static str| {
        let sort = sort.clone();
        click(move || sort.set(to))
    };
    let ask = |on: bool| {
        let asking = asking.clone();
        click(move || asking.set(on))
    };
    let clear = {
        let (task, asking, reload) = (task.clone(), asking.clone(), fetched.reload.clone());
        click(move || {
            let (asking, reload) = (asking.clone(), reload.clone());
            task.send("DELETE", "/history".into(), None, move |_| {
                crate::listen::forget_preview();
                asking.set(false);
                reload.emit(());
            });
        })
    };
    html! {<><div class="lib-tools small">{choice("Zuletzt gehört", *sort == "recent", pick("recent"))}{choice("Häufig gespielt", *sort == "frequent", pick("frequent"))}
            <button type="button" class="lib-b small quiet" onclick={fetched.reload.reform(|_| ())}>{"Aktualisieren"}</button>
            <button type="button" class="lib-b small quiet" disabled={*task.busy} onclick={ask(!*asking)}>{"Verlauf löschen"}</button></div>
        <p class="muted">{"Ein Titel zählt nach 30 Sekunden Wiedergabe, bei kurzen Titeln nach der halben Dauer. Dein Verlauf ist auf deinen Geräten verfügbar."}</p>
        if *asking {<div class="lib-box lib-tools"><span>{"Deinen gesamten Hörverlauf löschen?"}</span>
            <button type="button" class="lib-b danger" disabled={*task.busy} onclick={clear}>{"Verlauf endgültig löschen"}</button>
            <button type="button" class="lib-b quiet" disabled={*task.busy} onclick={ask(false)}>{"Abbrechen"}</button></div>}
        {task.alert()}{fetched.status()}
        if answer.is_some() && tracks.is_empty() {<p class="muted">{"Noch keine gehörten Titel."}</p>}
        {track_lines(&ctx, &tracks, |t| format!(" · {} · {}", count(n(t, "play_count"), "Wiedergabe", "Wiedergaben"), date_time(s(t, "last_played_at"))))}
    </>}
}

#[component(RadioPanel)]
fn radio_panel() -> Html {
    let ctx = use_ctx();
    let genres = use_get("/library/genres".into());
    let genre = use_state(String::new);
    let seeded = use_state(|| false);
    let tracks = use_state(|| None::<Rc<Vec<Item>>>);
    let task = use_task();
    let current = s(&ctx.player, "track_id").to_owned();
    let prepare = {
        let (task, tracks) = (task.clone(), tracks.clone());
        let seed = if *seeded {
            current.clone()
        } else {
            String::new()
        };
        let genre = (*genre).clone();
        click(move || {
            let path = Params::default()
                .with("seed", &seed)
                .with("genre", &genre)
                .with("nonce", &nonce())
                .to("/library/radio");
            let tracks = tracks.clone();
            task.send("GET", path, None, move |v| {
                tracks.set(Some(Rc::new(take_items(v))))
            });
        })
    };
    let answer = genres.answer();
    let found = (*tracks).clone().unwrap_or_default();
    let (all, queue) = (found.clone(), found.clone());
    html! {<><div class="lib-box lib-stack"><h3>{"Dein Song-Radio"}</h3>
        <p class="muted">{"Ein Mix aus deiner vorhandenen Musik: verwandte Künstler und Genres, deine Favoriten und dein Hörverlauf. Ohne zusätzliche Downloads. Kürzlich gehörte Songs rücken nach hinten."}</p>
        <div class="lib-tools"><label>{"Genre"}<select aria-label="Radio-Genre" disabled={*task.busy} onchange={let (g, t) = (genre.clone(), tracks.clone()); move |e: Event| {g.set(input_value(&e)); t.set(None)}}>
                <option value="" selected={genre.is_empty()}>{"Alle Genres"}</option>
                {for answer.iter().flat_map(|a| strings(a, "data")).map(|g| html!{<option value={g.clone()} selected={g == *genre}>{g.clone()}</option>})}</select></label>
            <label class="lib-tick"><input type="checkbox" checked={*seeded} disabled={*task.busy || current.is_empty()} onchange={let (x, t) = (seeded.clone(), tracks.clone()); move |e: Event| {x.set(checked(&e)); t.set(None)}}/>{"Zum aktuellen Titel"}</label>
            <button type="button" class="lib-b primary" disabled={*task.busy} onclick={prepare}>{if *task.busy {"Mix wird erstellt …"} else {"Neuen Mix zusammenstellen"}}</button></div>
        if matches!(*genres.state, Load::Failed(_)) {<div class="lib-tools"><span>{"Genres konnten nicht geladen werden."}</span><button type="button" class="lib-b small" onclick={genres.reload.reform(|_| ())}>{"Erneut versuchen"}</button></div>}
    </div>{task.alert()}
    if tracks.is_some() && found.is_empty() {{note("Keine passenden lokalen Titel verfügbar. Probiere ein anderes Genre.")}}
    if !found.is_empty() {<div class="lib-tools"><button type="button" class="lib-b primary" onclick={click(move || play(&all, 0))}>{icon("play")}{format!("{} Titel abspielen", found.len())}</button>
        <button type="button" class="lib-b" onclick={click(move || enqueue(&queue))}>{icon("queue")}{"Zur Warteschlange"}</button></div>}
    {track_lines(&ctx, &found, |_| String::new())}</>}
}

#[component(HandoffPanel)]
fn handoff_panel() -> Html {
    let ctx = use_ctx();
    let fetched = use_get("/playback/handoff".into());
    let name = use_state(|| "Mein Gerät".to_owned());
    let message = use_state(String::new);
    let task = use_task();
    let length = ctx.player["queue_length"].as_u64().unwrap_or_default();
    let answer = fetched.answer();
    let waiting = answer.as_ref().map_or(&Value::Null, |a| &a["data"]);
    let send = {
        let (task, name, message, reload) = (
            task.clone(),
            name.clone(),
            message.clone(),
            fetched.reload.clone(),
        );
        click(move || {
            // Read now: the position moves on between two renders.
            let now = crate::player::snapshot();
            let body = json!({"queue_ids": now["queue_ids"], "queue_index": now["index"], "position_seconds": now["position_seconds"],
                "repeat_mode": or(s(&now, "repeat_mode"), "off"), "source_name": name.trim()});
            let (message, reload) = (message.clone(), reload.clone());
            task.send("POST", "/playback/handoff".into(), Some(body), move |_| {
                let after = crate::player::snapshot();
                let same = ["track_id", "index", "queue_ids"].iter().all(|k| now[*k] == after[*k]);
                if same {
                    crate::player::pause();
                }
                message.set(if same {
                    "Übergabe bereit. Wiedergabe hier pausiert. Auf dem anderen Gerät mit demselben Konto „Aktualisieren“ und „Übernehmen und abspielen“ wählen."
                } else {
                    "Übergabe bereit. Deine Wiedergabe hat sich inzwischen geändert und läuft hier weiter."
                }.into());
                reload.emit(());
            });
        })
    };
    let receive = {
        let (task, message, reload, shown) = (
            task.clone(),
            message.clone(),
            fetched.reload.clone(),
            s(waiting, "id").to_owned(),
        );
        click(move || {
            let (message, reload, shown) = (message.clone(), reload.clone(), shown.clone());
            task.send("GET", "/playback/handoff".into(), None, move |mut v| {
                message.set(
                    if !v.is_object() {
                        "Keine aktuelle Übergabe vorhanden. Bitte am Ausgangsgerät neu übertragen."
                    } else if s(&v, "id") != shown {
                        "Die Übergabe wurde inzwischen ersetzt. Bitte die neue Auswahl prüfen."
                    } else {
                        let queue = v["queue"]
                            .as_array_mut()
                            .map(std::mem::take)
                            .unwrap_or_default();
                        let index = (n(&v, "queue_index").max(0.0) as usize)
                            .min(queue.len().saturating_sub(1));
                        if !queue.is_empty() {
                            crate::player::resume(
                                queue,
                                index,
                                n(&v, "position_seconds"),
                                or(s(&v, "repeat_mode"), "off").to_owned(),
                            );
                        }
                        "Warteschlange und Position übernommen."
                    }
                    .into(),
                );
                reload.emit(());
            });
        })
    };
    let discard = {
        let (task, message, reload, id) = (
            task.clone(),
            message.clone(),
            fetched.reload.clone(),
            waiting["id"].clone(),
        );
        click(move || {
            let (message, reload) = (message.clone(), reload.clone());
            task.send(
                "DELETE",
                "/playback/handoff".into(),
                Some(json!({"id": id})),
                move |_| {
                    message.set("Übergabe verworfen.".into());
                    reload.emit(());
                },
            );
        })
    };
    let off = *task.busy || s(&ctx.player, "track_id").is_empty() || length > 500;
    let queue = arr(waiting, "queue");
    html! {<><div class="lib-box lib-stack"><h3>{"Auf einem anderen Gerät weiterhören"}</h3>
        <p class="muted">{"Übertrage deine aktuelle Warteschlange und Position für 15 Minuten. Beide Geräte benötigen Verbindung zum Server und dasselbe Konto. Übernehmen ersetzt die Warteschlange auf dem Zielgerät; dessen Lautstärke und Klangeinstellungen bleiben erhalten."}</p>
        <label class="lib-field">{"Name dieses Geräts"}<input value={(*name).clone()} maxlength="80" disabled={*task.busy} placeholder="z. B. Laptop" oninput={let x = name.clone(); move |e: InputEvent| x.set(input_value(&e))}/></label>
        <div class="lib-tools"><button type="button" class="lib-b primary" disabled={off} onclick={send}>{"Hier pausieren und übertragen"}</button>
            <button type="button" class="lib-b" disabled={*task.busy} onclick={fetched.reload.reform(|_| ())}>{"Aktualisieren"}</button></div>
        if length > 500 {<p class="muted">{"Für eine Übergabe die Warteschlange auf höchstens 500 Titel verkürzen."}</p>}
    </div>{task.alert()}{note(&message)}{fetched.status()}
    if waiting.is_object() {<div class="lib-box lib-stack">
        <strong>{format!("Bereit von {}", or(s(waiting, "source_name"), "einem anderen Gerät"))}</strong>
        <p>{format!("{} · {} · {} Titel", queue.get(n(waiting, "queue_index") as usize).map_or("", |t| s(t, "title")), duration(n(waiting, "position_seconds") * 1000.0), queue.len())}</p>
        <p class="muted">{format!("Gültig bis {}", time(s(waiting, "expires_at")))}</p>
        <div class="lib-tools"><button type="button" class="lib-b primary" disabled={*task.busy} onclick={receive}>{icon("play")}{"Übernehmen und abspielen"}</button>
            <button type="button" class="lib-b quiet" disabled={*task.busy} onclick={discard}>{"Übergabe verwerfen"}</button></div></div>}
    else if answer.is_some() {<p class="muted">{"Keine aktuelle Übergabe vorhanden."}</p>}</>}
}

/// Which of these images the server does not have.
async fn missing_images(kind: &str, ids: &[String]) -> Result<Vec<String>, String> {
    let checks: js_sys::Array = ids
        .iter()
        .map(|id| {
            let request = gloo_net::http::RequestBuilder::new(&artwork(kind, id))
                .method(gloo_net::http::Method::HEAD);
            JsValue::from(wasm_bindgen_futures::future_to_promise(async move {
                match request.send().await {
                    Ok(x) if x.ok() => Ok(JsValue::FALSE),
                    Ok(x) if x.status() == 404 => Ok(JsValue::TRUE),
                    _ => Err(JsValue::NULL),
                }
            }))
        })
        .collect();
    let all = wasm_bindgen_futures::JsFuture::from(js_sys::Promise::all(&checks))
        .await
        .map_err(|_| "Bilder konnten nicht geprüft werden.".to_owned())?;
    let all = js_sys::Array::from(&all);
    Ok(ids
        .iter()
        .enumerate()
        .filter(|(at, _)| all.get(*at as u32).is_truthy())
        .map(|(_, id)| id.clone())
        .collect())
}

#[component(ArtworkPanel)]
fn artwork_panel() -> Html {
    let ctx = use_ctx();
    let kind = use_state(|| "artists");
    let text = use_state(String::new);
    let query = use_state(String::new);
    let offset = use_state(|| 0usize);
    let version = use_state(|| 0u32);
    let only = use_state(|| false);
    let missing = use_state(|| None::<Result<Vec<String>, String>>);
    {
        // The list follows the field after a short pause.
        let (query, offset) = (query.clone(), offset.clone());
        use_effect_with((*text).clone(), move |text| {
            let text = text.trim().to_owned();
            let timer = (*query != text).then(|| {
                gloo_timers::callback::Timeout::new(250, move || {
                    offset.set(0);
                    query.set(text);
                })
            });
            move || drop(timer)
        });
    }
    let fetched = use_get(
        Params::default()
            .with("q", &query)
            .with("limit", "20")
            .with("offset", &offset.to_string())
            .to(&format!("/library/{}", *kind)),
    );
    let answer = fetched.answer();
    {
        let missing = missing.clone();
        use_effect_with(
            // The thumbnails already load the local artwork. Only probe every
            // file when the user explicitly filters for missing originals.
            (*kind, answer.clone().filter(|_| *only), *version),
            move |(kind, answer, _)| {
                let alive = Rc::new(Cell::new(true));
                missing.set(None);
                if let Some(answer) = answer {
                    let ids: Vec<String> = arr(answer, "data")
                        .iter()
                        .map(|x| s(x, "id").to_owned())
                        .collect();
                    let (still, kind) = (alive.clone(), *kind);
                    wasm_bindgen_futures::spawn_local(async move {
                        let found = missing_images(kind, &ids).await;
                        if still.get() {
                            missing.set(Some(found));
                        }
                    });
                }
                move || alive.set(false)
            },
        );
    }
    let pick = |to: &'static str| {
        let (kind, offset) = (kind.clone(), offset.clone());
        click(move || {
            offset.set(0);
            kind.set(to);
        })
    };
    let move_to = |to: usize| {
        let offset = offset.clone();
        click(move || offset.set(to))
    };
    let total = answer
        .as_ref()
        .map_or(0, |a| n(&a["meta"], "total") as usize);
    let gone = |id: &str| matches!(&*missing, Some(Ok(ids)) if ids.iter().any(|x| x == id));
    html! {<><div class="lib-tools small">{choice("Künstlerbilder", *kind == "artists", pick("artists"))}{choice("Albumcover", *kind == "releases", pick("releases"))}</div>
        <input type="search" aria-label="Cover nach Namen suchen" placeholder="Name suchen …" value={(*text).clone()} oninput={let t = text.clone(); move |e: InputEvent| t.set(input_value(&e))}/>
        <label class="lib-tick"><input type="checkbox" checked={*only} onchange={let o = only.clone(); move |e: Event| o.set(checked(&e))}/>{"Auf dieser Seite nur fehlende lokale Bilder"}</label>
        {fetched.status()}
        if *only && missing.is_none() && answer.is_some() {
            <p role="status">{"Lokale Bilder werden geprüft …"}</p>
        }
        if let Some(Err(e)) = &*missing {{failure(e, {let v = version.clone(); click(move || v.set(*v + 1))})}}
        if let Some(answer) = &answer {
            <div class="lib-pairs">{for arr(answer, "data").iter().filter(|x| !*only || gone(s(x, "id"))).map(|x| {
                let id = s(x, "id").to_owned();
                let label = or(s(x, "name"), s(x, "title")).to_owned();
                html! {<div class="lib-box lib-pair" key={id.clone()}><Cover round={*kind == "artists"} src={format!("{}?v={}", artwork(*kind, &id), *version)} alt={label.clone()}/>
                    <div><strong>{label}</strong>
                    if *only {<p class="muted">{"Kein lokales Bild vorhanden"}</p>}
                    if ctx.admin {<ArtworkEditor kind={*kind} {id} saved={let v = version.clone(); Callback::from(move |()| v.set(*v + 1))}/>}</div></div>}
            })}</div>
            <div class="lib-tools small"><button type="button" class="lib-b small" disabled={*offset == 0} onclick={move_to(offset.saturating_sub(20))}>{"Zurück"}</button>
                <span class="muted">{format!("Seite {} · {} Einträge", *offset / 20 + 1, number(total as f64))}</span>
                <button type="button" class="lib-b small" disabled={*offset + 20 >= total} onclick={move_to(*offset + 20)}>{"Weiter"}</button></div>
        }
    </>}
}

#[component(TrashPanel)]
fn trash_panel() -> Html {
    let page = use_state(|| 0usize);
    let fetched = use_get(format!("/library/trash?offset={}", *page * 20));
    let task = use_task();
    let message = use_state(String::new);
    let asking = use_state(|| None::<Rc<Value>>);
    let answer = fetched.answer();
    let rows = answer.as_ref().map(|a| arr(a, "data")).unwrap_or_default();
    let run = {
        let (task, message, asking, reload) = (
            task.clone(),
            message.clone(),
            asking.clone(),
            fetched.reload.clone(),
        );
        Callback::from(
            move |(path, body, done): (String, Option<Value>, &'static str)| {
                let (message, asking, reload) = (message.clone(), asking.clone(), reload.clone());
                message.set(String::new());
                task.send("POST", path, body, move |_| {
                    message.set(done.into());
                    asking.set(None);
                    reload.emit(());
                });
            },
        )
    };
    let busy = *task.busy;
    let move_to = |to: usize| {
        let page = page.clone();
        click(move || page.set(to))
    };
    let close = {
        let asking = asking.clone();
        Callback::from(move |()| asking.set(None))
    };
    html! {<><div class="lib-box lib-stack"><h3>{"Dein Papierkorb"}</h3>
            <p class="muted">{"Entfernte Duplikate bleiben sieben Tage mit Audio und Songtext auf dem Server erhalten. Danach werden sie automatisch endgültig gelöscht. Wiederherstellen bringt Favoriten und Zuordnungen zu noch vorhandenen Playlists zurück; neu hinzugefügte Titel bleiben erhalten."}</p>
            <p class="muted">{"Die Wiederherstellung überschreibt keine vorhandenen Dateien."}</p></div>
        <div class="lib-tools small"><button type="button" class="lib-b small" disabled={busy} onclick={fetched.reload.reform(|_| ())}>{"Aktualisieren"}</button>
            <button type="button" class="lib-b small quiet" disabled={busy} onclick={let r = run.clone(); click(move || r.emit(("/library/trash/recover".into(), None, "Unterbrochene Aktionen geprüft.")))}>{"Unterbrochene Aktionen wiederherstellen"}</button></div>
        {task.alert()}{note(&message)}{fetched.status()}
        <ul class="lib-lines">{for rows.iter().map(|x| {
            let (state, id, entry) = (s(x, "state"), api::encode(s(x, "id")), Rc::new(x.clone()));
            let (run, asking) = (run.clone(), asking.clone());
            html! {<li key={id.clone()}><div class="lib-name"><strong>{s(x, "title")}</strong><small class="muted">{format!("Entfernt am {} · Aufbewahrung bis {}", date_time(s(x, "created_at")), date_time(s(x, "expires_at")))}</small>
                if state != "ready" {<small>{if state == "purging" {"Endgültiges Entfernen noch nicht abgeschlossen."} else {"Aktion unterbrochen – bitte oben wiederherstellen."}}</small>}</div>
                <button type="button" class="lib-b small" disabled={busy || state != "ready"} onclick={click(move || run.emit((format!("/library/trash/{id}/restore"), None, "Titel, Favoriten und Playlist-Zuordnungen wiederhergestellt.")))}>{"Wiederherstellen"}</button>
                <button type="button" class="lib-b small quiet" disabled={busy || !matches!(state, "ready" | "purging")} onclick={click(move || asking.set(Some(entry.clone())))}>{"Endgültig löschen"}</button></li>}
        })}</ul>
        if answer.is_some() && rows.is_empty() {<p class="muted">{if *page > 0 {"Keine weiteren Einträge."} else {"Der Papierkorb ist leer."}}</p>}
        <div class="lib-tools small"><button type="button" class="lib-b small" disabled={busy || *page == 0} onclick={move_to(page.saturating_sub(1))}>{"Zurück"}</button>
            <button type="button" class="lib-b small" disabled={busy || rows.len() < 20} onclick={move_to(*page + 1)}>{"Weitere Einträge"}</button></div>
        if let Some(x) = &*asking {<Dialog title="Endgültig löschen?" close={close.clone()} {busy}
            text={format!("„{}“ wird mit allen aufbewahrten Dateien dauerhaft aus dem Papierkorb entfernt. Danach ist keine Wiederherstellung mehr möglich.", s(x, "title"))}
            actions={html!{<><button type="button" class="lib-b" disabled={busy} onclick={close.reform(|_| ())}>{"Abbrechen"}</button>
                <button type="button" class="lib-b danger" disabled={busy} onclick={let (r, path) = (run.clone(), format!("/library/trash/{}/purge", api::encode(s(x, "id")))); click(move || r.emit((path.clone(), Some(json!({"confirmed": true})), "Papierkorbeintrag endgültig gelöscht.")))}>{if busy {"Verarbeite …"} else {"Dateien endgültig löschen"}}</button></>}}>{task.alert()}</Dialog>}
    </>}
}

#[component(AudioPanel)]
fn audio_panel() -> Html {
    let fetched = use_get("/library/audio-analysis".into());
    let task = use_task();
    let limit = use_state(|| 50usize);
    let done = use_state_eq(|| 0usize);
    let running = use_state_eq(|| false);
    let asking = use_state(|| false);
    // Cleared to stop after the title in progress, also when the panel closes.
    let go = use_memo((), |()| Cell::new(false));
    {
        let go = go.clone();
        use_effect_with((), move |_| move || go.set(false));
    }
    let answer = fetched.answer();
    let data = answer.as_ref().map_or(&Value::Null, |a| &a["data"]);
    let start = {
        let (task, go, done, running, reload, limit) = (
            task.clone(),
            go.clone(),
            done.clone(),
            running.clone(),
            fetched.reload.clone(),
            *limit,
        );
        click(move || {
            if go.replace(true) {
                return;
            }
            running.set(true);
            done.set(0);
            let (go, done, running, reload) =
                (go.clone(), done.clone(), running.clone(), reload.clone());
            task.run(
                async move {
                    let result = analyse(&go, limit, &done).await;
                    go.set(false);
                    running.set(false);
                    reload.emit(());
                    result.map(|()| Value::Null)
                },
                |_| (),
            );
        })
    };
    let reset = {
        let (task, asking, reload) = (task.clone(), asking.clone(), fetched.reload.clone());
        click(move || {
            let (asking, reload) = (asking.clone(), reload.clone());
            task.send(
                "DELETE",
                "/library/audio-analysis".into(),
                None,
                move |_| {
                    asking.set(false);
                    reload.emit(());
                },
            );
        })
    };
    let busy = *task.busy;
    let ask = |on: bool| {
        let asking = asking.clone();
        click(move || asking.set(on))
    };
    html! {<><div class="lib-box lib-stack"><h3>{"Audio statt nur Namen vergleichen"}</h3>
            <p class="muted">{"Chromaprint untersucht bis zu 90 Sekunden je lokaler Audiodatei. Es werden keine Audiodaten an einen Anbieter geschickt und keine Musikdateien verändert. Ähnliche Aufnahmen erscheinen unter „Mögliche Duplikate“; bitte die Versionen dort anhören."}</p>
            <p class="muted">{"Kurze oder gleichförmige Aufnahmen können unklar bleiben. Ein Ausschnitt beweist nicht, dass zwei vollständige Songs identisch sind. Die Analyse startet nur hier und endet beim Abbrechen oder Verlassen dieses Bereichs."}</p></div>
        {fetched.status()}if data.is_object() {<p>{format!("{} erkannt · {} offen · {} unklar · {} nicht analysierbar", number(n(data, "ready")), number(n(data, "pending")), number(n(data, "inconclusive")), number(n(data, "failed")))}</p>}
        <div class="lib-tools"><label>{"Titel je Durchlauf"}<select aria-label="Titel je Audioanalyse" disabled={busy} onchange={let l = limit.clone(); move |e: Event| l.set(input_value(&e).parse().unwrap_or(50))}>
                {for [10usize, 50, 100].into_iter().map(|x| html!{<option value={x.to_string()} selected={x == *limit}>{x}</option>})}</select></label>
            <button type="button" class="lib-b primary" disabled={busy || n(data, "pending") == 0.0} onclick={start}>{"Audioerkennung starten"}</button>
            if *running {<button type="button" class="lib-b" onclick={let go = go.clone(); click(move || go.set(false))}>{"Abbrechen"}</button>}
            <button type="button" class="lib-b quiet" disabled={busy} onclick={fetched.reload.reform(|_| ())}>{"Aktualisieren"}</button></div>
        <p role="status">{if *done > 0 {format!("{} Titel in diesem Durchlauf geprüft.", *done)} else {String::new()}}{if *running {" Analyse läuft …"} else {""}}</p>
        {task.alert()}
        <div><button type="button" class="lib-b small quiet" disabled={busy} onclick={ask(!*asking)}>{"Analyseindex zurücksetzen"}</button></div>
        if *asking {<div class="lib-box lib-stack"><p>{"Nur abgeleitete Audioergebnisse zurücksetzen? Musik, Favoriten und Playlists bleiben erhalten. Bereits erledigte Audiovergleiche können nach einer Neuanalyse erneut erscheinen."}</p>
            <div class="lib-tools small"><button type="button" class="lib-b danger" disabled={busy} onclick={reset}>{"Index zurücksetzen"}</button><button type="button" class="lib-b quiet" onclick={ask(false)}>{"Abbrechen"}</button></div></div>}
    </>}
}

async fn analyse(
    go: &Cell<bool>,
    limit: usize,
    progress: &UseStateHandle<usize>,
) -> Result<(), String> {
    let mut done = 0;
    while done < limit && go.get() {
        let ids = strings(&api::get("/library/audio-analysis").await?, "next_ids");
        if ids.is_empty() {
            break;
        }
        for id in ids {
            if done >= limit || !go.get() {
                return Ok(());
            }
            api::request(
                "POST",
                &format!("/library/audio-analysis/{}", api::encode(&id)),
                None,
            )
            .await?;
            done += 1;
            progress.set(done);
        }
    }
    Ok(())
}
