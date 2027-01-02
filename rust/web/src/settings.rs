//! Server settings for administrators: diagnosis, updates, downloads, storage, media sessions,
//! providers and library maintenance. The open section lives in the URL hash.
mod completion;
mod downloads;
mod http;
mod integrity;
mod maintenance;
mod notes;
mod problems;
mod sessions;
mod storage;
mod ui;
mod updates;

use crate::PageProps;
use serde_json::Value;
use ui::{badge, click, flag, heading, items, num, number, region, text, use_load};
use yew::prelude::*;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Tab {
    General,
    Downloads,
    Storage,
    Providers,
    Maintenance,
}

const TABS: [(Tab, &str, &str); 5] = [
    (Tab::General, "Allgemein", "health"),
    (Tab::Downloads, "Downloads", "downloads"),
    (Tab::Storage, "Speicher", "storage"),
    (Tab::Providers, "Provider", "providers"),
    (Tab::Maintenance, "Wartung", "maintenance"),
];

/// The hash decides; without one, the last segment of `/settings/<section>` does.
fn section<'a>(hash: &'a str, path: &'a str) -> &'a str {
    let hash = hash.trim_start_matches('#');
    if !hash.is_empty() {
        return hash;
    }
    path.split(['?', '#'])
        .next()
        .unwrap_or_default()
        .trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or_default()
}

fn tab_of(section: &str) -> Tab {
    match section {
        "downloads" => Tab::Downloads,
        "storage" => Tab::Storage,
        "media-sessions" | "sources" | "providers" => Tab::Providers,
        "maintenance" | "migrations" | "complete-releases" | "integrity" | "analysis" | "trash" => {
            Tab::Maintenance
        }
        _ => Tab::General,
    }
}

fn current_hash() -> String {
    web_sys::window()
        .and_then(|window| window.location().hash().ok())
        .unwrap_or_default()
}

#[hook]
fn use_hash() -> String {
    let hash = use_state(current_hash);
    {
        let hash = hash.clone();
        use_effect_with((), move |()| {
            let listeners = web_sys::window().map(|window| {
                ["hashchange", "popstate"].map(|name| {
                    let hash = hash.clone();
                    gloo_events::EventListener::new(&window, name, move |_| {
                        hash.set(current_hash())
                    })
                })
            });
            move || drop(listeners)
        });
    }
    (*hash).clone()
}

#[component(Settings)]
pub fn settings(props: &PageProps) -> Html {
    if !props.admin {
        return html! {
            <div class="page settings">
                <h1>{"Seite nicht gefunden"}</h1>
                <p class="muted">{"Die Servereinstellungen sind nur für Administratoren verfügbar."}</p>
            </div>
        };
    }
    html! { <AdminSettings path={props.path.clone()} /> }
}

#[derive(Properties, PartialEq)]
struct PathProps {
    path: String,
}

#[component]
fn AdminSettings(props: &PathProps) -> Html {
    let hash = use_hash();
    let section = section(&hash, &props.path).to_owned();
    let active = tab_of(&section);
    use_effect_with(section, |section| {
        let Some(document) = web_sys::window().and_then(|window| window.document()) else {
            return;
        };
        // Top-level tabs keep the heading and navigation visible. Only a
        // deep link to a specific tool should scroll past the tab bar.
        if TABS.iter().any(|&(_, _, target)| target == section) {
            if let Some(main) = document.get_element_by_id("main") {
                main.set_scroll_top(0);
            }
        } else if let Some(element) = document.get_element_by_id(section) {
            element.scroll_into_view();
        }
    });
    html! {
        <div class="page settings">
            <header>
                <h1>{"Servereinstellungen"}</h1>
                <p class="muted">{"Konfiguration, Diagnose und Dienste verwalten."}</p>
            </header>
            <nav class="st-tabs" aria-label="Einstellungsbereiche">
                { for TABS.iter().map(|&(tab, label, target)| html! {
                    <button
                        type="button"
                        class={(tab == active).then_some("primary")}
                        aria-current={(tab == active).then_some("page")}
                        onclick={move |_: MouseEvent| {
                            if let Some(window) = web_sys::window()
                                && current_hash().trim_start_matches('#') != target
                            {
                                let _ = window.location().set_hash(target);
                            }
                        }}
                    >{label}</button>
                }) }
            </nav>
            { match active {
                Tab::General => html! { <General /> },
                Tab::Downloads => html! { <downloads::Downloads /> },
                Tab::Storage => html! { <storage::Storage /> },
                Tab::Providers => html! { <Providers /> },
                Tab::Maintenance => html! { <maintenance::Maintenance /> },
            } }
        </div>
    }
}

#[component]
fn General() -> Html {
    let (health, reload_health) = use_load("/health".into(), false);
    let (settings, reload_settings) = use_load("/settings".into(), false);
    html! {
        <>
            <section id="health" aria-labelledby="health-heading">
                { heading("health", "Systemdiagnose", "Backend, Datenbank und die externen Werkzeuge.") }
                { region(&health, "Systemstatus wird geladen", &reload_health, |data| health_panel(data, &reload_health)) }
            </section>
            <section id="updates" aria-labelledby="updates-heading">
                { heading("updates", "System & Updates", "Versionsprüfung und offizielle GitHub-Releases.") }
                <updates::Updates />
            </section>
            <section id="startup" aria-labelledby="startup-heading">
                { heading("startup", "Beim Start festgelegt", "Diese Werte stammen aus der Serverkonfiguration und lassen sich nur dort ändern.") }
                { region(&settings, "Serverkonfiguration wird geladen", &reload_settings, startup_panel) }
            </section>
        </>
    }
}

fn health_panel(health: &Value, reload: &Callback<()>) -> Html {
    let status = match text(health, "status") {
        "ok" => badge("good", "Betriebsbereit"),
        "degraded" => badge("warning", "Eingeschränkt"),
        _ => badge("bad", "Nicht betriebsbereit"),
    };
    let checks = health["checks"].as_object();
    let checks = || checks.into_iter().flatten();
    html! {
        <div class="card">
            <div class="row">
                { status }
                if !text(health, "version").is_empty() && health["uptime_seconds"].is_number() {
                    <span class="muted">{format!("Version {} · seit {} Min.", text(health, "version"), number((num(health, "uptime_seconds") / 60.0).round()))}</span>
                }
                <button type="button" class="st-end" onclick={click(reload.clone())}>{"Erneut prüfen"}</button>
            </div>
            <div class="grid">
                { for checks().map(|(name, check)| html! {
                    <div class="st-tile" key={name.clone()}>
                        <span>{name}</span>
                        { if flag(check, "ok") { badge("good", "OK") } else { badge("bad", "Fehler") } }
                    </div>
                }) }
            </div>
            { for checks().filter(|(_, check)| !flag(check, "ok") && !text(check, "detail").is_empty()).map(|(name, check)| html! {
                <p class="st-warning">{format!("{name}: {}", text(check, "detail"))}</p>
            }) }
        </div>
    }
}

fn startup_panel(settings: &Value) -> Html {
    let row = |label: &str, value: String, note: String, advanced: bool| {
        html! {
            <div class="st-fact">
                <dt>{label.to_owned()}{" "}if advanced { { badge("", "Erweitert") } }</dt>
                <dd class="st-mono">{value}</dd>
                if !note.is_empty() { <p class="muted">{note}</p> }
            </div>
        }
    };
    html! {
        <dl class="card">
            { row("Bibliothekspfad", text(settings, "library_path").into(), String::new(), false) }
            { row("Matching-Schwelle", number(num(settings, "match_min_score")),
                format!("Toleranz der Spieldauer: {} ms", number(num(settings, "match_duration_tolerance_ms"))), false) }
            { row("Transcoding erlauben", if flag(settings, "allow_transcode") { "Ja" } else { "Nein" }.into(),
                "Erlaubt eine Neukodierung nur dann, wenn kein geeignetes natives Audioformat verfügbar ist. Bevorzugt wird immer der native Opus-Stream.".into(), true) }
        </dl>
    }
}

#[component]
fn Providers() -> Html {
    let (providers, reload) = use_load("/providers".into(), false);
    let (settings, _) = use_load("/settings".into(), false);
    let configured = match &settings {
        ui::Load::Ready(answer) => text(&answer["data"], "default_metadata_provider").to_owned(),
        _ => String::new(),
    };
    html! {
        <>
            <section id="media-sessions" aria-labelledby="media-sessions-heading">
                { heading("media-sessions", "Medienquellen & Sessions", "YouTube-Sessions für authentifizierten und unterbrechungsfreien Medienzugriff.") }
                <sessions::Sessions />
            </section>
            <section id="providers" aria-labelledby="providers-heading">
                { heading("providers", "Provider", "Woher Metadaten kommen und woher die Audioquellen.") }
                { region(&providers, "Provider werden geladen", &reload, |data| providers_panel(data, &configured)) }
            </section>
        </>
    }
}

fn providers_panel(data: &Value, configured: &str) -> Html {
    let of_kind = |kind: &'static str| {
        items(data)
            .iter()
            .filter(move |provider| text(provider, "kind") == kind)
    };
    if of_kind("metadata").chain(of_kind("media")).next().is_none() {
        return html! {
            <div class="card st-empty">
                <strong>{"Keine Provider gemeldet"}</strong>
                <p class="muted">{"Der Server hat keine Metadaten- oder Audioquellen zurückgegeben. Prüfe unter „Allgemein“ die Systemdiagnose und lade die Seite neu."}</p>
            </div>
        };
    }
    let group = |title: &str, kind: &'static str| {
        html! {
            <div class="card">
                <h3>{title.to_owned()}</h3>
                <ul class="grid st-plain">
                    { for of_kind(kind).map(|provider| html! {
                        <li class="st-tile" key={text(provider, "name").to_owned()}>
                            <div>
                                <strong>{text(provider, "name").to_owned()}</strong>
                                <p class="muted">{text(provider, "detail").to_owned()}</p>
                            </div>
                            <span class="st-badges">
                                if flag(provider, "default") { { badge("", "Standard") } }
                                { if flag(provider, "available") { badge("good", "Aktiv") } else { badge("bad", "Inaktiv") } }
                            </span>
                        </li>
                    }) }
                </ul>
            </div>
        }
    };
    let missing = !configured.is_empty()
        && !of_kind("metadata")
            .any(|provider| text(provider, "name") == configured && flag(provider, "available"));
    html! {
        <>
            { group("Metadaten", "metadata") }
            { group("Audioquellen", "media") }
            if missing {
                <p class="st-note">{"Als Standard-Metadatenprovider ist "}<strong>{configured.to_owned()}</strong>{" konfiguriert, aber nicht verfügbar."}</p>
            }
        </>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hash_wins_over_path() {
        for (hash, path, want) in [
            ("", "/settings/server", Tab::General),
            ("#updates", "/settings/server", Tab::General),
            ("#sources", "/settings/server", Tab::Providers),
            ("", "/settings/storage?x=1", Tab::Storage),
            ("#downloads", "/settings/storage/", Tab::Downloads),
            ("", "/settings/trash/", Tab::Maintenance),
        ] {
            assert_eq!(tab_of(section(hash, path)), want, "{hash} {path}");
        }
    }
}
