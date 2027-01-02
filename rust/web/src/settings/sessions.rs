//! YouTube media sessions. Cookie files go straight to the server; only the leading comment
//! lines are read here to prefill the account label, and only that label is shown.
use super::http::{ApiError, Body, call, send};
use super::ui::{
    Dialog, Notice, badge, click, flag, items, region, relative, text, until, use_load,
};
use crate::api::encode;
use gloo_net::http::Method;
use serde_json::{Value, json};
use std::rc::Rc;
use yew::prelude::*;

const MAX_ACCOUNT: usize = 254;
const IN_USE: &str = "Die Session wird gerade für einen Download verwendet. Versuche es nach Abschluss des Downloads erneut.";
const ACCOUNT_HINT: &str = "Nur eine Beschriftung, damit du die Sessions auseinanderhältst. YTMDL prüft sie nicht und fragt Google nicht danach.";

// ----------------------------------------------------------------- texts

fn is_legacy(session: &Value) -> bool {
    text(session, "id").starts_with("legacy:")
}

/// What the last probe found, for categories that leave the health unknown.
fn probe_failure(category: &str) -> Option<(&'static str, &'static str)> {
    match category {
        "NO_USABLE_AUDIO_FORMATS" | "TOOL_EXTRACTION_BROKEN" | "TRACK_NOT_FOUND" => Some((
            "Keine Tonspuren",
            "Der Test erreichte YouTube, bekam aber keine Tonspur. Meist kann yt-dlp die Player-Prüfung von YouTube nicht lösen; die Session ist nicht schuld. Hilft meist ein Update des Servers.",
        )),
        "EMPTY_METADATA" => Some((
            "Keine Metadaten",
            "Der Test bekam von YouTube keine Metadaten zurück. Prüfe die Session später erneut.",
        )),
        _ => None,
    }
}

fn health(session: &Value) -> (&'static str, &'static str) {
    if !flag(session, "has_credentials") {
        return ("bad", "Cookies fehlen");
    }
    match text(session, "health_status") {
        "healthy" => ("good", "Bereit"),
        "rate_limited" => ("warning", "Rate-Limit"),
        "bot_challenge" => ("bad", "Bot-Prüfung erforderlich"),
        "auth_failed" => ("bad", "Anmeldung erforderlich"),
        "cooldown" => ("warning", "Abkühlphase / Pause"),
        _ => match probe_failure(text(session, "last_probe_failure")) {
            Some((label, _)) => ("warning", label),
            // A passed test is not a verified download, so not "Bereit" yet.
            None if flag(session, "last_probe_ok") => ("", "Test bestanden"),
            None => ("", "Ungeprüft"),
        },
    }
}

fn health_explanation(status: &str) -> Option<&'static str> {
    match status {
        "rate_limited" => Some(
            "YouTube begrenzt diese Session derzeit. YTMDL verwendet sie bis zum Ende der Abkühlzeit nicht.",
        ),
        "bot_challenge" => Some(
            "YouTube verlangt eine Prüfung im Browser. Prüfe die Browser-Sitzung und lade bei Bedarf neue Cookies hoch. Eine laufende Schutzpause bleibt dabei erhalten.",
        ),
        "auth_failed" => Some("Die Anmeldung dieser Session ist nicht mehr gültig."),
        _ => None,
    }
}

fn explanation(session: &Value) -> Option<&'static str> {
    let status = text(session, "health_status");
    health_explanation(status).or_else(|| {
        if !matches!(status, "" | "unknown") {
            return None;
        }
        probe_failure(text(session, "last_probe_failure")).map(|(_, explanation)| explanation).or(flag(session, "last_probe_ok")
            .then_some("Anmeldung und Tonspuren geprüft. Wird nach dem ersten erfolgreichen Download als bereit geführt."))
    })
}

/// The tone and label of the whole family, and how many enabled sessions are ready.
fn family(sessions: &[Value]) -> (&'static str, &'static str, usize) {
    let enabled = sessions
        .iter()
        .filter(|session| flag(session, "enabled"))
        .count();
    let ready = sessions
        .iter()
        .filter(|s| {
            flag(s, "enabled")
                && flag(s, "has_credentials")
                && text(s, "health_status") == "healthy"
        })
        .count();
    let (tone, label) = match (sessions.len(), enabled, ready) {
        (0, _, _) => ("", "Anonymer Modus"),
        (_, 0, _) => ("", "Deaktiviert"),
        (_, _, 0) => ("bad", "Nicht betriebsbereit"),
        (_, enabled, ready) if enabled == ready => ("good", "Betriebsbereit"),
        _ => ("warning", "Eingeschränkt"),
    };
    (tone, label, ready)
}

fn names_size_limit(message: &str) -> bool {
    ["limit", "too large", "exceeds"]
        .iter()
        .any(|word| message.contains(word))
        || message
            .match_indices("mb")
            .chain(message.match_indices("mib"))
            .any(|(at, _)| {
                message[..at]
                    .trim_end()
                    .ends_with(|c: char| c.is_ascii_digit())
            })
}

fn explain(error: &ApiError) -> String {
    match error.code.as_str() {
        "SESSION_IN_USE" => IN_USE.into(),
        "SESSION_RATE_LIMITED" | "RATE_LIMITED" | "PROVIDER_RATE_LIMITED" => {
            "YouTube begrenzt diese Session derzeit. YTMDL verwendet sie bis zum Ende der Abkühlzeit nicht.".into()
        }
        "SESSION_BOT_CHALLENGE" => "Diese YouTube-Session muss erneuert werden. Exportiere neue Cookies aus einer funktionierenden Browser-Sitzung.".into(),
        "SESSION_AUTH_FAILED" => "Die Anmeldung dieser Session ist nicht mehr gültig.".into(),
        "SESSION_NOT_FOUND" => "Die angeforderte Session wurde nicht gefunden.".into(),
        "FORBIDDEN" | "UNAUTHENTICATED" => "Für diese Aktion sind Administratorrechte erforderlich.".into(),
        "CSRF_INVALID" => "Die Sitzung ist abgelaufen oder das Sicherheits-Token ist ungültig. Bitte lade die Seite neu.".into(),
        "INVALID_REQUEST" => {
            let message = error.message.to_lowercase();
            if message.contains("session account") {
                format!("Das Konto darf höchstens {MAX_ACCOUNT} Zeichen lang sein und keine Steuerzeichen enthalten.")
            } else if message.contains("session name must not be empty") {
                "Bitte gib einen Namen für die Session ein.".into()
            } else if names_size_limit(&message) {
                "Die Cookie-Datei überschreitet das Limit von 25 MB.".into()
            } else if ["netscape", "malformed", "format", "cookie"].iter().any(|word| message.contains(word)) {
                "Die Cookie-Datei ist ungültig oder entspricht nicht dem Netscape-Format.".into()
            } else {
                error.message.clone()
            }
        }
        _ if error.status == 409 => IN_USE.into(),
        _ => error.message.clone(),
    }
}

// --------------------------------------------------------------- account

fn account_error(value: &str) -> Option<String> {
    let value = value.trim();
    if value.chars().count() > MAX_ACCOUNT {
        return Some(format!(
            "Das Konto darf höchstens {MAX_ACCOUNT} Zeichen lang sein."
        ));
    }
    value
        .contains(char::is_control)
        .then(|| "Das Konto darf keine Zeilenumbrüche oder Steuerzeichen enthalten.".into())
}

/// The `# YTMDL-Account: …` line in the leading comment block, as the server reads it.
/// `#HttpOnly_` lines are cookie records and end the block.
fn account_from_cookies(source: &str) -> String {
    for line in source
        .trim_start_matches('\u{feff}')
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
    {
        let Some(comment) = line
            .strip_prefix('#')
            .filter(|_| !line.starts_with("#HttpOnly_"))
        else {
            break;
        };
        if let Some((key, value)) = comment.split_once(':')
            && key.trim().eq_ignore_ascii_case("ytmdl-account")
        {
            let value = value.trim();
            return if account_error(value).is_none() {
                value.into()
            } else {
                String::new()
            };
        }
    }
    String::new()
}

async fn read_account(file: &web_sys::File) -> String {
    let Ok(head) = file.slice_with_i32_and_i32(0, 8 * 1024) else {
        return String::new();
    };
    let head = wasm_bindgen_futures::JsFuture::from(head.text())
        .await
        .ok()
        .and_then(|text| text.as_string());
    account_from_cookies(&head.unwrap_or_default())
}

/// The account field of an upload: typed by the user, or taken from the chosen file as long as
/// the user typed nothing. A reducer, so a slow file read never overwrites later typing.
#[derive(Clone, Default, PartialEq)]
struct Account {
    initial: String,
    value: String,
    from_file: bool,
    edited: bool,
}
enum Change {
    Typed(String),
    File(String),
}
impl Account {
    fn new(initial: &str) -> Self {
        Self {
            initial: initial.into(),
            value: initial.into(),
            ..Default::default()
        }
    }
    /// An untouched empty field sends nothing, which leaves the label to the file;
    /// a cleared one sends an empty value, which wins over the file.
    fn upload(&self) -> Option<&str> {
        let value = self.value.trim();
        (self.edited || !value.is_empty()).then_some(value)
    }
}
impl Reducible for Account {
    type Action = Change;
    fn reduce(self: Rc<Self>, change: Change) -> Rc<Self> {
        let mut next = (*self).clone();
        match change {
            Change::Typed(value) => {
                (next.value, next.from_file, next.edited) = (value, false, true)
            }
            Change::File(_) if self.edited => return self,
            Change::File(found) if !found.is_empty() => {
                (next.value, next.from_file) = (found, true)
            }
            // The previous file named an account, this one does not.
            Change::File(_) if self.from_file => {
                (next.value, next.from_file) = (self.initial.clone(), false)
            }
            Change::File(_) => return self,
        }
        next.into()
    }
}

fn account_field(value: &str, from_file: bool, oninput: Callback<String>) -> Html {
    html! {
        <label class="st-field">
            <span>{"Konto (E-Mail) · optional"}</span>
            <input type="text" inputmode="email" autocomplete="off" spellcheck="false" maxlength={MAX_ACCOUNT.to_string()}
                value={value.to_owned()} placeholder="z. B. konto@example.com" oninput={typed(oninput)} />
            <small class="muted">{if from_file { "Aus der Cookie-Datei übernommen. " } else { "" }}{ACCOUNT_HINT}</small>
        </label>
    }
}

fn typed(callback: Callback<String>) -> Callback<InputEvent> {
    callback.reform(|event: InputEvent| {
        event
            .target_unchecked_into::<web_sys::HtmlInputElement>()
            .value()
    })
}

// ----------------------------------------------------------------- panel

#[derive(Clone, PartialEq)]
enum Open {
    Add,
    Cookies(Value),
    Edit(Value),
    Delete(Value),
}

#[component]
pub fn Sessions() -> Html {
    let (loaded, reload) = use_load("/admin/media-sessions".into(), true);
    let result = use_state(|| None::<Notice>);
    let open = use_state(|| None::<Open>);
    // One shared clock for the cooldown countdowns.
    let now = use_state(js_sys::Date::now);
    {
        let now = now.clone();
        use_effect_with((), move |()| {
            let timer =
                gloo_timers::callback::Interval::new(15_000, move || now.set(js_sys::Date::now()));
            move || drop(timer)
        });
    }
    {
        let handle = result.clone();
        use_effect_with((*result).clone(), move |shown| {
            let timer = shown
                .is_some()
                .then(|| gloo_timers::callback::Timeout::new(6000, move || handle.set(None)));
            move || drop(timer)
        });
    }
    let show = {
        let open = open.clone();
        Callback::from(move |dialog: Open| open.set(Some(dialog)))
    };
    let close = {
        let open = open.clone();
        Callback::from(move |()| open.set(None))
    };
    let notify = {
        let result = result.clone();
        Callback::from(move |notice: Option<Notice>| result.set(notice))
    };
    let done = {
        let (close, notify, reload) = (close.clone(), notify.clone(), reload.clone());
        Callback::from(move |message: String| {
            close.emit(());
            reload.emit(());
            notify.emit(Notice::new("good", message));
        })
    };
    let add = click(show.reform(|()| Open::Add));
    html! {
        <>
            <div class="card">
                { region(&loaded, "YouTube-Sessions werden geladen", &reload, |data| {
                    let sessions = items(data);
                    let (tone, label, ready) = family(sessions);
                    html! {
                        <>
                            <div class="row">
                                <h3>{"YouTube"}</h3>{ badge("", "Audioquelle") }{ badge(tone, label) }
                                <button type="button" class="primary st-end" onclick={add}>{"Session hinzufügen"}</button>
                            </div>
                            <p class="muted">
                                {"Suche: YouTube Music → YouTube Fallback · "}
                                {if sessions.is_empty() { "Standardmäßig anonymer Modus aktiv".into() } else { format!("{ready} bereit / {} eingerichtet", sessions.len()) }}
                            </p>
                            if sessions.is_empty() {
                                <div class="st-empty">
                                    <strong>{"Keine YouTube-Session eingerichtet"}</strong>
                                    <p class="muted">{"YTMDL greift standardmäßig anonym auf YouTube zu. Für höhere Zuverlässigkeit und unterbrechungsfreie Downloads können YouTube-Sitzungen mit Cookies hinterlegt werden."}</p>
                                </div>
                            }
                            <ul class="st-plain st-list">
                                { for sessions.iter().map(|session| html! {
                                    <Row key={text(session, "id").to_owned()} session={session.clone()} now={*now}
                                        show={show.clone()} notify={notify.clone()} reload={reload.clone()} />
                                }) }
                            </ul>
                        </>
                    }
                }) }
                if let Some(shown) = &*result {
                    <div role="status" aria-live="polite" class={classes!("st-note", "row", shown.tone)}>
                        <span>{&shown.message}</span>
                        <button type="button" class="st-end" aria-label="Hinweis schließen" onclick={click(notify.reform(|()| None))}>{"✕"}</button>
                    </div>
                }
            </div>
            { match (*open).clone() {
                None => Html::default(),
                Some(Open::Add) => html! { <Upload session={None::<Value>} {done} {close} created={reload} /> },
                Some(Open::Cookies(session)) => html! { <Upload {session} {done} {close} created={reload} /> },
                Some(Open::Edit(session)) => html! { <Edit {session} {done} {close} /> },
                Some(Open::Delete(session)) => html! { <Delete {session} {done} {close} /> },
            } }
        </>
    }
}

#[derive(Properties, PartialEq)]
struct RowProps {
    session: Value,
    now: f64,
    show: Callback<Open>,
    notify: Callback<Option<Notice>>,
    reload: Callback<()>,
}

fn probe_notice(name: &str, answer: &Value) -> Option<Notice> {
    let (probe, session) = (&answer["probe"], &answer["session"]);
    let status = text(session, "health_status");
    if text(probe, "status") != "healthy" {
        let reason = health_explanation(text(probe, "status"))
            .or(explanation(session))
            .unwrap_or(health(session).1);
        return Notice::new("warning", format!("Session-Test für \"{name}\": {reason}"));
    }
    if status == "healthy" {
        Notice::new(
            "good",
            format!("Session-Test für \"{name}\" erfolgreich: Bereit."),
        )
    } else if status == "unknown" && flag(session, "last_probe_ok") {
        Notice::new(
            "good",
            format!(
                "Session-Test für \"{name}\" bestanden. Die Session gilt als bereit, sobald ihr erster Download geklappt hat."
            ),
        )
    } else {
        Notice::new(
            "warning",
            format!("Session-Test für \"{name}\": Metadaten erreichbar, Medienstatus unbestätigt."),
        )
    }
}

#[component]
fn Row(props: &RowProps) -> Html {
    let session = &props.session;
    let busy = use_state(|| None::<&'static str>);
    let name = text(session, "name").to_owned();
    let legacy = is_legacy(session);
    let enabled = flag(session, "enabled");
    let path = format!("/admin/media-sessions/{}", encode(text(session, "id")));
    let run = {
        let (busy, notify, reload, name) = (
            busy.clone(),
            props.notify.clone(),
            props.reload.clone(),
            name.clone(),
        );
        move |probe: bool| {
            if busy.is_some() {
                return;
            }
            let (busy, notify, reload, name) =
                (busy.clone(), notify.clone(), reload.clone(), name.clone());
            let path = path.clone();
            busy.set(Some(if probe { "probe" } else { "toggle" }));
            wasm_bindgen_futures::spawn_local(async move {
                let answer = if probe {
                    call(Method::POST, &format!("{path}/probe"), None).await
                } else {
                    call(Method::PATCH, &path, Some(json!({ "enabled": !enabled }))).await
                };
                notify.emit(match (answer, probe) {
                    (Ok(answer), true) => probe_notice(&name, &answer),
                    (Ok(answer), false) => Notice::new(
                        "good",
                        format!(
                            "Session \"{name}\" {}.",
                            if flag(&answer, "enabled") {
                                "aktiviert"
                            } else {
                                "deaktiviert"
                            }
                        ),
                    ),
                    (Err(error), true) => {
                        Notice::new("bad", format!("Test fehlgeschlagen: {}", explain(&error)))
                    }
                    (Err(error), false) => Notice::new(
                        "bad",
                        format!("Änderung fehlgeschlagen: {}", explain(&error)),
                    ),
                });
                busy.set(None);
                reload.emit(());
            });
        }
    };
    let probe = {
        let run = run.clone();
        move |_: MouseEvent| run(true)
    };
    let toggle = move |_: Event| run(false);
    let show = |dialog: fn(Value) -> Open| {
        let session = session.clone();
        click(props.show.reform(move |()| dialog(session.clone())))
    };
    let (tone, label) = health(session);
    let account = text(session, "account").trim();
    let cooldown = until(text(session, "cooldown_until"), props.now)
        .map(|left| (left / 60_000.0).ceil().max(1.0));
    let last = text(session, "last_success_at");
    html! {
        <li class="st-session">
            <div>
                <div class="row">
                    <strong>{&name}</strong>
                    if legacy { { badge("", "Extern konfiguriert") } }
                    if flag(session, "in_use") { { badge("warning", "In Verwendung") } }
                </div>
                if !account.is_empty() {
                    <p class="muted st-ellipsis" title={account.to_owned()}><span class="st-sr">{"Konto: "}</span>{account.to_owned()}</p>
                }
                <small class="muted">{if last.is_empty() { "Noch kein Download erfolgreich".into() } else { format!("Zuletzt erfolgreich {}", relative(last)) }}</small>
            </div>
            <div>
                <div class="row">
                    { badge(tone, label) }
                    if let Some(minutes) = cooldown { <small class="st-warning">{format!("erneut verfügbar in {minutes} Min.")}</small> }
                </div>
                if let Some(explanation) = explanation(session) { <small class="muted">{explanation}</small> }
            </div>
            <div class="row">
                if legacy {
                    <span class="muted" title="Extern konfigurierte Sessions können nicht im UI umgeschaltet werden.">{"Aktiv"}</span>
                } else {
                    <label class="row">
                        <input type="checkbox" role="switch" checked={enabled} disabled={busy.is_some()} onchange={toggle}
                            aria-label={format!("Session \"{name}\" aktivieren oder deaktivieren")} />
                        {if enabled { "Aktiv" } else { "Inaktiv" }}
                    </label>
                }
                <button type="button" aria-label={format!("Session \"{name}\" testen")} disabled={busy.is_some()} onclick={probe}>
                    {if *busy == Some("probe") { "Testet …" } else { "Testen" }}
                </button>
                if !legacy {
                    <button type="button" aria-label={format!("Session \"{name}\" bearbeiten")} onclick={show(Open::Edit)}>{"Bearbeiten"}</button>
                    <button type="button" aria-label={format!("Cookies für \"{name}\" ersetzen")} onclick={show(Open::Cookies)}>{"Cookies"}</button>
                    <button type="button" class="danger" aria-label={format!("Session \"{name}\" löschen")} onclick={show(Open::Delete)}>{"Löschen"}</button>
                }
            </div>
        </li>
    }
}

// --------------------------------------------------------------- dialogs

fn dialog_actions(
    busy: bool,
    working: &str,
    label: &str,
    danger: bool,
    close: &Callback<()>,
) -> Html {
    html! {
        <div class="row st-actions">
            <button type="button" disabled={busy} onclick={click(close.clone())}>{"Abbrechen"}</button>
            <button type="submit" class={if danger { "danger" } else { "primary" }} disabled={busy}>{if busy { working } else { label }.to_owned()}</button>
        </div>
    }
}

fn alert(error: &str) -> Html {
    if error.is_empty() {
        Html::default()
    } else {
        html! { <p role="alert" class="st-note bad">{error.to_owned()}</p> }
    }
}

#[derive(Properties, PartialEq)]
struct UploadProps {
    /// `None` adds a session, otherwise the cookies of this one are replaced.
    session: Option<Value>,
    done: Callback<String>,
    close: Callback<()>,
    /// Shows a session that exists although its cookie upload failed.
    created: Callback<()>,
}

#[component]
fn Upload(props: &UploadProps) -> Html {
    let adding = props.session.is_none();
    let name = use_state(String::new);
    let file = use_state(|| None::<web_sys::File>);
    let busy = use_state(|| false);
    let error = use_state(String::new);
    let account = {
        let initial = props
            .session
            .as_ref()
            .map_or("", |session| text(session, "account"))
            .to_owned();
        use_reducer(move || Account::new(&initial))
    };
    // A repeated attempt uploads to the session the first one created instead of adding another.
    let id = {
        let existing = props
            .session
            .as_ref()
            .map(|session| text(session, "id").to_owned());
        use_mut_ref(move || existing)
    };
    let choose = {
        let (file, error, account) = (file.clone(), error.clone(), account.dispatcher());
        move |event: Event| {
            let chosen = event
                .target_unchecked_into::<web_sys::HtmlInputElement>()
                .files()
                .and_then(|files| files.get(0));
            file.set(chosen.clone());
            error.set(String::new());
            let account = account.clone();
            wasm_bindgen_futures::spawn_local(async move {
                let found = match &chosen {
                    Some(file) => read_account(file).await,
                    None => String::new(),
                };
                account.dispatch(Change::File(found));
            });
        }
    };
    let onsubmit = {
        let (name, file, busy, error, account) = (
            name.clone(),
            file.clone(),
            busy.clone(),
            error.clone(),
            account.clone(),
        );
        let (done, created) = (props.done.clone(), props.created.clone());
        move |event: SubmitEvent| {
            event.prevent_default();
            if *busy {
                return;
            }
            let title = name.trim().to_owned();
            if adding && title.is_empty() {
                return error.set("Bitte gib einen Namen für die Session ein.".into());
            }
            let Some(cookies) = (*file).clone() else {
                return error.set("Bitte wähle eine Cookie-Datei aus.".into());
            };
            if let Some(problem) = account_error(&account.value) {
                return error.set(problem);
            }
            let (busy, error, done, created, id) = (
                busy.clone(),
                error.clone(),
                done.clone(),
                created.clone(),
                id.clone(),
            );
            let account = (*account).clone();
            busy.set(true);
            error.set(String::new());
            wasm_bindgen_futures::spawn_local(async move {
                let known = id.borrow().clone();
                let target = match known {
                    Some(target) => target,
                    None => {
                        let mut body = json!({ "name": title, "provider_family": "youtube" });
                        if !account.value.trim().is_empty() {
                            body["account"] = json!(account.value.trim());
                        }
                        match call(Method::POST, "/admin/media-sessions", Some(body)).await {
                            Ok(session) => {
                                let target = text(&session, "id").to_owned();
                                id.replace(Some(target.clone()));
                                target
                            }
                            Err(failure) => {
                                error.set(explain(&failure));
                                return busy.set(false);
                            }
                        }
                    }
                };
                match upload(&target, &cookies, account.upload()).await {
                    Ok(()) => done.emit(
                        if adding {
                            "YouTube-Session wurde hinzugefügt."
                        } else {
                            "Cookies wurden erfolgreich aktualisiert."
                        }
                        .into(),
                    ),
                    Err(failure) => {
                        let reason = explain(&failure);
                        error.set(if adding {
                            created.emit(());
                            format!("Session \"{title}\" wurde erstellt, aber der Cookie-Upload ist fehlgeschlagen ({reason}). Die Session verbleibt im Zustand \"Cookies fehlen\" und kann über \"Cookies ersetzen\" aktualisiert werden.")
                        } else if reason == IN_USE {
                            reason
                        } else {
                            format!("Die neuen Cookies konnten nicht verwendet werden. Die bisherigen Cookies bleiben aktiv. ({reason})")
                        });
                        busy.set(false);
                    }
                }
            });
        }
    };
    let type_name = {
        let (name, error) = (name.clone(), error.clone());
        Callback::from(move |value: String| {
            name.set(value);
            error.set(String::new());
        })
    };
    let type_account = {
        let (account, error) = (account.dispatcher(), error.clone());
        Callback::from(move |value: String| {
            account.dispatch(Change::Typed(value));
            error.set(String::new());
        })
    };
    let current = props
        .session
        .as_ref()
        .map_or("", |session| text(session, "name"));
    html! {
        <Dialog title={if adding { "Session hinzufügen" } else { "Cookies ersetzen" }} busy={*busy} onclose={props.close.clone()}>
            <p class="muted">{if adding { "Richte eine authentifizierte YouTube-Session mit Cookies ein.".into() } else { format!("Neue Cookie-Datei für Session „{current}“ hochladen.") }}</p>
            <form class="st-form" {onsubmit}>
                <fieldset disabled={*busy}>
                    if adding {
                        <label class="st-field"><span>{"Name der Session"}</span>
                            <input value={(*name).clone()} placeholder="z. B. YouTube Account" autofocus=true oninput={typed(type_name)} /></label>
                    }
                    <label class="st-field"><span>{if adding { "Cookie-Datei (Netscape cookies.txt)" } else { "Neue Cookie-Datei (Netscape cookies.txt)" }}</span>
                        <input type="file" accept=".txt,text/plain" onchange={choose} /></label>
                    if file.is_some() { <small class="st-good">{"Cookie-Datei ausgewählt"}</small> }
                    { account_field(&account.value, account.from_file, type_account) }
                </fieldset>
                <div class="st-note">
                    <strong>{if adding { "Sicherheit & Format" } else { "Sicherheitsgarantie" }}</strong>
                    <p>{if adding {
                        "Exportiere Cookies im Netscape cookies.txt-Format aus einer funktionierenden YouTube-Sitzung. Die Datei wird serverseitig gespeichert und in YTMDL niemals im Klartext angezeigt."
                    } else {
                        "Sollte die Prüfung der neuen Cookie-Datei fehlschlagen, bleiben die bisherigen funktionierenden Cookies aktiv."
                    }}</p>
                </div>
                { alert(&error) }
                { dialog_actions(*busy, if adding { "Wird gespeichert..." } else { "Wird geprüft & aktualisiert..." }, if adding { "Session speichern" } else { "Cookies aktualisieren" }, false, &props.close) }
            </form>
        </Dialog>
    }
}

async fn upload(id: &str, cookies: &web_sys::File, account: Option<&str>) -> Result<(), ApiError> {
    let form = web_sys::FormData::new().expect("FormData without a form element");
    if let Some(account) = account {
        let _ = form.append_with_str("account", account);
    }
    let _ = form.append_with_blob("cookie_file", cookies);
    send(
        Method::POST,
        &format!("/admin/media-sessions/{}/cookies", encode(id)),
        Body::Form(&form),
        None,
    )
    .await
    .map(drop)
}

#[derive(Properties, PartialEq)]
struct SessionProps {
    session: Value,
    done: Callback<String>,
    close: Callback<()>,
}

#[component]
fn Edit(props: &SessionProps) -> Html {
    let name = use_state(|| text(&props.session, "name").to_owned());
    let account = use_state(|| text(&props.session, "account").to_owned());
    let busy = use_state(|| false);
    let error = use_state(String::new);
    let onsubmit = {
        let (name, account, busy, error) =
            (name.clone(), account.clone(), busy.clone(), error.clone());
        let (done, id) = (props.done.clone(), text(&props.session, "id").to_owned());
        move |event: SubmitEvent| {
            event.prevent_default();
            if *busy {
                return;
            }
            if name.trim().is_empty() {
                return error.set("Bitte gib einen Namen für die Session ein.".into());
            }
            if let Some(problem) = account_error(&account) {
                return error.set(problem);
            }
            let body = json!({ "name": name.trim(), "account": account.trim() });
            let path = format!("/admin/media-sessions/{}", encode(&id));
            let (busy, error, done) = (busy.clone(), error.clone(), done.clone());
            busy.set(true);
            error.set(String::new());
            wasm_bindgen_futures::spawn_local(async move {
                match call(Method::PATCH, &path, Some(body)).await {
                    Ok(updated) => done.emit(format!(
                        "Session \"{}\" wurde gespeichert.",
                        text(&updated, "name")
                    )),
                    Err(failure) => {
                        error.set(explain(&failure));
                        busy.set(false);
                    }
                }
            });
        }
    };
    let type_into = |target: &UseStateHandle<String>| {
        let (target, error) = (target.clone(), error.clone());
        Callback::from(move |value: String| {
            target.set(value);
            error.set(String::new());
        })
    };
    html! {
        <Dialog title="Session bearbeiten" busy={*busy} onclose={props.close.clone()}>
            <p class="muted">{format!("Name und Konto von „{}“ ändern. Cookies und Status bleiben unverändert.", text(&props.session, "name"))}</p>
            <form class="st-form" {onsubmit}>
                <fieldset disabled={*busy}>
                    <label class="st-field"><span>{"Name der Session"}</span>
                        <input value={(*name).clone()} autofocus=true oninput={typed(type_into(&name))} /></label>
                    { account_field(&account, false, type_into(&account)) }
                </fieldset>
                { alert(&error) }
                { dialog_actions(*busy, "Wird gespeichert...", "Änderungen speichern", false, &props.close) }
            </form>
        </Dialog>
    }
}

#[component]
fn Delete(props: &SessionProps) -> Html {
    let busy = use_state(|| false);
    let error = use_state(|| None::<ApiError>);
    let onsubmit = {
        let (busy, error, done) = (busy.clone(), error.clone(), props.done.clone());
        let path = format!(
            "/admin/media-sessions/{}",
            encode(text(&props.session, "id"))
        );
        move |event: SubmitEvent| {
            event.prevent_default();
            if *busy {
                return;
            }
            let (busy, error, done, path) =
                (busy.clone(), error.clone(), done.clone(), path.clone());
            busy.set(true);
            error.set(None);
            wasm_bindgen_futures::spawn_local(async move {
                match call(Method::DELETE, &path, None).await {
                    Ok(_) => done.emit("Session wurde gelöscht.".into()),
                    Err(failure) => {
                        error.set(Some(failure));
                        busy.set(false);
                    }
                }
            });
        }
    };
    html! {
        <Dialog title="Session löschen" busy={*busy} onclose={props.close.clone()}>
            <form class="st-form" {onsubmit}>
                <p>{format!("Möchtest du die Session „{}“ wirklich löschen?", text(&props.session, "name"))}</p>
                <p class="muted">{"Das Löschen entfernt die gespeicherte Cookie-Datei dieser Session unwiderruflich vom Server."}</p>
                { error.as_ref().map_or_else(Html::default, |error| alert(&explain(error))) }
                { dialog_actions(*busy, "Wird gelöscht...", "Session löschen", true, &props.close) }
            </form>
        </Dialog>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn account_line_is_read_like_the_server_does() {
        for (source, want) in [
            (
                "\u{feff}# Netscape\n# ytmdl-ACCOUNT :  a@example.com \n",
                "a@example.com",
            ),
            ("# Netscape\r\n\r\n#YTMDL-Account: b\r\n", "b"),
            ("#HttpOnly_.x\tTRUE\n# YTMDL-Account: c", ""),
            (".x\tTRUE\n# YTMDL-Account: c", ""),
            ("# YTMDL-Account: a\u{7}b", ""),
            ("", ""),
        ] {
            assert_eq!(account_from_cookies(source), want, "{source:?}");
        }
        assert_eq!(
            account_from_cookies(&format!("# YTMDL-Account: {}", "ä".repeat(255))),
            ""
        );
    }

    #[test]
    fn typing_wins_over_the_file() {
        let step = |account: Rc<Account>, change| account.reduce(change);
        let start = Rc::new(Account::new(""));
        assert_eq!(start.upload(), None);
        let filled = step(start, Change::File("a".into()));
        assert_eq!((filled.upload(), filled.from_file), (Some("a"), true));
        let other = step(filled.clone(), Change::File(String::new()));
        assert_eq!(other.upload(), None);
        let cleared = step(filled, Change::Typed(String::new()));
        assert_eq!(cleared.upload(), Some(""));
        assert_eq!(step(cleared, Change::File("b".into())).upload(), Some(""));
    }

    #[test]
    fn errors_are_german() {
        let error = |message: &str| {
            explain(&ApiError {
                code: "INVALID_REQUEST".into(),
                status: 400,
                message: message.into(),
                ..Default::default()
            })
        };
        assert!(error("The cookie file exceeds 25 MiB.").contains("25 MB"));
        assert!(error("malformed Netscape file").contains("Netscape-Format"));
        assert!(error("The session account is too long").starts_with("Das Konto"));
        assert_eq!(
            explain(&ApiError {
                code: "CONFLICT".into(),
                status: 409,
                ..Default::default()
            }),
            IN_USE
        );
    }

    #[test]
    fn badges_follow_probe_and_credentials() {
        let session = |extra: Value| {
            let mut session =
                json!({ "enabled": true, "has_credentials": true, "health_status": "unknown" });
            session
                .as_object_mut()
                .unwrap()
                .extend(extra.as_object().unwrap().clone());
            session
        };
        assert_eq!(health(&session(json!({}))).1, "Ungeprüft");
        assert_eq!(
            health(&session(json!({ "last_probe_ok": true }))).1,
            "Test bestanden"
        );
        assert_eq!(
            health(&session(json!({ "last_probe_failure": "TRACK_NOT_FOUND" }))).1,
            "Keine Tonspuren"
        );
        assert_eq!(
            health(&session(json!({ "has_credentials": false }))).1,
            "Cookies fehlen"
        );
        let ready = session(json!({ "health_status": "healthy" }));
        assert_eq!(family(&[]).1, "Anonymer Modus");
        assert_eq!(family(&[ready.clone()]).1, "Betriebsbereit");
        assert_eq!(family(&[ready, session(json!({}))]).1, "Eingeschränkt");
        assert_eq!(
            family(&[session(json!({ "enabled": false }))]).1,
            "Deaktiviert"
        );
    }
}
