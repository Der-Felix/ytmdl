//! Import of an exported file: choose, preview, apply.
use super::ui::*;
use crate::api;
use serde_json::Value;
use std::rc::Rc;
use wasm_bindgen_futures::{JsFuture, spawn_local};
use yew::prelude::*;

#[derive(Properties, PartialEq)]
pub struct ImportProps {
    pub on_close: Callback<()>,
    pub on_success: Callback<()>,
}

#[derive(Clone, PartialEq)]
enum Stage {
    Pick,
    Preview(Rc<Value>, Rc<Value>),
    Done(Rc<Value>),
}

async fn preview(file: web_sys::File) -> Result<Stage, String> {
    if !file.name().ends_with(".json") && file.type_() != "application/json" {
        return Err("Bitte wähle eine gültige .json Datei aus.".into());
    }
    let text = JsFuture::from(file.text())
        .await
        .ok()
        .and_then(|t| t.as_string())
        .ok_or("Die Datei konnte nicht gelesen werden.")?;
    let payload: Value =
        serde_json::from_str(&text).map_err(|_| "Die Datei enthält kein gültiges JSON.")?;
    if !payload["subscriptions"].is_array() {
        return Err(
            "Ungültiges Dateiformat: Das Feld \"subscriptions\" fehlt oder ist ungültig.".into(),
        );
    }
    let result = api::request(
        "POST",
        "/subscriptions/import/preview",
        Some(payload.clone()),
    )
    .await?;
    Ok(Stage::Preview(payload.into(), result.into()))
}

fn stats(data: &Value, list: [(&'static str, &'static str, &str); 4]) -> Html {
    html! {
        <dl class="sub-stats">
            { for list.into_iter().map(|(label, tone, key)| html! {
                <div class={tone}><dt>{label}</dt><dd>{data[key].as_u64().unwrap_or(0)}</dd></div>
            }) }
        </dl>
    }
}

fn entry(item: &Value) -> Html {
    let (tone, label) = match item["status"].as_str().unwrap_or_default() {
        "new" => ("ok", "Neu"),
        "would_update" => ("warn", "Änderung"),
        "unchanged" => ("", "Unverändert"),
        "duplicate" => ("bad", "Duplikat"),
        "invalid" => ("bad", "Ungültig"),
        _ => ("", "?"),
    };
    let text = |key: &str| item[key].as_str().unwrap_or_default().to_owned();
    let changes: Vec<_> = item["changes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    html! {
        <li>
            <div>
                <strong>{text("artist_name")}</strong>{" "}{badge("code", text("provider"))}
                if !changes.is_empty() { <p class="sub-warn">{changes.join(", ")}</p> }
                { for item["error"].as_str().map(|e| html! { <p class="sub-error">{e}</p> }) }
            </div>
            {badge(tone, label)}
        </li>
    }
}

#[component]
pub fn ImportDialog(p: &ImportProps) -> Html {
    let stage = use_state(|| Stage::Pick);
    let loading = use_state_eq(|| false);
    let error = use_state_eq(|| None::<String>);
    let dragging = use_state_eq(|| false);

    let run = {
        let (stage, loading, error) = (stage.setter(), loading.setter(), error.setter());
        move |work: std::pin::Pin<Box<dyn Future<Output = Result<Stage, String>>>>| {
            let (stage, loading, error) = (stage.clone(), loading.clone(), error.clone());
            loading.set(true);
            error.set(None);
            spawn_local(async move {
                match work.await {
                    Ok(next) => stage.set(next),
                    Err(message) => error.set(Some(message)),
                }
                loading.set(false);
            });
        }
    };
    let pick = {
        let run = run.clone();
        let busy = *loading;
        move |files: Option<web_sys::FileList>| {
            if let Some(file) = files.and_then(|f| f.get(0)).filter(|_| !busy) {
                run(Box::pin(preview(file)));
            }
        }
    };
    let onchange = {
        let pick = pick.clone();
        move |e: Event| {
            let input: web_sys::HtmlInputElement = e.target_unchecked_into();
            pick(input.files());
            input.set_value(""); // the corrected file may have the same name
        }
    };
    let drag = |on: bool| {
        let dragging = dragging.setter();
        move |e: DragEvent| {
            e.prevent_default();
            dragging.set(on);
        }
    };
    let ondrop = {
        let leave = drag(false);
        move |e: DragEvent| {
            let files = e.data_transfer().and_then(|d| d.files());
            leave(e);
            pick(files);
        }
    };
    let close = p.on_close.reform(|_: MouseEvent| ());
    let text = match *stage {
        Stage::Pick => {
            "Wähle eine zuvor exportierte JSON-Abonnementdatei aus, um eine Vorschau anzuzeigen."
        }
        Stage::Preview(..) => {
            "Vorschau der Änderungen prüfen. Es wurden noch keine Datenbank-Änderungen vorgenommen."
        }
        Stage::Done(_) => "Zusammenfassung des abgeschlossenen Imports.",
    };
    let (body, footer) = match &*stage {
        Stage::Pick => (
            html! { <>
                <label class={classes!("sub-drop", dragging.then_some("over"), loading.then_some("busy"))}
                    ondragover={drag(true)} ondragleave={drag(false)} {ondrop}>
                    <input type="file" class="sub-sr" accept=".json,application/json" disabled={*loading} {onchange} />
                    {icon(UPLOAD)}
                    <strong>{if *loading { "Datei wird analysiert..." } else { "Klicke zum Auswählen oder ziehe die JSON-Datei hierher" }}</strong>
                    <span class="sub-muted">{"Unterstützt: Versionierte YTMDL-Abonnement-Exporte (.json)"}</span>
                </label>
                <p class="sub-note"><strong>{"Sicherer zweistufiger Import:"}</strong>{" Beim Auswählen der Datei wird zuerst eine vollständige Vorschau erstellt. Dabei werden keine Aufträge angelegt oder gestartet."}</p>
            </> },
            html! { <button type="button" class="sub-btn ghost" onclick={close}>{"Abbrechen"}</button> },
        ),
        Stage::Preview(payload, data) => {
            let count = |key: &str| data[key].as_u64().unwrap_or(0);
            let changes = count("new") + count("would_update");
            let items = data["items"].as_array().map_or(&[][..], Vec::as_slice);
            let apply = {
                let (payload, success) = (payload.clone(), p.on_success.clone());
                move |_: MouseEvent| {
                    let (payload, success) = (payload.clone(), success.clone());
                    run(Box::pin(async move {
                        let body = Some((*payload).clone());
                        let result =
                            api::request("POST", "/subscriptions/import/apply", body).await?;
                        success.emit(());
                        Ok(Stage::Done(result.into()))
                    }));
                }
            };
            let back = {
                let (stage, error) = (stage.setter(), error.setter());
                move |_: MouseEvent| {
                    error.set(None);
                    stage.set(Stage::Pick);
                }
            };
            (
                html! { <>
                    {stats(data, [("Gesamt", "", "total"), ("Neu", "ok", "new"), ("Aktualisierungen", "warn", "would_update"), ("Unverändert", "", "unchanged")])}
                    if count("invalid") + count("duplicates") > 0 {
                        <p class="sub-alert">
                            if count("invalid") > 0 { {format!("{} ungültige Einträge. ", count("invalid"))} }
                            if count("duplicates") > 0 { {format!("{} Duplikate in Datei.", count("duplicates"))} }
                        </p>
                    }
                    <h3>{format!("Vorschau der Einträge ({})", items.len())}</h3>
                    <ul class="sub-list" tabindex="0">{ for items.iter().map(entry) }</ul>
                </> },
                html! { <>
                    <button type="button" class="sub-btn ghost" disabled={*loading} onclick={back}>{"Zurück"}</button>
                    <button type="button" class="sub-btn main" disabled={*loading || changes == 0} onclick={apply}>
                        {if *loading { "Wird importiert...".into() } else if changes > 0 { format!("{changes} Abonnements importieren") } else { "Keine Änderungen vorhanden".into() }}
                    </button>
                </> },
            )
        }
        Stage::Done(data) => {
            let errors = data["errors"].as_array().map_or(&[][..], Vec::as_slice);
            (
                html! { <>
                    <p class="sub-success" role="status"><strong>{"Import erfolgreich angewendet"}</strong><br />{"Abonnements wurden aktualisiert. Bestehende Aufträge bleiben unverändert."}</p>
                    {stats(data, [("Neu erstellt", "ok", "created"), ("Aktualisiert", "warn", "updated"), ("Unverändert", "", "unchanged"), ("Fehlgeschlagen", "", "failed")])}
                    if !errors.is_empty() {
                        <h3>{"Fehlerhafte Einträge:"}</h3>
                        <ul class="sub-list" tabindex="0">
                            { for errors.iter().map(|e| html! {
                                <li class="sub-error">{ for e["artist_name"].as_str().filter(|n| !n.is_empty()).map(|n| format!("\"{n}\": ")) }{e["error"].as_str().unwrap_or_default()}</li>
                            }) }
                        </ul>
                    }
                </> },
                html! { <button type="button" class="sub-btn main" onclick={close}>{"Fertig"}</button> },
            )
        }
    };
    html! {
        <Dialog title="Abonnements importieren" {text} on_close={p.on_close.clone()} {footer}>
            {alert(&error)}
            {body}
        </Dialog>
    }
}
