//! Installed version, update channel and the host commands. Nothing here installs anything.
use super::http::call;
use super::notes::ReleaseNotes;
use super::ui::{Load, badge, click, date_time, flag, items, region, relative, text, use_load};
use gloo_net::http::Method;
use serde_json::{Value, json};
use yew::prelude::*;

fn state_badge(state: &str) -> Html {
    let (tone, label) = match state {
        "up_to_date" => ("good", "Aktuell"),
        "update_available" => ("accent", "Update verfügbar"),
        "ahead_of_channel" => ("warning", "Neuer als Kanal"),
        "no_public_release" => ("", "Kein Public Release"),
        "no_channel_release" => ("", "Keine Vorabversion"),
        "disabled" => ("", "Deaktiviert"),
        "development_version" => ("", "Entwicklungsversion"),
        _ => ("warning", "Nicht verfügbar"),
    };
    badge(tone, label)
}

fn failure_text(failure: &str) -> &'static str {
    match failure {
        "network_error" => "GitHub ist nicht erreichbar (Netzwerkfehler). ",
        "rate_limited" => "GitHub begrenzt gerade die Anfragen (Rate-Limit). ",
        "unexpected_status" => "GitHub hat unerwartet geantwortet. ",
        "invalid_response" => "Die Release-Angaben auf GitHub sind ungültig. ",
        "configuration" => "Die Update-Konfiguration des Servers ist ungültig. ",
        _ => "",
    }
}

#[derive(Properties, PartialEq)]
struct CommandProps {
    command: String,
}

#[component]
fn CommandLine(props: &CommandProps) -> Html {
    let copied = use_state(|| false);
    {
        let handle = copied.clone();
        use_effect_with(*copied, move |copied| {
            let timer = copied
                .then(|| gloo_timers::callback::Timeout::new(2000, move || handle.set(false)));
            move || drop(timer)
        });
    }
    let copy = {
        let (copied, command) = (copied.clone(), props.command.clone());
        move |_: MouseEvent| {
            let (copied, command) = (copied.clone(), command.clone());
            // Browsers only offer the clipboard on HTTPS and localhost.
            let Some(clipboard) = web_sys::window().and_then(|window| {
                js_sys::Reflect::get(&window.navigator(), &"clipboard".into())
                    .ok()
                    .filter(|value| value.is_object())
                    .map(|_| window.navigator().clipboard())
            }) else {
                return;
            };
            wasm_bindgen_futures::spawn_local(async move {
                if wasm_bindgen_futures::JsFuture::from(clipboard.write_text(&command))
                    .await
                    .is_ok()
                {
                    copied.set(true);
                }
            });
        }
    };
    html! {
        <div class="st-command">
            <code>{&props.command}</code>
            <button type="button" title="Befehl in Zwischenablage kopieren" onclick={copy}>{if *copied { "Kopiert!" } else { "Kopieren" }}</button>
        </div>
    }
}

#[component]
pub fn Updates() -> Html {
    let (loaded, reload) = use_load("/system/update".into(), true);
    // A manual check or a channel change answers with the fresh status.
    let fresh = use_state(|| None::<Value>);
    let busy = use_state(|| false);
    let pending = use_state(|| false);
    let error = use_state(String::new);
    let shown = match &*fresh {
        Some(status) => Load::Ready(json!({ "data": status })),
        None => loaded,
    };
    let run = {
        let (fresh, busy, pending, error) =
            (fresh.clone(), busy.clone(), pending.clone(), error.clone());
        Callback::from(
            move |(method, path, body): (Method, &'static str, Option<Value>)| {
                let (fresh, busy, pending, error) =
                    (fresh.clone(), busy.clone(), pending.clone(), error.clone());
                busy.set(true);
                error.set(String::new());
                wasm_bindgen_futures::spawn_local(async move {
                    match call(method, path, body).await {
                        Ok(status) => {
                            fresh.set(Some(status));
                            pending.set(false);
                        }
                        Err(failure) => error.set(failure.message),
                    }
                    busy.set(false);
                });
            },
        )
    };
    let channel_to = |channel: &'static str| {
        run.reform(move |()| {
            (
                Method::PUT,
                "/system/update/channel",
                Some(json!({ "channel": channel })),
            )
        })
    };
    region(&shown, "Update-Status wird geladen", &reload, |data| {
        let state = text(data, "state");
        let development = text(data, "channel") == "development";
        let latest = text(data, "latest_version");
        let current = text(data, "current_version");
        let prerelease = |key: &str| {
            if flag(data, key) {
                badge("warning", "Vorabversion")
            } else {
                Html::default()
            }
        };
        // Prereleases are opted into deliberately; going back to stable never downgrades anything.
        let stable = {
            let (pending, apply) = (pending.clone(), channel_to("stable"));
            move |_: MouseEvent| {
                if development {
                    apply.emit(())
                } else {
                    pending.set(false)
                }
            }
        };
        let ask = {
            let pending = pending.clone();
            move |_: MouseEvent| pending.set(!development)
        };
        let dismiss = {
            let pending = pending.clone();
            move |_: MouseEvent| pending.set(false)
        };
        html! {
            <div class="card">
                <div class="row">
                    <h3>{"YTMDL Version"}</h3>
                    { state_badge(state) }
                    <button type="button" class="st-end" disabled={*busy || state == "disabled"}
                        onclick={click(run.reform(|()| (Method::POST, "/system/update/check", None)))}>
                        {if *busy { "Wird geprüft..." } else { "Nach Updates suchen" }}
                    </button>
                </div>
                <p class="row muted">
                    <span>{"Installiert: "}<strong>{current.to_owned()}</strong>{" "}{ prerelease("current_prerelease") }</span>
                    if !latest.is_empty() {
                        <span>{if development { "Neueste Vorabversion: " } else { "Neueste Version: " }}<strong>{latest.to_owned()}</strong>{" "}{ prerelease("latest_prerelease") }</span>
                    }
                    if !text(data, "checked_at").is_empty() {
                        <span>{format!("Geprüft: {}", relative(text(data, "checked_at")))}</span>
                    }
                </p>
                <fieldset disabled={*busy}>
                    <legend>{"Update-Kanal"}</legend>
                    <div class="row">
                        <button type="button" aria-pressed={(!development).to_string()} class={(!development).then_some("primary")} onclick={stable}>{"Stabil"}</button>
                        <button type="button" aria-pressed={development.to_string()} class={development.then_some("primary")} onclick={ask}>{"Entwicklung"}</button>
                    </div>
                    <p class="muted">
                        {if development {
                            "Entwicklung: ausdrücklich veröffentlichte, qualifizierte Vorabversionen aus dem Entwicklungszweig."
                        } else {
                            "Stabil: nur reguläre, veröffentlichte Releases. Empfohlen für den laufenden Betrieb."
                        }}
                        {" Der Kanal bestimmt nur, welche Version angeboten wird. Er installiert nichts und startet nichts neu."}
                    </p>
                    if *pending {
                        <div class="st-note warning">
                            <p>{"Vorabversionen sind qualifiziert, aber noch nicht als stabil freigegeben. Aktualisiert wird weiterhin nur über "}<code>{"ytmdlctl"}</code>{" auf dem Host, mit Backup und Prüfungen."}</p>
                            <div class="row">
                                <button type="button" class="primary" onclick={click(channel_to("development"))}>{"Entwicklungskanal aktivieren"}</button>
                                <button type="button" onclick={dismiss}>{"Abbrechen"}</button>
                            </div>
                        </div>
                    }
                </fieldset>
                if !error.is_empty() { <p role="alert" class="st-note bad">{&*error}</p> }
                { match state {
                    "update_available" => available(data),
                    "ahead_of_channel" => html! {
                        <div class="st-note warning">
                            <p>{format!("Die installierte Version {current} ist neuer als die neueste Version {latest} im Kanal {}. Es wird nichts automatisch zurückgestuft und kein älteres Image gestartet.", if development { "Entwicklung" } else { "Stabil" })}</p>
                            <p>{"Eine Rückkehr ist nur ausdrücklich über den geprüften Rollback- oder Restore-Ablauf möglich:"}</p>
                            <CommandLine command="ytmdlctl rollback" />
                            <CommandLine command="ytmdlctl recover status" />
                            <p><code>{"rollback"}</code>{" geht direkt nach einem Update auf den vorherigen Stand zurück, solange das Datenbankschema unverändert ist; sonst über ein Backup mit "}<code>{"ytmdlctl recover restore"}</code>{"."}</p>
                        </div>
                    },
                    "no_public_release" => html! { <p class="muted">{"Noch keine öffentliche Stable-Version auf GitHub verfügbar. Neue Releases werden automatisch hier angezeigt."}</p> },
                    "no_channel_release" => html! { <p class="muted">{"Im Entwicklungskanal ist derzeit keine qualifizierte Vorabversion veröffentlicht."}</p> },
                    "unavailable" | "invalid_release" => html! {
                        <p class="muted">{failure_text(text(data, "failure"))}{"Updateprüfung momentan nicht verfügbar – das bedeutet nicht, dass kein Update vorliegt. Das Backend versucht es bei Bedarf automatisch erneut."}</p>
                    },
                    "disabled" => html! { <p class="muted">{"Die automatische Updateprüfung ist serverseitig deaktiviert ("}<code>{"MUSICDL_UPDATE_CHECKS_ENABLED=false"}</code>{")."}</p> },
                    _ => Html::default(),
                } }
                if !text(data, "newer_stable_version").is_empty() {
                    <p class="muted">{format!("Ein neueres stabiles Release ({}) ist verfügbar. Zum Installieren den Kanal „Stabil“ wählen.", text(data, "newer_stable_version"))}</p>
                }
            </div>
        }
    })
}

fn available(data: &Value) -> Html {
    let latest = text(data, "latest_version");
    let url = text(data, "release_url");
    let commands: Vec<&str> = items(&data["update_commands"])
        .iter()
        .filter_map(Value::as_str)
        .collect();
    let commands = if commands.is_empty() {
        vec!["ytmdlctl update"]
    } else {
        commands
    };
    html! {
        <div class="st-note accent">
            <div class="row">
                <h4>{match text(data, "release_name") { "" => format!("Version {latest} verfügbar"), name => name.to_owned() }}</h4>
                <a class="st-end" href="/ytmdl/updates" target="_blank" rel="noopener noreferrer">{"Dokumentation"}</a>
                if url.starts_with("https://") {
                    <a href={url.to_owned()} target="_blank" rel="noopener noreferrer">{"Auf GitHub ansehen"}</a>
                }
            </div>
            if !text(data, "published_at").is_empty() {
                <p class="muted">{format!("Veröffentlicht am {}", date_time(text(data, "published_at")))}</p>
            }
            if text(data, "current_version").trim_start_matches('v') == "0.28.0" {
                <p role="note" class="st-note warning">
                    {format!("Bei deaktiviertem Storage Identity Guard blockiert die CLI aus v0.28.0 dieses Update. Lade zuerst die CLI aus dem Ziel-Release {latest} für deinen Host herunter, prüfe sie mit ")}
                    <code>{"SHA256SUMS"}</code>{" und verwende sie als "}<code>{"ytmdlctl"}</code>
                    {" für die Befehle unten. Die installierte App-Version sagt nicht aus, welche CLI auf dem Host vorhanden ist."}
                </p>
            }
            <p class="muted">{"Auf dem YTMDL-Host ausführen:"}</p>
            { for commands.into_iter().map(|command| html! { <CommandLine key={command} command={command.to_owned()} /> }) }
            if flag(data, "latest_prerelease") {
                <p class="muted">{"Vorabversion: dafür "}<code>{format!("ytmdlctl {latest}")}</code>{" aus den Assets desselben Releases verwenden und vorher mit "}<code>{"SHA256SUMS"}</code>{" prüfen."}</p>
            }
            <ReleaseNotes content={text(data, "release_notes").to_owned()} />
        </div>
    }
}
