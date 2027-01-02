//! Library maintenance: naming migration, completing albums, integrity, audio analysis, trash.
use super::completion::CompleteReleases;
use super::http::{Body, call, send};
use super::integrity::Integrity;
use super::ui::{
    Aborter, Dialog, Load, Notice, Select, badge, choices, click, date_time, figure, heading,
    items, notice, num, number, region, text, use_load, use_poll,
};
use crate::api::encode;
use gloo_net::http::Method;
use serde_json::{Value, json};
use std::rc::Rc;
use yew::prelude::*;

#[component]
pub fn Maintenance() -> Html {
    html! {
        <>
            <section id="maintenance" aria-labelledby="maintenance-heading">
                { heading("maintenance", "Wartung", "Umstellungen, Vollständigkeit und Zustand der Bibliothek.") }
                <NamingMigration />
                <CompleteReleases />
            </section>
            <section id="integrity" aria-labelledby="integrity-heading">
                { heading("integrity", "Bibliotheks-Integritätsprüfung", "Read-Only Audit zur Identifikation von fehlenden, unregistrierten oder veralteten Dateien.") }
                <Integrity />
            </section>
            <section id="analysis" aria-labelledby="analysis-heading">
                { heading("analysis", "Audioerkennung", "Audio statt nur Namen vergleichen.") }
                <AudioAnalysis />
            </section>
            <section id="trash" aria-labelledby="trash-heading">
                { heading("trash", "Papierkorb", "Entfernte Duplikate wiederherstellen oder endgültig löschen.") }
                <Trash />
            </section>
        </>
    }
}

// ------------------------------------------------------ naming migration

fn skip_reason(reason: &str) -> &'static str {
    match reason {
        "target_exists" => "Am Ziel liegt schon eine Datei.",
        "checksum_mismatch" => "Die Prüfsumme der kopierten Datei stimmt nicht.",
        "source_missing" => "Die Datei fehlt am alten Ort.",
        "move_failed" => "Das Verschieben ist fehlgeschlagen.",
        "database_update_failed" => "Die Datenbank konnte nicht aktualisiert werden.",
        "outside_library" => "Die Datei liegt außerhalb der Bibliothek.",
        "partial_target" => "Am Ziel liegt eine unvollständige Datei.",
        "folder_shared" => "Der Ordner wird von mehreren Veröffentlichungen genutzt.",
        "extra_not_carried" => "Eine Zusatzdatei konnte nicht mitgenommen werden.",
        _ => "Die Datei blieb unverändert.",
    }
}

#[component]
fn NamingMigration() -> Html {
    let (status, reload) = use_load("/library/naming-migration".into(), true);
    let running = matches!(&status, Load::Ready(answer)
        if matches!(text(&answer["data"], "state"), "pending" | "running" | "waiting_for_storage"));
    use_poll(running, 4000, reload.clone());
    // A server that predates the endpoint has nothing to show.
    if matches!(&status, Load::Failed(error) if error.status == 404) {
        return Html::default();
    }
    region(
        &status,
        "Dateinamen-Umstellung wird geladen",
        &reload,
        |status| {
            let count = |key: &str| num(status, key);
            let state = text(status, "state");
            if state == "completed" && count("planned") + count("moved") + count("skipped") == 0.0 {
                return html! { <p class="muted">{"Dateinamen-Umstellung: Alle Dateien folgen bereits dem aktuellen Schema."}</p> };
            }
            let (tone, label) = match state {
                "disabled" => ("", "Ausgeschaltet"),
                "pending" => ("", "Wartet auf den Start"),
                "running" => ("accent", "Läuft"),
                "waiting_for_storage" => ("warning", "Wartet auf den Speicher"),
                "incomplete" => ("warning", "Unvollständig"),
                "completed" => ("good", "Abgeschlossen"),
                "failed" => ("bad", "Fehlgeschlagen"),
                _ => ("", "Unbekannt"),
            };
            let skips = items(&status["skips"]);
            html! {
                <div class="card">
                    <div class="row">
                        <h3>{"Dateinamen-Umstellung"}</h3>{ badge(tone, label) }
                        <span class="muted st-end">{
                            match (text(status, "finished_at"), text(status, "started_at")) {
                                ("", "") => String::new(),
                                ("", started) => format!("Gestartet: {}", date_time(started)),
                                (finished, _) => format!("Beendet: {}", date_time(finished)),
                            }
                        }</span>
                    </div>
                    <p class="muted">{"Bestehende Dateien werden automatisch auf das aktuelle Namensschema umgestellt."}</p>
                    if !text(status, "last_error").is_empty() { <p role="alert" class="error">{text(status, "last_error").to_owned()}</p> }
                    <dl class="st-figures">
                        { for [("Geplant", "planned"), ("Verschoben", "moved"), ("Übersprungen", "skipped"), ("Zusatzdateien mitgenommen", "extras_carried"), ("Leere Ordner entfernt", "folders_removed")]
                            .map(|(label, key)| figure(label, number(count(key)), "")) }
                    </dl>
                    if !skips.is_empty() {
                        <h4>{"Übersprungene Dateien"}</h4>
                        <ul class="st-plain st-list st-scroll">
                            { for skips.iter().map(|skip| html! {
                                <li>
                                    <strong>{skip_reason(text(skip, "reason"))}</strong>
                                    <p class="st-mono muted">{text(skip, "path").to_owned()}</p>
                                    <small class="muted">{text(skip, "detail").to_owned()}</small>
                                </li>
                            }) }
                        </ul>
                        if count("skipped") > skips.len() as f64 {
                            <p class="muted">{format!("Angezeigt werden {} von {} Dateien.", number(skips.len() as f64), number(count("skipped")))}</p>
                        }
                    }
                </div>
            }
        },
    )
}

// -------------------------------------------------------- audio analysis

/// Analyses one title after the other until `limit`, the end of the list or an abort.
async fn analyse(
    limit: u32,
    signal: &web_sys::AbortSignal,
    progress: impl Fn(u32),
) -> Result<(), String> {
    let mut done = 0;
    while done < limit {
        let status = send(
            Method::GET,
            "/library/audio-analysis",
            Body::None,
            Some(signal),
        )
        .await
        .map_err(|error| error.message)?;
        let ids = items(&status["data"]["next_ids"]);
        if ids.is_empty() {
            break;
        }
        for id in ids
            .iter()
            .filter_map(Value::as_str)
            .take((limit - done) as usize)
        {
            let path = format!("/library/audio-analysis/{}", encode(id));
            send(Method::POST, &path, Body::None, Some(signal))
                .await
                .map_err(|error| error.message)?;
            done += 1;
            progress(done);
        }
    }
    Ok(())
}

#[component]
fn AudioAnalysis() -> Html {
    let (status, reload) = use_load("/library/audio-analysis".into(), true);
    let running = use_mut_ref(|| None::<Rc<Aborter>>);
    let busy = use_state(|| false);
    let progress = use_state(|| 0u32);
    let limit = use_state(|| 50u32);
    let error = use_state(String::new);
    let reset = use_state(|| false);
    let abort = {
        let running = running.clone();
        Callback::from(move |()| {
            if let Some(aborter) = &*running.borrow() {
                aborter.abort();
            }
        })
    };
    {
        let abort = abort.clone();
        use_effect_with((), move |()| move || abort.emit(()));
    }
    let start = {
        let (running, busy, progress, error, reload, limit) = (
            running.clone(),
            busy.clone(),
            progress.clone(),
            error.clone(),
            reload.clone(),
            *limit,
        );
        move |_: MouseEvent| {
            if running.borrow().is_some() {
                return;
            }
            let aborter = Rc::new(Aborter::new());
            running.replace(Some(aborter.clone()));
            let (running, busy, progress, error, reload) = (
                running.clone(),
                busy.clone(),
                progress.clone(),
                error.clone(),
                reload.clone(),
            );
            busy.set(true);
            progress.set(0);
            error.set(String::new());
            wasm_bindgen_futures::spawn_local(async move {
                let signal = aborter.signal();
                let result = analyse(limit, &signal, |done| progress.set(done)).await;
                if let Err(message) = result
                    && !signal.aborted()
                {
                    error.set(message);
                }
                running.replace(None);
                busy.set(false);
                reload.emit(());
            });
        }
    };
    let clear = {
        let (busy, error, reset, reload) =
            (busy.clone(), error.clone(), reset.clone(), reload.clone());
        move |_: MouseEvent| {
            let (busy, error, reset, reload) =
                (busy.clone(), error.clone(), reset.clone(), reload.clone());
            busy.set(true);
            error.set(String::new());
            wasm_bindgen_futures::spawn_local(async move {
                match call(Method::DELETE, "/library/audio-analysis", None).await {
                    Ok(_) => {
                        reset.set(false);
                        reload.emit(());
                    }
                    Err(failure) => error.set(failure.message),
                }
                busy.set(false);
            });
        }
    };
    let toggle_reset = {
        let reset = reset.clone();
        move |_: MouseEvent| reset.set(!*reset)
    };
    let choose = {
        let limit = limit.clone();
        move |value: String| limit.set(value.parse().unwrap_or(50))
    };
    let pending = matches!(&status, Load::Ready(answer) if num(&answer["data"], "pending") > 0.0);
    html! {
        <div class="card">
            <p class="muted">{"Chromaprint untersucht bis zu 90 Sekunden je lokaler Audiodatei. Es werden keine Audiodaten an einen Anbieter geschickt und keine Musikdateien verändert. Ähnliche Aufnahmen erscheinen unter „Mögliche Duplikate“; bitte die Versionen dort anhören."}</p>
            <p class="muted">{"Kurze oder gleichförmige Aufnahmen können unklar bleiben. Ein Ausschnitt beweist nicht, dass zwei vollständige Songs identisch sind. Die Analyse startet nur hier und endet beim Abbrechen oder Verlassen dieses Bereichs."}</p>
            { region(&status, "Audioerkennung wird geladen", &reload, |data| html! {
                <p>{format!("{} erkannt · {} offen · {} unklar · {} nicht analysierbar", num(data, "ready"), num(data, "pending"), num(data, "inconclusive"), num(data, "failed"))}</p>
            }) }
            <div class="row">
                <label class="row">{"Titel je Durchlauf"}
                    <Select value={limit.to_string()} options={choices(&[("10", "10"), ("50", "50"), ("100", "100")])} disabled={*busy} onchange={choose} />
                </label>
                <button type="button" class="primary" disabled={*busy || !pending} onclick={start}>{"Audioerkennung starten"}</button>
                if running.borrow().is_some() { <button type="button" onclick={click(abort)}>{"Abbrechen"}</button> }
                <button type="button" disabled={*busy} onclick={click(reload.clone())}>{"Aktualisieren"}</button>
                <button type="button" disabled={*busy} onclick={toggle_reset.clone()}>{"Analyseindex zurücksetzen"}</button>
            </div>
            <p role="status">
                if *progress > 0 { {format!("{} Titel in diesem Durchlauf geprüft.", *progress)} }
                if running.borrow().is_some() { {" Analyse läuft …"} }
            </p>
            if !error.is_empty() { <p role="alert" class="error">{&*error}</p> }
            if *reset {
                <div class="st-note warning">
                    <p>{"Nur abgeleitete Audioergebnisse zurücksetzen? Musik, Favoriten und Playlists bleiben erhalten. Bereits erledigte Audiovergleiche können nach einer Neuanalyse erneut erscheinen."}</p>
                    <div class="row">
                        <button type="button" class="danger" disabled={*busy} onclick={clear}>{"Index zurücksetzen"}</button>
                        <button type="button" onclick={toggle_reset}>{"Abbrechen"}</button>
                    </div>
                </div>
            }
        </div>
    }
}

// ----------------------------------------------------------------- trash

const TRASH_PAGE: usize = 20;

#[component]
fn Trash() -> Html {
    let page = use_state(|| 0usize);
    let (entries, reload) = use_load(
        format!("/library/trash?offset={}", *page * TRASH_PAGE),
        true,
    );
    let busy = use_state(|| false);
    let result = use_state(|| None::<Notice>);
    let confirm = use_state(|| None::<Value>);
    let run = {
        let (busy, result, confirm, reload) = (
            busy.clone(),
            result.clone(),
            confirm.clone(),
            reload.clone(),
        );
        Callback::from(
            move |(path, body, success): (String, Option<Value>, &'static str)| {
                if *busy {
                    return;
                }
                let (busy, result, confirm, reload) = (
                    busy.clone(),
                    result.clone(),
                    confirm.clone(),
                    reload.clone(),
                );
                busy.set(true);
                result.set(None);
                wasm_bindgen_futures::spawn_local(async move {
                    match call(Method::POST, &path, body).await {
                        Ok(_) => {
                            result.set(Notice::new("good", success));
                            reload.emit(());
                        }
                        Err(failure) => result.set(Notice::new("bad", failure.message)),
                    }
                    confirm.set(None);
                    busy.set(false);
                });
            },
        )
    };
    let count = match &entries {
        Load::Ready(answer) => items(&answer["data"]).len(),
        _ => 0,
    };
    let turn = |next: usize| {
        let page = page.clone();
        move |_: MouseEvent| page.set(next)
    };
    let dismiss = {
        let confirm = confirm.clone();
        Callback::from(move |()| confirm.set(None))
    };
    html! {
        <div class="card">
            <p class="muted">{"Entfernte Duplikate bleiben sieben Tage mit Audio und Songtext auf dem Server erhalten. Danach werden sie automatisch endgültig gelöscht. Wiederherstellen bringt Favoriten und Zuordnungen zu noch vorhandenen Playlists zurück; neu hinzugefügte Titel bleiben erhalten."}</p>
            <p class="muted">{"Bereits vor dieser Version endgültig gelöschte Titel können nicht zurückgeholt werden. Die Wiederherstellung überschreibt keine vorhandenen Dateien."}</p>
            <div class="row">
                <button type="button" disabled={*busy} onclick={click(reload.clone())}>{"Aktualisieren"}</button>
                <button type="button" disabled={*busy} onclick={click(run.reform(|()| ("/library/trash/recover".into(), None, "Unterbrochene Aktionen geprüft.")))}>{"Unterbrochene Aktionen wiederherstellen"}</button>
            </div>
            { notice(&result) }
            { region(&entries, "Papierkorb wird geladen", &reload, |data| html! {
                <>
                    if items(data).is_empty() { <p class="muted">{if *page > 0 { "Keine weiteren Einträge." } else { "Der Papierkorb ist leer." }}</p> }
                    <ul class="st-plain st-list">
                        { for items(data).iter().map(|entry| {
                            let state = text(entry, "state");
                            let path = format!("/library/trash/{}/restore", encode(text(entry, "id")));
                            let ask = { let (confirm, entry) = (confirm.clone(), entry.clone()); move |_: MouseEvent| confirm.set(Some(entry.clone())) };
                            html! {
                                <li class="row" key={text(entry, "id").to_owned()}>
                                    <div class="st-grow">
                                        <strong>{text(entry, "title").to_owned()}</strong>
                                        <p class="muted">{format!("Entfernt am {} · Aufbewahrung bis {}", date_time(text(entry, "created_at")), date_time(text(entry, "expires_at")))}</p>
                                        if state != "ready" {
                                            <p class="st-warning">{if state == "purging" { "Endgültiges Entfernen noch nicht abgeschlossen." } else { "Aktion unterbrochen – bitte oben wiederherstellen." }}</p>
                                        }
                                    </div>
                                    <button type="button" disabled={*busy || state != "ready"}
                                        onclick={click(run.reform(move |()| (path.clone(), None, "Titel, Favoriten und Playlist-Zuordnungen wiederhergestellt.")))}>{"Wiederherstellen"}</button>
                                    <button type="button" class="danger" disabled={*busy || !matches!(state, "ready" | "purging")} onclick={ask}>{"Endgültig löschen"}</button>
                                </li>
                            }
                        }) }
                    </ul>
                </>
            }) }
            <div class="row">
                <button type="button" disabled={*busy || *page == 0} onclick={turn(page.saturating_sub(1))}>{"Zurück"}</button>
                <button type="button" disabled={*busy || count < TRASH_PAGE} onclick={turn(*page + 1)}>{"Weitere Einträge"}</button>
            </div>
            if let Some(entry) = &*confirm {
                <Dialog title="Endgültig löschen?" busy={*busy} onclose={dismiss.clone()}>
                    <p>{format!("„{}“ wird mit allen aufbewahrten Dateien dauerhaft aus dem Papierkorb entfernt. Danach ist keine Wiederherstellung mehr möglich.", text(entry, "title"))}</p>
                    <div class="row st-actions">
                        <button type="button" disabled={*busy} onclick={click(dismiss)}>{"Abbrechen"}</button>
                        <button type="button" class="danger" disabled={*busy} onclick={{
                            let path = format!("/library/trash/{}/purge", encode(text(entry, "id")));
                            click(run.reform(move |()| (path.clone(), Some(json!({ "confirmed": true })), "Papierkorbeintrag endgültig gelöscht.")))
                        }}>{if *busy { "Verarbeite …" } else { "Dateien endgültig löschen" }}</button>
                    </div>
                </Dialog>
            }
        </div>
    }
}
