//! The pages of one artist and one album.
use super::{lists::release_card, tracks::*, ui::*, util::*, virtual_list::*};
use crate::api;
use gloo_timers::callback::Interval;
use serde_json::{Value, json};
use std::rc::Rc;
use wasm_bindgen::JsCast;
use yew::prelude::*;

#[derive(Properties, PartialEq)]
pub struct PageProps {
    pub id: String,
}

/// Names the tab after the page once it is known.
#[hook]
fn use_title(name: String) {
    use_effect_with(name, |name| {
        if let (false, Some(doc)) = (name.is_empty(), win().document()) {
            doc.set_title(&format!("{name} · YTMDL"));
        }
    });
}

fn listen_actions(ctx: &Ctx, tracks: &Rc<Vec<Item>>, queue: bool) -> Html {
    let off = tracks.is_empty();
    let playing = tracks.iter().any(|t| ctx.is_playing(t));
    let (all, mix, next, add) = (
        tracks.clone(),
        tracks.clone(),
        tracks.clone(),
        tracks.clone(),
    );
    // What plays from this page pauses; a paused title of it goes on.
    let current = tracks.iter().position(|t| ctx.is_current(t));
    let run = click(move || {
        if playing {
            crate::player::pause()
        } else {
            start(&all, current.unwrap_or(0))
        }
    });
    let label = if playing {
        "Pause"
    } else if current.is_some() {
        "Fortsetzen"
    } else {
        "Abspielen"
    };
    html! {<div class="lib-tools small">
        <button type="button" class="lib-b primary" disabled={off} onclick={run}>{icon(if playing {"pause"} else {"play"})}{label}</button>
        <button type="button" class="lib-b" disabled={off} onclick={click(move || play_shuffled(&mix))}>{icon("shuffle")}{"Zufällig"}</button>
        if queue {
            <button type="button" class="lib-b quiet" disabled={off} onclick={click(move || crate::player::play_next(next.iter().map(|t| (**t).clone()).collect()))}>{icon("next")}{"Als Nächstes"}</button>
            <button type="button" class="lib-b quiet" disabled={off} onclick={click(move || enqueue(&add))}>{icon("queue")}{"Zur Warteschlange"}</button>
        }
    </div>}
}

#[derive(Properties, PartialEq)]
pub struct ArtworkProps {
    pub kind: &'static str,
    pub id: String,
    pub saved: Callback<()>,
    #[prop_or_default]
    pub children: Html,
}

/// Uploads or removes an own image.
#[component(ArtworkEditor)]
pub fn artwork_editor(p: &ArtworkProps) -> Html {
    let ctx = use_ctx();
    let task = use_task();
    let path = artwork(p.kind, &p.id)
        .trim_start_matches("/api/v1")
        .to_owned();
    let done = |text: &'static str| {
        let (saved, toast) = (p.saved.clone(), ctx.toast.clone());
        move |_: Value| {
            toast.emit((false, text.into()));
            saved.emit(());
        }
    };
    let upload = {
        let (task, path, done) = (task.clone(), path.clone(), done("Bild gespeichert"));
        move |e: Event| {
            let Some(input) = e.target_dyn_into::<web_sys::HtmlInputElement>() else {
                return;
            };
            let file = input.files().and_then(|x| x.get(0));
            let Some(file) = file else { return };
            if file.size() > 8.0 * 1024.0 * 1024.0 {
                task.error.set("Das Bild ist größer als 8 MiB.".into());
            } else if let Ok(form) = web_sys::FormData::new()
                && form.append_with_blob("image", file.unchecked_ref()).is_ok()
            {
                let path = path.clone();
                task.run(
                    async move { api::upload("PUT", &path, form).await },
                    done.clone(),
                );
            }
            input.set_value("");
        }
    };
    let remove = {
        let (task, done) = (task.clone(), done("Eigenes Bild entfernt"));
        click(move || task.send("DELETE", path.clone(), None, done.clone()))
    };
    html! {<div class="lib-artwork"><div class="lib-tools small">
        <label class={classes!("lib-b", "small", task.busy.then_some("off"))}>{if *task.busy {"Speichere …"} else {"Eigenes Bild hochladen"}}
            <input class="lib-hidden" type="file" accept="image/jpeg,image/png" disabled={*task.busy} onchange={upload}/></label>
        <button type="button" class="lib-b small quiet" disabled={*task.busy} onclick={remove}>{"Eigenes Bild entfernen"}</button>
        {p.children.clone()}</div>
        <small class="muted">{"JPEG oder PNG, bis 8 MiB. Audiodateien bleiben unverändert."}</small>{task.alert()}
    </div>}
}

/// Where the image of a page comes from after it was changed here.
fn fresh(kind: &str, id: &str, version: u32, otherwise: String) -> String {
    if version > 0 {
        format!("{}?v={version}", artwork(kind, id))
    } else {
        otherwise
    }
}
fn missing(fetched: &Fetched, back: &str, label: &str) -> Option<Html> {
    if fetched.answer().is_some() {
        return None;
    }
    Some(
        html! {<div class="lib-stack"><a class="lib-back" href={back.to_owned()}>{icon("back")}{label}</a>{fetched.status()}</div>},
    )
}

#[component(ArtistPage)]
pub fn artist_page(p: &PageProps) -> Html {
    let ctx = use_ctx();
    let path = format!("/library/artists/{}", api::encode(&p.id));
    let fetched = use_get(path.clone());
    // Asked for here, beside the artist: the section stands above the albums.
    let top = use_get(format!("{path}/top-tracks?limit=10"));
    let answer = fetched.answer();
    let tracks: Rc<Vec<Item>> = use_memo(answer.clone(), |a| {
        a.as_ref()
            .map(|a| {
                arr(&a["data"], "tracks")
                    .iter()
                    .cloned()
                    .map(Rc::new)
                    .collect()
            })
            .unwrap_or_default()
    });
    let data = answer.as_ref().map_or(&Value::Null, |a| &a["data"]);
    let artist = &data["artist"];
    let version = use_state(|| 0u32);
    let kind = use_state(String::new);
    let open = use_state(String::new);
    let task = use_task();
    let draft = use_state(|| None::<String>);
    let saved = use_state(|| false);
    use_title(s(artist, "name").to_owned());
    let releases = use_memo((answer.clone(), (*kind).clone()), |(a, kind)| {
        let all = a
            .as_ref()
            .map(|a| arr(&a["data"], "releases"))
            .unwrap_or_default();
        all.iter()
            .filter(|r| kind.is_empty() || s(r, "release_type") == kind)
            .cloned()
            .collect::<Vec<Value>>()
    });
    if let Some(page) = missing(&fetched, "/library?view=artists", "Bibliothek · Künstler") {
        return page;
    }
    let genres = strings(artist, "genres");
    let all = arr(data, "releases");
    let mut kinds: Vec<&str> = Vec::new();
    for release in all {
        if !s(release, "release_type").is_empty() && !kinds.contains(&s(release, "release_type")) {
            kinds.push(s(release, "release_type"));
        }
    }
    let save = {
        let (task, draft, saved, reload) = (
            task.clone(),
            draft.clone(),
            saved.clone(),
            fetched.reload.clone(),
        );
        move |e: SubmitEvent| {
            e.prevent_default();
            let names: Vec<String> = draft
                .as_deref()
                .unwrap_or_default()
                .split(',')
                .map(|x| x.trim().to_owned())
                .filter(|x| !x.is_empty())
                .collect();
            let (draft, saved, reload) = (draft.clone(), saved.clone(), reload.clone());
            task.send(
                "PUT",
                format!("{path}/genres"),
                Some(json!({"genres": names})),
                move |_| {
                    draft.set(None);
                    saved.set(true);
                    reload.emit(());
                },
            );
        }
    };
    let edit = {
        let (draft, saved, text) = (draft.clone(), saved.clone(), genres.join(", "));
        click(move || {
            saved.set(false);
            draft.set(Some(text.clone()));
        })
    };
    let render = {
        let (ctx, releases) = (ctx.clone(), releases.clone());
        Callback::from(move |row: usize| {
            releases
                .get(row)
                .map(|r| release_card(&ctx, r))
                .unwrap_or_default()
        })
    };
    let pick = |value: String| {
        let kind = kind.clone();
        click(move || kind.set(value.clone()))
    };
    html! {<div class="lib-stack">
        <a class="lib-back" href="/library?view=artists">{icon("back")}{"Bibliothek · Künstler"}</a>
        <header class="card lib-hero">
            <Cover round={true} src={fresh("artists", &p.id, *version, s(artist, "image_url").to_owned())} fallback={cover("artists", &p.id, 384, s(artist, "cover_hash"))} alt={s(artist, "name").to_owned()}/>
            <div class="lib-stack"><h1>{s(artist, "name")}</h1>
                <p class="muted">{format!("{} · {} · {}", albums(n(data, "release_count")), titles(n(data, "track_count")), bytes(n(data, "total_size_bytes")))}</p>
                if !tracks.is_empty() {{listen_actions(&ctx, &tracks, false)}}
                <SubscribeControl artist={Rc::new(artist.clone())}/>
                if ctx.admin {<ArtworkEditor kind="artists" id={p.id.clone()} saved={let v = version.clone(); Callback::from(move |()| v.set(*v + 1))}/>}
            </div>
        </header>
        <section class="card lib-stack" aria-label="Künstler-Genres">
            <div class="lib-between"><div><h2>{"Genres"}</h2><p class="muted">{if genres.is_empty() {"Ohne Genre".into()} else {genres.join(" · ")}}</p></div>
                if ctx.admin && draft.is_none() {<button type="button" class="lib-b small" onclick={edit}>{"Genres bearbeiten"}</button>}</div>
            if let Some(text) = &*draft {<form class="lib-stack" onsubmit={save}>
                <label class="lib-field">{"Genres, durch Kommas getrennt"}<input value={text.clone()} disabled={*task.busy} placeholder="z. B. Hip-Hop, Deutschrap" oninput={let d = draft.clone(); move |e: InputEvent| d.set(Some(input_value(&e)))}/></label>
                <div class="lib-tools small"><button type="submit" class="lib-b primary" disabled={*task.busy}>{if *task.busy {"Speichern …"} else {"Speichern"}}</button>
                    <button type="button" class="lib-b quiet" disabled={*task.busy} onclick={let d = draft.clone(); click(move || d.set(None))}>{"Abbrechen"}</button></div>
                <small class="muted">{"Bis zu 20 Genres. Die Zuordnung gilt für die Bibliotheksfilter des Künstlers, seiner Alben und Titel. Ein leeres Feld entfernt die Zuordnung."}</small>
            </form>}
            {task.alert()}if *saved {{note("Genres gespeichert.")}}
        </section>
        <TopTracks fetched={top}/>
        <section class="lib-stack"><div class="lib-between"><h2>{format!("Alben in der Bibliothek ({})", number(n(data, "release_count")))}</h2>
            if kinds.len() > 1 {<div class="lib-tools small">{choice(&format!("Alle ({})", all.len()), kind.is_empty(), pick(String::new()))}
                {for kinds.iter().map(|k| choice(&format!("{} ({})", type_label(k), all.iter().filter(|r| s(r, "release_type") == *k).count()), *kind == *k, pick((*k).to_owned())))}</div>}</div>
            if releases.is_empty() {<p class="muted lib-center">{"Keine Alben für diesen Filter vorhanden."}</p>}
            else {<VirtualList count={releases.len()} shape={Shape::Release} {render} noun="Alben" label={format!("Alben von {}", s(artist, "name"))}/>}
        </section>
        <section class="lib-stack"><h2>{format!("Alle Titel ({})", number(n(data, "track_count")))}</h2>
            <TrackTable tracks={tracks} sort="recent" order="desc" show_artist={false} label={format!("Titel von {}", s(artist, "name"))}
                details={let o = open.clone(); Callback::from(move |t: Item| o.set(s(&t, "id").to_owned()))} changed={fetched.reload.clone()}/></section>
        {details_dialog(&open, &fetched)}
    </div>}
}

fn details_dialog(open: &UseStateHandle<String>, fetched: &Fetched) -> Html {
    if open.is_empty() {
        return Html::default();
    }
    let (close, gone, reload) = (open.clone(), open.clone(), fetched.reload.clone());
    html! {<TrackDialog key={(**open).clone()} id={(**open).clone()} close={Callback::from(move |()| close.set(String::new()))} updated={fetched.reload.clone()}
    deleted={Callback::from(move |()| {gone.set(String::new()); reload.emit(())})}/>}
}

#[derive(Properties, PartialEq)]
struct TopProps {
    fetched: Fetched,
}

/// The listener's most played titles of one artist; missing without history.
#[component(TopTracks)]
fn top_tracks(p: &TopProps) -> Html {
    let ctx = use_ctx();
    let more = use_state(|| false);
    let tracks: Rc<Vec<Item>> = Rc::new(
        p.fetched
            .answer()
            .map(|a| arr(&a, "data").iter().cloned().map(Rc::new).collect())
            .unwrap_or_default(),
    );
    if tracks.is_empty() {
        return Html::default();
    }
    html! {<section class="lib-stack" aria-labelledby="library-top"><h2 id="library-top">{"Am meisten gehört"}</h2>
        <ol class="lib-top">{for tracks.iter().take(if *more {10} else {5}).enumerate().map(|(at, t)| {
            let (queue, c) = (tracks.clone(), ctx.clone());
            let heard = n(t, "play_count");
            html! {<li key={s(t, "id").to_owned()}><button type="button" class={classes!("lib-hit-main", ctx.is_current(t).then_some("on"))} onclick={click(move || toggle(&c, &queue, at))}
                aria-label={format!("{} {}, {}-mal gehört", s(t, "title"), if ctx.is_playing(t) {"pausieren"} else {"abspielen"}, number(heard))}>
                <span class="lib-rank muted">{at + 1}</span><Cover src={track_cover(t)} fallback={s(t, "cover_url").to_owned()}/>
                <span>{s(t, "title")}<small class="muted">{s(t, "album")}</small></span><small class="muted">{format!("{}× gehört", number(heard))}</small><small class="muted">{duration(n(t, "duration_ms"))}</small></button></li>}
        })}</ol>
        if tracks.len() > 5 {<button type="button" class="lib-b small quiet" aria-expanded={more.to_string()} onclick={let m = more.clone(); click(move || m.set(!*m))}>{if *more {"Weniger anzeigen"} else {"Mehr anzeigen"}}</button>}
    </section>}
}

#[derive(Properties, PartialEq)]
struct SubscribeProps {
    artist: Rc<Value>,
}

/// Whether the artist is watched; only administrators change it.
#[component(SubscribeControl)]
fn subscribe_control(p: &SubscribeProps) -> Html {
    let ctx = use_ctx();
    let a = p.artist.clone();
    let query = Params::default()
        .with("provider", s(&a, "provider"))
        .with("artist_source_id", s(&a, "source_id"));
    let fetched = use_get(query.to("/subscriptions"));
    let task = use_task();
    let answer = fetched.answer();
    let found = answer
        .as_ref()
        .and_then(|x| arr(x, "data").first())
        .cloned();
    let syncing = found.as_ref().is_some_and(|x| b(x, "syncing"));
    {
        // shortcut: asks every 4 s while a check runs; use the app's event stream once it has a shared one.
        let reload = fetched.reload.clone();
        use_effect_with(syncing, move |on| {
            let timer = on.then(|| Interval::new(4000, move || reload.emit(())));
            move || drop(timer)
        });
    }
    if matches!(*fetched.state, Load::Loading) || s(&a, "source_id").is_empty() {
        return Html::default();
    }
    let send = |method: &'static str, path: String, body: Option<Value>| {
        let (task, fetched) = (task.clone(), fetched.clone());
        Callback::from(move |()| {
            let fetched = fetched.clone();
            task.send(method, path.clone(), body.clone(), move |v| {
                fetched.set(json!([v]))
            });
        })
    };
    let failed = if let Load::Failed(e) = &*fetched.state {
        alert(e)
    } else {
        Html::default()
    };
    let Some(sub) = found else {
        let mut body = json!({"provider": a["provider"], "artist_source_id": a["source_id"], "artist_name": a["name"]});
        if !s(&a, "image_url").is_empty() {
            body["artist_image_url"] = a["image_url"].clone();
        }
        let add = send("POST", "/subscriptions".into(), Some(body));
        return html! {<>if ctx.admin && failed == Html::default() {<div><button type="button" class="lib-b" disabled={*task.busy} onclick={add.reform(|_| ())}>{"Abonnieren"}</button></div>}{failed}{task.alert()}</>};
    };
    let (enabled, auto) = (b(&sub, "enabled"), b(&sub, "auto_download"));
    if !ctx.admin {
        return html! {<div title="Abonnements verwaltet ein Administrator.">{badge(if enabled {"accent"} else {""}, if enabled {"Abonniert"} else {"Abo pausiert"})}</div>};
    }
    let path = format!("/subscriptions/{}", api::encode(s(&sub, "id")));
    let (turn, sync) = (
        send("PATCH", path.clone(), Some(json!({"enabled": !enabled}))),
        send("POST", format!("{path}/sync"), None),
    );
    let auto_set = send("PATCH", path, Some(json!({"auto_download": !auto})));
    html! {<div class="lib-stack"><div class="lib-tools small">
    <button type="button" class={classes!("lib-b", enabled.then_some("on"))} disabled={*task.busy} onclick={turn.reform(|_| ())}
        title={if enabled {"Automatische Prüfung pausieren"} else {"Automatische Prüfung fortsetzen"}}>{if enabled {"Abonniert"} else {"Pausiert"}}</button>
    <button type="button" class="lib-b" disabled={*task.busy || syncing} onclick={sync.reform(|_| ())}>{if syncing {"Wird geprüft …"} else {"Jetzt prüfen"}}</button></div>
    <label class="lib-tick"><input type="checkbox" checked={auto} disabled={*task.busy} onchange={auto_set.reform(|_: Event| ())}/>{"Neue Titel automatisch herunterladen"}</label>
    {task.alert()}</div>}
}

#[component(ReleasePage)]
pub fn release_page(p: &PageProps) -> Html {
    let ctx = use_ctx();
    let path = format!("/library/releases/{}", api::encode(&p.id));
    let fetched = use_get(path.clone());
    let answer = fetched.answer();
    let tracks = use_memo(answer.clone(), |a| {
        let rows: Vec<Item> = a
            .as_ref()
            .map(|a| {
                arr(&a["data"], "tracks")
                    .iter()
                    .cloned()
                    .map(Rc::new)
                    .collect()
            })
            .unwrap_or_default();
        sort_tracks(&rows, "track_number", "asc")
    });
    let discs = use_memo(tracks.clone(), |tracks| {
        let mut out: Vec<(i64, Rc<Vec<Item>>)> = Vec::new();
        for part in tracks.chunk_by(|a, b| i(a, "disc_number").max(1) == i(b, "disc_number").max(1))
        {
            out.push((i(&part[0], "disc_number").max(1), Rc::new(part.to_vec())));
        }
        out
    });
    let version = use_state(|| 0u32);
    let open = use_state(String::new);
    let task = use_task();
    let data = answer.as_ref().map_or(&Value::Null, |a| &a["data"]);
    let (release, artist) = (&data["release"], &data["artist"]);
    use_title(s(release, "title").to_owned());
    if let Some(page) = missing(&fetched, "/library?view=releases", "Bibliothek · Alben") {
        return page;
    }
    let title = s(release, "title").to_owned();
    let delete = {
        let (task, title, path) = (task.clone(), title.clone(), path.clone());
        click(move || {
            if confirm(&format!(
                "Möchtest du das gesamte Album „{title}“ und alle zugehörigen Dateien aus der Bibliothek löschen?"
            )) {
                let here = path.clone();
                task.send("DELETE", path.clone(), None, move |_| {
                    // Only while this page is still open.
                    if location().0 == here {
                        api::navigate("/library?view=releases");
                    }
                });
            }
        })
    };
    let length: f64 = tracks.iter().map(|t| n(t, "duration_ms")).sum();
    let mut facts = vec![titles(tracks.len() as f64)];
    if discs.len() > 1 {
        facts.push(format!("{} Discs", discs.len()));
    }
    facts.extend([duration(length), bytes(n(data, "total_size_bytes"))]);
    let (source, provider) = (s(release, "source_id"), s(release, "provider"));
    let known = !source.is_empty() && !provider.is_empty();
    let load = if known {
        format!(
            "/releases/{}?provider={}",
            api::encode(source),
            api::encode(provider)
        )
    } else {
        "/search".into()
    };
    let details = {
        let open = open.clone();
        Callback::from(move |t: Item| open.set(s(&t, "id").to_owned()))
    };
    html! {<div class="lib-stack">
        <a class="lib-back" href="/library?view=releases">{icon("back")}{"Bibliothek · Alben"}</a>
        <header class="card lib-hero">
            <Cover src={fresh("releases", &p.id, *version, cover("releases", &p.id, 384, s(release, "cover_hash")))} fallback={s(release, "cover_url").to_owned()} alt={title.clone()}/>
            <div class="lib-stack">
                <div class="lib-tools small">{badge("", or(&type_label(s(release, "release_type")), "Album"))}if i(release, "year") > 0 {{badge("", i(release, "year"))}}</div>
                <h1>{&title}</h1>
                <p>if artist.is_object() {<a href={artist_href(s(artist, "id"))}>{s(artist, "name")}</a>} else {{s(release, "album_artist")}}</p>
                <p class="muted">{facts.join(" · ")}</p>
                if !tracks.is_empty() {{listen_actions(&ctx, &tracks, true)}}
                if ctx.admin {<ArtworkEditor kind="releases" id={p.id.clone()} saved={let v = version.clone(); Callback::from(move |()| v.set(*v + 1))}>
                    <button type="button" class="lib-b small danger" disabled={*task.busy} onclick={delete}>{"Album löschen"}</button></ArtworkEditor>}
                {task.alert()}
            </div>
        </header>
        if tracks.is_empty() {
            {empty("disc", "Noch nicht geladen", "Von diesem Album liegt noch kein Titel in der Mediathek. Unter Laden kannst du es herunterladen.", html!{<a class="lib-b" href={load}>{if known {"Album unter Laden öffnen"} else {"Zu Laden"}}</a>})}
        }
        {for discs.iter().map(|(no, rows)| html!{<section class="lib-stack" key={*no}>
            <h2>{if discs.len() > 1 {format!("Disc {no} ({} Titel)", rows.len())} else {"Trackliste".into()}}</h2>
            <TrackTable tracks={rows.clone()} queue={Some(tracks.clone())} show_album={false} label={if discs.len() > 1 {format!("{title}, Disc {no}")} else {title.clone()}} details={details.clone()} changed={fetched.reload.clone()}/>
        </section>})}
        {details_dialog(&open, &fetched)}
    </div>}
}
