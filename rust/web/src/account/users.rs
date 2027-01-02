use gloo_timers::callback::Timeout;
use serde_json::{Value, json};
use wasm_bindgen_futures::spawn_local;
use web_sys::HtmlSelectElement;
use yew::prelude::*;

use super::profile::Props;
use super::ui::{Field, Modal, close, date, failure, icon, length, refresh_user, role_badge, text};
use crate::api;

#[derive(Clone, PartialEq)]
enum Open {
    Create,
    Reset(Value),
    Delete(Value),
}

/// Ok is a success title, Err the server's message for a failed change.
type Notice = Result<String, String>;

fn user_path(user: &Value) -> String {
    format!("/users/{}", api::encode(text(user, "id")))
}

#[component(Users)]
pub fn users(props: &Props) -> Html {
    const LIMIT: usize = 100;
    let offset = use_state_eq(|| 0usize);
    let total = use_state_eq(|| 0usize);
    let users = use_state(|| None::<Value>);
    let error = use_state(|| None::<String>);
    let open = use_state(|| None::<Open>);
    let draft = use_state(Draft::default);
    let notice = use_state(|| None::<Notice>);
    let reload = use_state(|| 0u32);

    {
        let (users, error) = (users.clone(), error.clone());
        let (page, total) = (offset.clone(), total.clone());
        use_effect_with((*reload, *offset), move |&(_, start)| {
            let active = std::rc::Rc::new(std::cell::Cell::new(true));
            let running = active.clone();
            users.set(None);
            error.set(None);
            spawn_local(async move {
                let response = api::envelope(&format!("/users?limit={LIMIT}&offset={start}")).await;
                if !running.get() {
                    return;
                }
                match response {
                    Ok(mut result) => {
                        let count = result["meta"]["total"].as_u64().unwrap_or_default() as usize;
                        total.set(count);
                        if start > 0 && start >= count {
                            page.set(count.saturating_sub(1) / LIMIT * LIMIT);
                        } else {
                            users.set(Some(result["data"].take()));
                        }
                    }
                    Err(message) => error.set(Some(message)),
                }
            });
            move || active.set(false)
        });
    }
    {
        let notice = notice.clone();
        use_effect_with((*notice).clone(), move |shown| {
            let timer = shown.as_ref().map(|n| {
                Timeout::new(if n.is_ok() { 5000 } else { 8000 }, move || {
                    notice.set(None)
                })
            });
            move || drop(timer)
        });
    }

    // Runs after every successful change; own changes also concern the shell.
    let on_done = {
        let (notice, reload) = (notice.clone(), reload.clone());
        let own = props.user["id"].clone();
        Callback::from(move |(id, message): (Value, String)| {
            notice.set(Some(Ok(message)));
            if id == own {
                refresh_user();
            }
            // The time differs from any earlier value, also in a stale closure.
            reload.set(js_sys::Date::now() as u64 as u32);
        })
    };
    let change = |user: &Value, body: Value, message: String| {
        let (path, id) = (user_path(user), user["id"].clone());
        let (on_done, notice) = (on_done.clone(), notice.clone());
        Callback::from(move |_: MouseEvent| {
            let (path, id, body, message) =
                (path.clone(), id.clone(), body.clone(), message.clone());
            let (on_done, notice) = (on_done.clone(), notice.clone());
            spawn_local(async move {
                match api::request("PATCH", &path, Some(body)).await {
                    Ok(_) => on_done.emit((id, message)),
                    Err(message) => notice.set(Some(Err(message))),
                }
            });
        })
    };
    let show = |target: Open| {
        let open = open.clone();
        Callback::from(move |_: MouseEvent| open.set(Some(target.clone())))
    };
    let on_close = {
        let open = open.clone();
        Callback::from(move |()| open.set(None))
    };

    let row = |u: &Value| {
        let username = text(u, "username");
        let (admin, enabled) = (u["role"] == "admin", u["enabled"] == true);
        let toggle_role = change(
            u,
            json!({"role": if admin { "user" } else { "admin" }}),
            format!(
                "Rolle von \"{username}\" geändert zu {}.",
                if admin { "Benutzer" } else { "Administrator" }
            ),
        );
        let toggle_enabled = change(
            u,
            json!({"enabled": !enabled}),
            format!(
                "Benutzer \"{username}\" wurde {}.",
                if enabled { "deaktiviert" } else { "aktiviert" }
            ),
        );
        html! {
            <tr key={text(u, "id")}>
                <td>
                    <div class="account-name">
                        {match text(u, "display_name") { "" => username, name => name }.to_owned()}
                        if u["id"] == props.user["id"] { <span class="account-badge account-accent">{"Du"}</span> }
                    </div>
                    <div class="muted account-small">{format!("@{username}")}</div>
                </td>
                <td>{role_badge(u)}</td>
                <td>
                    if enabled {
                        <span class="account-badge account-ok">{"Aktiv"}</span>
                    } else {
                        <span class="account-badge account-off">{"Deaktiviert"}</span>
                    }
                </td>
                <td class="muted account-small">
                    {match text(u, "last_login_at") { "" => "Nie".into(), at => date(at, "short") }}
                </td>
                <td class="account-tools">
                    {tool(if admin { "Zu Benutzer herabstufen" } else { "Zu Admin befördern" }, "shield", "", toggle_role)}
                    {tool(
                        if enabled { "Benutzer deaktivieren" } else { "Benutzer aktivieren" },
                        if enabled { "user-x" } else { "user-check" },
                        if enabled { "account-warn" } else { "account-ok" },
                        toggle_enabled,
                    )}
                    {tool("Passwort zurücksetzen", "key", "", show(Open::Reset(u.clone())))}
                    {tool("Benutzer löschen", "trash", "account-risky", show(Open::Delete(u.clone())))}
                </td>
            </tr>
        }
    };
    let list = users
        .as_ref()
        .map(|u| u.as_array().map_or(&[][..], Vec::as_slice));
    let table = match list {
        None if error.is_some() => html! {},
        None => html! { <p class="muted account-empty">{"Benutzer werden geladen..."}</p> },
        Some([]) => html! { <p class="muted account-empty">{"Keine Benutzer gefunden."}</p> },
        Some(list) => html! {
            <div class="account-table">
                <table>
                    <thead>
                        <tr>
                            <th scope="col">{"Benutzer"}</th>
                            <th scope="col">{"Rolle"}</th>
                            <th scope="col">{"Status"}</th>
                            <th scope="col">{"Zuletzt aktiv"}</th>
                            <th scope="col" class="account-tools">{"Aktionen"}</th>
                        </tr>
                    </thead>
                    <tbody>{ for list.iter().map(row) }</tbody>
                </table>
            </div>
        },
    };
    let dialog = match (*open).clone() {
        None => html! {},
        Some(Open::Create) => html! { <CreateDialog {draft} {on_done} {on_close} /> },
        Some(Open::Reset(user)) => html! { <ResetDialog {user} {on_done} {on_close} /> },
        Some(Open::Delete(user)) => html! { <DeleteDialog {user} {on_done} {on_close} /> },
    };
    let dismiss = {
        let notice = notice.clone();
        move |_: MouseEvent| notice.set(None)
    };
    html! {
        <div class="account-users">
            <div class="account-head">
                <header>
                    <h1>{"Benutzerverwaltung"}</h1>
                    <p class="muted">{"Erstelle und verwalte Benutzerkonten, Rollen und Zugriffsrechte."}</p>
                </header>
                <button type="button" class="primary" aria-haspopup="dialog" onclick={show(Open::Create)}>{icon("plus")}{"Neuer Benutzer"}</button>
            </div>
            {failure(&error)}
            <section class="card" aria-labelledby="users-heading">
                <h2 id="users-heading">{"Benutzerliste"}</h2>
                <p class="muted">{"Alle im System registrierten Konten."}</p>
                {table}
                if *total>LIMIT {
                    <div class="account-head">
                        <button type="button" disabled={*offset==0} onclick={let page=offset.clone(); move |_|page.set(page.saturating_sub(LIMIT))}>{"Vorherige Seite"}</button>
                        <span role="status">{format!("{}–{} von {}",*offset+1,(*offset+LIMIT).min(*total),*total)}</span>
                        <button type="button" disabled={*offset+LIMIT>=*total} onclick={let page=offset.clone(); move |_|page.set(*page+LIMIT)}>{"Nächste Seite"}</button>
                    </div>
                }
            </section>
            {dialog}
            <div class="account-notices" role="region" aria-label="Meldungen" aria-live="polite">
                if let Some(shown) = &*notice {
                    <div class="account-notice">
                        {match shown {
                            Ok(message) => html! { <p class="account-ok">{icon("check")}<span>{message}</span></p> },
                            Err(message) => html! { <p role="alert"><strong>{"Änderung nicht gespeichert"}</strong><span class="muted">{message}</span></p> },
                        }}
                        <button type="button" class="account-ghost" aria-label="Meldung schließen" onclick={dismiss}>{icon("x")}</button>
                    </div>
                }
            </div>
        </div>
    }
}

fn tool(
    title: &'static str,
    name: &str,
    class: &'static str,
    onclick: Callback<MouseEvent>,
) -> Html {
    html! {
        <button type="button" class={classes!("account-ghost", class)} {title} aria-label={title} {onclick}>{icon(name)}</button>
    }
}

/// Lives in the page, so closing the dialog by accident keeps the entries.
#[derive(Clone, PartialEq, Default)]
struct Draft {
    username: String,
    display_name: String,
    password: String,
    admin: bool,
}

#[derive(Properties, PartialEq)]
struct CreateProps {
    draft: UseStateHandle<Draft>,
    on_done: Callback<(Value, String)>,
    on_close: Callback<()>,
}

#[component(CreateDialog)]
fn create_dialog(props: &CreateProps) -> Html {
    let dialog = use_node_ref();
    let busy = use_state(|| false);
    let error = use_state(|| None::<String>);
    let draft = &props.draft;

    let onsubmit = {
        let (dialog, busy, error) = (dialog.clone(), busy.clone(), error.clone());
        let (draft, on_done) = (draft.clone(), props.on_done.clone());
        move |e: SubmitEvent| {
            e.prevent_default();
            if *busy {
                return;
            }
            let username = draft.username.trim().to_owned();
            if username.is_empty() {
                error.set(Some("Benutzername ist erforderlich.".into()));
                return;
            }
            if length(&draft.password) < 8 {
                error.set(Some("Passwort muss mindestens 8 Zeichen lang sein.".into()));
                return;
            }
            let mut body = json!({
                "username": username,
                "password": draft.password,
                "role": if draft.admin { "admin" } else { "user" },
            });
            if !draft.display_name.trim().is_empty() {
                body["display_name"] = draft.display_name.trim().into();
            }
            error.set(None);
            busy.set(true);
            let (dialog, busy, error) = (dialog.clone(), busy.clone(), error.clone());
            let (draft, on_done) = (draft.clone(), on_done.clone());
            spawn_local(async move {
                match api::request("POST", "/users", Some(body)).await {
                    Ok(_) => {
                        draft.set(Draft::default());
                        close(&dialog);
                        let message = format!("Benutzer \"{username}\" erfolgreich erstellt.");
                        on_done.emit((Value::Null, message));
                    }
                    Err(message) => error.set(Some(message)),
                }
                busy.set(false);
            });
        }
    };
    let edit = |apply: fn(&mut Draft, String)| {
        let draft = draft.clone();
        Callback::from(move |value: String| {
            let mut next = (*draft).clone();
            apply(&mut next, value);
            draft.set(next);
        })
    };
    let on_role = edit(|d, v| d.admin = v == "admin");
    let onchange = move |e: Event| {
        on_role.emit(e.target_unchecked_into::<HtmlSelectElement>().value());
    };
    let cancel = {
        let dialog = dialog.clone();
        move |_: MouseEvent| close(&dialog)
    };
    html! {
        <Modal {dialog} title="Neuen Benutzer erstellen" description={html! {"Erstelle ein neues lokales Benutzerkonto mit festgelegter Rolle."}} on_close={props.on_close.clone()}>
            <form {onsubmit}>
                {failure(&error)}
                <Field id="create-username" label="Benutzername" placeholder="z. B. johndoe" autocomplete="off" required={true} value={draft.username.clone()} on_change={edit(|d, v| d.username = v)} disabled={*busy} />
                <Field id="create-display-name" label="Anzeigename (optional)" placeholder="z. B. John Doe" autocomplete="off" value={draft.display_name.clone()} on_change={edit(|d, v| d.display_name = v)} disabled={*busy} />
                <Field id="create-password" label="Initiales Passwort" placeholder="Mindestens 8 Zeichen" kind="password" autocomplete="new-password" required={true} value={draft.password.clone()} on_change={edit(|d, v| d.password = v)} disabled={*busy} />
                <div class="account-field">
                    <label for="create-role">{"Rolle"}</label>
                    <select id="create-role" disabled={*busy} {onchange}>
                        <option value="user" selected={!draft.admin}>{"Benutzer (Standard)"}</option>
                        <option value="admin" selected={draft.admin}>{"Administrator (Voller Zugriff)"}</option>
                    </select>
                </div>
                <div class="account-dialog-actions">
                    <button type="button" disabled={*busy} onclick={cancel}>{"Abbrechen"}</button>
                    <button type="submit" class="primary" disabled={*busy}>{if *busy { "Wird erstellt..." } else { "Benutzer anlegen" }}</button>
                </div>
            </form>
        </Modal>
    }
}

#[derive(Properties, PartialEq)]
struct TargetProps {
    user: Value,
    on_done: Callback<(Value, String)>,
    on_close: Callback<()>,
}

#[component(ResetDialog)]
fn reset_dialog(props: &TargetProps) -> Html {
    let dialog = use_node_ref();
    let password = use_state(String::new);
    let busy = use_state(|| false);
    let error = use_state(|| None::<String>);

    let onsubmit = {
        let (dialog, password, busy, error) = (
            dialog.clone(),
            password.clone(),
            busy.clone(),
            error.clone(),
        );
        let (user, on_done) = (props.user.clone(), props.on_done.clone());
        move |e: SubmitEvent| {
            e.prevent_default();
            if *busy {
                return;
            }
            if length(&password) < 8 {
                error.set(Some(
                    "Das neue Passwort muss mindestens 8 Zeichen lang sein.".into(),
                ));
                return;
            }
            error.set(None);
            busy.set(true);
            let body = json!({"password": *password});
            let (dialog, busy, error) = (dialog.clone(), busy.clone(), error.clone());
            let (user, on_done) = (user.clone(), on_done.clone());
            spawn_local(async move {
                let path = format!("{}/reset-password", user_path(&user));
                match api::request("POST", &path, Some(body)).await {
                    Ok(_) => {
                        close(&dialog);
                        let name = text(&user, "username");
                        let message = format!("Passwort für \"{name}\" erfolgreich zurückgesetzt.");
                        on_done.emit((user["id"].clone(), message));
                    }
                    Err(message) => error.set(Some(message)),
                }
                busy.set(false);
            });
        }
    };
    let on_change = {
        let password = password.clone();
        move |value| password.set(value)
    };
    let cancel = {
        let dialog = dialog.clone();
        move |_: MouseEvent| close(&dialog)
    };
    let description = html! {
        {format!("Setze das Passwort für {} zurück. Alle bestehenden Sitzungen dieses Benutzers werden sofort widerrufen.", text(&props.user, "username"))}
    };
    html! {
        <Modal {dialog} title="Passwort zurücksetzen" {description} on_close={props.on_close.clone()}>
            <form {onsubmit}>
                {failure(&error)}
                <Field id="reset-new-password" label="Neues Passwort" placeholder="Mindestens 8 Zeichen" kind="password" autocomplete="new-password" required={true} value={(*password).clone()} {on_change} disabled={*busy} />
                <div class="account-dialog-actions">
                    <button type="button" disabled={*busy} onclick={cancel}>{"Abbrechen"}</button>
                    <button type="submit" class="primary" disabled={*busy}>{if *busy { "Wird zurückgesetzt..." } else { "Passwort zurücksetzen" }}</button>
                </div>
            </form>
        </Modal>
    }
}

#[component(DeleteDialog)]
fn delete_dialog(props: &TargetProps) -> Html {
    let dialog = use_node_ref();
    let busy = use_state(|| false);
    let error = use_state(|| None::<String>);

    let confirm = {
        let (dialog, busy, error) = (dialog.clone(), busy.clone(), error.clone());
        let (user, on_done) = (props.user.clone(), props.on_done.clone());
        move |_: MouseEvent| {
            if *busy {
                return;
            }
            error.set(None);
            busy.set(true);
            let (dialog, busy, error) = (dialog.clone(), busy.clone(), error.clone());
            let (user, on_done) = (user.clone(), on_done.clone());
            spawn_local(async move {
                match api::request("DELETE", &user_path(&user), None).await {
                    Ok(_) => {
                        close(&dialog);
                        let name = text(&user, "username");
                        let message = format!("Benutzer \"{name}\" erfolgreich gelöscht.");
                        on_done.emit((user["id"].clone(), message));
                    }
                    Err(message) => error.set(Some(message)),
                }
                busy.set(false);
            });
        }
    };
    let cancel = {
        let dialog = dialog.clone();
        move |_: MouseEvent| close(&dialog)
    };
    let description = html! {
        <>
            {"Möchtest du das Benutzerkonto von "}
            <strong>{text(&props.user, "username").to_owned()}</strong>
            {" wirklich unwiderruflich löschen? Alle Sitzungen dieses Kontos werden sofort beendet."}
        </>
    };
    html! {
        <Modal {dialog} title="Benutzer löschen" {description} on_close={props.on_close.clone()}>
            {failure(&error)}
            <div class="account-dialog-actions">
                <button type="button" disabled={*busy} onclick={cancel}>{"Abbrechen"}</button>
                <button type="button" class="danger" disabled={*busy} onclick={confirm}>{if *busy { "Wird gelöscht..." } else { "Benutzer unwiderruflich löschen" }}</button>
            </div>
        </Modal>
    }
}
