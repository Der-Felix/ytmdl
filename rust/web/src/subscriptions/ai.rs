//! Filling the subscriptions with an AI assistant: copy a prompt, paste the
//! answer, check every match, subscribe. Nothing here talks to an AI service.
use super::{model::*, ui::*};
use crate::api;
use serde::Deserialize;
use serde_json::json;
use std::{collections::HashSet, rc::Rc};
use wasm_bindgen_futures::{JsFuture, spawn_local};
use yew::prelude::*;

/// Subscriptions are Deezer artists.
const PROVIDER: &str = "deezer";
/// The most names one POST /subscriptions/match accepts.
const CHUNK: usize = 50;

#[derive(Properties, PartialEq)]
pub struct AiProps {
    pub subs: Rc<Vec<Rc<Sub>>>,
    pub on_close: Callback<()>,
    pub on_subscribed: Callback<()>,
}

#[derive(Clone, Copy, PartialEq)]
enum Stage {
    Compose,
    Checking,
    Review,
    Subscribing,
    Done,
}

#[derive(Clone, PartialEq, Default, Deserialize)]
#[serde(default)]
struct Candidate {
    source_id: String,
    name: String,
    image_url: Option<String>,
    source_url: Option<String>,
    fans: Option<usize>,
    subscription_id: Option<String>,
}
impl Candidate {
    fn subscribed(&self) -> bool {
        self.subscription_id.as_ref().is_some_and(|s| !s.is_empty())
    }
    fn fans(&self) -> Option<String> {
        self.fans
            .filter(|n| *n > 0)
            .map(|n| format!("{} Fans", number(n)))
    }
}
#[derive(Clone, PartialEq, Default, Deserialize)]
#[serde(default)]
struct Match {
    name: String,
    status: String,
    candidates: Vec<Candidate>,
    selected: i64,
    error: Option<String>,
}
#[derive(Default, Deserialize)]
#[serde(default)]
struct Matches {
    matches: Vec<Match>,
    duplicates: usize,
}

/// The candidate chosen for a name, and whether to subscribe to it.
type Choice = Option<(usize, bool)>;

async fn copy(text: &str) -> bool {
    let Some(window) = web_sys::window() else {
        return false;
    };
    let clipboard = window.navigator().clipboard();
    // Undefined without a secure context, as on a plain http address.
    !clipboard.is_undefined() && JsFuture::from(clipboard.write_text(text)).await.is_ok()
}

#[component]
pub fn AiDialog(p: &AiProps) -> Html {
    let stage = use_state(|| Stage::Compose);
    let wish = use_state(String::new);
    let copied = use_state_eq(|| None::<bool>);
    let answer = use_state(String::new);
    let progress = use_state(|| (0, 0));
    let matches = use_state(|| Rc::new(Vec::<Match>::new()));
    let duplicates = use_state(|| 0);
    let choices = use_state(Vec::<Choice>::new);
    let outcome = use_state(|| (0, Vec::<String>::new()));
    let error = use_state(|| None::<String>);
    let prompt_node = use_node_ref();
    let open = use_mut_ref(|| true);
    {
        let open = open.clone();
        use_effect_with((), move |_| move || *open.borrow_mut() = false);
    }
    {
        let node = prompt_node.clone();
        use_effect_with(*copied, move |copied| {
            if let (Some(false), Some(text)) = (copied, node.cast::<web_sys::HtmlTextAreaElement>())
            {
                text.select();
            }
        });
    }
    let text = use_memo((p.subs.clone(), (*wish).clone()), |(subs, wish)| {
        let mut subs = (**subs).clone();
        subs.sort_by_key(|s| s.rank);
        prompt(subs.iter().map(|s| s.artist_name.as_str()), wish)
    });
    let names = use_memo((*answer).clone(), |answer| parse_names(answer));
    let count = names.len().min(MAX_PASTED);

    let on_copy = {
        let (copied, text) = (copied.setter(), text.clone());
        move |_: MouseEvent| {
            let (copied, text) = (copied.clone(), text.clone());
            spawn_local(async move { copied.set(Some(copy(&text).await)) });
        }
    };
    let check = {
        let (names, open) = (names.clone(), open.clone());
        let (stage, progress, error) = (stage.setter(), progress.setter(), error.setter());
        let (matches, duplicates, choices) =
            (matches.setter(), duplicates.setter(), choices.setter());
        move |_: MouseEvent| {
            let (names, open) = (names.clone(), open.clone());
            let (stage, progress, error) = (stage.clone(), progress.clone(), error.clone());
            let (matches, duplicates, choices) =
                (matches.clone(), duplicates.clone(), choices.clone());
            error.set(None);
            progress.set((0, count));
            stage.set(Stage::Checking);
            spawn_local(async move {
                let mut found = Vec::new();
                let mut dropped = names.len() - count;
                for chunk in names[..count].chunks(CHUNK) {
                    let body = json!({"provider": PROVIDER, "names": chunk});
                    let result = api::request("POST", "/subscriptions/match", Some(body))
                        .await
                        .and_then(|v| {
                            serde_json::from_value::<Matches>(v)
                                .map_err(|_| "Ungültige Serverantwort.".into())
                        });
                    if !*open.borrow() {
                        return;
                    }
                    match result {
                        Ok(result) => {
                            found.extend(result.matches);
                            dropped += result.duplicates;
                        }
                        Err(message) => {
                            error.set(Some(message));
                            stage.set(Stage::Compose);
                            return;
                        }
                    }
                    progress.set((found.len().min(count), count));
                }
                // What needs a decision comes first.
                found.sort_by_key(|m| match m.status.as_str() {
                    "ambiguous" => 0,
                    "matched" => 1,
                    "failed" => 2,
                    "not_found" => 3,
                    _ => 4,
                });
                choices.set(
                    found
                        .iter()
                        .map(|m| {
                            let index = usize::try_from(m.selected).ok()?;
                            Some((index, m.status == "matched"))
                        })
                        .collect(),
                );
                matches.set(Rc::new(found));
                duplicates.set(dropped);
                stage.set(Stage::Review);
            });
        }
    };

    // Two names can lead to the same artist; it is subscribed once.
    let mut seen = HashSet::new();
    let chosen: Vec<Candidate> = matches
        .iter()
        .zip(choices.iter())
        .filter_map(|(m, choice)| {
            let (index, _) = choice.filter(|c| c.1)?;
            let candidate = m.candidates.get(index).filter(|c| !c.subscribed())?;
            seen.insert(&candidate.source_id).then(|| candidate.clone())
        })
        .collect();
    let chosen_count = chosen.len();
    let subscribe = {
        let (stage, progress, outcome) = (stage.setter(), progress.setter(), outcome.setter());
        let done = p.on_subscribed.clone();
        move |_: MouseEvent| {
            let (stage, progress, outcome) = (stage.clone(), progress.clone(), outcome.clone());
            let (chosen, open, done) = (chosen.clone(), open.clone(), done.clone());
            progress.set((0, chosen.len()));
            stage.set(Stage::Subscribing);
            spawn_local(async move {
                let (mut created, mut errors) = (0, Vec::new());
                for (i, c) in chosen.iter().enumerate() {
                    if !*open.borrow() {
                        break;
                    }
                    let mut body = json!({"provider": PROVIDER, "artist_source_id": c.source_id, "artist_name": c.name});
                    if let Some(url) = &c.image_url {
                        body["artist_image_url"] = json!(url);
                    }
                    match api::request("POST", "/subscriptions", Some(body)).await {
                        Ok(_) => created += 1,
                        Err(message) => errors.push(format!("{}: {message}", c.name)),
                    }
                    progress.set((i + 1, chosen.len()));
                }
                outcome.set((created, errors));
                stage.set(Stage::Done);
                if created > 0 {
                    done.emit(());
                }
            });
        }
    };
    let go = |to: Stage| {
        let stage = stage.setter();
        move |_: MouseEvent| stage.set(to)
    };
    let close = p.on_close.reform(|_: MouseEvent| ());
    let cancel = html! { <button type="button" class="sub-btn ghost" onclick={close.clone()}>{"Abbrechen"}</button> };

    let (description, body, footer) = match *stage {
        Stage::Compose => {
            let on_wish = {
                let (wish, copied) = (wish.setter(), copied.setter());
                move |e: InputEvent| {
                    wish.set(
                        e.target_unchecked_into::<web_sys::HtmlInputElement>()
                            .value(),
                    );
                    copied.set(None);
                }
            };
            let on_answer = {
                let answer = answer.setter();
                move |e: InputEvent| {
                    answer.set(
                        e.target_unchecked_into::<web_sys::HtmlTextAreaElement>()
                            .value(),
                    )
                }
            };
            let recognised = match names.len() {
                0 => "Noch keine Namen erkannt.".into(),
                1 => "1 Name erkannt.".into(),
                n => format!("{} Namen erkannt.", number(n)),
            };
            (
                "Gib deine Künstler an ChatGPT, Claude oder eine andere KI und lass dir passende vorschlagen.",
                html! { <>
                    <section>
                        <h3>{"1. Liste für die KI kopieren"}</h3>
                        <p class="sub-muted">{format!("Der Text enthält deine {} und bittet um {SUGGESTIONS} Vorschläge, einen Namen pro Zeile.", artists(p.subs.len()))}</p>
                        <div class="sub-copy">
                            <input class="sub-input" value={(*wish).clone()} oninput={on_wish} maxlength="200" aria-label="Wunsch an die KI" placeholder="Wunsch, optional: z. B. mehr Deutschrap aus den 2000ern" />
                            <button type="button" class="sub-btn main" disabled={p.subs.is_empty()} onclick={on_copy}>{if *copied == Some(true) { "Kopiert" } else { "Für KI kopieren" }}</button>
                        </div>
                        if *copied == Some(false) {
                            <p class="sub-warn" role="alert">{"Der Browser hat das Kopieren nicht erlaubt. Der Text unten ist markiert: kopiere ihn mit Strg+C oder ⌘C."}</p>
                        }
                        <details open={*copied == Some(false)}>
                            <summary>{"Text ansehen"}</summary>
                            <textarea ref={prompt_node} class="sub-input" readonly={true} rows="8" aria-label="Text für die KI" value={(*text).clone()} />
                        </details>
                    </section>
                    <section>
                        <h3>{"2. Antwort der KI einfügen"}</h3>
                        <textarea class="sub-input" rows="7" aria-label="Antwort der KI" value={(*answer).clone()} oninput={on_answer}
                            placeholder={"Die Antwort hier einfügen, ein Künstler pro Zeile.\nNummern, Aufzählungszeichen und kurze Erklärungen werden entfernt."} />
                        <p class="sub-muted" aria-live="polite">
                            {recognised}
                            if names.len() > MAX_PASTED { {format!(" Geprüft werden die ersten {MAX_PASTED}.")} }
                        </p>
                    </section>
                </> },
                html! { <>
                    {cancel}
                    <button type="button" class="sub-btn main" disabled={count == 0} onclick={check}>
                        {if count > 0 { format!("{count} Namen prüfen") } else { "Namen prüfen".into() }}
                    </button>
                </> },
            )
        }
        Stage::Checking | Stage::Subscribing => {
            let checking = *stage == Stage::Checking;
            let (done, total) = *progress;
            let label = format!(
                "{} von {} {}",
                number(done),
                number(total),
                if checking {
                    "Namen geprüft"
                } else {
                    "abonniert"
                }
            );
            (
                if checking {
                    "Die Namen werden bei Deezer gesucht."
                } else {
                    "Die ausgewählten Künstler werden abonniert."
                },
                html! { <div aria-live="polite">
                    <p>{label}</p>
                    <progress aria-label="Fortschritt" value={done.to_string()} max={total.max(1).to_string()} />
                    if checking { <p class="sub-muted">{"Deezer begrenzt die Anfragen, darum dauert das bei vielen Namen etwas."}</p> }
                </div> },
                cancel,
            )
        }
        Stage::Review => {
            let on_choice = {
                let choices = choices.clone();
                Callback::from(move |(at, choice): (usize, (usize, bool))| {
                    let mut next = (*choices).clone();
                    next[at] = Some(choice);
                    choices.set(next);
                })
            };
            let summary = [
                ("matched", "ok", "gefunden"),
                ("ambiguous", "warn", "zur Auswahl"),
                ("subscribed", "", "schon abonniert"),
                ("not_found", "", "nicht gefunden"),
                ("failed", "bad", "Suche fehlgeschlagen"),
            ]
            .into_iter()
            .map(|(status, tone, label)| {
                let n = matches.iter().filter(|m| m.status == status).count();
                (n, tone, label)
            })
            .chain([(*duplicates, "", "doppelt, übersprungen")])
            .filter(|(n, tone, _)| *n > 0 || *tone == "ok");
            (
                "Prüfe, welcher Künstler zu jedem Namen gefunden wurde. Abonniert wird erst, wenn du bestätigst.",
                html! { <>
                    <div class="sub-badges">{ for summary.map(|(n, tone, label)| badge(tone, format!("{n} {label}"))) }</div>
                    if matches.is_empty() {
                        <p class="sub-muted">{"Keiner der Namen konnte geprüft werden."}</p>
                    } else {
                        <ul class="sub-matches">
                            { for (0..matches.len()).map(|at| html! {
                                <MatchRow key={at} list={(*matches).clone()} {at} choice={choices[at]} on={on_choice.clone()} />
                            }) }
                        </ul>
                    }
                </> },
                html! { <>
                    <button type="button" class="sub-btn ghost" onclick={go(Stage::Compose)}>{"Zurück"}</button>
                    <button type="button" class="sub-btn main" disabled={chosen_count == 0} onclick={subscribe}>
                        {if chosen_count > 0 { format!("{} abonnieren", artists(chosen_count)) } else { "Nichts ausgewählt".into() }}
                    </button>
                </> },
            )
        }
        Stage::Done => (
            "Fertig.",
            html! { <>
                <p class="sub-success" role="status">
                    <strong>{format!("{} abonniert", artists(outcome.0))}</strong><br />
                    {"Die neuen Abos folgen den Standard-Einstellungen für Abonnements und werden gleich das erste Mal geprüft."}
                </p>
                if !outcome.1.is_empty() {
                    <h3>{"Nicht abonniert:"}</h3>
                    <ul class="sub-list">{ for outcome.1.iter().map(|e| html! { <li class="sub-error">{e}</li> }) }</ul>
                }
            </> },
            html! { <button type="button" class="sub-btn main" onclick={close}>{"Fertig"}</button> },
        ),
    };
    html! {
        <Dialog title="Mit KI ergänzen" text={description} on_close={p.on_close.clone()} {footer}>
            {alert(&error)}
            {body}
        </Dialog>
    }
}

#[derive(Properties, PartialEq)]
struct MatchProps {
    list: Rc<Vec<Match>>,
    at: usize,
    choice: Choice,
    on: Callback<(usize, (usize, bool))>,
}

#[component]
fn MatchRow(p: &MatchProps) -> Html {
    let m = &p.list[p.at];
    // Open where a choice is needed, one click away where the match is clear.
    let picking = use_state_eq(|| m.status == "ambiguous");
    let current = p
        .choice
        .and_then(|(index, on)| Some((index, on, m.candidates.get(index)?)));
    let candidate = current.map(|c| c.2);
    let subscribed = candidate.is_some_and(Candidate::subscribed);
    let selectable = candidate.is_some() && !subscribed;
    let name = candidate.map_or(&m.name, |c| &c.name);
    let (tone, label) = match m.status.as_str() {
        _ if subscribed => ("", "Schon abonniert"),
        "matched" => ("ok", "Gefunden"),
        "ambiguous" => ("warn", "Auswahl"),
        "subscribed" => ("", "Schon abonniert"),
        "failed" => ("bad", "Fehlgeschlagen"),
        _ => ("", "Nicht gefunden"),
    };
    let details: Vec<String> = [
        candidate
            .filter(|c| c.name.to_lowercase() != m.name.to_lowercase())
            .map(|_| format!("Eingegeben: {}", m.name)),
        candidate.and_then(Candidate::fans),
        m.error.clone().filter(|_| m.status == "failed"),
    ]
    .into_iter()
    .flatten()
    .collect();
    let image = candidate.and_then(|c| c.image_url.clone());
    let onchange = {
        let (at, index) = (p.at, current.map_or(0, |c| c.0));
        p.on.reform(move |e: Event| {
            let on = e.target_unchecked_into::<web_sys::HtmlInputElement>();
            (at, (index, on.checked()))
        })
    };
    let onpick = {
        let (at, list, on) = (p.at, p.list.clone(), p.on.clone());
        move |value: String| {
            let index = value.parse().unwrap_or(0);
            let free = list[at]
                .candidates
                .get(index)
                .is_some_and(|c| !c.subscribed());
            on.emit((at, (index, free)));
        }
    };
    let link = candidate
        .and_then(|c| c.source_url.clone())
        .filter(|u| u.starts_with("https://"));
    html! {
        <li>
            <input type="checkbox" checked={selectable && current.is_some_and(|c| c.1)} disabled={!selectable} {onchange} aria-label={format!("{name} abonnieren")} />
            <Cover key={image.clone().unwrap_or_default()} src={image.clone()} />
            <div class="sub-match">
                <strong>{name}</strong>
                if let Some(href) = link {
                    {" "}<a {href} target="_blank" rel="noreferrer" aria-label={format!("{name} bei Deezer öffnen")}>{"↗"}</a>
                }
                <p class="sub-muted">{details.join(" · ")}</p>
                if let Some((index, ..)) = current.filter(|_| m.candidates.len() > 1) {
                    if *picking {
                        <Select label={format!("Künstler für {} wählen", m.name)} value={index.to_string()} onchange={onpick}
                            options={m.candidates.iter().enumerate().map(|(i, c)| {
                                let mut label = c.name.clone();
                                if let Some(fans) = c.fans() { label += &format!(" · {fans}"); }
                                if c.subscribed() { label += " · schon abonniert"; }
                                (i.to_string().into(), label.into())
                            }).collect::<Options>()} />
                    } else {
                        <button type="button" class="sub-link" onclick={let picking = picking.setter(); move |_| picking.set(true)}>{"Anderen wählen"}</button>
                    }
                }
            </div>
            {badge(tone, label)}
        </li>
    }
}
