//! Library volume, local staging and the download queue switch.
use super::http::call;
use super::ui::{
    Notice, badge, bytes, flag, heading, notice, num, progress, region, relative, text, use_load,
};
use gloo_net::http::Method;
use serde_json::Value;
use yew::prelude::*;

fn status_badge(status: &str) -> Html {
    let (tone, label) = match status {
        "healthy" => ("good", "Bereit & Beschreibbar"),
        "degraded" => ("warning", "Eingeschränkt"),
        "unavailable" => ("bad", "Nicht erreichbar"),
        "guard_missing" => ("bad", "Identity Marker fehlt (Nicht gemountet?)"),
        "guard_mismatch" => ("bad", "Guard ID Mismatch"),
        "read_only" => ("warning", "Schreibgeschützt"),
        "low_space" => ("warning", "Wenig freier Speicher"),
        "unknown" => ("", "Unbekannter Status"),
        other => return badge("", other.to_owned()),
    };
    badge(tone, label)
}

fn fact(label: &str, value: Html) -> Html {
    html! { <div class="st-pair"><dt>{label.to_owned()}</dt><dd>{value}</dd></div> }
}

#[component]
pub fn Storage() -> Html {
    let (status, reload) = use_load("/storage/status".into(), true);
    let busy = use_state(|| false);
    let result = use_state(|| None::<Notice>);
    let run = {
        let (busy, result, reload) = (busy.clone(), result.clone(), reload.clone());
        move |path: &'static str| {
            let (busy, result, reload) = (busy.clone(), result.clone(), reload.clone());
            Callback::from(move |_: MouseEvent| {
                let (busy, result, reload) = (busy.clone(), result.clone(), reload.clone());
                busy.set(true);
                result.set(None);
                wasm_bindgen_futures::spawn_local(async move {
                    if let Err(error) = call(Method::POST, path, None).await {
                        result.set(Notice::new("bad", error.message));
                    }
                    busy.set(false);
                    reload.emit(());
                });
            })
        }
    };
    html! {
        <section id="storage" aria-labelledby="storage-heading">
            { heading("storage", "Speicher & Netzwerk-Storage", "Storage Identity Guard, Mount-Status, Staging und Download-Steuerung.") }
            { region(&status, "Speicherstatus wird geladen", &reload, |data| {
                let paused = flag(&data["queue"], "paused");
                html! {
                    <>
                        <div class="st-columns">{ library(&data["library"]) }{ staging(&data["staging"]) }</div>
                        <div class="card row">
                            <span>{"Downloads: "}<strong class={if paused { "st-warning" } else { "st-good" }}>{if paused { "Pausiert" } else { "Aktiv" }}</strong></span>
                            <button type="button" class="st-end" disabled={*busy} onclick={run("/storage/probe")}>{"Jetzt prüfen"}</button>
                            <button type="button" class={paused.then_some("primary")} disabled={*busy}
                                onclick={run(if paused { "/storage/queue/resume" } else { "/storage/queue/pause" })}>
                                {if paused { "Downloads fortsetzen" } else { "Downloads anhalten" }}
                            </button>
                        </div>
                    </>
                }
            }) }
            { notice(&result) }
        </section>
    }
}

fn library(library: &Value) -> Html {
    let total = num(library, "total_bytes");
    let used = if total > 0.0 {
        ((total - num(library, "free_bytes")) / total * 100.0).round()
    } else {
        0.0
    };
    let guard = match text(library, "guard_status") {
        "verified" => badge("good", "Verifiziert"),
        "missing" => badge("bad", "Marker fehlt"),
        "mismatch" => badge("bad", "Guard Mismatch"),
        "invalid" => badge("bad", "Ungültiger Marker"),
        _ => badge("", "Deaktiviert"),
    };
    html! {
        <div class="card">
            <div class="row"><h3>{"Musik-Bibliothek"}</h3>{ status_badge(text(library, "status")) }</div>
            <p class="st-mono muted">{text(library, "path").to_owned()}</p>
            if !text(library, "status_detail").is_empty() {
                <p class="st-note bad">{text(library, "status_detail").to_owned()}</p>
            }
            { progress("Belegung der Bibliothek", Some(used)) }
            <dl>
                { fact(&format!("Belegung ({used} %)"), format!("{} / {}", bytes(num(library, "used_bytes")), bytes(total)).into()) }
                { fact("Frei", format!("{} ({} %)", bytes(num(library, "free_bytes")), format!("{:.1}", num(library, "free_percent")).replace('.', ",")).into()) }
                { fact("Reserve-Limit", bytes(num(library, "min_free_bytes")).into()) }
                { fact("Dateisystem", format!("{}{}", match text(library, "fs_type") { "" => "unbekannt", kind => kind }, if flag(library, "is_network_fs") { " (Netzwerk)" } else { "" }).into()) }
                { fact("Storage Guard", guard) }
                if !text(library, "last_checked_at").is_empty() {
                    { fact("Zuletzt geprüft", relative(text(library, "last_checked_at")).into()) }
                }
            </dl>
        </div>
    }
}

fn staging(staging: &Value) -> Html {
    let (total, used) = (num(staging, "total_bytes"), num(staging, "used_bytes"));
    html! {
        <div class="card">
            <div class="row"><h3>{"Persistentes Staging"}</h3>{ badge("", "Lokal (/data)") }</div>
            <p class="st-mono muted">{text(staging, "path").to_owned()}</p>
            { progress("Belegung des Staging-Laufwerks", Some(if total > 0.0 { used / total * 100.0 } else { 0.0 })) }
            <dl>
                { fact("Laufwerks-Kapazität", format!("{} / {}", bytes(used), bytes(total)).into()) }
                { fact("Frei", bytes(num(staging, "free_bytes")).into()) }
                { fact("Reserve", bytes(num(staging, "min_free_bytes")).into()) }
                { fact("Aktuell belegtes Staging", bytes(num(staging, "current_staged_bytes")).into()) }
                { fact("Aktive Teildownloads (.part)", num(staging, "active_partials").to_string().into()) }
                if num(staging, "max_bytes") > 0.0 {
                    { fact("Staging-Kontingent", bytes(num(staging, "max_bytes")).into()) }
                }
            </dl>
        </div>
    }
}
