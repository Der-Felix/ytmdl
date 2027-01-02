//! Download jobs: the card, the queue overview and the Downloads page.

use gloo_timers::future::TimeoutFuture;
use serde_json::{Value, json};
use wasm_bindgen_futures::spawn_local;
use yew::prelude::*;

use super::{
    icons::icon,
    live::{
        Patch, jobs_of, preview, replace_job, use_alive, use_current_tracks, use_jobs, use_summary,
    },
    replace,
    ui::{Cover, Modal, Select, Toast, badge, busy_icon, empty, failure, problem, progress, rows},
    util::*,
};
use crate::api;

const PAGE: i64 = 20;

fn job_path(job: &Value) -> String {
    format!("/jobs/{}", api::encode(s(job, "id")))
}

fn priorities() -> Vec<(String, String)> {
    PRIORITIES
        .iter()
        .map(|(v, l)| ((*v).into(), (*l).into()))
        .collect()
}

/* --------------------------------------------------------------- job card */

#[derive(Properties, PartialEq)]
pub struct JobProps {
    pub job: Value,
    /// Only known while the event stream is connected.
    pub track: Option<String>,
    /// Receives the job as an action left it.
    pub on_changed: Callback<Value>,
}

#[component(JobCard)]
pub fn job_card(props: &JobProps) -> Html {
    let job = &props.job;
    let done = is_done(job);
    // Servers before schema 26 send no flag and let everyone change every job.
    let manageable = job["can_manage"] != false;
    let copies = on(&job["options"], "copies_only");
    let (failed, total) = (n(job, "failed"), n(job, "total"));

    let open = use_state_eq(|| false);
    let only_failed = use_state_eq(|| false);
    let items = use_state_eq(|| None::<Result<Vec<Value>, String>>);
    let loading = use_state_eq(|| false);
    let pending = use_state_eq(|| false);
    let toast = use_context::<Toast>();

    let load = {
        let (items, loading, path) = (items.setter(), loading.setter(), job_path(job));
        Callback::from(move |()| {
            let (items, loading, path) = (items.clone(), loading.clone(), path.clone());
            loading.set(true);
            spawn_local(async move {
                let detail = api::get(&path).await;
                items.set(Some(detail.map(|d| list(&d["items"]).to_vec())));
                loading.set(false);
            });
        })
    };
    let show = {
        let (open, only_failed, load) = (open.clone(), only_failed.clone(), load.clone());
        Callback::from(move |filter: bool| {
            only_failed.set(filter);
            if !*open {
                open.set(true);
                load.emit(());
            }
        })
    };
    // One request that changes the job; the details follow when they are open.
    let act = {
        let (pending, load, open) = (pending.setter(), load.clone(), *open);
        let (path, changed) = (job_path(job), props.on_changed.clone());
        Callback::from(
            move |(method, tail, body): (&'static str, String, Option<Value>)| {
                let (pending, load, toast) = (pending.clone(), load.clone(), toast.clone());
                let (path, changed) = (path.clone(), changed.clone());
                pending.set(true);
                spawn_local(async move {
                    let result = async {
                        let answer = api::request(method, &format!("{path}{tail}"), body).await?;
                        Ok::<_, String>(if tail.ends_with("/retry") {
                            // This one answers with the item, not with the job.
                            api::get(&path).await?["job"].take()
                        } else if tail == "/retry-failed" {
                            answer["job"].clone()
                        } else {
                            answer
                        })
                    }
                    .await;
                    match result {
                        Ok(job) => {
                            changed.emit(job);
                            if open && tail.contains("retry") {
                                load.emit(());
                            }
                        }
                        Err(error) => {
                            if let Some(toast) = toast {
                                toast
                                    .0
                                    .emit(("Auftrag konnte nicht geändert werden".into(), error));
                            }
                        }
                    }
                    pending.set(false);
                });
            },
        )
    };
    let post = |tail: &str| {
        let tail = tail.to_owned();
        act.reform(move |_: MouseEvent| ("POST", tail.clone(), None))
    };

    let status = s(job, "status");
    let partial = status == "completed" && failed > 0;
    let tone = match status {
        _ if partial || is_waiting(status) => "warn",
        "completed" => "good",
        "failed" => "bad",
        "queued" | "cancelled" => "",
        _ => "info",
    };
    let priority = or(s(job, "priority"), "normal").to_owned();
    let meta = [
        match s(job, "type") {
            "artist" => "Diskografie",
            "release" => "Album",
            _ => "Titel",
        }
        .to_owned(),
        relative(s(job, "created_at")),
        match s(job, "created_by_name") {
            "" => String::new(),
            name => format!("von {name}"),
        },
    ]
    .into_iter()
    .filter(|part| !part.is_empty())
    .collect::<Vec<_>>()
    .join(" · ");

    html! {
        <article class="card dl-job">
            <header>
                <div class="dl-grow">
                    <h3>
                        {or(s(job, "label"), "Unbenannter Auftrag").to_owned()}
                        if on(job, "paused") { {badge("warn", "Pausiert")} }
                        if copies { {badge("", "Kopien")} }
                    </h3>
                    <p class="muted dl-small">{meta}</p>
                </div>
                <div class="dl-badges">
                    {badge(match priority.as_str() { "very_high" => "bad", "high" => "warn", _ => "" },
                        PRIORITIES.iter().find(|p| p.0 == priority).map_or("Normal", |p| p.1))}
                    {badge(tone, if partial { "Abgeschlossen mit Problemen" } else { job_status(job) }.to_owned())}
                </div>
            </header>

            if !done {
                {progress(percent(job), "Fortschritt")}
                <div class="dl-between dl-small muted">
                    <span class="dl-cut">
                        if let Some(track) = &props.track {
                            {icon("loader-circle")}{" "}{track.clone()}
                        } else if on(job, "paused") {
                            {"Pausiert (laufende Downloads werden abgeschlossen)"}
                        } else {
                            {job_status(job).to_owned()}
                        }
                    </span>
                    <span class="dl-figures">
                        {match percent(job) {
                            Some(p) => format!("{} / {} · {p} %", num(processed(job)), num(total)),
                            None => "Wird ermittelt".into(),
                        }}
                    </span>
                </div>
            }

            if processed(job) > 0 {
                <ul class="dl-outcome dl-small">
                    {for [("good", "completed", "erfolgreich"), ("bad", "failed", "fehlgeschlagen"), ("", "skipped", "übersprungen")]
                        .into_iter().filter(|part| n(job, part.1) > 0).map(|(tone, key, label)| html! {
                            <li><i class={classes!("dl-dot", tone)} />{num(n(job, key))}<span class="muted">{label}</span></li>
                        })}
                </ul>
            }

            if failed > 0 || status == "failed" {
                {announced(&job["options"]["release_announcement"])}
            }
            if !s(job, "error_code").is_empty() || !s(job, "error_message").is_empty() || status == "failed" {
                {problem(s(job, "error_code"), is_waiting(status), false, (status == "retry_wait").then(||
                    "Dieser Auftrag wird automatisch fortgesetzt, sobald er wieder an der Reihe ist und die Musikquelle bereit ist.".into()))}
            }
            if failed > 0 {
                <button type="button" class="dl-review" onclick={show.reform(|_| true)}>
                    {icon("circle-alert")}
                    <span class="dl-grow">{num(failed)}{if failed == 1 { " Titel braucht Prüfung" } else { " Titel brauchen Prüfung" }}</span>
                    <span class="muted">{"Ansehen"}</span>
                </button>
            }

            <footer>
                if !manageable {
                    <p class="muted dl-small">{"Nicht dein Auftrag – nur zur Ansicht."}</p>
                }
                if manageable && !done {
                    <button type="button" class="dl-btn small" disabled={*pending}
                        onclick={post(if on(job, "paused") { "/resume" } else { "/pause" })}>
                        {busy_icon(*pending, if on(job, "paused") { "play" } else { "pause" })}
                        {if on(job, "paused") { "Fortsetzen" } else { "Pausieren" }}
                    </button>
                    <Select label="Priorität:" value={priority.clone()} options={priorities()} disabled={*pending}
                        onchange={act.reform(|p: String| ("PATCH", String::new(), Some(json!({"priority": p}))))} />
                }
                if manageable && failed > 0 {
                    <button type="button" class="dl-btn small danger" disabled={*pending} onclick={post("/retry-failed")}>
                        {busy_icon(*pending, "rotate-ccw")}{"Fehlgeschlagene wiederholen"}
                    </button>
                }
                <span class="dl-grow" />
                if total > 0 {
                    <button type="button" class="dl-btn small ghost" aria-expanded={open.to_string()} onclick={
                        let (open, show) = (open.clone(), show.clone());
                        move |_| if *open { open.set(false) } else { show.emit(false) }
                    }>
                        <span class={classes!("dl-turn", open.then_some("up"))}>{icon("chevron-down")}</span>
                        {if *open { "Details verbergen" } else { "Details" }}
                    </button>
                }
                if manageable && !done {
                    <button type="button" class="dl-btn small ghost" disabled={*pending}
                        onclick={act.reform(|_: MouseEvent| ("DELETE", String::new(), None))}>
                        {icon("x")}{"Abbrechen"}
                    </button>
                }
            </footer>

            if *open {
                {match &*items {
                    _ if *loading && !matches!(&*items, Some(Ok(_))) =>
                        html! { <p role="status" class="muted dl-small">{"Titel werden geladen …"}</p> },
                    None => html! {},
                    Some(Err(error)) => failure(error, load.clone()),
                    Some(Ok(items)) => details(items, &only_failed, |item| {
                        let label = format!("{} erneut versuchen", item_title(item));
                        let retry = post(&format!("/items/{}/retry", api::encode(s(item, "id"))));
                        let possible = s(item, "status") == "failed"
                            || s(item, "status") == "retry_wait" && !waits_for_provider(item);
                        html! {
                            <li key={s(item, "id").to_owned()}>
                                <div class="dl-between">
                                    <span class="dl-grow"><b>{item_title(item).to_owned()}</b>
                                        if !list(&item["track"]["artists"]).is_empty() {
                                            <span class="muted">{" · "}{artists(&item["track"]["artists"])}</span>
                                        }
                                    </span>
                                    {badge(match s(item, "status") { "completed" => "good", "failed" => "bad", other if is_waiting(other) => "warn", _ => "" },
                                        if waits_for_provider(item) { "Wartet auf Provider" } else { item_status(s(item, "status")) }.to_owned())}
                                    if manageable && possible {
                                        <button type="button" class="dl-btn icon small" disabled={*pending} title="Titel jetzt wiederholen"
                                            aria-label={label} onclick={retry}>{icon("rotate-ccw")}</button>
                                    }
                                </div>
                                {item_note(item, copies)}
                            </li>
                        }
                    }),
                }}
            }
        </article>
    }
}

fn item_title(item: &Value) -> &str {
    or(s(&item["track"], "title"), or(s(item, "label"), "Titel"))
}

fn details(
    items: &[Value],
    only_failed: &UseStateHandle<bool>,
    row: impl Fn(&Value) -> Html,
) -> Html {
    let failed = items.iter().filter(|i| s(i, "status") == "failed").count();
    let tab = |value: bool, label: String| {
        let state = only_failed.clone();
        html! {
            <button type="button" class="dl-btn small ghost" aria-pressed={(**only_failed == value).to_string()}
                onclick={move |_| state.set(value)}>{label}</button>
        }
    };
    html! {
        <section class="dl-items" aria-label="Titel des Auftrags">
            <div class="dl-between">
                <h4>{format!("Titel ({})", num(items.len() as i64))}</h4>
                <div role="group" aria-label="Titel filtern">
                    {tab(false, "Alle Titel".into())}
                    {tab(true, format!("Fehlgeschlagene ({failed})"))}
                </div>
            </div>
            if **only_failed && failed == 0 {
                <p class="muted dl-small">{"Keine fehlgeschlagenen Titel in diesen Details."}</p>
            }
            <ul>{for items.iter().filter(|i| !**only_failed || s(i, "status") == "failed").map(row)}</ul>
        </section>
    }
}

/// An expected skip is a remark; everything else that went wrong is explained.
fn item_note(item: &Value, copies: bool) -> Html {
    let (status, code) = (s(item, "status"), s(item, "error_code"));
    let skipped = match (status, code) {
        ("skipped", "ALREADY_EXISTS") => "Liegt schon in der Bibliothek.",
        ("skipped", "TRACK_NOT_FOUND") if copies => {
            "Nicht in der Bibliothek, wird von diesem Auftrag nicht geladen."
        }
        _ => "",
    };
    if !skipped.is_empty() {
        return html! { <p class="muted dl-small">{skipped}</p> };
    }
    let wrong = !code.is_empty()
        || !s(item, "error_message").is_empty()
        || matches!(status, "failed" | "retry_wait");
    if !wrong {
        return html! {};
    }
    let next = (status == "retry_wait").then(|| continuation(s(item, "next_retry_at")));
    problem(code, is_waiting(status), true, next)
}

fn announced(value: &Value) -> Html {
    let Some((headline, source, upcoming)) = announcement(value) else {
        return html! {};
    };
    html! {
        <aside class="dl-notice">
            {icon("calendar-days")}
            <div>
                <strong>{headline}</strong>
                <p class="muted">{source}</p>
                <p class="muted">
                    {if upcoming {
                        "Einzelne Titel können schon vorher verfügbar sein. Der Termin garantiert keine verfügbare Downloadquelle."
                    } else {
                        "Ob die fehlenden Aufnahmen inzwischen verfügbar sind, muss erneut geprüft werden."
                    }}
                    {" Es ist kein automatischer Neustart für diesen Termin eingerichtet."}
                </p>
            </div>
        </aside>
    }
}

/* --------------------------------------------------------- queue overview */

#[derive(Properties, PartialEq)]
struct QueueProps {
    summary: Value,
    admin: bool,
    open: bool,
    on_toggle: Callback<MouseEvent>,
    on_changed: Callback<()>,
}

#[component(QueueCard)]
fn queue_card(props: &QueueProps) -> Html {
    let sum = &props.summary;
    let pause = list(&sum["provider_pauses"]).first();
    let paused = pause.is_some_and(|p| s(p, "phase") == "paused");
    let busy = use_state_eq(|| "");
    let feedback = use_state_eq(|| None::<Result<String, String>>);
    {
        // "Pause beendet" describes the probe just sent; a new pause ends that.
        let feedback = feedback.clone();
        let state = pause.map(|p| (s(p, "phase").to_owned(), s(p, "resumes_at").to_owned()));
        use_effect_with(state, move |state| {
            if state.as_ref().is_some_and(|s| s.0 == "paused") && matches!(&*feedback, Some(Ok(_)))
            {
                feedback.set(None);
            }
        });
    }
    let run = |action: &'static str| {
        let (busy, feedback) = (busy.setter(), feedback.setter());
        let changed = props.on_changed.clone();
        Callback::from(move |_: MouseEvent| {
            let (busy, feedback, changed) = (busy.clone(), feedback.clone(), changed.clone());
            busy.set(action);
            feedback.set(None);
            spawn_local(async move {
                let result = api::request("POST", &format!("/jobs/{action}"), None).await;
                if result.is_ok() {
                    changed.emit(());
                }
                feedback.set(Some(result.map(|answer| match n(&answer, "items") {
                    _ if action == "provider-pause/probe" => "Pause beendet. YTMDL prüft am nächsten Titel, ob der Download wieder möglich ist.".into(),
                    0 => "Keine gesperrten Titel mehr zum Einreihen.".into(),
                    items => format!("{} aus {} wieder eingereiht.", plural(items, "Titel", "Titel"),
                        plural(n(&answer, "jobs"), "Auftrag", "Aufträgen")),
                })));
                busy.set("");
            });
        })
    };

    let healthy = on(sum, "storage_healthy");
    let confidence = s(sum, "eta_confidence");
    let eta = match pause {
        Some(pause) if confidence == "provider_paused" => pause_eta(pause),
        _ => s(sum, "eta_text").into(),
    };
    let tone = match confidence {
        _ if !healthy => "warn",
        "provider_paused" | "paused" => "warn",
        "high" => "good",
        "medium" => "info",
        _ => "",
    };
    let blocked = n(sum, "blocked_failed_items");
    let rate = sum["throughput_items_per_hour"].as_f64().unwrap_or(0.0);
    let (active, resting, retry) = (
        n(sum, "active_items"),
        n(sum, "paused_jobs"),
        n(sum, "retry_wait_items"),
    );
    let figures = [
        (
            "Offene Titel",
            num(n(sum, "remaining_items")),
            "in anstehenden Aufträgen",
        ),
        (
            "In Bearbeitung",
            num(active),
            if active == 1 {
                "aktiver Worker"
            } else {
                "aktive Worker"
            },
        ),
        (
            "Durchsatz",
            if rate > 0.0 {
                format!("~{rate:.0}")
            } else {
                "—".into()
            },
            if rate > 0.0 {
                "Titel pro Stunde (gemessen)"
            } else if pause.is_some() {
                "Anbieter pausiert"
            } else {
                "Berechnung läuft …"
            },
        ),
        (
            "Pausiert",
            num(resting),
            if resting > 0 {
                "Aufträge außerhalb der Schätzung"
            } else {
                "Keine Aufträge pausiert"
            },
        ),
        (
            "Wiederholung geplant",
            num(retry),
            if retry > 0 {
                "Warten auf Wiederholung"
            } else {
                "Keine Wiederholung ausstehend"
            },
        ),
    ];

    html! {
        <section class="card dl-stack dl-queue">
            <div class="dl-between">
                <h2>{"Auftragsübersicht"}</h2>
                <button type="button" class="dl-btn small ghost dl-narrow" aria-expanded={props.open.to_string()}
                    aria-controls="queue-metrics queue-preview" onclick={props.on_toggle.clone()}>
                    {"Details"}<span class={classes!("dl-turn", props.open.then_some("up"))}>{icon("chevron-down")}</span>
                </button>
                <span class="dl-grow" />
                <span class={classes!("dl-badge", tone)}>{icon("clock")}{eta}</span>
            </div>
            if !healthy {
                <p class="dl-notice warn">{icon("triangle-alert")}
                    <span>{"Der Bibliotheksspeicher ist aktuell nicht schreibbar oder nicht erreichbar. Titel warten, bis er wieder bereit ist. Bereits geladene Titel übernimmt YTMDL dann in die Bibliothek."}</span>
                </p>
            }
            if let Some(pause) = pause {
                <div class="dl-notice warn" role="status">
                    {busy_icon(s(pause, "phase") == "probing", "triangle-alert")}
                    <span class="dl-grow">{pause_message(pause)}</span>
                    if props.admin && paused {
                        <button type="button" class="dl-btn small" disabled={!busy.is_empty()} onclick={run("provider-pause/probe")}>
                            {busy_icon(*busy == "provider-pause/probe", "rotate-ccw")}{"Jetzt erneut prüfen"}
                        </button>
                    }
                </div>
            }
            if props.admin && blocked > 0 {
                <div class="dl-notice">
                    <span class="dl-grow"><b>{num(blocked)}</b>
                        {if blocked == 1 { " Titel ist" } else { " Titel sind" }}
                        {" endgültig fehlgeschlagen, weil der Anbieter Anfragen gesperrt hat oder yt-dlp keine Tonspur abrufen konnte. Sie lassen sich mit neuen Versuchen wieder einreihen."}
                    </span>
                    <button type="button" class="dl-btn small" disabled={!busy.is_empty()} onclick={run("retry-blocked")}>
                        {busy_icon(*busy == "retry-blocked", "rotate-ccw")}{"Wieder einreihen"}
                    </button>
                </div>
            }
            {match &*feedback {
                Some(Ok(text)) => html! { <p role="status" class="muted dl-small">{text.clone()}</p> },
                Some(Err(text)) => html! { <p role="alert" class="error dl-small">{text.clone()}</p> },
                None => html! {},
            }}
            <dl id="queue-metrics" class={classes!("dl-figuregrid", "dl-fold", props.open.then_some("open"))}>
                {for figures.into_iter().map(|(label, value, note)| html! {
                    <div><dt class="muted">{label}</dt><dd>{value}</dd><dd class="muted dl-small">{note}</dd></div>
                })}
            </dl>
        </section>
    }
}

fn workers(sum: &Value) -> Html {
    let workers = preview(sum, "current");
    html! {
        <section class="card dl-stack">
            <div class="dl-between">
                <h2>{"Aktive Verarbeitung"}</h2>
                {badge(if workers.is_empty() { "" } else { "info" }, format!("{} Worker aktiv", workers.len()))}
            </div>
            if workers.is_empty() {
                {empty("download", "Keine Downloads in Bearbeitung",
                    "Sobald die Voraussetzungen erfüllt sind, werden wartende Titel automatisch verarbeitet.", html! {})}
            }
            {for workers.iter().enumerate().map(|(i, w)| {
                let phase = item_status(s(w, "phase")).to_owned();
                let value = (s(w, "phase") == "downloading")
                    .then(|| w["progress_percent"].as_f64().unwrap_or(0.0).round().clamp(0.0, 100.0) as i64);
                html! {
                    <div class="dl-inset" key={or(s(w, "item_id"), &i.to_string()).to_owned()}>
                        <p class="dl-cut"><b>{or(s(w, "artist"), "Unbekannter Künstler").to_owned()}</b>
                            if !s(w, "release").is_empty() { <span class="muted">{" — "}{s(w, "release").to_owned()}</span> }
                        </p>
                        <p class="dl-cut">
                            if n(w, "track_number") > 0 { {format!("{:02}. ", n(w, "track_number"))} }
                            {s(w, "track").to_owned()}
                        </p>
                        {progress(value, "Fortschritt des Titels")}
                        <p class="dl-between dl-small muted"><span>{format!("Worker {} · {phase}", i + 1)}</span>
                            <span class="dl-figures">{value.map_or("Verarbeitung …".into(), |v| format!("{v} %"))}</span></p>
                    </div>
                }
            })}
        </section>
    }
}

fn next_up(sum: &Value) -> Html {
    let jobs = preview(sum, "next");
    html! {
        <section class="card dl-stack">
            <div class="dl-between">
                <h2>{"Anstehende Aufträge"}</h2>
                {badge("", if jobs.is_empty() { "Keine".into() } else { format!("{} in Vorschau", jobs.len()) })}
            </div>
            if jobs.is_empty() {
                {empty("disc", "Keine anstehenden Aufträge", "Derzeit steht kein weiterer Auftrag an.", html! {})}
            }
            <ol class="dl-next">{for jobs.iter().map(|job| html! {
                <li class="dl-inset dl-line" key={s(job, "job_id").to_owned()}>
                    <Cover src={s(job, "cover_url").to_owned()} class="tiny" />
                    <span class="dl-grow">
                        <b class="dl-cut">{or(s(job, "artist"), "Unbekannter Künstler").to_owned()}</b>
                        <span class="dl-cut muted">{or(s(job, "release"), "Unbekannter Auftrag").to_owned()}</span>
                    </span>
                    {badge("", match job["open_tracks"].as_i64() {
                        Some(open) if open >= 0 => format!("{} offen", plural(open, "Titel", "Titel")),
                        _ => "Anzahl unbekannt".into(),
                    })}
                </li>
            })}</ol>
        </section>
    }
}

/* ------------------------------------------------------------------- page */

#[derive(Properties, PartialEq)]
pub struct JobsPageProps {
    pub id: Option<String>,
    pub view: String,
    pub priority: String,
    pub page: i64,
    pub admin: bool,
}

const VIEWS: [(&str, &str, &str); 6] = [
    ("all", "Alle", "total_jobs"),
    ("active", "Aktiv", "active_jobs"),
    ("queued", "Wartend", "queued_jobs"),
    ("paused", "Pausiert", "paused_jobs"),
    ("done", "Fertig", "done_jobs"),
    ("failed", "Fehlgeschlagen", "failed_jobs"),
];

/// Changes the filters in the address without adding a history entry.
fn go(view: &str, priority: &str, page: i64) {
    let mut query = Vec::new();
    if view != "all" {
        query.push(format!("view={view}"));
    }
    if page > 1 {
        query.push(format!("page={page}"));
    }
    if priority != "all" {
        query.push(format!("priority={priority}"));
    }
    let mark = if query.is_empty() { "" } else { "?" };
    replace(&format!("/downloads{mark}{}", query.join("&")));
}

#[component(JobsPage)]
pub fn jobs_page(props: &JobsPageProps) -> Html {
    let view = VIEWS
        .iter()
        .find(|v| v.0 == props.view)
        .unwrap_or(&VIEWS[0]);
    let priority = PRIORITIES
        .iter()
        .find(|p| p.0 == props.priority)
        .map_or("all", |p| p.0);
    let page = props.page.max(1);
    let filtered = view.0 != "all" || priority != "all";

    let path = match &props.id {
        Some(id) => format!("/jobs/{}", api::encode(id)),
        None => format!(
            "/jobs?view={}&limit={PAGE}&offset={}{}",
            view.0,
            (page - 1).saturating_mul(PAGE),
            if priority == "all" {
                String::new()
            } else {
                format!("&priority={priority}")
            }
        ),
    };
    let jobs = use_jobs(path, props.id.clone(), view.0 != "all");
    let tracks = use_current_tracks();
    let summary = use_summary();
    let managing = use_state_eq(|| false);
    let open = use_state_eq(|| false);
    let cleaning = use_state_eq(|| false);

    let refresh = {
        let (jobs, summary) = (jobs.reload(), summary.reload());
        Callback::from(move |()| {
            jobs.emit(());
            summary.emit(());
        })
    };
    let changed = jobs
        .patch()
        .reform(|job: Value| -> Patch { Box::new(move |body| replace_job(body, &job)) });
    let toggle = |state: &UseStateHandle<bool>| {
        let state = state.clone();
        Callback::from(move |_: MouseEvent| state.set(!*state))
    };

    let total = jobs
        .body
        .as_ref()
        .and_then(|body| body["meta"]["total"].as_i64());
    let shown: Vec<Value> = jobs
        .body
        .as_ref()
        .map(jobs_of)
        .unwrap_or_default()
        .into_iter()
        .filter(|job| props.id.is_some() || in_view(job, view.0))
        .collect();
    let loading = jobs.loading() || jobs.busy || summary.busy;

    html! {
        <>
            <header class="dl-head">
                <div class="dl-grow">
                    <h1>{"Deine Aufträge"}</h1>
                    <p class="muted dl-wide">{"Fortschritt verfolgen, Wartezeiten verstehen und fehlgeschlagene Titel prüfen."}</p>
                </div>
                <button type="button" class="dl-btn dl-refresh" aria-label="Aktualisieren" disabled={loading} onclick={refresh.reform(|_| ())}>
                    {busy_icon(loading, "refresh-cw")}<span>{"Aktualisieren"}</span>
                </button>
                if props.admin {
                    <button type="button" class="dl-btn icon dl-narrow" aria-label="Verwalten" aria-expanded={managing.to_string()}
                        aria-controls="download-management" onclick={toggle(&managing)}>{icon("ellipsis")}</button>
                    <div id="download-management" class={classes!("dl-fold", managing.then_some("open"))}>
                        <button type="button" class="dl-btn" title="Alte Aufträge aus dem Verlauf entfernen" onclick={toggle(&cleaning)}>
                            {icon("trash-2")}{"Verlauf bereinigen"}
                        </button>
                    </div>
                }
            </header>

            if let Some(data) = summary.data() {
                if summary.error.is_some() {
                    <div class="dl-notice warn" role="status">
                        {icon("triangle-alert")}
                        <span class="dl-grow">{"Aktualisierung fehlgeschlagen — angezeigte Auftragsdaten sind möglicherweise veraltet."}</span>
                        <button type="button" class="dl-btn small" onclick={summary.reload().reform(|_| ())}>{"Erneut versuchen"}</button>
                    </div>
                }
                <QueueCard summary={data.clone()} admin={props.admin} open={*open} on_toggle={toggle(&open)} on_changed={refresh.clone()} />
                <div id="queue-preview" class={classes!("dl-two", "dl-fold", open.then_some("open"))}>
                    {workers(data)}
                    {next_up(data)}
                </div>
            } else if let Some(error) = &summary.error {
                {failure(error, summary.reload())}
            } else {
                <div class="dl-stack dl-summary-loading" role="status" aria-busy="true">
                    <span class="dl-sr">{"Auftragsstatus wird geladen"}</span>
                    <div class="dl-skeleton" />
                    <div class="dl-skeleton dl-fold" />
                </div>
            }

            <div class="dl-toolbar">
                <div class="dl-mobile-status">
                    <Select label="Status" value={view.0} onchange={move |v: String| go(&v, priority, 1)}
                        options={VIEWS.iter().map(|(key, label, count)| {
                            let count = summary.data().map_or(0, |data| n(data, count));
                            let title = if count > 0 { format!("{label} ({})", num(count)) } else { (*label).to_owned() };
                            ((*key).to_owned(), title)
                        }).collect::<Vec<_>>()} />
                </div>
                <div role="group" aria-label="Status" class="dl-tabs">
                    {for VIEWS.iter().map(|(key, label, count)| {
                        let count = summary.data().map_or(0, |data| n(data, count));
                        html! {
                            <button type="button" class="dl-btn small ghost" aria-pressed={(*key == view.0).to_string()}
                                onclick={move |_| go(key, priority, 1)}>
                                {*label}
                                if count > 0 { <span class="dl-count">{num(count)}</span> }
                            </button>
                        }
                    })}
                </div>
                <Select label="Priorität:" value={priority} onchange={
                    let view = view.0;
                    move |p: String| go(view, &p, 1)
                } options={
                    let mut options = vec![("all".to_owned(), "Alle Prioritäten".to_owned())];
                    options.extend(priorities());
                    options
                } />
            </div>

            if jobs.loading() { {rows("Aufträge werden geladen", 3)} }
            if let Some(error) = &jobs.error { {failure(error, jobs.reload())} }
            if jobs.body.is_some() && shown.is_empty() {
                <div class="card">
                    if filtered {
                        {empty("download", "Keine passenden Aufträge", &format!(
                            "In dieser Ansicht ({}{}) gibt es keine Aufträge. Wähle eine andere Ansicht oder setze die Filter zurück.",
                            view.1, if priority == "all" { "" } else { ", mit dem gewählten Prioritätsfilter" }),
                            html! { <button type="button" class="dl-btn" onclick={|_| go("all", "all", 1)}>{"Filter zurücksetzen"}</button> })}
                    } else {
                        {empty("download", "Keine Aufträge vorhanden", "Suche nach einem Künstler oder Album, um den ersten Auftrag zu starten.",
                            html! { <a href="/discover" class="dl-btn primary">{"Zur Suche"}</a> })}
                    }
                </div>
            }
            if !shown.is_empty() {
                if let Some(total) = total {
                    <p class="muted dl-small">
                        {plural(total, "Auftrag", "Aufträge")}{" in dieser Ansicht"}
                        if total > PAGE { {format!(" · Seite {}", num(page))} }
                    </p>
                }
                <div class="dl-stack">
                    {for shown.iter().map(|job| html! {
                        <JobCard key={s(job, "id").to_owned()} job={job.clone()} track={tracks.of(job)} on_changed={changed.clone()} />
                    })}
                </div>
                {pager(page, total.unwrap_or(0), view.0, priority)}
            }
            if *cleaning {
                <Cleanup on_close={let cleaning = cleaning.clone(); move |()| cleaning.set(false)} on_done={refresh} />
            }
        </>
    }
}

fn pager(page: i64, total: i64, view: &'static str, priority: &'static str) -> Html {
    let pages = (total + PAGE - 1) / PAGE;
    if pages <= 1 {
        return html! {};
    }
    let to = |page: i64| move |_: MouseEvent| go(view, priority, page);
    html! {
        <nav class="dl-between dl-pager" aria-label="Seiten">
            <span class="muted dl-small">{format!("Zeige {}–{} von {}", num((page - 1) * PAGE + 1), num((page * PAGE).min(total)), num(total))}</span>
            <span>
                <button type="button" class="dl-btn icon small" aria-label="Vorherige Seite" disabled={page <= 1} onclick={to(page - 1)}>{icon("chevron-left")}</button>
                {for page_numbers(page, pages).into_iter().map(|p| match p {
                    None => html! { <span class="muted">{"…"}</span> },
                    Some(p) => html! {
                        <button type="button" class="dl-btn small ghost" aria-current={(p == page).then_some("page")} onclick={to(p)}>{p}</button>
                    },
                })}
                <button type="button" class="dl-btn icon small" aria-label="Nächste Seite" disabled={page >= pages} onclick={to(page + 1)}>{icon("chevron-right")}</button>
            </span>
        </nav>
    }
}

#[derive(Properties, PartialEq)]
struct CleanupProps {
    on_close: Callback<()>,
    on_done: Callback<()>,
}

#[component(Cleanup)]
fn cleanup(props: &CleanupProps) -> Html {
    let days = use_state_eq(|| "30".to_owned());
    let pending = use_state_eq(|| false);
    let result = use_state_eq(|| None::<Result<String, String>>);
    let alive = use_alive();
    let onclick = {
        let (days, pending, result) = (days.clone(), pending.setter(), result.setter());
        let (close, done) = (props.on_close.clone(), props.on_done.clone());
        Callback::from(move |_: MouseEvent| {
            let path = format!("/jobs/history?older_than_days={}", *days);
            let (pending, result, alive) = (pending.clone(), result.clone(), alive.clone());
            let (close, done) = (close.clone(), done.clone());
            pending.set(true);
            result.set(None);
            spawn_local(async move {
                let answer = api::request("DELETE", &path, None).await;
                let ok = answer.is_ok();
                result.set(Some(answer.map(|a| {
                    format!(
                        "{} und {} erfolgreich aus dem Verlauf entfernt.",
                        plural(n(&a, "deleted_jobs"), "Auftrag", "Aufträge"),
                        plural(n(&a, "deleted_items"), "Titel", "Titel")
                    )
                })));
                pending.set(false);
                if ok {
                    done.emit(());
                    TimeoutFuture::new(1800).await;
                    if alive.get() {
                        close.emit(());
                    }
                }
            });
        })
    };
    html! {
        <Modal title="Auftragsverlauf bereinigen" on_close={props.on_close.clone()}
            text="Löscht alte abgeschlossene und abgebrochene Aufträge aus der Datenbank.">
            <p class="dl-notice"><span><b>{"Sicherheitsgarantie: "}</b>
                {"Ihre Musikbibliothek, Audiodateien, Metadaten und Cover bleiben zu 100% unberührt. Es werden ausschließlich Verlaufsdaten der Aufträge entfernt."}</span></p>
            <Select label="Aufträge löschen, die älter sind als:" value={(*days).clone()}
                onchange={let days = days.clone(); move |value| days.set(value)}
                options={[("7", "7 Tage"), ("14", "14 Tage"), ("30", "30 Tage (Standard)"), ("60", "60 Tage"), ("90", "90 Tage")]
                    .map(|(v, l)| (v.to_owned(), l.to_owned())).to_vec()} />
            {match &*result {
                Some(Ok(text)) => html! { <p role="status">{text.clone()}</p> },
                Some(Err(text)) => html! { <p role="alert" class="error">{text.clone()}</p> },
                None => html! {},
            }}
            <footer>
                <button type="button" class="dl-btn ghost" disabled={*pending} onclick={props.on_close.reform(|_| ())}>{"Abbrechen"}</button>
                <button type="button" class="dl-btn danger" disabled={*pending || matches!(&*result, Some(Ok(_)))} {onclick}>
                    {busy_icon(*pending, "trash-2")}{"Jetzt bereinigen"}
                </button>
            </footer>
        </Modal>
    }
}
