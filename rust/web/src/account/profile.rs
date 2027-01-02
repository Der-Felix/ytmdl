use serde_json::{Value, json};
use wasm_bindgen_futures::spawn_local;
use yew::prelude::*;

use super::device::DevicePairing;
use super::ui::{Field, date, failure, icon, length, refresh_user, role_badge, success, text};
use crate::api;

#[derive(Properties, PartialEq)]
pub struct Props {
    pub user: Value,
}

#[component(Profile)]
pub fn profile(props: &Props) -> Html {
    // Bumped after a password change, which ends the other sessions.
    let version = use_state(|| 0u32);
    let on_changed = {
        let version = version.clone();
        move |()| version.set(*version + 1)
    };
    html! {
        <div class="account-profile">
            <header>
                <h1>{"Profil & Sicherheit"}</h1>
                <p class="muted">{"Verwalte deine Kontoeinstellungen, Passwort und aktive Sitzungen."}</p>
            </header>
            <Details user={props.user.clone()} />
            <Password {on_changed} />
            <DevicePairing />
            <Sessions version={*version} />
        </div>
    }
}

#[component(Details)]
fn details(props: &Props) -> Html {
    let name = use_state(|| text(&props.user, "display_name").to_owned());
    let saving = use_state(|| false);
    let error = use_state(|| None::<String>);
    let done = use_state(|| None::<String>);

    let onsubmit = {
        let (name, saving, error, done) =
            (name.clone(), saving.clone(), error.clone(), done.clone());
        move |e: SubmitEvent| {
            e.prevent_default();
            if *saving {
                return;
            }
            error.set(None);
            done.set(None);
            saving.set(true);
            let body = json!({"display_name": name.trim()});
            let (saving, error, done) = (saving.clone(), error.clone(), done.clone());
            spawn_local(async move {
                match api::request("PATCH", "/profile", Some(body)).await {
                    Ok(_) => {
                        done.set(Some("Anzeigename erfolgreich gespeichert.".into()));
                        refresh_user();
                    }
                    Err(message) => error.set(Some(message)),
                }
                saving.set(false);
            });
        }
    };
    let on_change = {
        let name = name.clone();
        move |value| name.set(value)
    };
    html! {
        <section aria-labelledby="profile-heading">
            <h2 id="profile-heading">{"Kontoinformationen"}</h2>
            <p class="muted">{"Dein Benutzerkonto und Anzeigename."}</p>
            <div class="card">
                <form {onsubmit}>
                    {failure(&error)}
                    {success(&done)}
                    <div class="account-field">
                        <label for="profile-username">{"Benutzername"}</label>
                        <div class="row">
                            <input id="profile-username" value={text(&props.user, "username").to_owned()} disabled={true} />
                            {role_badge(&props.user)}
                        </div>
                    </div>
                    <Field id="display-name" label="Anzeigename" placeholder="Anzeigename" value={(*name).clone()} {on_change} disabled={*saving} />
                    <button type="submit" class="primary" disabled={*saving}>
                        {icon("save")}
                        {if *saving { "Wird gespeichert..." } else { "Anzeigename speichern" }}
                    </button>
                </form>
            </div>
        </section>
    }
}

#[derive(Properties, PartialEq)]
struct PasswordProps {
    on_changed: Callback<()>,
}

fn password_problem(current: &str, new: &str, confirm: &str) -> Option<&'static str> {
    if current.is_empty() {
        Some("Bitte gib dein aktuelles Passwort ein.")
    } else if length(new) < 8 {
        Some("Das neue Passwort muss mindestens 8 Zeichen lang sein.")
    } else if new != confirm {
        Some("Die Passwörter stimmen nicht überein.")
    } else {
        None
    }
}

#[component(Password)]
fn password(props: &PasswordProps) -> Html {
    let current = use_state(String::new);
    let new = use_state(String::new);
    let confirm = use_state(String::new);
    let saving = use_state(|| false);
    let error = use_state(|| None::<String>);
    let done = use_state(|| None::<String>);

    let onsubmit = {
        let (current, new, confirm) = (current.clone(), new.clone(), confirm.clone());
        let (saving, error, done) = (saving.clone(), error.clone(), done.clone());
        let on_changed = props.on_changed.clone();
        move |e: SubmitEvent| {
            e.prevent_default();
            if *saving {
                return;
            }
            done.set(None);
            let problem = password_problem(&current, &new, &confirm);
            error.set(problem.map(String::from));
            if problem.is_some() {
                return;
            }
            saving.set(true);
            let body = json!({"current_password": *current, "new_password": *new});
            let fields = [current.clone(), new.clone(), confirm.clone()];
            let (saving, error, done) = (saving.clone(), error.clone(), done.clone());
            let on_changed = on_changed.clone();
            spawn_local(async move {
                match api::request("POST", "/profile/password", Some(body)).await {
                    Ok(_) => {
                        done.set(Some(
                            "Passwort geändert. Alle anderen Sitzungen wurden abgemeldet.".into(),
                        ));
                        for field in fields {
                            field.set(String::new());
                        }
                        on_changed.emit(());
                    }
                    Err(message) => error.set(Some(message)),
                }
                saving.set(false);
            });
        }
    };
    let input = |id, label, placeholder, autocomplete, state: &UseStateHandle<String>| {
        let on_change = {
            let state = state.clone();
            move |value| state.set(value)
        };
        html! {
            <Field {id} {label} {placeholder} {autocomplete} kind="password" required={true} value={(**state).clone()} {on_change} disabled={*saving} />
        }
    };
    html! {
        <section aria-labelledby="password-heading">
            <h2 id="password-heading">{"Passwort ändern"}</h2>
            <p class="muted">{"Beim Ändern des Passworts werden alle anderen Sitzungen automatisch beendet."}</p>
            <div class="card">
                <form {onsubmit}>
                    {failure(&error)}
                    {success(&done)}
                    {input("current-password", "Aktuelles Passwort", "", "current-password", &current)}
                    {input("new-password", "Neues Passwort", "Mindestens 8 Zeichen", "new-password", &new)}
                    {input("confirm-new-password", "Neues Passwort bestätigen", "Neues Passwort wiederholen", "new-password", &confirm)}
                    <button type="submit" class="primary" disabled={*saving}>
                        {icon("key")}
                        {if *saving { "Wird geändert..." } else { "Passwort aktualisieren" }}
                    </button>
                </form>
            </div>
        </section>
    }
}

#[derive(Properties, PartialEq)]
struct SessionsProps {
    version: u32,
}

#[component(Sessions)]
fn sessions(props: &SessionsProps) -> Html {
    let sessions = use_state(|| None::<Value>);
    let busy = use_state(|| false);
    let error = use_state(|| None::<String>);
    let done = use_state(|| None::<String>);
    let reload = use_state(|| 0u32);

    {
        let (sessions, error) = (sessions.clone(), error.clone());
        use_effect_with((props.version, *reload), move |_| {
            spawn_local(async move {
                match api::get("/profile/sessions").await {
                    Ok(list) => sessions.set(Some(list)),
                    Err(message) => error.set(Some(message)),
                }
            });
        });
    }

    // None ends all other sessions.
    let revoke = {
        let (busy, error, done, reload) =
            (busy.clone(), error.clone(), done.clone(), reload.clone());
        move |session: Option<&Value>| {
            let (method, path, current) = match session {
                Some(s) => (
                    "DELETE",
                    format!("/profile/sessions/{}", api::encode(text(s, "id"))),
                    s["is_current"] == true,
                ),
                None => ("POST", "/profile/sessions/revoke-others".into(), false),
            };
            let message = if session.is_some() {
                "Sitzung erfolgreich abgemeldet."
            } else {
                "Alle anderen Sitzungen wurden erfolgreich abgemeldet."
            };
            let (busy, error, done, reload) =
                (busy.clone(), error.clone(), done.clone(), reload.clone());
            Callback::from(move |_: MouseEvent| {
                if *busy {
                    return;
                }
                busy.set(true);
                error.set(None);
                done.set(None);
                let path = path.clone();
                let (busy, error, done, reload) =
                    (busy.clone(), error.clone(), done.clone(), reload.clone());
                spawn_local(async move {
                    match api::request(method, &path, None).await {
                        Ok(_) if current => refresh_user(),
                        Ok(_) => {
                            done.set(Some(message.into()));
                            reload.set(*reload + 1);
                        }
                        Err(message) => error.set(Some(message)),
                    }
                    busy.set(false);
                });
            })
        }
    };

    let list = sessions
        .as_ref()
        .map(|s| s.as_array().map_or(&[][..], Vec::as_slice));
    let body = match list {
        None if error.is_some() => html! {},
        None => html! { <p class="muted account-empty">{"Sitzungen werden geladen..."}</p> },
        Some([]) => {
            html! { <p class="muted account-empty">{"Keine aktiven Sitzungen gefunden."}</p> }
        }
        Some(list) => html! {
            <ul class="account-sessions">
                { for list.iter().map(|s| session_row(s, *busy, revoke(Some(s)))) }
            </ul>
        },
    };
    html! {
        <section aria-labelledby="sessions-heading">
            <div class="account-head">
                <div>
                    <h2 id="sessions-heading">{"Aktive Sitzungen"}</h2>
                    <p class="muted">{"Übersicht aller angemeldeten Geräte und Browser."}</p>
                </div>
                if list.is_some_and(|l| l.len() > 1) {
                    <button type="button" class="danger" disabled={*busy} onclick={revoke(None)}>
                        {icon("log-out")}{"Andere Sitzungen beenden"}
                    </button>
                }
            </div>
            <div class="card">
                {failure(&error)}
                {success(&done)}
                {body}
            </div>
        </section>
    }
}

fn session_row(s: &Value, busy: bool, onclick: Callback<MouseEvent>) -> Html {
    let or = |key, fallback: &'static str| match text(s, key) {
        "" => fallback.to_owned(),
        value => value.to_owned(),
    };
    let current = s["is_current"] == true;
    html! {
        <li key={text(s, "id")}>
            <div>
                <div class="account-session-name">
                    {icon("laptop")}
                    <span>{or("user_agent", "Unbekannter Browser / Client")}</span>
                    if current { <span class="account-badge account-accent">{"Diese Sitzung"}</span> }
                </div>
                <div class="muted account-facts">
                    <span>{format!("IP: {}", or("ip_address", "Unbekannt"))}</span>
                    <span>{format!("Zuletzt aktiv: {}", date(text(s, "last_seen_at"), "short"))}</span>
                    <span>{format!("Erstellt: {}", date(text(s, "created_at"), "short"))}</span>
                </div>
            </div>
            <button type="button" class="account-ghost account-risky" disabled={busy} {onclick}>
                {icon("trash")}{if current { "Abmelden" } else { "Beenden" }}
            </button>
        </li>
    }
}

#[cfg(test)]
mod tests {
    use super::password_problem;

    #[test]
    fn password_rules() {
        assert!(
            password_problem("", "12345678", "12345678")
                .unwrap()
                .contains("aktuelles")
        );
        assert!(
            password_problem("x", "1234567", "1234567")
                .unwrap()
                .contains("8 Zeichen")
        );
        assert!(
            password_problem("x", "12345678", "12345679")
                .unwrap()
                .contains("überein")
        );
        assert_eq!(password_problem("x", "12345678", "12345678"), None);
    }
}
