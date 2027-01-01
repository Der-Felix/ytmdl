//! Read-only library audit, its findings, and single confirmed repairs.
use super::http::call;
use super::ui::{
    Dialog, Load, Notice, Select, badge, click, figure, flag, items, notice, num, number, problem,
    progress, region, relative, skeleton, text, use_load, use_poll,
};
use crate::api::encode;
use gloo_net::http::Method;
use serde_json::{Value, json};
use yew::prelude::*;

const PAGE: usize = 25;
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

/// The repairs offered for a finding: action, button label.
fn repairs(finding: &Value) -> Vec<(&'static str, &'static str)> {
    const QUARANTINE: (&str, &str) = ("QUARANTINE_FILE", "In Quarantäne");
    match text(finding, "finding_code") {
        "PATH_MISMATCH" => vec![("MOVE_CANONICAL", "Pfad korrigieren")],
        "TAG_MISMATCH" => vec![("RESTORE_TAGS", "Tags reparieren")],
        "FILE_UNTRACKED" if text(&finding["evidence"], "level") == "EXACT_CATALOG_ID" => {
            vec![("ADOPT_FILE", "Adoptieren"), QUARANTINE]
        }
        "FILE_UNTRACKED" | "LEGACY_DUPLICATE" | "FILE_DUPLICATE" => vec![QUARANTINE],
        _ => vec![],
    }
}

fn action_title(action: &str) -> &'static str {
    match action {
        "MOVE_CANONICAL" => "Pfad-Korrektur (Verschieben)",
        "RESTORE_TAGS" => "Metadaten & Tags wiederherstellen",
        "ADOPT_FILE" => "Datei in Katalog adoptieren",
        _ => "In Quarantäne verschieben (.ytmdl-trash)",
    }
}

/// The page numbers to show; 0 stands for a gap.
fn pages(page: usize, total: usize) -> Vec<usize> {
    if total <= 7 {
        return (1..=total).collect();
    }
    let mut shown = vec![1];
    if page > 3 {
        shown.push(0);
    }
    shown.extend(page.saturating_sub(1).max(2)..=(page + 1).min(total - 1));
    if page + 2 < total {
        shown.push(0);
    }
    shown.push(total);
    shown
}

#[component]
pub fn Integrity() -> Html {
    let (current, reload) = use_load("/library/audits/current".into(), true);
    let busy = use_state(|| false);
    let error = use_state(|| None::<Notice>);
    use_poll(
        matches!(&current, Load::Ready(answer) if text(&answer["data"], "status") == "running"),
        1500,
        reload.clone(),
    );
    let run = {
        let (busy, error, reload) = (busy.clone(), error.clone(), reload.clone());
        move |path: String, body: Option<Value>| {
            let (busy, error, reload) = (busy.clone(), error.clone(), reload.clone());
            Callback::from(move |_: MouseEvent| {
                let (busy, error, reload, path, body) = (
                    busy.clone(),
                    error.clone(),
                    reload.clone(),
                    path.clone(),
                    body.clone(),
                );
                busy.set(true);
                error.set(None);
                wasm_bindgen_futures::spawn_local(async move {
                    if let Err(failure) = call(Method::POST, &path, body).await {
                        error.set(Notice::new("bad", failure.message));
                    }
                    busy.set(false);
                    reload.emit(());
                });
            })
        }
    };
    html! {
        <>
            <div class="card">
                { region(&current, "Audit-Status wird geladen", &reload, |audit| {
                    let status = text(audit, "status");
                    let (scanned, total) = (num(audit, "scanned"), num(audit, "total"));
                    let mode = if text(audit, "mode") == "deep" { "Deep" } else { "Quick" };
                    let (tone, label) = match status {
                        "completed" => ("good", "Abgeschlossen"),
                        "running" => ("accent", "Läuft"),
                        "cancelled" => ("", "Abgebrochen"),
                        _ => ("bad", "Fehlgeschlagen"),
                    };
                    html! {
                        <>
                            <div class="row">
                                if audit.is_null() {
                                    <span class="muted">{"Noch kein Audit ausgeführt."}</span>
                                } else {
                                    <strong>{format!("Letzter Lauf: {mode} Audit")}</strong>{ badge(tone, label) }
                                    <span class="muted">{format!("Gestartet: {}", relative(text(audit, "started_at")))}</span>
                                }
                                if status == "running" {
                                    <button type="button" class="danger st-end" disabled={*busy}
                                        onclick={run(format!("/library/audits/{}/cancel", encode(text(audit, "id"))), None)}>{if *busy { "Bricht ab..." } else { "Audit abbrechen" }}</button>
                                } else {
                                    <button type="button" class="st-end" disabled={*busy} onclick={run("/library/audits".into(), Some(json!({ "mode": "quick" })))}>{"Quick Audit"}</button>
                                    <button type="button" class="primary" disabled={*busy} onclick={run("/library/audits".into(), Some(json!({ "mode": "deep" })))}>{"Deep Audit"}</button>
                                }
                            </div>
                            if status == "running" {
                                <p class="muted">{format!("Prüfe Dateien... {} / {}", number(scanned), if total > 0.0 { number(total) } else { "?".into() })}</p>
                                { progress("Fortschritt des Audits", if total > 0.0 { Some(scanned / total * 100.0) } else { None }) }
                            }
                            if !audit.is_null() {
                                <dl class="st-figures">
                                    { figure("Geprüfte Einträge", number(scanned), "") }
                                    { figure("Gefundene Probleme", number(num(audit, "findings_count")), "warning") }
                                </dl>
                            }
                        </>
                    }
                }) }
                { notice(&error) }
            </div>
            if let Load::Ready(answer) = &current && text(&answer["data"], "status") == "completed" {
                <Findings key={text(&answer["data"], "id").to_owned()} run={text(&answer["data"], "id").to_owned()} changed={reload.clone()} />
            }
        </>
    }
}

#[derive(Properties, PartialEq)]
struct FindingsProps {
    run: String,
    changed: Callback<()>,
}

/// The finding, the chosen action and the server's preview of it.
#[derive(Clone, PartialEq)]
struct Repair {
    finding: Value,
    action: &'static str,
    preview: Value,
}

#[component]
fn Findings(props: &FindingsProps) -> Html {
    // Severity, finding code, page.
    let query = use_state(|| (String::new(), String::new(), 1usize));
    let (severity, code, page) = (*query).clone();
    let mut path = format!(
        "/library/audits/{}/findings?limit={PAGE}&offset={}",
        encode(&props.run),
        (page - 1) * PAGE
    );
    for (key, value) in [("severity", &severity), ("finding_code", &code)] {
        if !value.is_empty() {
            path.push_str(&format!("&{key}={value}"));
        }
    }
    let (found, reload) = use_load(path, true);
    let previewing = use_state(|| false);
    let error = use_state(|| None::<Notice>);
    let repair = use_state(|| None::<Repair>);
    let preview = {
        let (previewing, error, repair) = (previewing.clone(), error.clone(), repair.clone());
        move |finding: &Value, action: &'static str| {
            let (previewing, error, repair, finding) = (
                previewing.clone(),
                error.clone(),
                repair.clone(),
                finding.clone(),
            );
            move |_: MouseEvent| {
                let (previewing, error, repair, finding) = (
                    previewing.clone(),
                    error.clone(),
                    repair.clone(),
                    finding.clone(),
                );
                previewing.set(true);
                error.set(None);
                wasm_bindgen_futures::spawn_local(async move {
                    let body = json!({ "finding_ids": [finding["id"]] });
                    match call(Method::POST, "/library/repairs/preview", Some(body)).await {
                        Ok(previews) => match items(&previews).first() {
                            Some(preview) => repair.set(Some(Repair {
                                finding,
                                action,
                                preview: preview.clone(),
                            })),
                            None => error.set(Notice::new(
                                "bad",
                                "Der Server hat keine Vorschau geliefert.",
                            )),
                        },
                        Err(failure) => error.set(Notice::new(
                            "bad",
                            format!("Vorschau fehlgeschlagen: {}", failure.message),
                        )),
                    }
                    previewing.set(false);
                });
            }
        }
    };
    let go = |severity: &str, code: &str, page: usize| {
        let (query, next) = (query.clone(), (severity.to_owned(), code.to_owned(), page));
        move |_: MouseEvent| query.set(next.clone())
    };
    let choose_code = {
        let (query, severity) = (query.clone(), severity.clone());
        move |code: String| query.set((severity.clone(), code, 1))
    };
    let code_options: Vec<(AttrValue, AttrValue)> =
        std::iter::once(("".into(), "Alle Typen".into()))
            .chain(CODES.map(|code| (code.into(), code.into())))
            .collect();
    let close = {
        let repair = repair.clone();
        Callback::from(move |()| repair.set(None))
    };
    let done = {
        let (close, reload, changed) = (close.clone(), reload.clone(), props.changed.clone());
        Callback::from(move |()| {
            close.emit(());
            reload.emit(());
            changed.emit(());
        })
    };
    let list = match &found {
        Load::Loading => skeleton("Befunde werden geladen"),
        Load::Failed(error) => problem(error, Some(reload.clone())),
        Load::Ready(answer) => {
            let findings = items(&answer["data"]);
            let total = answer["meta"]["total"]
                .as_u64()
                .map_or(findings.len(), |total| total as usize);
            let last = total.div_ceil(PAGE).max(1);
            html! {
                <>
                    if findings.is_empty() {
                        <div class="st-empty"><strong>{"Keine Befunde für die aktuellen Filter"}</strong><p class="muted">{"Alle geprüften Dateien entsprechen den Richtlinien."}</p></div>
                    }
                    <ul class="st-plain st-list">
                        { for findings.iter().map(|finding| html! {
                            <li key={text(finding, "id").to_owned()}>
                                <div class="row">
                                    { match text(finding, "severity") { "error" => badge("bad", "Fehler"), "warning" => badge("warning", "Warnung"), _ => badge("", "Info") } }
                                    <code>{text(finding, "finding_code").to_owned()}</code>
                                    { match text(&finding["evidence"], "level") {
                                        "EXACT_CONTENT" => badge("good", "Exact Content (SHA256)"),
                                        "EXACT_CATALOG_ID" => badge("accent", "Katalog-ID Match"),
                                        "STRONG_METADATA" => badge("warning", "Metadaten Match"),
                                        "WEAK_METADATA" => badge("", "Schwacher Match"),
                                        "UNKNOWN" => badge("", "Unbekannt"),
                                        _ => Html::default(),
                                    } }
                                    <span class="row st-end">
                                        { for repairs(finding).into_iter().map(|(action, label)| html! {
                                            <button type="button" class={(action == "QUARANTINE_FILE").then_some("danger")} disabled={*previewing} onclick={preview(finding, action)}>{label}</button>
                                        }) }
                                    </span>
                                </div>
                                <p class="st-mono">{text(finding, "relative_path").to_owned()}</p>
                                <small class="muted">{text(&finding["evidence"], "details").to_owned()}</small>
                                if !text(&finding["evidence"], "expected_path").is_empty() {
                                    <p class="st-mono muted">{format!("Erwarteter Pfad: {}", text(&finding["evidence"], "expected_path"))}</p>
                                }
                            </li>
                        }) }
                    </ul>
                    if last > 1 {
                        <nav class="row" aria-label="Seiten der Befunde">
                            <span class="muted">{format!("Zeige {}–{} von {}", (page - 1) * PAGE + 1, (page * PAGE).min(total), number(total as f64))}</span>
                            <button type="button" class="st-end" disabled={page <= 1} aria-label="Vorherige Seite" onclick={go(&severity, &code, page.saturating_sub(1).max(1))}>{"Zurück"}</button>
                            { for pages(page, last).into_iter().map(|number| if number == 0 { html! { <span class="muted">{"…"}</span> } } else { html! {
                                <button type="button" class={(number == page).then_some("primary")} aria-current={(number == page).then_some("page")} onclick={go(&severity, &code, number)}>{number}</button>
                            } }) }
                            <button type="button" disabled={page >= last} aria-label="Nächste Seite" onclick={go(&severity, &code, page + 1)}>{"Weiter"}</button>
                        </nav>
                    }
                </>
            }
        }
    };
    html! {
        <div class="card">
            <div class="row">
                <span class="muted">{"Schweregrad:"}</span>
                { for [("", "Alle"), ("error", "Fehler"), ("warning", "Warnung"), ("info", "Info")].map(|(value, label)| html! {
                    <button type="button" aria-pressed={(severity == value).to_string()} class={(severity == value).then_some("primary")} onclick={go(value, &code, 1)}>{label}</button>
                }) }
                <label class="row st-end">{"Problemtyp:"}
                    <Select value={code.clone()} options={code_options} onchange={choose_code} />
                </label>
            </div>
            { notice(&error) }
            { list }
            if let Some(repair) = &*repair { <RepairDialog repair={repair.clone()} {close} {done} /> }
        </div>
    }
}

#[derive(Properties, PartialEq)]
struct RepairProps {
    repair: Repair,
    close: Callback<()>,
    done: Callback<()>,
}

#[component]
fn RepairDialog(props: &RepairProps) -> Html {
    let Repair {
        finding,
        action,
        preview,
    } = &props.repair;
    let busy = use_state(|| false);
    let error = use_state(|| None::<Notice>);
    // The preview follows the finding, not the button: never confirm one action and run another.
    let other_action = flag(preview, "allowed") && text(preview, "action") != *action;
    let allowed = flag(preview, "allowed") && !other_action;
    let apply = {
        let (busy, error, done) = (busy.clone(), error.clone(), props.done.clone());
        let body = json!({ "confirm": true, "actions": [{ "finding_id": finding["id"], "action": action }] });
        move |_: MouseEvent| {
            let (busy, error, done, body) =
                (busy.clone(), error.clone(), done.clone(), body.clone());
            busy.set(true);
            error.set(None);
            wasm_bindgen_futures::spawn_local(async move {
                match call(Method::POST, "/library/repairs/apply", Some(body)).await {
                    Ok(result) if num(&result, "failed") == 0.0 => return done.emit(()),
                    Ok(result) => {
                        let warnings: Vec<&str> = items(&result["warnings"])
                            .iter()
                            .filter_map(Value::as_str)
                            .collect();
                        let reason = if warnings.is_empty() {
                            "Reparatur fehlgeschlagen.".into()
                        } else {
                            warnings.join("\n")
                        };
                        error.set(Notice::new("bad", reason));
                    }
                    Err(failure) => error.set(Notice::new("bad", failure.message)),
                }
                busy.set(false);
            });
        }
    };
    let changes = |title: &str, key: &str| {
        let lines = items(&preview[key]);
        html! {
            if !lines.is_empty() {
                <h4>{title.to_owned()}</h4>
                <ul>{ for lines.iter().filter_map(Value::as_str).map(|line| html! { <li class="st-mono">{line.to_owned()}</li> }) }</ul>
            }
        }
    };
    html! {
        <Dialog title={action_title(action)} busy={*busy} onclose={props.close.clone()}>
            <p class="muted">{"Vorschau der Änderungen für Datei "}<span class="st-mono">{text(finding, "relative_path").to_owned()}</span></p>
            if allowed {
                <div class="st-note good"><strong>{"Sicherheitsprüfung bestanden"}</strong><p>{"Alle Vorbedingungen (Pfade, Datei-Integrität, Identität) sind erfüllt."}</p></div>
            } else {
                <div class="st-note bad"><strong>{"Aktion kann nicht ausgeführt werden"}</strong><p>{
                    if other_action { format!("Der Server sieht für diesen Befund eine andere Aktion vor: {}.", action_title(text(preview, "action"))) } else { text(preview, "message").to_owned() }
                }</p></div>
            }
            <h4>{"Quelldatei:"}</h4>
            <p class="st-mono">{text(preview, "source_path").to_owned()}</p>
            if !text(preview, "destination_path").is_empty() {
                <h4>{"Zielpfad:"}</h4>
                <p class="st-mono">{text(preview, "destination_path").to_owned()}</p>
            }
            { changes("Dateisystem-Änderungen:", "file_changes") }
            { changes("Datenbank-Änderungen:", "db_changes") }
            { changes("Hinweis:", "warnings") }
            { notice(&error) }
            <div class="row st-actions">
                <button type="button" disabled={*busy} onclick={click(props.close.clone())}>{"Abbrechen"}</button>
                <button type="button" class={if *action == "QUARANTINE_FILE" { "danger" } else { "primary" }} disabled={!allowed || *busy} onclick={apply}>
                    {if *busy { "Wird ausgeführt..." } else { "Bestätigen & Ausführen" }}
                </button>
            </div>
        </Dialog>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_numbers_keep_the_ends() {
        assert_eq!(pages(1, 3), [1, 2, 3]);
        assert_eq!(pages(1, 9), [1, 2, 0, 9]);
        assert_eq!(pages(5, 9), [1, 0, 4, 5, 6, 0, 9]);
        assert_eq!(pages(9, 9), [1, 0, 8, 9]);
    }

    #[test]
    fn adopting_needs_an_exact_catalog_match() {
        let actions = |finding: Value| {
            repairs(&finding)
                .into_iter()
                .map(|(action, _)| action)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            actions(json!({ "finding_code": "FILE_UNTRACKED" })),
            ["QUARANTINE_FILE"]
        );
        assert_eq!(
            actions(
                json!({ "finding_code": "FILE_UNTRACKED", "evidence": { "level": "EXACT_CATALOG_ID" } })
            ),
            ["ADOPT_FILE", "QUARANTINE_FILE"]
        );
        assert!(actions(json!({ "finding_code": "FILE_MISSING" })).is_empty());
    }
}
