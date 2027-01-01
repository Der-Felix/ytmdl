//! Possible duplicates: swipe comparison, table and removal into the trash.
use super::{tracks::TrackTable, ui::*, util::*};
use crate::api;
use gloo_timers::callback::Timeout;
use serde_json::{Value, json};
use std::{collections::HashSet, rc::Rc};
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::HtmlAudioElement;
use yew::prelude::*;

/// Vertical scrolling and small or diagonal gestures never decide anything.
fn swipe(dx: f64, dy: f64) -> Option<bool> {
    (dx.abs() >= 90.0 && dx.abs() > dy.abs() * 1.3).then_some(dx > 0.0)
}
/// Only members of the group, never the preferred version, each once.
fn removal(winner: &str, members: &[Item], selected: &[String]) -> Vec<String> {
    let members: HashSet<&str> = members.iter().map(|t| s(t, "id")).collect();
    let mut seen = HashSet::new();
    selected
        .iter()
        .filter(|id| *id != winner && members.contains(id.as_str()) && seen.insert(id.as_str()))
        .cloned()
        .collect()
}
fn preference_key(user: &str) -> String {
    format!("ytmdl.duplicate-review.{user}.confirmation")
}
/// Unknown settings keep the question; the choice belongs to this browser and account.
fn asks_first(user: &str) -> bool {
    let store = win().local_storage().ok().flatten();
    store
        .and_then(|x| x.get_item(&preference_key(user)).ok().flatten())
        .as_deref()
        != Some("off")
}

#[component(DuplicatePanel)]
pub fn duplicate_panel() -> Html {
    let ctx = use_ctx();
    let ask = use_state(|| asks_first(&ctx.user));
    let working = use_state_eq(|| false);
    let table = use_state(|| false);
    let reviewed = use_state(|| false);
    // The last key of each page before; the newest entry opens the current page.
    let cursors = use_state(|| vec![String::new()]);
    let at = use_state(|| 0usize);
    let after = cursors.last().cloned().unwrap_or_default();
    let fetched = use_get(
        Params::default()
            .with("offset", "0")
            .with("review", if *reviewed { "all" } else { "open" })
            .with("after", &after)
            .to("/library/duplicates"),
    );
    let answer = fetched.answer();
    let groups: Rc<Vec<Item>> = use_memo(answer.clone(), |a| {
        a.as_ref()
            .map(|a| arr(a, "data").iter().cloned().map(Rc::new).collect())
            .unwrap_or_default()
    });
    let restart = {
        let (cursors, at, reload) = (cursors.clone(), at.clone(), fetched.reload.clone());
        Callback::from(move |()| {
            cursors.set(vec![String::new()]);
            at.set(0);
            reload.emit(());
        })
    };
    let off = *working;
    let mode = |to: bool| {
        let table = table.clone();
        click(move || table.set(to))
    };
    let set_reviewed = {
        let (reviewed, cursors, at) = (reviewed.clone(), cursors.clone(), at.clone());
        move |e: Event| {
            reviewed.set(checked(&e));
            cursors.set(vec![String::new()]);
            at.set(0);
        }
    };
    let set_ask = {
        let (ask, user) = (ask.clone(), ctx.user.clone());
        move |e: Event| {
            let on = checked(&e);
            if let Some(store) = win().local_storage().ok().flatten() {
                let _ = store.set_item(&preference_key(&user), if on { "on" } else { "off" });
            }
            ask.set(on);
        }
    };
    let back = {
        let (cursors, at) = (cursors.clone(), at.clone());
        click(move || {
            let mut x = (*cursors).clone();
            x.pop();
            cursors.set(x);
            at.set(0);
        })
    };
    let forward = {
        let (cursors, at, last) = (
            cursors.clone(),
            at.clone(),
            groups.last().map(|g| s(g, "key").to_owned()),
        );
        click(move || {
            if let Some(last) = &last {
                cursors.set(cursors.iter().cloned().chain([last.clone()]).collect());
                at.set(0);
            }
        })
    };
    let step = {
        let at = at.clone();
        Callback::from(move |()| at.set(*at + 1))
    };
    let again = {
        let at = at.clone();
        click(move || at.set(0))
    };
    let details = Callback::from(|t: Item| api::navigate(&track_href(s(&t, "id"))));
    html! {<div class="lib-stack lib-duplicates">
        <fieldset class="lib-tools small" disabled={off}><legend class="lib-hidden">{"Ansicht"}</legend>
            {choice("Wischvergleich", !*table, mode(false))}{choice("Tabelle", *table, mode(true))}
            <button type="button" class="lib-b small quiet" onclick={restart.reform(|_| ())}>{"Neu laden"}</button>
            <label class="lib-tick"><input type="checkbox" checked={*reviewed} onchange={set_reviewed}/>{"Erledigte Gruppen anzeigen"}</label></fieldset>
        <div class="lib-box lib-stack"><h3>{"Ein Song. Dein Favorit."}</h3>
            <p class="muted">{"Cover ansehen, kurz reinhören, entscheiden. Gleicher Titel und Künstler sind nur ein Hinweis: Live- und Remix-Versionen können absichtlich verschieden sein."}</p>
            if ctx.admin {<label class="lib-tick"><input type="checkbox" role="switch" checked={*ask} disabled={off} onchange={set_ask}/>{"Vor dem Löschen nachfragen"}</label>
                <p class={if *ask {"muted"} else {"lib-warning"}}>{if *ask {"Du wählst nach dem Vergleich aus, welche Versionen in den Papierkorb kommen."} else {"Direktmodus: Nach der letzten Auswahl werden alle anderen Versionen samt Dateien und Favoriten-/Playlist-Einträgen für alle Nutzer in den Papierkorb verschoben und nach sieben Tagen endgültig gelöscht. Wiederherstellen ist bis dahin möglich. Nur in diesem Browser und für dein Konto."}}</p>}</div>
        {fetched.status()}
        if answer.is_some() {
            if groups.is_empty() {<p role="status">{"Keine weiteren offenen Kandidaten. Neue oder geänderte Versionen erscheinen beim nächsten Laden."}</p>}
            else if *table {{for groups.iter().map(|g| {
                let tracks: Rc<Vec<Item>> = Rc::new(arr(g, "tracks").iter().cloned().map(Rc::new).collect());
                let title = tracks.first().map_or("", |t| s(t, "title")).to_owned();
                let shown = if n(g, "count") as usize > tracks.len() {format!(" (erste {} angezeigt)", tracks.len())} else {String::new()};
                html! {<section key={s(g, "key").to_owned()} class="lib-stack"><h4>{format!("{title} · {} Versionen{shown}", number(n(g, "count")))}</h4>
                    if !s(g, "outcome").is_empty() {<p class="muted">{if s(g, "outcome") == "preferred" {"Bevorzugte Version gespeichert"} else {"Alle Versionen behalten"}}</p>}
                    <TrackTable {tracks} sortable={false} label={format!("Versionen von {title}")} details={details.clone()} changed={fetched.reload.clone()}/></section>}
            })}}
            else if let Some(group) = groups.get(*at) {
                <Comparison key={format!("{}:{}", s(group, "key"), s(group, "fingerprint"))} group={group.clone()} ask={*ask} position={*at + 1} total={groups.len()}
                    busy={let w = working.clone(); Callback::from(move |x| w.set(x))} next={step} reload={restart}/>
            } else {<div class="lib-box lib-stack"><p>{"Diese Seite ist durchgesehen. Übersprungene Gruppen bleiben offen."}</p><div><button type="button" class="lib-b" onclick={again}>{"Diese Seite nochmals ansehen"}</button></div></div>}
            <div class="lib-tools small"><button type="button" class="lib-b small" disabled={off || cursors.len() < 2} onclick={back}>{"Zurück"}</button>
                <button type="button" class="lib-b small" disabled={off || groups.len() < 20} onclick={forward}>{"Weitere Gruppen"}</button></div>
        }
    </div>}
}

#[derive(Properties, PartialEq)]
struct ComparisonProps {
    group: Item,
    ask: bool,
    position: usize,
    total: usize,
    busy: Callback<bool>,
    next: Callback<()>,
    reload: Callback<()>,
}

/// The versions compared one after another: the winner so far against the next.
#[derive(Clone, PartialEq)]
struct Round {
    winner: usize,
    cursor: usize,
    history: Vec<(usize, usize)>,
    outcome: String,
}

#[component(Comparison)]
fn comparison(p: &ComparisonProps) -> Html {
    let ctx = use_ctx();
    let group = p.group.clone();
    let versions: Rc<Vec<Item>> = use_memo(group.clone(), |g| {
        let mut all: Vec<Item> = arr(g, "tracks").iter().cloned().map(Rc::new).collect();
        if let Some(at) = all
            .iter()
            .position(|t| s(t, "id") == s(g, "preferred_track_id"))
        {
            all[..=at].rotate_right(1);
        }
        all
    });
    let round = use_state(|| Round {
        winner: 0,
        cursor: 1,
        history: Vec::new(),
        outcome: s(&group, "outcome").to_owned(),
    });
    let task = use_task();
    let message = use_state(String::new);
    let asking = use_state(|| false);
    let selected = use_state(Vec::<String>::new);
    let removed = use_state(|| false);
    let drag = use_state_eq(|| 0.0f64);
    let leaving = use_state_eq(|| None::<bool>);
    let card_node = use_node_ref();
    use_styles(
        &card_node,
        vec![(
            "transform",
            format!("translateX({}px) rotate({}deg)", *drag, *drag / 28.0),
        )],
    );
    let gesture = use_mut_ref(|| None::<(i32, f64, f64)>);
    let timer = use_mut_ref(|| None::<Timeout>);
    let audio = use_node_ref();
    let preview = use_state_eq(String::new);
    let preview_error = use_state_eq(String::new);
    let cue = use_state_eq(|| 0.0f64);
    let busy = *task.busy || leaving.is_some();
    {
        let report = p.busy.clone();
        use_effect_with(busy, move |busy| report.emit(*busy));
    }
    {
        let (report, audio) = (p.busy.clone(), audio.clone());
        use_effect_with((), move |_| {
            let element = audio.cast::<HtmlAudioElement>();
            move || {
                if let Some(x) = element {
                    let _ = x.pause();
                    x.set_src("");
                }
                report.emit(false);
            }
        });
    }
    {
        // The player starting again ends the sample.
        let audio = audio.clone();
        use_effect_with(b(&ctx.player, "playing"), move |playing| {
            if let (true, Some(x)) = (*playing, audio.cast::<HtmlAudioElement>()) {
                let _ = x.pause();
            }
        });
    }
    let stop = {
        let (audio, preview) = (audio.clone(), preview.clone());
        Callback::from(move |()| {
            if let Some(x) = audio.cast::<HtmlAudioElement>() {
                let _ = x.pause();
            }
            preview.set(String::new());
        })
    };
    let Some(winner) = versions.get(round.winner).cloned() else {
        return html! {<p role="status">{"Diese Gruppe hat sich geändert. Bitte neu laden."}</p>};
    };
    let challenger = versions.get(round.cursor).cloned();
    let comparable = versions.len() > 1
        && versions.len() <= 100
        && n(&group, "count") as usize == versions.len();
    let shorter = n(&winner, "duration_ms").min(
        challenger
            .as_ref()
            .map_or(f64::MAX, |t| n(t, "duration_ms")),
    );
    let cue_max = ((shorter / 1000.0).floor() - 5.0).max(0.0);
    let cue_at = cue.min(cue_max);
    let review = {
        let group = group.clone();
        move |id: &str, outcome: &str| json!({"group_key": group["key"], "fingerprint": group["fingerprint"], "outcome": outcome, "preferred_track_id": if outcome == "preferred" {id} else {""}})
    };
    let remove = {
        let (task, versions, review) = (task.clone(), versions.clone(), review.clone());
        let (asking, removed, message, selected) = (
            asking.clone(),
            removed.clone(),
            message.clone(),
            selected.clone(),
        );
        Callback::from(move |(winner, chosen): (String, Vec<String>)| {
            let ids = removal(&winner, &versions, &chosen);
            let mut body = review(&winner, "preferred");
            body["remove_track_ids"] = json!(ids);
            body["confirmed"] = json!(true);
            let (asking, removed, message, selected, error) = (
                asking.clone(),
                removed.clone(),
                message.clone(),
                selected.clone(),
                task.error.clone(),
            );
            task.send("POST", "/library/duplicates/remove".into(), Some(body), move |v| {
                let gone = strings(&v, "deleted_track_ids");
                asking.set(false);
                removed.set(!gone.is_empty());
                selected.set(chosen.into_iter().filter(|id| !gone.contains(id)).collect());
                message.set(format!("{} Versionen im Papierkorb. Die bevorzugte Version bleibt erhalten.", gone.len()));
                if !s(&v, "failed_track_id").is_empty() {
                    error.set(format!("{} Versionen wurden in den Papierkorb verschoben. {} Bitte die Gruppe neu laden.", gone.len(), or(s(&v, "message"), "Eine weitere Version konnte nicht gelöscht werden.")));
                }
            });
        })
    };
    let save = {
        let (task, round, versions, review) = (
            task.clone(),
            round.clone(),
            versions.clone(),
            review.clone(),
        );
        let (message, selected, asking, remove, stop) = (
            message.clone(),
            selected.clone(),
            asking.clone(),
            remove.clone(),
            stop.clone(),
        );
        let (admin, ask) = (ctx.admin, p.ask);
        Callback::from(move |(at, outcome): (usize, &'static str)| {
            stop.emit(());
            let id = s(&versions[at], "id").to_owned();
            let losers: Vec<String> = versions
                .iter()
                .map(|t| s(t, "id").to_owned())
                .filter(|x| *x != id)
                .collect();
            let (round, message, selected, asking, remove) = (
                round.clone(),
                message.clone(),
                selected.clone(),
                asking.clone(),
                remove.clone(),
            );
            task.send(
                "POST",
                "/library/duplicates/review".into(),
                Some(review(&id, outcome)),
                move |_| {
                    round.set(Round {
                        winner: at,
                        outcome: outcome.into(),
                        ..(*round).clone()
                    });
                    let preferred = outcome == "preferred";
                    message.set(
                        if preferred {
                            "Bevorzugte Version gespeichert. Bisher wurde nichts gelöscht."
                        } else {
                            "Alle Versionen bleiben erhalten. Die Gruppe ist erledigt."
                        }
                        .into(),
                    );
                    if admin && preferred {
                        selected.set(losers.clone());
                        if ask {
                            asking.set(true)
                        } else {
                            remove.emit((id, losers))
                        }
                    }
                },
            );
        })
    };
    let choose = {
        let (round, leaving, drag, timer, save, stop, total) = (
            round.clone(),
            leaving.clone(),
            drag.clone(),
            timer.clone(),
            save.clone(),
            stop.clone(),
            versions.len(),
        );
        let ready = !busy && comparable && round.outcome.is_empty() && challenger.is_some();
        Callback::from(move |new: bool| {
            if !ready || timer.borrow().is_some() {
                return;
            }
            stop.emit(());
            leaving.set(Some(new));
            let (round, leaving, drag, save, held) = (
                round.clone(),
                leaving.clone(),
                drag.clone(),
                save.clone(),
                timer.clone(),
            );
            *timer.borrow_mut() = Some(Timeout::new(180, move || {
                held.borrow_mut().take().map(Timeout::forget);
                drag.set(0.0);
                leaving.set(None);
                let next = if new { round.cursor } else { round.winner };
                if round.cursor + 1 == total {
                    save.emit((next, "preferred"));
                } else {
                    let mut history = round.history.clone();
                    history.push((round.winner, round.cursor));
                    round.set(Round {
                        winner: next,
                        cursor: round.cursor + 1,
                        history,
                        outcome: String::new(),
                    });
                }
            }));
        })
    };
    let listen = |track: &Item| {
        let (audio, preview, error, stop) = (
            audio.clone(),
            preview.clone(),
            preview_error.clone(),
            stop.clone(),
        );
        let (id, cue_at) = (s(track, "id").to_owned(), cue_at);
        click(move || {
            let Some(x) = audio.cast::<HtmlAudioElement>() else {
                return;
            };
            if *preview == id {
                return stop.emit(());
            }
            crate::player::pause();
            error.set(String::new());
            x.set_src(&format!(
                "/api/v1/library/tracks/{}/stream",
                api::encode(&id)
            ));
            x.set_current_time(cue_at);
            preview.set(id.clone());
            let (started, preview, error) = (x.play(), preview.clone(), error.clone());
            spawn_local(async move {
                // Stopping or changing the sample ends this promise too; that is no failure.
                let result = match started {
                    Ok(promise) => JsFuture::from(promise).await.map(|_| ()),
                    Err(e) => Err(e),
                };
                if let Err(e) = result
                    && js_sys::Reflect::get(&e, &"name".into())
                        .ok()
                        .and_then(|x| x.as_string())
                        .as_deref()
                        != Some("AbortError")
                {
                    error.set(
                        "Hörprobe konnte nicht abgespielt werden. Bitte erneut versuchen.".into(),
                    );
                    preview.set(String::new());
                }
            });
        })
    };
    let card = |track: &Item, label: &str| {
        let on = *preview == s(track, "id");
        let year = i(track, "year");
        html! {<><small class="muted">{label.to_owned()}</small>
        <Cover src={cover_large(track)} fallback={s(track, "cover_url").to_owned()} alt={s(track, "title").to_owned()}/>
        <h4>{s(track, "title")}</h4><p class="muted">{artists(track)}</p>
        <dl><dt>{"Album"}</dt><dd>{or(s(track, "album"), "Unbekannt")}</dd><dt>{"Dauer"}</dt><dd>{duration(n(track, "duration_ms"))}</dd>
            <dt>{"Format"}</dt><dd>{or(&codec(track), "Unbekannt")}</dd><dt>{"Größe"}</dt><dd>{if n(track, "file_size_bytes") > 0.0 {bytes(n(track, "file_size_bytes"))} else {"Unbekannt".into()}}</dd>
            <dt>{"Jahr"}</dt><dd>{if year > 0 {year.to_string()} else {"Unbekannt".into()}}</dd></dl>
        <button type="button" class="lib-b" disabled={busy} aria-label={format!("{}: {}", or(s(track, "album"), s(track, "title")), if on {"Hörprobe stoppen"} else {"Hörprobe abspielen"})} onclick={listen(track)}>{icon(if on {"pause"} else {"play"})}{if on {"Hörprobe stoppen"} else {"Hörprobe"}}</button></>}
    };
    let next_group = {
        let (stop, next) = (stop.clone(), p.next.clone());
        click(move || {
            stop.emit(());
            next.emit(());
        })
    };
    let title = versions.first().map_or("", |t| s(t, "title"));
    let rounds = versions.len().max(2) - 1;
    let done = if round.outcome.is_empty() {
        round.cursor - 1
    } else {
        rounds
    };
    let keydown = {
        let choose = choose.clone();
        move |e: KeyboardEvent| {
            if e.ctrl_key()
                || e.meta_key()
                || e.alt_key()
                || target(&e).is_none_or(|x| x.get_attribute("data-card").is_none())
            {
                return;
            }
            if let "ArrowLeft" | "ArrowRight" = e.key().as_str() {
                e.prevent_default();
                e.stop_propagation();
                choose.emit(e.key() == "ArrowRight");
            }
        }
    };
    let down = {
        let gesture = gesture.clone();
        move |e: PointerEvent| {
            let Some(at) = target(&e) else { return };
            if busy
                || e.button() != 0
                || at.closest("button,input,select,a").ok().flatten().is_some()
            {
                return;
            }
            if let Some(card) = at.closest("[data-card]").ok().flatten() {
                let _ = card.set_pointer_capture(e.pointer_id());
            }
            gesture.replace(Some((
                e.pointer_id(),
                f64::from(e.client_x()),
                f64::from(e.client_y()),
            )));
        }
    };
    let moved = {
        let (gesture, drag) = (gesture.clone(), drag.clone());
        move |e: PointerEvent| {
            if let Some((id, x, y)) = *gesture.borrow()
                && id == e.pointer_id()
            {
                let (dx, dy) = (f64::from(e.client_x()) - x, f64::from(e.client_y()) - y);
                drag.set(if dx.abs() > dy.abs() * 1.3 {
                    dx.clamp(-160.0, 160.0)
                } else {
                    0.0
                });
            }
        }
    };
    let up = {
        let (gesture, drag, choose) = (gesture.clone(), drag.clone(), choose.clone());
        move |e: PointerEvent| {
            let Some((_, x, y)) = gesture.take() else {
                return;
            };
            match swipe(f64::from(e.client_x()) - x, f64::from(e.client_y()) - y) {
                Some(new) => choose.emit(new),
                None => drag.set(0.0),
            }
        }
    };
    let cancelled = {
        let (gesture, drag) = (gesture.clone(), drag.clone());
        move |_: PointerEvent| {
            gesture.take();
            drag.set(0.0);
        }
    };
    let undo = {
        let (round, stop) = (round.clone(), stop.clone());
        click(move || {
            let mut history = round.history.clone();
            if let Some((winner, cursor)) = history.pop() {
                stop.emit(());
                round.set(Round {
                    winner,
                    cursor,
                    history,
                    outcome: String::new(),
                });
            }
        })
    };
    let compare_again = {
        let (task, round, message, path) = (
            task.clone(),
            round.clone(),
            message.clone(),
            format!(
                "/library/duplicates/review/{}",
                api::encode(s(&group, "key"))
            ),
        );
        click(move || {
            let (round, message) = (round.clone(), message.clone());
            task.send("DELETE", path.clone(), None, move |_| {
                message.set(String::new());
                round.set(Round {
                    winner: 0,
                    cursor: 1,
                    history: Vec::new(),
                    outcome: String::new(),
                });
            });
        })
    };
    let ask_removal = {
        let (selected, asking, versions, id) = (
            selected.clone(),
            asking.clone(),
            versions.clone(),
            s(&winner, "id").to_owned(),
        );
        click(move || {
            selected.set(
                versions
                    .iter()
                    .map(|t| s(t, "id").to_owned())
                    .filter(|x| *x != id)
                    .collect(),
            );
            asking.set(true);
        })
    };
    let set_cue = {
        let (cue, audio, on) = (cue.clone(), audio.clone(), !preview.is_empty());
        move |e: InputEvent| {
            let value: f64 = input_value(&e).parse().unwrap_or(0.0);
            cue.set(value);
            if let (true, Some(x)) = (on, audio.cast::<HtmlAudioElement>()) {
                x.set_current_time(value);
            }
        }
    };
    let pick = |new: bool| {
        let choose = choose.clone();
        click(move || choose.emit(new))
    };
    let close = {
        let asking = asking.clone();
        Callback::from(move |()| asking.set(false))
    };
    let chosen = selected.len();
    let preferred = round.outcome == "preferred";
    let ended = {
        let preview = preview.clone();
        move |_: Event| preview.set(String::new())
    };
    html! {<section class="lib-stack" aria-label="Duplikat-Wischvergleich">
        <audio ref={audio.clone()} preload="none" aria-hidden="true" onpause={ended.clone()} onended={ended}/>
        <div class="lib-between"><h3>{format!("{title} · {} Versionen", number(n(&group, "count")))}</h3><span class="muted">{format!("Gruppe {} von {} auf dieser Seite", p.position, p.total)}</span></div>
        if s(&group, "source") == "audio" {<p class="lib-warning">{"Ähnliche Audioaufnahme · bitte anhören"}</p>}
        <progress aria-label="Vergleichsfortschritt" max={rounds.to_string()} value={done.to_string()}/>
        if !task.error.is_empty() {<div class="error lib-between" role="alert"><span>{&*task.error}</span><button type="button" class="lib-b small" onclick={p.reload.reform(|_| ())}>{"Gruppe neu laden"}</button></div>}
        {alert(&preview_error)}
        if !comparable {<div class="lib-box lib-stack"><p>{"Der Wischvergleich unterstützt vollständige Gruppen mit 2 bis 100 Versionen. Bitte nutze für diese Gruppe die Tabellenansicht."}</p><div><button type="button" class="lib-b" onclick={next_group}>{"Überspringen"}</button></div></div>}
        else if !round.outcome.is_empty() {<div class="lib-box lib-stack">
            <h4>{if preferred {"Die richtige Version für dich."} else {"Mehr Vielfalt in deiner Bibliothek."}}</h4>
            <p role="status">{or(&message, if preferred {"Bevorzugte Version gespeichert."} else {"Alle Versionen behalten."})}</p>
            if preferred {<article class="lib-version">{card(&winner, "Bevorzugte Version")}</article>}
            <div class="lib-tools">
                if ctx.admin && preferred && !*removed {<button type="button" class="lib-b" disabled={busy} onclick={ask_removal}>{"Andere Versionen prüfen und löschen"}</button>}
                if !*removed {<button type="button" class="lib-b quiet" disabled={busy} onclick={compare_again}>{icon("undo")}{"Neu vergleichen"}</button>}
                <button type="button" class="lib-b primary" disabled={busy} onclick={next_group}>{"Nächste Gruppe"}</button></div></div>}
        else if let Some(new) = &challenger {
            <p class="muted" aria-live="polite">{format!("Vergleich {} von {rounds}: links behält die bisherige Version, rechts bevorzugt diese neue Version. {}", round.cursor, if ctx.admin && !p.ask {"Die letzte Auswahl verschiebt alle anderen Versionen sofort in den Papierkorb."} else {"Wischen speichert zunächst nur die Auswahl."})}</p>
            <div class="lib-arena"><article class="lib-version">{card(&winner, "Bisher bevorzugt")}</article>
                <article class={classes!("lib-version", "new", leaving.map(|x| if x {"leave-right"} else {"leave-left"}))} data-card="" tabindex="0" aria-label="Versionen mit Pfeiltasten vergleichen"
                    ref={card_node} onkeydown={keydown} onpointerdown={down} onpointermove={moved} onpointerup={up} onpointercancel={cancelled}>
                    {card(new, "Neue Version")}
                    if *drag != 0.0 {<span class={classes!("lib-stamp", if *drag > 0.0 {"good"} else {"bad"})} aria-hidden="true">{if *drag > 0.0 {"BEHALTEN"} else {"PASST NICHT"}}</span>}</article></div>
            <div class="lib-tools lib-decide"><button type="button" class="lib-b" disabled={busy} title="Pfeil links" onclick={pick(false)}>{icon("x")}{"Bisherige behalten"}</button>
                <button type="button" class="lib-b quiet" disabled={busy || round.history.is_empty()} title="Letzte Auswahl zurücknehmen" onclick={undo}>{icon("undo")}{"Zurück"}</button>
                <button type="button" class="lib-b primary" disabled={busy} title="Pfeil rechts" onclick={pick(true)}>{icon("heart")}{"Diese bevorzugen"}</button></div>
            <label class="lib-cue">{format!("Hörprobe ab {}", if cue_at > 0.0 {duration(cue_at * 1000.0)} else {"0:00".into()})}<input type="range" aria-label="Startpunkt der Hörprobe" min="0" max={cue_max.to_string()} step="1" value={cue_at.to_string()} oninput={set_cue}/></label>
            <p class="muted">{"Hörproben pausieren den Player. Deine Warteschlange bleibt erhalten. Pfeiltasten funktionieren, wenn die neue Karte fokussiert ist."}</p>
            <div class="lib-tools lib-decide"><button type="button" class="lib-b quiet" disabled={busy} onclick={let (save, at) = (save.clone(), round.winner); click(move || save.emit((at, "distinct")))}>{"Alle Versionen behalten"}</button>
                <button type="button" class="lib-b quiet" disabled={busy} onclick={next_group}>{"Später prüfen"}</button></div>
        }
        if *asking {<Dialog title="Andere Versionen in den Papierkorb?" close={close.clone()} {busy} wide={true}
            text="Die bevorzugte Version bleibt erhalten. Ausgewählte Titel, Audiodateien und zugehörige Favoriten-/Playlist-Einträge werden für alle Nutzer entfernt und für eine Wiederherstellung sieben Tage aufbewahrt. Abonnements können Titel später erneut herunterladen."
            actions={html!{<><button type="button" class="lib-b" disabled={busy} onclick={close.reform(|_| ())}>{"Alle Dateien behalten"}</button>
                <button type="button" class="lib-b danger" disabled={busy || chosen == 0} onclick={let (remove, id, chosen) = (remove.clone(), s(&winner, "id").to_owned(), selected.clone()); click(move || remove.emit((id.clone(), (*chosen).clone())))}>{if busy {"Verarbeite …".into()} else {format!("{chosen} Versionen in den Papierkorb")}}</button></>}}>
            {task.alert()}<p><strong>{format!("Behalten: {} · {}", s(&winner, "title"), or(s(&winner, "album"), "Unbekanntes Album"))}</strong></p>
            {for versions.iter().filter(|t| t["id"] != winner["id"]).map(|t| {
                let id = s(t, "id").to_owned();
                let on = selected.contains(&id);
                let (set, key) = (selected.clone(), id.clone());
                let flip = move |_: Event| {
                    let mut x = (*set).clone();
                    if on {x.retain(|y| *y != key)} else {x.push(key.clone())}
                    set.set(x);
                };
                html! {<label class="lib-box lib-tick" key={id}><input type="checkbox" checked={on} disabled={busy} onchange={flip}/><div><strong>{format!("{} · {}", s(t, "title"), or(s(t, "album"), "Unbekanntes Album"))}</strong><p class="muted">{format!("{} · {}", or(&codec(t), "Format unbekannt"), duration(n(t, "duration_ms")))}</p></div></label>}
            })}
        </Dialog>}
    </section>}
}

fn cover_large(track: &Value) -> String {
    match s(track, "release_id") {
        "" => artwork("tracks", s(track, "id")),
        release => cover("releases", release, 384, s(track, "cover_hash")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_clear_swipes_decide() {
        assert_eq!(swipe(120.0, 10.0), Some(true));
        assert_eq!(swipe(-95.0, 0.0), Some(false));
        assert_eq!(swipe(80.0, 0.0), None);
        assert_eq!(swipe(120.0, 100.0), None);
    }

    #[test]
    fn never_removes_the_preferred_or_strangers() {
        let members: Vec<Item> = ["a", "b", "c"]
            .into_iter()
            .map(|id| Rc::new(json!({"id": id})))
            .collect();
        let selected = ["a", "b", "b", "x"].map(String::from);
        assert_eq!(removal("a", &members, &selected), ["b"]);
        assert!(removal("a", &members, &[]).is_empty());
    }
}
