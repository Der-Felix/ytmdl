use gloo_timers::callback::Interval;
use serde_json::{Value, json};
use wasm_bindgen_futures::spawn_local;
use web_sys::{HtmlElement, HtmlInputElement};
use yew::prelude::*;

use super::ui::{date, icon, text};
use crate::api;

/// The device shows eight characters from the base32 alphabet as ABCD-EFGH.
fn normalize(value: &str) -> String {
    value
        .to_uppercase()
        .chars()
        .filter(|c| *c != '-' && !c.is_whitespace())
        .collect()
}

#[derive(Clone, PartialEq, Debug)]
enum Link {
    Absent,
    Malformed,
    Code(String),
}

/// A code from a link (the QR code on the device) is never trusted on its own:
/// anyone can send such a link. Only its first half is shown; the user proves
/// they are looking at the device by typing the last four characters.
/// Also returns the address without the code.
fn read_link(href: &str) -> (Link, Option<String>) {
    let Ok(mut url) = url::Url::parse(href) else {
        return (Link::Absent, None);
    };
    let pairs: Vec<(String, String)> = url.query_pairs().into_owned().collect();
    let Some((_, raw)) = pairs.iter().find(|(key, _)| key == "device_code") else {
        return (Link::Absent, None);
    };
    let code = normalize(&raw.chars().take(20).collect::<String>());
    let valid = code.len() == 8 && code.bytes().all(|b| matches!(b, b'A'..=b'Z' | b'2'..=b'7'));
    url.set_query(None);
    let rest = pairs.iter().filter(|(key, _)| key != "device_code");
    if rest.clone().next().is_some() {
        url.query_pairs_mut().extend_pairs(rest);
    }
    let clean = url[url::Position::BeforePath..].to_owned();
    (
        if valid {
            Link::Code(code)
        } else {
            Link::Malformed
        },
        Some(clean),
    )
}

fn remaining_text(ms: f64) -> String {
    let seconds = (ms / 1000.0).max(0.0) as u64;
    format!("{}:{:02} min", seconds / 60, seconds % 60)
}

#[derive(Clone, Copy)]
enum Focus {
    Heading,
    Input,
}

#[component(DevicePairing)]
pub fn device_pairing() -> Html {
    let link = use_state(|| {
        let href = web_sys::window().and_then(|w| w.location().href().ok());
        read_link(&href.unwrap_or_default()).0
    });
    let code = use_state(String::new);
    let suffix = use_state(String::new);
    let preview = use_state(|| None::<Value>);
    let busy = use_state(|| false);
    let error = use_state(|| None::<String>);
    let outcome = use_state(|| None::<&'static str>);
    let now = use_state(js_sys::Date::now);
    let heading = use_node_ref();
    let code_input = use_node_ref();
    let suffix_input = use_node_ref();
    // Where the focus goes after the next render: the controls that held it
    // are disabled or removed by then, and it must not fall back to <body>.
    let focus_next = use_mut_ref(|| None::<Focus>);

    {
        let (heading, code_input, suffix_input) =
            (heading.clone(), code_input.clone(), suffix_input.clone());
        let focus_next = focus_next.clone();
        use_effect(move || {
            // Never the approve button: a second Enter must not approve.
            let target = match focus_next.borrow_mut().take() {
                Some(Focus::Heading) => heading.cast::<HtmlElement>(),
                Some(Focus::Input) => code_input.cast().or_else(|| suffix_input.cast()),
                None => None,
            };
            if let Some(element) = target {
                let _ = element.focus();
            }
        });
    }

    // The code is in memory now; it does not stay in the address bar or history.
    use_effect_with((), |_| {
        if let Some(window) = web_sys::window()
            && let Ok(href) = window.location().href()
            && let (_, Some(clean)) = read_link(&href)
            && let Ok(history) = window.history()
        {
            let state = history.state().unwrap_or_default();
            let _ = history.replace_state_with_url(&state, "", Some(&clean));
        }
    });

    {
        let now = now.clone();
        use_effect_with(preview.is_some(), move |shown| {
            let timer = shown.then(|| Interval::new(1000, move || now.set(js_sys::Date::now())));
            move || drop(timer)
        });
    }

    let linked = match &*link {
        Link::Code(code) => Some(code.clone()),
        _ => None,
    };
    let full_code = linked.clone().unwrap_or_else(|| normalize(&code));

    let reset = {
        let (preview, outcome, error) = (preview.clone(), outcome.clone(), error.clone());
        move || {
            preview.set(None);
            outcome.set(None);
            error.set(None);
        }
    };

    let inspect = {
        let (preview, busy, error, outcome, now) = (
            preview.clone(),
            busy.clone(),
            error.clone(),
            outcome.clone(),
            now.clone(),
        );
        let (suffix, focus_next) = (suffix.clone(), focus_next.clone());
        let (linked, full_code) = (linked.clone(), full_code.clone());
        move |e: SubmitEvent| {
            e.prevent_default();
            // Enter in the field only ever runs this step, never the decision.
            if *busy || preview.is_some() {
                return;
            }
            outcome.set(None);
            if let Some(code) = &linked {
                let typed = normalize(&suffix);
                if typed.chars().count() != 4 {
                    error.set(Some(
                        "Bitte die letzten vier Zeichen vom Gerät eingeben.".into(),
                    ));
                    return;
                }
                if typed != code[4..] {
                    error.set(Some("Die Zeichen passen nicht zum Code aus dem Link. Es wurde nichts gesendet. Prüfe den Code auf deinem Gerät oder tippe ihn ganz ein.".into()));
                    return;
                }
            }
            error.set(None);
            busy.set(true);
            let body = json!({"user_code": full_code});
            let (preview, busy, error, now) =
                (preview.clone(), busy.clone(), error.clone(), now.clone());
            let focus_next = focus_next.clone();
            spawn_local(async move {
                let result = api::request("POST", "/auth/device/preview", Some(body)).await;
                busy.set(false);
                match result {
                    Ok(found) => {
                        now.set(js_sys::Date::now());
                        *focus_next.borrow_mut() = Some(Focus::Heading);
                        preview.set(Some(found));
                    }
                    Err(message) => {
                        *focus_next.borrow_mut() = Some(Focus::Input);
                        error.set(Some(message));
                    }
                }
            });
        }
    };

    let decide = |action: &'static str, message: &'static str| {
        let (preview, busy, error, outcome) = (
            preview.clone(),
            busy.clone(),
            error.clone(),
            outcome.clone(),
        );
        let (link, code, suffix) = (link.clone(), code.clone(), suffix.clone());
        let (focus_next, full_code) = (focus_next.clone(), full_code.clone());
        Callback::from(move |_: MouseEvent| {
            if *busy {
                return;
            }
            busy.set(true);
            error.set(None);
            let body = json!({"user_code": full_code});
            let (preview, busy, error, outcome) = (
                preview.clone(),
                busy.clone(),
                error.clone(),
                outcome.clone(),
            );
            let (link, code, suffix) = (link.clone(), code.clone(), suffix.clone());
            let focus_next = focus_next.clone();
            spawn_local(async move {
                let path = format!("/auth/device/{action}");
                let result = api::request("POST", &path, Some(body)).await;
                busy.set(false);
                preview.set(None);
                match result {
                    Ok(_) => {
                        code.set(String::new());
                        suffix.set(String::new());
                        link.set(Link::Absent);
                        *focus_next.borrow_mut() = Some(Focus::Input);
                        outcome.set(Some(message));
                    }
                    Err(message) => {
                        *focus_next.borrow_mut() = Some(Focus::Input);
                        error.set(Some(message));
                    }
                }
            });
        })
    };

    let typing = |state: &UseStateHandle<String>| {
        let (state, reset) = (state.clone(), reset.clone());
        Callback::from(move |e: InputEvent| {
            let input = e.target_unchecked_into::<HtmlInputElement>();
            state.set(input.value().to_uppercase());
            reset();
        })
    };
    let type_whole_code = {
        let (link, suffix, reset) = (link.clone(), suffix.clone(), reset.clone());
        move |_: MouseEvent| {
            link.set(Link::Absent);
            suffix.set(String::new());
            reset();
        }
    };

    let form = if let Some(code) = &linked {
        html! {
            <form key="link" onsubmit={inspect}>
                <p>{"Code aus dem Link: "}<span class="account-code">{format!("{}-····", &code[..4])}</span></p>
                <div class="account-field">
                    <label for="device-code-suffix">{"Letzte vier Zeichen vom Gerät"}</label>
                    <p id="device-code-suffix-hint" class="muted account-small">{"Schau auf den Bildschirm deines Geräts und tippe die vier Zeichen nach dem Bindestrich ab."}</p>
                    <input ref={suffix_input} id="device-code-suffix" class="account-code account-suffix" aria-describedby="device-code-suffix-hint" value={(*suffix).clone()} placeholder="····" autocapitalize="characters" autocomplete="off" spellcheck="false" maxlength="4" disabled={*busy} oninput={typing(&suffix)} />
                </div>
                <div class="row account-actions">
                    <button type="submit" class="primary" disabled={*busy || preview.is_some() || normalize(&suffix).chars().count() != 4}>{"Code abgleichen"}</button>
                    <button type="button" class="account-ghost" disabled={*busy} onclick={type_whole_code}>{"Code stattdessen ganz eintippen"}</button>
                </div>
            </form>
        }
    } else {
        html! {
            <form key="code" onsubmit={inspect}>
                <div class="account-field">
                    <label for="device-code">{"Code vom gewünschten Gerät"}</label>
                    <input ref={code_input} id="device-code" value={(*code).clone()} placeholder="ABCD-EFGH" autocapitalize="characters" autocomplete="off" spellcheck="false" maxlength="20" disabled={*busy} oninput={typing(&code)} />
                </div>
                <button type="submit" class="primary" disabled={*busy || preview.is_some() || normalize(&code).chars().count() != 8}>{"Gerät prüfen"}</button>
            </form>
        }
    };

    let confirmation = preview.as_ref().map(|found| {
        let name = text(found, "device_name").to_owned();
        let remaining = js_sys::Date::parse(text(found, "expires_at")) - *now;
        // An unreadable expiry counts as expired.
        let open = remaining > 0.0;
        html! {
            <div class="account-confirm">
                <h3 ref={heading.clone()} tabindex="-1">{icon("tv")}{format!("{name} anmelden?")}</h3>
                <dl>
                    <dt class="muted">{"Gerätename"}</dt>
                    <dd>{&name}{" "}<span class="muted">{"(vom Gerät selbst gewählt)"}</span></dd>
                    if let Some(at) = found["requested_at"].as_str() {
                        <dt class="muted">{"Angefragt"}</dt>
                        <dd>{date(at, "medium")}</dd>
                    }
                    if let Some(address) = found["source_address"].as_str().filter(|a| !a.is_empty()) {
                        <dt class="muted">{"Von Adresse"}</dt>
                        <dd class="account-code">{address.to_owned()}</dd>
                    }
                    <dt class="muted">{"Gültig noch"}</dt>
                    <dd>{if open { remaining_text(remaining) } else { "abgelaufen".into() }}</dd>
                </dl>
                <p class="account-warning">{icon("shield-alert")}{"Nur bestätigen, wenn du die Anmeldung gerade selbst an deinem Gerät gestartet hast."}</p>
                <p class="muted">{"Das Gerät erhält die Rechte deines Kontos, einschließlich Verwaltungsrechten bei einem Administratorkonto. Du kannst seine Sitzung hier im Profil jederzeit beenden."}</p>
                if open {
                    <div class="row account-actions account-decision">
                        <button type="button" class="primary" disabled={*busy} onclick={decide("confirm", "Gerät freigegeben. Die Anmeldung wird auf dem Gerät abgeschlossen; die Sitzung erscheint nach dem Aktualisieren im Profil.")}>{"Dieses Gerät ausdrücklich freigeben"}</button>
                        <button type="button" class="danger" disabled={*busy} onclick={decide("deny", "Anmeldung abgelehnt. Das Gerät erhält keinen Zugang; die Anmeldung dort ist beendet.")}>{"Ablehnen"}</button>
                    </div>
                } else {
                    <p role="alert" class="error">{"Der Code ist abgelaufen. Bitte am Gerät einen neuen anfordern."}</p>
                }
            </div>
        }
    });

    html! {
        <section aria-labelledby="device-pairing-heading">
            <h2 id="device-pairing-heading">{"Apple TV & Geräte anmelden"}</h2>
            <p class="muted">{"Bestätige den kurzen Code auf einem Gerät, das bereits angemeldet ist."}</p>
            <div class="card account-stack">
                if *link == Link::Malformed {
                    <p role="status" class="muted">{"Der Code aus dem Link ist unvollständig oder ungültig. Bitte den Code von deinem Gerät hier eintippen."}</p>
                }
                {form}
                {confirmation}
                if let Some(message) = &*error { <p role="alert" class="error">{message}</p> }
                if let Some(message) = *outcome { <p role="status" class="muted">{message}</p> }
            </div>
        </section>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn link_code_is_read_and_removed_from_the_address() {
        let (link, clean) = read_link("http://localhost/profile?a=1&device_code=abcd-efgh#x");
        assert_eq!(link, Link::Code("ABCDEFGH".into()));
        assert_eq!(clean.as_deref(), Some("/profile?a=1#x"));

        let (link, clean) = read_link("http://localhost/profile?device_code=AB%3Cscript%3E");
        assert_eq!(link, Link::Malformed);
        assert_eq!(clean.as_deref(), Some("/profile"));

        // Not ASCII: must not reach the byte slices that split the code.
        assert_eq!(
            read_link("http://localhost/profile?device_code=%C3%84BCDEFG").0,
            Link::Malformed
        );
        assert_eq!(read_link("http://localhost/profile"), (Link::Absent, None));
    }

    #[test]
    fn code_and_time_formats() {
        assert_eq!(normalize(" abcd-ef gh"), "ABCDEFGH");
        assert_eq!(remaining_text(240_999.0), "4:00 min");
        assert_eq!(remaining_text(65_000.0), "1:05 min");
        assert_eq!(remaining_text(-5.0), "0:00 min");
    }
}
