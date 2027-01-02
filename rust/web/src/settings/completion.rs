//! Completing albums with copies of songs the library already holds: scan, review, apply.
use super::http::{ApiError, call};
use super::problems;
use super::ui::{
    Dialog, Load, Notice, badge, bytes, click, date_time, figure, flag, items, notice, num, number,
    plural, progress, region, text, until, use_load, use_poll,
};
use gloo_net::http::Method;
use serde_json::Value;
use yew::prelude::*;

const PATH: &str = "/library/complete-releases";

/// A scanned result splits into the cases a person acts on differently.
#[derive(Clone, Copy, PartialEq, Debug)]
enum View {
    Idle,
    Scanning,
    Ready,
    Complete,
    Expired,
    Applied,
    Failed,
    Cancelled,
}

/// `valid`: the result has not expired and the server has not refused it as stale.
fn view_of(status: &Value, valid: bool) -> View {
    let result = &status["result"];
    match text(status, "state") {
        "scanning" => View::Scanning,
        "failed" => View::Failed,
        "cancelled" => View::Cancelled,
        "scanned" if !text(status, "applied_at").is_empty() => View::Applied,
        "scanned" if num(result, "copies") == 0.0 || num(result, "releases_incomplete") == 0.0 => {
            View::Complete
        }
        "scanned" if valid => View::Ready,
        "scanned" => View::Expired,
        _ => View::Idle,
    }
}

fn view_badge(view: View) -> Html {
    let (tone, label) = match view {
        View::Idle => ("", "Nicht geprüft"),
        View::Scanning => ("accent", "Prüft"),
        View::Ready => ("warning", "Lücken gefunden"),
        View::Complete => ("good", "Vollständig"),
        View::Expired => ("", "Veraltet"),
        View::Applied => ("good", "Aufgefüllt"),
        View::Failed => ("bad", "Fehlgeschlagen"),
        View::Cancelled => ("", "Abgebrochen"),
    };
    badge(tone, label)
}

fn albums(count: f64) -> String {
    plural(count, "Album", "Alben")
}

fn failed_reasons(by_code: &Value) -> String {
    let mut counts: Vec<(&String, f64)> = by_code
        .as_object()
        .into_iter()
        .flatten()
        .map(|(code, count)| (code, count.as_f64().unwrap_or_default()))
        .collect();
    counts.sort_by(|a, b| b.1.total_cmp(&a.1));
    let reasons: Vec<String> = counts
        .into_iter()
        .map(|(code, count)| {
            let reason = match code.as_str() {
                "PROVIDER_NOT_FOUND" => "Provider nicht eingerichtet",
                "RELEASE_NOT_FOUND" => "beim Provider nicht gefunden",
                "PROVIDER_UNAVAILABLE" => "Provider nicht erreichbar",
                "PROVIDER_RATE_LIMITED" => "Provider drosselt Anfragen",
                other => problems::explain(other, None).title,
            };
            format!("{} × {reason}", number(count))
        })
        .collect();
    reasons.join(", ")
}

/// What was left alone and why, so the figures add up.
fn explanations(result: &Value) -> Html {
    let (held, unknown) = (num(result, "held_tracks"), num(result, "unknown_tracks"));
    let (failed, sourceless) = (
        num(result, "releases_failed"),
        num(result, "releases_without_source"),
    );
    let pick =
        |count: f64, one: &'static str, many: &'static str| if count == 1.0 { one } else { many };
    let mut lines = vec![format!(
        "{} geprüft.",
        albums(num(result, "releases_examined"))
    )];
    if held > 0.0 {
        lines.push(format!(
            "{} {} schon im richtigen Album.",
            plural(held, "Song", "Songs"),
            pick(held, "liegt", "liegen")
        ));
    }
    if unknown > 0.0 {
        lines.push(format!(
            "{} {} der Bibliothek ganz und {} hierbei nicht geladen.",
            plural(unknown, "Song", "Songs"),
            pick(unknown, "fehlt", "fehlen"),
            pick(unknown, "wird", "werden")
        ));
    }
    if failed > 0.0 {
        let reasons = failed_reasons(&result["failed_by_code"]);
        let separator = if reasons.is_empty() { "" } else { ": " };
        lines.push(format!(
            "{} {} nicht geprüft werden{separator}{reasons}.",
            albums(failed),
            pick(failed, "konnte", "konnten")
        ));
    }
    if sourceless > 0.0 {
        lines.push(format!(
            "{} ohne Provider-Kennung {} ausgelassen.",
            albums(sourceless),
            pick(sourceless, "wurde", "wurden")
        ));
    }
    html! { <ul class="st-plain muted">{ for lines.into_iter().map(|line| html! { <li>{line}</li> }) }</ul> }
}

fn title_of(error: &ApiError) -> &'static str {
    problems::explain(&error.code, Some(error.status)).title
}

#[derive(Clone, Copy, PartialEq)]
enum Action {
    Scan,
    Cancel,
    Apply,
}

#[component]
pub fn CompleteReleases() -> Html {
    let (status, reload) = use_load(PATH.into(), true);
    let busy = use_state(|| None::<Action>);
    let confirm = use_state(|| false);
    let result = use_state(|| None::<Notice>);
    // What the last apply here queued; the status only says when.
    let applied = use_state(|| None::<Value>);
    // The server refused the apply as stale before the status caught up.
    let stale = use_state(|| false);
    use_poll(
        matches!(&status, Load::Ready(answer) if text(&answer["data"], "state") == "scanning"),
        2000,
        reload.clone(),
    );

    let run = {
        let (busy, confirm, result, applied, stale, reload) = (
            busy.clone(),
            confirm.clone(),
            result.clone(),
            applied.clone(),
            stale.clone(),
            reload.clone(),
        );
        move |action: Action| {
            let (busy, confirm, result, applied, stale, reload) = (
                busy.clone(),
                confirm.clone(),
                result.clone(),
                applied.clone(),
                stale.clone(),
                reload.clone(),
            );
            Callback::from(move |_: MouseEvent| {
                if busy.is_some() {
                    return;
                }
                let (busy, confirm, result, applied, stale, reload) = (
                    busy.clone(),
                    confirm.clone(),
                    result.clone(),
                    applied.clone(),
                    stale.clone(),
                    reload.clone(),
                );
                busy.set(Some(action));
                result.set(None);
                wasm_bindgen_futures::spawn_local(async move {
                    let (method, path) = match action {
                        Action::Scan => (Method::POST, "/library/complete-releases/scan"),
                        Action::Cancel => (Method::DELETE, "/library/complete-releases/scan"),
                        Action::Apply => (Method::POST, "/library/complete-releases/apply"),
                    };
                    match (call(method, path, None).await, action) {
                        (Ok(_), Action::Scan) => {
                            applied.set(None);
                            stale.set(false);
                        }
                        (Ok(_), Action::Cancel) => {}
                        (Ok(answer), Action::Apply) => {
                            let failed = num(&answer, "failed_jobs");
                            result.set(if failed > 0.0 {
                                Notice::new("bad", format!("Nicht alle Alben wurden eingereiht. {} fehlen noch. Auffüllen lässt sich erneut starten.", albums(failed)))
                            } else {
                                Notice::new("good", format!("Auffüllen gestartet: {} eingereiht.", plural(num(&answer, "queued_jobs"), "Auftrag", "Aufträge")))
                            });
                            applied.set(Some(answer));
                        }
                        (Err(error), Action::Scan) if error.code == "ALREADY_EXISTS" => {
                            result.set(Notice::new("", "Eine Prüfung läuft bereits."));
                        }
                        (Err(error), Action::Scan) => result.set(Notice::new(
                            "bad",
                            format!("Prüfung konnte nicht starten: {}.", title_of(&error)),
                        )),
                        // The scan finished in the meantime.
                        (Err(error), Action::Cancel) if error.code == "INVALID_REQUEST" => {}
                        (Err(error), Action::Cancel) => result.set(Notice::new(
                            "bad",
                            format!(
                                "Prüfung konnte nicht abgebrochen werden: {}.",
                                title_of(&error)
                            ),
                        )),
                        (Err(error), Action::Apply) if error.code == "STALE_REPAIR" => {
                            stale.set(true);
                            result.set(Notice::new("bad", "Ergebnis ist nicht mehr gültig. Erneut prüfen, um den aktuellen Stand zu sehen."));
                        }
                        (Err(error), Action::Apply) => result.set(Notice::new(
                            "bad",
                            format!("Auffüllen fehlgeschlagen: {}.", title_of(&error)),
                        )),
                    }
                    confirm.set(false);
                    busy.set(None);
                    reload.emit(());
                });
            })
        }
    };

    // A server that predates the endpoint has nothing to show.
    if matches!(&status, Load::Failed(error) if error.status == 404) {
        return Html::default();
    }
    region(
        &status,
        "Alben vervollständigen wird geladen",
        &reload,
        |status| {
            let found = &status["result"];
            let valid = !*stale && until(text(status, "expires_at"), js_sys::Date::now()).is_some();
            let view = view_of(status, valid);
            let free = found["free_bytes"].as_f64();
            let too_big = free.is_some_and(|free| num(found, "bytes") > free);
            let (done, total) = (
                num(&status["progress"], "done"),
                num(&status["progress"], "total"),
            );
            let time = match (
                view,
                text(status, "finished_at"),
                text(status, "started_at"),
            ) {
                (View::Applied, ..) => {
                    format!("Aufgefüllt: {}", date_time(text(status, "applied_at")))
                }
                (_, "", "") => String::new(),
                (_, "", started) => format!("Gestartet: {}", date_time(started)),
                (_, finished, _) => format!("Geprüft: {}", date_time(finished)),
            };
            let ask = {
                let confirm = confirm.clone();
                move |_: MouseEvent| confirm.set(true)
            };
            let dismiss = {
                let confirm = confirm.clone();
                Callback::from(move |()| confirm.set(false))
            };
            html! {
                <div class="card" id="complete-releases">
                    <div class="row"><h3>{"Alben vervollständigen"}</h3>{ view_badge(view) }<span class="muted st-end">{time}</span></div>
                    <p class="muted">{"Legt Songs, die schon in der Bibliothek liegen, als Kopie auch in die anderen Alben, auf denen sie erscheinen. So zeigen Medienserver vollständige Alben; heruntergeladen wird dabei nichts."}</p>
                    if !flag(status, "setting_enabled") {
                        <p class="muted">{"„Alben vollständig halten“ ist ausgeschaltet: Auffüllen funktioniert hier trotzdem, neue Aufträge halten Alben aber nicht vollständig."}</p>
                    }
                    { match view {
                        View::Idle => Html::default(),
                        View::Scanning => html! {
                            <>
                                <p class="muted">{"Prüft Alben … "}{if total > 0.0 { format!("{} / {}", number(done), number(total)) } else { "Wird ermittelt".into() }}</p>
                                { progress("Fortschritt der Prüfung", if total > 0.0 { Some(done / total * 100.0) } else { None }) }
                            </>
                        },
                        View::Failed => {
                            let info = problems::explain(text(status, "error_code"), None);
                            html! { <div role="alert" class="st-note bad"><strong>{format!("Die Prüfung ist fehlgeschlagen: {}.", info.title)}</strong><p>{info.next_step}</p></div> }
                        }
                        View::Cancelled => html! { <p>{"Die Prüfung wurde abgebrochen."}</p> },
                        View::Expired => html! { <p>{"Das Ergebnis ist älter als 24 Stunden oder nicht mehr aktuell. Erneut prüfen, um den aktuellen Stand zu sehen."}</p> },
                        View::Complete => html! {
                            <><p class="st-good">{"Keine Kopien nötig: Alle Alben enthalten die Songs, die in der Bibliothek liegen."}</p>{ explanations(found) }</>
                        },
                        View::Applied => html! {
                            <>
                                <p class="st-good">{match &*applied {
                                    Some(answer) => format!("{} eingereiht.", plural(num(answer, "queued_jobs"), "Auftrag", "Aufträge")),
                                    None => "Die Aufträge wurden eingereiht.".into(),
                                }}</p>
                                if let Some(already) = applied.as_ref().map(|answer| num(answer, "already_queued")).filter(|count| *count > 0.0) {
                                    <p class="muted">{format!("{} {} schon einen offenen Auftrag.", albums(already), if already == 1.0 { "hatte" } else { "hatten" })}</p>
                                }
                            </>
                        },
                        View::Ready => scan_result(found, free, too_big, text(status, "expires_at")),
                    } }
                    <div class="row">
                        if view == View::Scanning {
                            <button type="button" disabled={busy.is_some()} onclick={run(Action::Cancel)}>{if *busy == Some(Action::Cancel) { "Bricht ab …" } else { "Abbrechen" }}</button>
                        } else {
                            if view == View::Ready { <button type="button" class="primary" disabled={busy.is_some()} onclick={ask}>{"Auffüllen"}</button> }
                            if view == View::Applied { <a href="/downloads">{"Zu den Downloads"}</a> }
                            <button type="button" disabled={busy.is_some()} onclick={run(Action::Scan)}>{
                                if *busy == Some(Action::Scan) { "Startet …" } else if view == View::Idle { "Prüfen" } else { "Erneut prüfen" }
                            }</button>
                        }
                    </div>
                    { notice(&result) }
                    if *confirm && view == View::Ready {
                        <Dialog title="Alben auffüllen?" busy={busy.is_some()} onclose={dismiss.clone()}>
                            <p>{format!("Für {} werden {} angelegt, zusammen etwa {}. Es sind Kopien von Songs, die schon in der Bibliothek liegen.",
                                albums(num(found, "releases_incomplete")), plural(num(found, "copies"), "Datei", "Dateien"), bytes(num(found, "bytes")))}</p>
                            <p class="muted">{"Du kannst die Kopien unter „Downloads“ abbrechen."}</p>
                            if let Some(free) = free.filter(|_| too_big) {
                                <p class="st-note warning">{format!("Frei sind nur {}. Das reicht nicht für alle Kopien.", bytes(free))}</p>
                            }
                            <div class="row st-actions">
                                <button type="button" disabled={busy.is_some()} onclick={click(dismiss)}>{"Abbrechen"}</button>
                                <button type="button" class="primary" disabled={busy.is_some()} onclick={run(Action::Apply)}>{if busy.is_some() { "Wird eingereiht …" } else { "Auffüllen" }}</button>
                            </div>
                        </Dialog>
                    }
                </div>
            }
        },
    )
}

fn scan_result(result: &Value, free: Option<f64>, too_big: bool, expires: &str) -> Html {
    let releases = items(&result["releases"]);
    let incomplete = num(result, "releases_incomplete");
    html! {
        <>
            <dl class="st-figures">
                { figure("Unvollständige Alben", number(incomplete), "") }
                { figure("Kopien anzulegen", number(num(result, "copies")), "") }
                { figure("Benötigter Platz", bytes(num(result, "bytes")), "") }
                { figure("Freier Platz", free.map_or("Unbekannt".into(), bytes), if too_big { "warning" } else { "" }) }
            </dl>
            if let Some(free) = free.filter(|_| too_big) {
                <p role="alert" class="st-note warning">{format!("Der freie Speicher reicht nicht: Die Kopien brauchen {}, frei sind {}. Schaffe vor dem Auffüllen Platz.", bytes(num(result, "bytes")), bytes(free))}</p>
            }
            { explanations(result) }
            <details>
                <summary>{format!("Betroffene Alben ({})", number(incomplete))}</summary>
                <p class="muted">{"„7 von 12“: so viele Songs liegen schon im Album. „+3“: so viele Kopien kommen dazu."}</p>
                <ul class="st-plain st-list st-scroll">
                    { for releases.iter().map(|release| html! {
                        <li class="row" key={text(release, "release_id").to_owned()}>
                            <div class="st-grow"><strong>{text(release, "title").to_owned()}</strong><p class="muted">{text(release, "artist").to_owned()}</p></div>
                            <span class="muted">{format!("{} von {}", number(num(release, "held")), number(num(release, "total")))}</span>
                            <span title={plural(num(release, "copies"), "Kopie", "Kopien")}>{ badge("accent", format!("+{}", number(num(release, "copies")))) }</span>
                        </li>
                    }) }
                </ul>
                if flag(result, "releases_truncated") {
                    <p class="muted">{format!("Angezeigt werden {} von {} Alben. Auffüllen erfasst alle.", number(releases.len() as f64), number(incomplete))}</p>
                }
            </details>
            if !expires.is_empty() { <p class="muted">{format!("Das Ergebnis lässt sich bis {} anwenden.", date_time(expires))}</p> }
        </>
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_a_valid_result_with_gaps_can_be_applied() {
        let scanned = |copies: u32| json!({ "state": "scanned", "result": { "copies": copies, "releases_incomplete": copies } });
        assert_eq!(view_of(&scanned(3), true), View::Ready);
        assert_eq!(view_of(&scanned(3), false), View::Expired);
        assert_eq!(view_of(&scanned(0), true), View::Complete);
        assert_eq!(
            view_of(&json!({ "state": "scanned" }), true),
            View::Complete
        );
        let mut done = scanned(3);
        done["applied_at"] = json!("2027-01-01T00:00:00Z");
        assert_eq!(view_of(&done, true), View::Applied);
        assert_eq!(view_of(&json!({ "state": "idle" }), true), View::Idle);
    }
}
