//! The form for everything the server can change while it runs.
use super::http::{ApiError, call};
use super::ui::{Select, badge, choices, flag, heading, region, text, use_load};
use gloo_net::http::Method;
use serde_json::{Map, Value, json};
use yew::prelude::*;

/// Highest limit of waiting jobs per user the server accepts.
const MAX_WAITING: f64 = 1000.0;

/// The editable fields with what an older server without the field runs.
fn editable(settings: &Value) -> Value {
    let defaults = json!({
        "skip_existing": false, "embed_cover": false, "write_cover_file": false,
        "lyrics_enabled": false, "lyrics_write_sidecar": false, "lyrics_genius_enabled": false,
        "max_workers": 2, "auto_workers": false, "rate_limit": "",
        "schedule_enabled": false, "schedule_start": "23:00", "schedule_end": "06:00", "schedule_timezone": "",
        "subscription_default_auto_download": false, "subscription_default_priority": "low",
        "subscription_default_release_filter": {
            "albums": true, "singles": true, "eps": true, "live": true, "compilations": true, "remixes": true
        },
        "subscription_include_appearances": true, "complete_releases": true
    });
    let Value::Object(mut fields) = defaults else {
        unreachable!()
    };
    for (key, value) in &mut fields {
        let current = &settings[key];
        if !current.is_null()
            && !(current == "" && value != "")
            && !(key == "max_workers" && *current == 0)
        {
            *value = current.clone();
        }
    }
    if let Some(limit) = settings.get("max_waiting_jobs_per_user") {
        fields.insert("max_waiting_jobs_per_user".into(), limit.clone());
    }
    Value::Object(fields)
}

/// The server rejects an update that changes nothing, so only differences are sent.
fn changes(initial: &Value, draft: &Value) -> Map<String, Value> {
    draft
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(key, value)| initial[*key] != **value)
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect()
}

fn parse_limit(input: &str) -> Option<u64> {
    let value: f64 = input.trim().parse().ok()?;
    (value.fract() == 0.0 && (0.0..=MAX_WAITING).contains(&value)).then_some(value as u64)
}

#[component]
pub fn Downloads() -> Html {
    // Kept while it reloads after saving, so the form and its "Gespeichert." stay.
    let (settings, reload) = use_load("/settings".into(), true);
    html! {
        <section id="downloads" aria-labelledby="downloads-heading">
            { heading("downloads", "Downloads und Automatisierung", "Worker-Pool, Bandbreitenbegrenzung, Download-Zeitfenster und Abo-Vorgaben.") }
            { region(&settings, "Einstellungen werden geladen", &reload, |data| html! {
                <Form settings={data.clone()} saved={reload.clone()} />
            }) }
        </section>
    }
}

#[derive(Properties, PartialEq)]
struct FormProps {
    settings: Value,
    saved: Callback<()>,
}

#[component]
fn Form(props: &FormProps) -> Html {
    let settings = &props.settings;
    let initial = editable(settings);
    let draft = use_state(|| initial.clone());
    let limit_text = use_state(|| initial["max_waiting_jobs_per_user"].to_string());
    let saving = use_state(|| false);
    let saved = use_state(|| false);
    let error = use_state(|| None::<ApiError>);
    {
        let (draft, limit_text) = (draft.clone(), limit_text.clone());
        use_effect_with(initial.clone(), move |initial| {
            draft.set(initial.clone());
            limit_text.set(initial["max_waiting_jobs_per_user"].to_string());
        });
    }
    {
        let handle = saved.clone();
        use_effect_with(*saved, move |saved| {
            let timer =
                saved.then(|| gloo_timers::callback::Timeout::new(3000, move || handle.set(false)));
            move || drop(timer)
        });
    }

    let has_limit = !initial["max_waiting_jobs_per_user"].is_null();
    let limit_valid = !has_limit || parse_limit(&limit_text).is_some();
    let patch = changes(&initial, &draft);
    let can_save = !patch.is_empty() && !*saving && limit_valid;

    let set = {
        let draft = draft.clone();
        move |fields: &[(&str, Value)]| {
            let mut next = (*draft).clone();
            for (key, value) in fields {
                next[*key] = value.clone();
            }
            draft.set(next);
        }
    };
    let switch = |key: &'static str, label: &str, description: &str| {
        let set = set.clone();
        html! {
            <label class="st-switch">
                <input type="checkbox" role="switch" checked={flag(&draft, key)}
                    onchange={move |event: Event| set(&[(key, json!(event.target_unchecked_into::<web_sys::HtmlInputElement>().checked()))])} />
                <span><strong>{label.to_owned()}</strong><small class="muted">{description.to_owned()}</small></span>
            </label>
        }
    };
    let field = |key: &'static str, kind: &'static str, label: &str, placeholder: &str| {
        let set = set.clone();
        html! {
            <label class="st-field">
                <span>{label.to_owned()}</span>
                <input type={kind} value={text(&draft, key).to_owned()} placeholder={placeholder.to_owned()}
                    oninput={move |event: InputEvent| set(&[(key, json!(event.target_unchecked_into::<web_sys::HtmlInputElement>().value().trim()))])} />
            </label>
        }
    };
    let auto = flag(&draft, "auto_workers");
    let workers = draft["max_workers"].as_u64().unwrap_or(2);
    let rate = text(&draft, "rate_limit");
    const RATES: [(&str, &str); 7] = [
        ("", "Unbegrenzt"),
        ("1M", "1 MB/s"),
        ("2M", "2 MB/s"),
        ("5M", "5 MB/s"),
        ("10M", "10 MB/s"),
        ("25M", "25 MB/s"),
        ("custom", "Benutzerdefiniert"),
    ];
    let custom_rate = !RATES.iter().any(|(value, _)| *value == rate);
    let mut worker_options: Vec<(AttrValue, AttrValue)> = (1..=16)
        .map(|count| {
            let note = match count {
                1 => " (schonend)",
                2 => " (Standard)",
                _ => "",
            };
            (
                count.to_string().into(),
                format!("{count} Worker{note}").into(),
            )
        })
        .collect();
    if settings["auto_workers"].is_boolean() {
        worker_options.insert(0, ("auto".into(), "Automatisch nach Kapazität".into()));
    }
    let filter = draft["subscription_default_release_filter"].clone();

    let onsubmit = {
        let (saving, saved, error, done) = (
            saving.clone(),
            saved.clone(),
            error.clone(),
            props.saved.clone(),
        );
        move |event: SubmitEvent| {
            event.prevent_default();
            if !can_save {
                return;
            }
            let (saving, saved, error, done) =
                (saving.clone(), saved.clone(), error.clone(), done.clone());
            let patch = Value::Object(patch.clone());
            saving.set(true);
            saved.set(false);
            error.set(None);
            wasm_bindgen_futures::spawn_local(async move {
                match call(Method::PUT, "/settings", Some(patch)).await {
                    Ok(_) => {
                        saved.set(true);
                        done.emit(());
                    }
                    Err(failure) => error.set(Some(failure)),
                }
                saving.set(false);
            });
        }
    };

    html! {
        <form class="card st-form" {onsubmit}>
            <fieldset disabled={*saving}>
                <h3>{"Worker & Bandbreitenbegrenzung"}</h3>
                <div class="grid">
                    <div>
                        <label class="st-field">
                            <span>{"Parallele Verarbeitung"}</span>
                            <Select value={if auto { "auto".into() } else { workers.to_string() }} options={worker_options} onchange={{
                                let set = set.clone();
                                move |value: String| match value.parse::<u64>() {
                                    Ok(count) => set(&[("auto_workers", json!(false)), ("max_workers", json!(count))]),
                                    Err(_) => set(&[("auto_workers", json!(true))]),
                                }
                            }} />
                        </label>
                        <small class="muted">
                            if auto {
                                {"Mit eingerichteten Konten richtet sich die Zahl der Worker nach den gleichzeitig möglichen Downloads. Im Automatikmodus sind es dann mindestens 2 und höchstens 16."}
                                if flag(&initial, "auto_workers") && let Some(count) = settings["effective_workers"].as_u64() {
                                    {format!(" Aktuelles Limit: {count}.")}
                                }
                            } else {
                                {"Die Einstellung gilt ohne Neustart für neu gestartete Downloads. Zusätzliche Worker warten bei Bedarf auf ein freies Konto."}
                            }
                        </small>
                    </div>
                    if has_limit {
                        <div>
                            <label class="st-field">
                                <span>{"Wartende Aufträge pro Benutzer"}</span>
                                <input type="number" inputmode="numeric" min="0" max="1000" step="1" value={(*limit_text).clone()}
                                    aria-invalid={(!limit_valid).to_string()} aria-describedby="max-waiting-jobs-hint"
                                    oninput={{
                                        let (set, limit_text) = (set.clone(), limit_text.clone());
                                        move |event: InputEvent| {
                                            let value = event.target_unchecked_into::<web_sys::HtmlInputElement>().value();
                                            if let Some(limit) = parse_limit(&value) {
                                                set(&[("max_waiting_jobs_per_user", json!(limit))]);
                                            }
                                            limit_text.set(value);
                                        }
                                    }} />
                            </label>
                            <small id="max-waiting-jobs-hint" class={if limit_valid { "muted" } else { "error" }}>
                                { if limit_valid {
                                    "Als wartend zählen offene Aufträge, die gerade nicht bearbeitet werden, und pausierte Aufträge. 0 = unbegrenzt. Administratoren sind ausgenommen."
                                } else {
                                    "Eine ganze Zahl von 0 bis 1000 eingeben (0 = unbegrenzt)."
                                } }
                            </small>
                        </div>
                    }
                    <div>
                        <label class="st-field">
                            <span>{"Bandbreitenlimit wählen"}</span>
                            <Select value={if custom_rate { "custom".to_owned() } else { rate.to_owned() }} options={choices(&RATES)} onchange={{
                                let set = set.clone();
                                move |value: String| if value != "custom" {
                                    set(&[("rate_limit", json!(value))]);
                                }
                            }} />
                        </label>
                        { field("rate_limit", "text", "Bandbreite pro Titel", "z.B. 5M, 500K") }
                        <small class="muted">{"Das Limit gilt für jeden yt-dlp-Aufruf pro Titel ("}<code>{"--limit-rate"}</code>{"). Parallele Downloads können zusammen mehr Bandbreite nutzen."}</small>
                    </div>
                </div>

                <h3>{"Download-Zeitfenster"}</h3>
                { switch("schedule_enabled", "Downloads nur im Zeitfenster starten", "Neue Downloads starten nur im gewählten Zeitraum. Bereits heruntergeladene Titel können auch außerhalb des Zeitfensters in die Bibliothek übernommen werden.") }
                if flag(&draft, "schedule_enabled") {
                    <div class="grid st-indent">
                        { field("schedule_start", "time", "Startzeit (inklusive)", "") }
                        { field("schedule_end", "time", "Endzeit (exklusive)", "") }
                        { field("schedule_timezone", "text", "Zeitzone (optional)", match text(settings, "server_timezone") { "" => "Server-Zeitzone", zone => zone }) }
                    </div>
                }

                <h3>{"Abonnements"}</h3>
                { switch("subscription_include_appearances", "Beteiligungen laden", "Lädt bei Abos auch Alben anderer Künstler, an denen der abonnierte Künstler beteiligt ist. Gilt für alle Abos ohne eigene Einstellung.") }
                <h4>{"Standardwerte für neue Abonnements"}</h4>
                { switch("subscription_default_auto_download", "Automatische Downloads standardmäßig aktivieren", "Neue Abonnements laden gefundene Neuerscheinungen direkt automatisch herunter.") }
                <label class="st-field st-narrow">
                    <span>{"Standard-Priorität für Abonnements"}</span>
                    <Select value={text(&draft, "subscription_default_priority").to_owned()}
                        options={choices(&[("low", "Niedrig (empfohlen für Hintergrund-Abos)"), ("normal", "Normal"), ("high", "Hoch"), ("very_high", "Sehr hoch")])}
                        onchange={{
                            let set = set.clone();
                            move |value: String| set(&[("subscription_default_priority", json!(value))])
                        }} />
                </label>
                <div role="group" aria-label="Standardmäßige Release-Filter">
                    <h4>{"Standardmäßige Release-Filter:"}</h4>
                    <div class="st-checks">
                        { for [("albums", "Alben"), ("singles", "Singles"), ("eps", "EPs"), ("live", "Live"), ("compilations", "Compilations"), ("remixes", "Remixe")].map(|(key, label)| {
                            let (set, filter) = (set.clone(), filter.clone());
                            html! {
                                <label>
                                    <input type="checkbox" checked={flag(&filter, key)} onchange={move |event: Event| {
                                        let mut next = filter.clone();
                                        next[key] = json!(event.target_unchecked_into::<web_sys::HtmlInputElement>().checked());
                                        set(&[("subscription_default_release_filter", next)]);
                                    }} />
                                    {label}
                                </label>
                            }
                        }) }
                    </div>
                </div>

                <h3>{"Metadaten & Dateiverwaltung"}</h3>
                { switch("skip_existing", "Bereits vorhandene Titel überspringen", "Titel, die schon in der Bibliothek liegen, werden nicht erneut geladen.") }
                { switch("complete_releases", "Alben vollständig halten", "Ein Song, der auf mehreren Alben erscheint, wird in jeden Albumordner kopiert, damit Medienserver wie Plex vollständige Alben zeigen. Geladen wird nichts doppelt, die Kopien brauchen aber Speicherplatz; Ausschalten gilt nur für neue Aufträge und entfernt nichts.") }
                { switch("embed_cover", "Cover in Audiodatei einbetten", "Bettet das Album-Cover in die Metadaten der heruntergeladenen Audiodatei ein.") }
                { switch("write_cover_file", "cover.jpg im Albumverzeichnis speichern", "Legt eine separate Bilddatei an, wie sie Medienserver wie Jellyfin oder Plex erwarten.") }
                { switch("lyrics_enabled", "Songtexte automatisch suchen", "Sucht bei LRCLIB und YouTube Music nach Songtexten mit und ohne Zeitmarken.") }
                { switch("lyrics_write_sidecar", "Songtexte als separate Datei speichern (.lrc / .txt)", "Legt synchronisierte Songtexte (.lrc) oder Songtexte ohne Zeitmarken (.txt) neben die Audiodatei.") }
                { switch("lyrics_genius_enabled", "Genius-Fallback", "Nutzt Genius als zusätzliche Quelle für Songtexte ohne Zeitmarken.") }
                { badge("", if flag(settings, "genius_token_configured") { "Token: Konfiguriert" } else { "Token: Nicht konfiguriert" }) }
            </fieldset>
            if let Some(error) = &*error {
                <p role="alert" class="st-note bad">{&error.message}</p>
            }
            <div class="row st-actions">
                <span role="status" class="st-good">{if *saved { "Gespeichert." } else { "" }}</span>
                <button type="submit" class="primary" disabled={!can_save}>{if *saving { "Speichert …" } else { "Speichern" }}</button>
            </div>
        </form>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sends_only_differences_and_fills_old_servers() {
        let initial =
            editable(&json!({ "max_workers": 0, "schedule_start": "", "embed_cover": true }));
        assert_eq!(initial["max_workers"], 2);
        assert_eq!(initial["schedule_start"], "23:00");
        assert_eq!(initial["complete_releases"], true);
        assert!(initial.get("max_waiting_jobs_per_user").is_none());
        assert!(changes(&initial, &initial).is_empty());
        let mut draft = initial.clone();
        draft["embed_cover"] = json!(false);
        draft["subscription_default_release_filter"]["live"] = json!(false);
        let patch = changes(&initial, &draft);
        assert_eq!(patch.len(), 2);
        assert_eq!(patch["subscription_default_release_filter"]["albums"], true);
    }

    #[test]
    fn waiting_limit_is_a_whole_number_in_range() {
        assert_eq!(
            ["0", " 1000 ", "1001", "-1", "1.5", "", "NaN"].map(parse_limit),
            [Some(0), Some(1000), None, None, None, None, None]
        );
    }
}
