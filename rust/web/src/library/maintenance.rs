//! Maintenance: naming migration, complete albums, integrity audit, repairs.
use super::{ui::*, util::*};
use crate::api;
use gloo_timers::callback::Interval;
use serde_json::{Value, json};
use std::rc::Rc;
use yew::prelude::*;

/// Asks again every `ms` while `on`.
#[hook]
fn use_poll(on: bool, ms: u32, reload: Callback<()>) {
    use_effect_with(on, move |on| {
        let timer = on.then(|| Interval::new(ms, move || reload.emit(())));
        move || drop(timer)
    });
}
fn progress(label: &str, done: f64, total: f64) -> Html {
    html! {<div class="lib-progress"><div class="lib-between muted"><span>{label.to_owned()}</span><span>{if total > 0.0 {format!("{} / {}", number(done), number(total))} else {"Wird ermittelt".into()}}</span></div>
    if total > 0.0 {<progress aria-label={label.to_owned()} max={total.to_string()} value={done.to_string()}/>} else {<progress aria-label={label.to_owned()}/>}</div>}
}

#[component(NamingCard)]
pub fn naming_card() -> Html {
    let fetched = use_get("/library/naming-migration".into());
    let answer = fetched.answer();
    let x = answer.as_ref().map_or(&Value::Null, |a| &a["data"]);
    let state = s(x, "state");
    use_poll(
        matches!(state, "pending" | "running" | "waiting_for_storage"),
        4000,
        fetched.reload.clone(),
    );
    if answer.is_none() {
        return fetched.status();
    }
    if !x.is_object() {
        return Html::default();
    }
    if state == "completed"
        && ["planned", "moved", "skipped"]
            .iter()
            .all(|k| n(x, k) == 0.0)
    {
        return html! {<p class="muted">{"Dateinamen-Umstellung: Alle Dateien folgen bereits dem aktuellen Schema."}</p>};
    }
    let (tone, label) = match state {
        "disabled" => ("", "Ausgeschaltet"),
        "pending" => ("", "Ausstehend"),
        "running" => ("accent", "Läuft"),
        "waiting_for_storage" => ("warn", "Wartet auf den Speicher"),
        "incomplete" => ("warn", "Unvollständig"),
        "completed" => ("good", "Abgeschlossen"),
        "failed" => ("bad", "Fehlgeschlagen"),
        other => ("", other),
    };
    let reason = |code: &str| match code {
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
    };
    let when = if s(x, "finished_at").is_empty() {
        ("Gestartet", s(x, "started_at"))
    } else {
        ("Beendet", s(x, "finished_at"))
    };
    let skips = arr(x, "skips");
    html! {<section class="card lib-stack"><div class="lib-between"><h3>{"Dateinamen-Umstellung"}{badge(tone, label)}</h3>if !when.1.is_empty() {<span class="muted">{format!("{}: {}", when.0, date_time(when.1))}</span>}</div>
        <p class="muted">{"Bestehende Dateien werden automatisch auf das aktuelle Namensschema umgestellt."}</p>{alert(s(x, "last_error"))}
        {figures(&[("Geplant", number(n(x, "planned"))), ("Verschoben", number(n(x, "moved"))), ("Übersprungen", number(n(x, "skipped"))), ("Zusatzdateien mitgenommen", number(n(x, "extras_carried"))), ("Leere Ordner entfernt", number(n(x, "folders_removed")))])}
        if !skips.is_empty() {<h4>{"Übersprungene Dateien"}</h4><ul class="lib-scroll">{for skips.iter().map(|y| html!{<li><strong>{reason(s(y, "reason"))}</strong><code>{s(y, "path")}</code><small class="muted">{s(y, "detail")}</small></li>})}</ul>
            if n(x, "skipped") > skips.len() as f64 {<p class="muted">{format!("Angezeigt werden {} von {} Dateien.", number(skips.len() as f64), number(n(x, "skipped")))}</p>}}
    </section>}
}

fn problem(code: &str) -> &'static str {
    match code {
        "PROVIDER_NOT_FOUND" => "Provider nicht eingerichtet",
        "RELEASE_NOT_FOUND" => "beim Provider nicht gefunden",
        "PROVIDER_UNAVAILABLE" => "Provider nicht erreichbar",
        "PROVIDER_RATE_LIMITED" => "Provider drosselt Anfragen",
        "STORAGE_UNAVAILABLE" => "Bibliotheksspeicher nicht erreichbar",
        "SHUTTING_DOWN" => "Server wird neu gestartet",
        _ => "Unerwarteter Fehler",
    }
}
/// What the card shows: a scanned result is one to fill, complete, too old or applied.
fn complete_view(x: &Value, now: f64, expires: f64) -> &'static str {
    match s(x, "state") {
        "scanning" => "scanning",
        "failed" => "failed",
        "cancelled" => "cancelled",
        "scanned" => {
            let result = &x["result"];
            if !s(x, "applied_at").is_empty() {
                "applied"
            } else if n(result, "copies") == 0.0 || n(result, "releases_incomplete") == 0.0 {
                "complete"
            } else if expires.is_nan() || expires <= now {
                "expired"
            } else {
                "ready"
            }
        }
        _ => "idle",
    }
}
/// What was left alone and why, so the figures stay explainable.
fn explanations(r: &Value) -> Vec<String> {
    let plural =
        |k: &str, one: &'static str, many: &'static str| if n(r, k) == 1.0 { one } else { many };
    let mut out = vec![format!("{} geprüft.", albums(n(r, "releases_examined")))];
    if n(r, "held_tracks") > 0.0 {
        out.push(format!(
            "{} {} schon im richtigen Album.",
            count(n(r, "held_tracks"), "Song", "Songs"),
            plural("held_tracks", "liegt", "liegen")
        ));
    }
    if n(r, "unknown_tracks") > 0.0 {
        out.push(format!(
            "{} {} der Bibliothek ganz und {} hierbei nicht geladen.",
            count(n(r, "unknown_tracks"), "Song", "Songs"),
            plural("unknown_tracks", "fehlt", "fehlen"),
            plural("unknown_tracks", "wird", "werden")
        ));
    }
    if n(r, "releases_failed") > 0.0 {
        let mut codes: Vec<(f64, &str)> = r["failed_by_code"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(k, v)| (v.as_f64().unwrap_or(0.0), k.as_str()))
            .collect();
        codes.sort_by(|a, b| b.0.total_cmp(&a.0));
        let why = codes
            .iter()
            .map(|(x, code)| format!("{} × {}", number(*x), problem(code)))
            .collect::<Vec<_>>()
            .join(", ");
        out.push(format!(
            "{} {} nicht geprüft werden{}.",
            albums(n(r, "releases_failed")),
            plural("releases_failed", "konnte", "konnten"),
            if why.is_empty() {
                String::new()
            } else {
                format!(": {why}")
            }
        ));
    }
    if n(r, "releases_without_source") > 0.0 {
        out.push(format!(
            "{} ohne Provider-Kennung {} ausgelassen.",
            albums(n(r, "releases_without_source")),
            plural("releases_without_source", "wurde", "wurden")
        ));
    }
    out
}

#[component(CompleteCard)]
pub fn complete_card() -> Html {
    let ctx = use_ctx();
    let fetched = use_get("/library/complete-releases".into());
    let task = use_task();
    let asking = use_state(|| false);
    let applied = use_state(|| None::<Rc<Value>>);
    let answer = fetched.answer();
    let x = answer.as_ref().map_or(&Value::Null, |a| &a["data"]);
    use_poll(s(x, "state") == "scanning", 2000, fetched.reload.clone());
    {
        // A refused action means the status moved on: show the current one.
        let reload = fetched.reload.clone();
        use_effect_with((*task.error).clone(), move |e| {
            if !e.is_empty() {
                reload.emit(())
            }
        });
    }
    if answer.is_none() {
        return fetched.status();
    }
    if !x.is_object() {
        return Html::default();
    }
    let view = complete_view(
        x,
        js_sys::Date::now(),
        js_sys::Date::parse(s(x, "expires_at")),
    );
    let (tone, label) = match view {
        "scanning" => ("accent", "Prüft"),
        "ready" => ("warn", "Lücken gefunden"),
        "complete" => ("good", "Vollständig"),
        "expired" => ("", "Veraltet"),
        "applied" => ("good", "Aufgefüllt"),
        "failed" => ("bad", "Fehlgeschlagen"),
        "cancelled" => ("", "Abgebrochen"),
        _ => ("", "Nicht geprüft"),
    };
    let r = &x["result"];
    let free = r["free_bytes"].as_f64();
    let tight = free.is_some_and(|free| n(r, "bytes") > free);
    let busy = *task.busy;
    let scan = |method: &'static str| {
        let (task, fetched, applied) = (task.clone(), fetched.clone(), applied.clone());
        click(move || {
            let (fetched, applied) = (fetched.clone(), applied.clone());
            task.send(
                method,
                "/library/complete-releases/scan".into(),
                None,
                move |v| {
                    applied.set(None);
                    fetched.set(v);
                },
            );
        })
    };
    let ask = |on: bool| {
        let asking = asking.clone();
        Callback::from(move |()| asking.set(on))
    };
    let apply = {
        let (task, asking, applied, reload) = (
            task.clone(),
            asking.clone(),
            applied.clone(),
            fetched.reload.clone(),
        );
        click(move || {
            let (asking, applied, reload) = (asking.clone(), applied.clone(), reload.clone());
            task.send(
                "POST",
                "/library/complete-releases/apply".into(),
                None,
                move |v| {
                    applied.set(Some(Rc::new(v)));
                    asking.set(false);
                    reload.emit(());
                },
            );
        })
    };
    let when = match view {
        "applied" => ("Aufgefüllt", s(x, "applied_at")),
        _ if !s(x, "finished_at").is_empty() => ("Geprüft", s(x, "finished_at")),
        _ => ("Gestartet", s(x, "started_at")),
    };
    let warning = format!(
        "Der freie Speicher reicht nicht: Die Kopien brauchen {}, frei sind {}. Schaffe vor dem Auffüllen Platz.",
        bytes(n(r, "bytes")),
        bytes(free.unwrap_or(0.0))
    );
    let why = html! {<ul class="muted">{for explanations(r).into_iter().map(|line| html!{<li>{line}</li>})}</ul>};
    let releases = arr(r, "releases");
    html! {<section class="card lib-stack"><div class="lib-between"><h3>{"Alben vervollständigen"}{badge(tone, label)}</h3>if !when.1.is_empty() {<span class="muted">{format!("{}: {}", when.0, date_time(when.1))}</span>}</div>
        <p class="muted">{"Legt Songs, die schon in der Bibliothek liegen, als Kopie auch in die anderen Alben, auf denen sie erscheinen. So zeigen Medienserver vollständige Alben; heruntergeladen wird dabei nichts."}</p>
        if !b(x, "setting_enabled") {<p class="muted">{"„Alben vollständig halten“ ist ausgeschaltet: Auffüllen funktioniert hier trotzdem, neue Aufträge halten Alben aber nicht vollständig."}</p>}
        {match view {
            "scanning" => progress("Prüft Alben …", n(&x["progress"], "done"), n(&x["progress"], "total")),
            "failed" => alert(&format!("Die Prüfung ist fehlgeschlagen: {}.", problem(s(x, "error_code")))),
            "cancelled" => html! {<p>{"Die Prüfung wurde abgebrochen."}</p>},
            "expired" => html! {<p>{"Das Ergebnis ist älter als 24 Stunden oder nicht mehr aktuell. Erneut prüfen, um den aktuellen Stand zu sehen."}</p>},
            "complete" => html! {<><p>{"Keine Kopien nötig: Alle Alben enthalten die Songs, die in der Bibliothek liegen."}</p>if r.is_object() {{why}}</>},
            "applied" => html! {<p>{match &*applied {
                Some(a) => format!("{} eingereiht. {}{}", count(n(a, "queued_jobs"), "Auftrag", "Aufträge"),
                    if n(a, "already_queued") > 0.0 {format!("{} hatten schon einen offenen Auftrag. ", albums(n(a, "already_queued")))} else {String::new()},
                    if n(a, "failed_jobs") > 0.0 {format!("{} fehlen noch. Auffüllen lässt sich erneut starten.", albums(n(a, "failed_jobs")))} else {String::new()}),
                None => "Die Aufträge wurden eingereiht.".into(),
            }}</p>},
            "ready" => html! {<>
                {figures(&[("Unvollständige Alben", number(n(r, "releases_incomplete"))), ("Kopien anzulegen", number(n(r, "copies"))), ("Benötigter Platz", bytes(n(r, "bytes"))), ("Freier Platz", free.map_or("Unbekannt".into(), bytes))])}
                if tight {{alert(&warning)}}{why}
                <details class="lib-box"><summary>{format!("Betroffene Alben ({})", number(n(r, "releases_incomplete")))}</summary>
                    <p class="muted">{"„7 von 12“: so viele Songs liegen schon im Album. „+3“: so viele Kopien kommen dazu."}</p>
                    <ul class="lib-scroll">{for releases.iter().map(|y| html!{<li class="lib-between"><div><strong>{s(y, "title")}</strong><small class="muted">{s(y, "artist")}</small></div><span class="muted">{format!("{} von {} ", number(n(y, "held")), number(n(y, "total")))}{badge("accent", format!("+{}", number(n(y, "copies"))))}</span></li>})}</ul>
                    if b(r, "releases_truncated") {<p class="muted">{format!("Angezeigt werden {} von {} Alben. Auffüllen erfasst alle.", number(releases.len() as f64), number(n(r, "releases_incomplete")))}</p>}</details>
                <p class="muted">{format!("Das Ergebnis lässt sich bis {} anwenden.", date_time(s(x, "expires_at")))}</p></>},
            _ => Html::default(),
        }}
        {task.alert()}
        if !ctx.admin && view != "applied" {<p class="muted">{"Prüfen und Auffüllen können nur Administratoren."}</p>}
        <div class="lib-tools small">
            if ctx.admin && view == "scanning" {<button type="button" class="lib-b" disabled={busy} onclick={scan("DELETE")}>{"Abbrechen"}</button>}
            if ctx.admin && view == "ready" {<button type="button" class="lib-b primary" disabled={busy} onclick={ask(true).reform(|_| ())}>{"Auffüllen"}</button>}
            if view == "applied" {<a class="lib-b" href="/downloads">{"Zu den Downloads"}</a>}
            if ctx.admin && view != "scanning" {<button type="button" class="lib-b" disabled={busy} onclick={scan("POST")}>{if view == "idle" {"Prüfen"} else {"Erneut prüfen"}}</button>}
        </div>
        if *asking && view == "ready" {<Dialog title="Alben auffüllen?" close={ask(false)} {busy}
            text={format!("Für {} werden {} angelegt, zusammen etwa {}. Es sind Kopien von Songs, die schon in der Bibliothek liegen.", albums(n(r, "releases_incomplete")), count(n(r, "copies"), "Datei", "Dateien"), bytes(n(r, "bytes")))}
            actions={html!{<><button type="button" class="lib-b" disabled={busy} onclick={ask(false).reform(|_| ())}>{"Abbrechen"}</button><button type="button" class="lib-b primary" disabled={busy} onclick={apply}>{if busy {"Wird eingereiht …"} else {"Auffüllen"}}</button></>}}>
            <p class="muted">{"Du kannst die Kopien unter „Downloads“ abbrechen."}</p>if tight {{alert(&warning)}}{task.alert()}</Dialog>}
    </section>}
}

const CODES: [&str; 12] = [
    "FILE_MISSING",
    "FILE_UNTRACKED",
    "LEGACY_DUPLICATE",
    "FILE_DUPLICATE",
    "AUDIO_INVALID",
    "TAG_MISMATCH",
    "PATH_MISMATCH",
    "COVER_MISSING",
    "COVER_INVALID",
    "LYRICS_MISSING",
    "LYRICS_ORPHANED",
    "RELEASE_INCOMPLETE",
];
/// The repairs the server offers for a finding: (action, label, destructive).
fn repairs(code: &str, evidence: &str) -> Vec<(&'static str, &'static str, bool)> {
    let mut out = Vec::new();
    match code {
        "PATH_MISMATCH" => out.push(("MOVE_CANONICAL", "Pfad korrigieren", false)),
        "TAG_MISMATCH" => out.push(("RESTORE_TAGS", "Tags reparieren", false)),
        "FILE_UNTRACKED" | "LEGACY_DUPLICATE" | "FILE_DUPLICATE" => {
            if code == "FILE_UNTRACKED" && evidence == "EXACT_CATALOG_ID" {
                out.push(("ADOPT_FILE", "Adoptieren", false));
            }
            out.push(("QUARANTINE_FILE", "In Quarantäne", true));
        }
        _ => {}
    }
    out
}

#[derive(Clone, PartialEq)]
struct Repair {
    finding: Rc<Value>,
    action: &'static str,
    preview: Value,
}

#[component(IntegrityPanel)]
pub fn integrity_panel() -> Html {
    let ctx = use_ctx();
    let current = use_get("/library/audits/current".into());
    let task = use_task();
    let preview = use_task();
    let repair = use_state(|| None::<Repair>);
    let severity = use_state(String::new);
    let code = use_state(String::new);
    let page = use_state(|| 0usize);
    let answer = current.answer();
    let run = answer.as_ref().map_or(&Value::Null, |a| &a["data"]);
    let status = s(run, "status").to_owned();
    use_poll(status == "running", 1500, current.reload.clone());
    let start = |mode: &'static str| {
        let (task, current, page) = (task.clone(), current.clone(), page.clone());
        click(move || {
            let (current, page) = (current.clone(), page.clone());
            task.send(
                "POST",
                "/library/audits".into(),
                Some(json!({"mode": mode})),
                move |v| {
                    page.set(0);
                    current.set(v);
                },
            );
        })
    };
    let cancel = {
        let (task, reload, id) = (
            task.clone(),
            current.reload.clone(),
            api::encode(s(run, "id")),
        );
        click(move || {
            let reload = reload.clone();
            task.send(
                "POST",
                format!("/library/audits/{id}/cancel"),
                None,
                move |_| reload.emit(()),
            );
        })
    };
    let (tone, label) = match status.as_str() {
        "completed" => ("good", "Abgeschlossen"),
        "running" => ("accent", "Läuft"),
        "cancelled" => ("", "Abgebrochen"),
        _ => ("bad", "Fehlgeschlagen"),
    };
    let mode = if s(run, "mode") == "deep" {
        "Deep Audit"
    } else {
        "Quick Audit"
    };
    let open = {
        let (preview, repair) = (preview.clone(), repair.clone());
        Callback::from(move |(finding, action): (Rc<Value>, &'static str)| {
            let repair = repair.clone();
            let body = json!({"finding_ids": [finding["id"]]});
            preview.send(
                "POST",
                "/library/repairs/preview".into(),
                Some(body),
                move |mut v| {
                    if v[0].is_object() {
                        repair.set(Some(Repair {
                            finding,
                            action,
                            preview: v[0].take(),
                        }));
                    }
                },
            );
        })
    };
    let pick = |value: &'static str| {
        let (severity, page) = (severity.clone(), page.clone());
        click(move || {
            page.set(0);
            severity.set(value.into());
        })
    };
    let close = {
        let repair = repair.clone();
        Callback::from(move |()| repair.set(None))
    };
    html! {<><section class="card lib-stack"><div class="lib-between"><div><h3>{"Bibliotheks-Integritätsprüfung"}</h3><p class="muted">{"Prüft nur lesend auf fehlende, unregistrierte oder veraltete Dateien."}</p></div>
            if ctx.admin {<div class="lib-tools small">if status == "running" {<button type="button" class="lib-b danger" disabled={*task.busy} onclick={cancel}>{if *task.busy {"Bricht ab …"} else {"Audit abbrechen"}}</button>}
                else {<button type="button" class="lib-b" disabled={*task.busy} onclick={start("quick")}>{"Quick Audit"}</button><button type="button" class="lib-b primary" disabled={*task.busy} onclick={start("deep")}>{"Deep Audit"}</button>}</div>}</div>
            {task.alert()}{preview.alert()}{current.status()}
            if run.is_object() {<p>{"Letzter Lauf: "}<strong>{mode}</strong>{" "}{badge(tone, label)}<span class="muted">{format!(" Gestartet: {}", relative(s(run, "started_at")))}</span></p>
                if status == "running" {{progress("Prüfe Dateien …", n(run, "scanned"), n(run, "total"))}}{alert(s(run, "error_summary"))}
                {figures(&[("Geprüfte Einträge", number(n(run, "scanned"))), ("Gefundene Probleme", number(n(run, "findings_count"))), ("Status", label.into()), ("Modus", mode.into())])}}
        </section>
        if status == "completed" {
            <div class="lib-tools small lib-between"><div class="lib-tools small"><span class="muted">{"Schweregrad:"}</span>
                {for [("", "Alle"), ("error", "Fehler"), ("warning", "Warnung"), ("info", "Hinweis")].into_iter().map(|(v, l)| choice(l, *severity == v, pick(v)))}</div>
                <label>{"Problemtyp"}<select aria-label="Problemtyp" onchange={let (c, p) = (code.clone(), page.clone()); move |e: Event| {p.set(0); c.set(input_value(&e))}}><option value="" selected={code.is_empty()}>{"Alle Typen"}</option>{for CODES.iter().map(|c| html!{<option value={*c} selected={*code == *c}>{*c}</option>})}</select></label></div>
            <Findings run={s(run, "id").to_owned()} severity={(*severity).clone()} code={(*code).clone()} page={*page} busy={*preview.busy} {open} go={let p = page.clone(); Callback::from(move |x| p.set(x))} stamp={repair.is_none()}/>
        }
        if let Some(x) = &*repair {<RepairDialog repair={x.clone()} {close} done={current.reload.clone()}/>}
    </>}
}

#[derive(Properties, PartialEq)]
struct FindingsProps {
    run: String,
    severity: String,
    code: String,
    page: usize,
    busy: bool,
    open: Callback<(Rc<Value>, &'static str)>,
    go: Callback<usize>,
    /// Turns true when a repair dialog closed; the list loads again.
    stamp: bool,
}

#[component(Findings)]
fn findings(p: &FindingsProps) -> Html {
    let ctx = use_ctx();
    let query = Params::default()
        .with("severity", &p.severity)
        .with("finding_code", &p.code)
        .with("limit", "25")
        .with("offset", &(p.page * 25).to_string());
    let fetched = use_get(query.to(&format!("/library/audits/{}/findings", api::encode(&p.run))));
    {
        let reload = fetched.reload.clone();
        let first = use_mut_ref(|| true);
        use_effect_with(p.stamp, move |closed| {
            if !first.replace(false) && *closed {
                reload.emit(());
            }
        });
    }
    let Some(answer) = fetched.answer() else {
        return fetched.status();
    };
    let rows = arr(&answer, "data");
    let total = n(&answer["meta"], "total") as usize;
    if rows.is_empty() {
        return empty(
            "check",
            "Keine Befunde für die aktuellen Filter",
            "Alle geprüften Dateien entsprechen den Richtlinien.",
            Html::default(),
        );
    }
    let go = |to: usize| {
        let go = p.go.clone();
        click(move || go.emit(to))
    };
    html! {<><ul class="lib-findings">{for rows.iter().map(|x| {
        let e = &x["evidence"];
        let (tone, label) = match s(x, "severity") {"error" => ("bad", "Fehler"), "warning" => ("warn", "Warnung"), _ => ("", "Hinweis")};
        let (proof, known) = match s(e, "level") {
            "EXACT_CONTENT" => ("good", "Gleicher Inhalt (SHA256)"), "EXACT_CATALOG_ID" => ("accent", "Katalog-ID stimmt"), "STRONG_METADATA" => ("warn", "Metadaten stimmen"),
            "WEAK_METADATA" => ("", "Schwacher Treffer"), "UNKNOWN" => ("", "Unbekannt"), _ => ("", "")};
        let finding = Rc::new(x.clone());
        html! {<li class="lib-box" key={s(x, "id").to_owned()}><div class="lib-between"><div class="lib-tools small">{badge(tone, label)}{badge("", s(x, "finding_code"))}if !known.is_empty() {{badge(proof, known)}}</div>
            if ctx.admin {<div class="lib-tools small">{for repairs(s(x, "finding_code"), s(e, "level")).into_iter().map(|(action, label, bad)| {
                let (open, finding) = (p.open.clone(), finding.clone());
                html! {<button type="button" class={classes!("lib-b", "small", bad.then_some("danger"))} disabled={p.busy} onclick={click(move || open.emit((finding.clone(), action)))}>{label}</button>}
            })}</div>}</div><code>{s(x, "relative_path")}</code>
            if !s(e, "details").is_empty() {<p class="muted">{s(e, "details")}</p>}
            if !s(e, "expected_path").is_empty() {<p class="muted">{"Erwarteter Pfad: "}<code>{s(e, "expected_path")}</code></p>}</li>}
    })}</ul>
    if total > 25 {<nav class="lib-tools small" aria-label="Seiten der Befunde"><button type="button" class="lib-b small" disabled={p.page == 0} onclick={go(p.page.saturating_sub(1))}>{"Zurück"}</button>
        <span class="muted">{format!("Seite {} von {} · {} Befunde", p.page + 1, total.div_ceil(25), number(total as f64))}</span>
        <button type="button" class="lib-b small" disabled={(p.page + 1) * 25 >= total} onclick={go(p.page + 1)}>{"Weiter"}</button></nav>}</>}
}

#[derive(Properties, PartialEq)]
struct RepairProps {
    repair: Repair,
    close: Callback<()>,
    done: Callback<()>,
}

#[component(RepairDialog)]
fn repair_dialog(p: &RepairProps) -> Html {
    let task = use_task();
    let Repair {
        finding,
        action,
        preview: x,
    } = &p.repair;
    let (title, risky) = match *action {
        "MOVE_CANONICAL" => ("Pfad-Korrektur (Verschieben)", false),
        "RESTORE_TAGS" => ("Metadaten und Tags wiederherstellen", false),
        "ADOPT_FILE" => ("Datei in Katalog adoptieren", false),
        _ => ("In Quarantäne verschieben (.ytmdl-trash)", true),
    };
    let allowed = b(x, "allowed");
    let apply = {
        let (task, close, done) = (task.clone(), p.close.clone(), p.done.clone());
        let body =
            json!({"confirm": true, "actions": [{"finding_id": finding["id"], "action": action}]});
        click(move || {
            let (close, done, body) = (close.clone(), done.clone(), body.clone());
            task.run(
                async move {
                    let v = api::request("POST", "/library/repairs/apply", Some(body)).await?;
                    if n(&v, "failed") > 0.0 {
                        let why = strings(&v, "warnings").join("\n");
                        return Err(or(&why, "Reparatur fehlgeschlagen.").to_owned());
                    }
                    Ok(v)
                },
                move |_| {
                    done.emit(());
                    close.emit(());
                },
            );
        })
    };
    let changes = |label: &str, key: &str| {
        let rows = strings(x, key);
        html! {if !rows.is_empty() {<h3>{label.to_owned()}</h3><ul>{for rows.iter().map(|y| html!{<li><code>{y}</code></li>})}</ul>}}
    };
    html! {<Dialog {title} text={format!("Vorschau der Änderungen für {}", s(finding, "relative_path"))} close={p.close.clone()} busy={*task.busy} wide={true}
        actions={html!{<><button type="button" class="lib-b quiet" disabled={*task.busy} onclick={p.close.reform(|_| ())}>{"Abbrechen"}</button>
            <button type="button" class={classes!("lib-b", if risky {"danger"} else {"primary"})} disabled={!allowed || *task.busy} onclick={apply}>{if *task.busy {"Wird ausgeführt …"} else {"Bestätigen und ausführen"}}</button></>}}>
        if allowed {{note("Sicherheitsprüfung bestanden: Pfade, Datei-Integrität und Identität sind erfüllt.")}} else {{alert(&format!("Aktion kann nicht ausgeführt werden. {}", s(x, "message")))}}
        <section class="lib-box"><h3>{"Quelldatei"}</h3><code>{s(x, "source_path")}</code>if !s(x, "destination_path").is_empty() {<h3>{"Zielpfad"}</h3><code>{s(x, "destination_path")}</code>}</section>
        {changes("Dateisystem-Änderungen", "file_changes")}{changes("Datenbank-Änderungen", "db_changes")}{changes("Hinweis", "warnings")}{task.alert()}
    </Dialog>}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decides_what_the_album_card_shows() {
        let scanned = |extra: Value| {
            let mut x =
                json!({"state": "scanned", "result": {"copies": 3, "releases_incomplete": 2}});
            for (k, v) in extra.as_object().into_iter().flatten() {
                x[k.as_str()] = v.clone();
            }
            x
        };
        assert_eq!(
            complete_view(&json!({"state": "idle"}), 1.0, f64::NAN),
            "idle"
        );
        assert_eq!(complete_view(&scanned(json!({})), 1.0, 2.0), "ready");
        assert_eq!(complete_view(&scanned(json!({})), 2.0, 2.0), "expired");
        assert_eq!(complete_view(&scanned(json!({})), 2.0, f64::NAN), "expired");
        assert_eq!(
            complete_view(&scanned(json!({"applied_at": "x"})), 1.0, 2.0),
            "applied"
        );
        assert_eq!(
            complete_view(
                &scanned(json!({"result": {"copies": 0, "releases_incomplete": 2}})),
                1.0,
                2.0
            ),
            "complete"
        );
    }

    #[test]
    fn offers_only_fitting_repairs() {
        let actions = |code, level| {
            repairs(code, level)
                .into_iter()
                .map(|x| x.0)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            actions("FILE_UNTRACKED", "EXACT_CATALOG_ID"),
            ["ADOPT_FILE", "QUARANTINE_FILE"]
        );
        assert_eq!(
            actions("FILE_UNTRACKED", "WEAK_METADATA"),
            ["QUARANTINE_FILE"]
        );
        assert!(actions("FILE_MISSING", "").is_empty());
    }

    #[test]
    fn explains_failures_by_number() {
        let lines = explanations(
            &json!({"releases_examined": 1200, "held_tracks": 1, "releases_failed": 3, "failed_by_code": {"RELEASE_NOT_FOUND": 1, "PROVIDER_UNAVAILABLE": 2}}),
        );
        assert_eq!(
            lines,
            [
                "1.200 Alben geprüft.",
                "1 Song liegt schon im richtigen Album.",
                "3 Alben konnten nicht geprüft werden: 2 × Provider nicht erreichbar, 1 × beim Provider nicht gefunden."
            ]
        );
    }
}
