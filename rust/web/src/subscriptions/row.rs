//! The table. Only the rows in and around the viewport exist in the DOM.
use super::{model::*, ui::*};
use gloo_events::{EventListener, EventListenerOptions};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    rc::Rc,
};
use yew::prelude::*;

pub enum Op {
    Select,
    Sync,
    Edit,
    Delete,
    Update(Value),
}
pub type OnOp = Callback<(Rc<Sub>, Op)>;

#[derive(Properties, PartialEq)]
pub struct TableProps {
    pub subs: Rc<Vec<Rc<Sub>>>,
    pub selected: Rc<HashSet<String>>,
    pub failures: Rc<HashMap<String, String>>,
    pub manage: bool,
    pub on: OnOp,
    pub on_all: Callback<MouseEvent>,
}

#[component]
pub fn Table(p: &TableProps) -> Html {
    let body = use_node_ref();
    let range = use_state_eq(|| (0, 40));
    let measure = {
        let (body, range) = (body.clone(), range.setter());
        use_callback((), move |(), _| {
            if let (Some(body), Some(height)) = (
                body.cast::<web_sys::Element>(),
                web_sys::window()
                    .and_then(|w| w.inner_height().ok())
                    .and_then(|h| h.as_f64()),
            ) {
                range.set(window(body.get_bounding_client_rect().top(), height));
            }
        })
    };
    {
        let measure = measure.clone();
        use_effect_with((), move |_| {
            // Captured on the window, because scroll events do not bubble.
            let listeners = web_sys::window().map(|window| {
                ["scroll", "resize"].map(|name| {
                    let measure = measure.clone();
                    EventListener::new_with_options(
                        &window,
                        name,
                        EventListenerOptions::run_in_capture_phase(),
                        move |_| measure.emit(()),
                    )
                })
            });
            move || drop(listeners)
        });
    }
    // The toolbar above the list comes and goes, which moves the rows.
    use_effect(move || measure.emit(()));

    let total = p.subs.len();
    let (first, last) = clamp(*range, total);
    let all = total > 0 && p.subs.iter().all(|s| p.selected.contains(&s.id));
    let gap = |key: &'static str, rows: usize| {
        // The height attribute instead of a style, which the page's policy blocks. One cell only:
        // spanning hidden columns would create them and take their width from the artist.
        (rows > 0).then(|| {
            html! { <tr {key} aria-hidden="true"><td height={(rows as f64 * ROW).to_string()} /></tr> }
        })
    };
    html! {
        <div class="sub-table">
            <table aria-rowcount={(total + 1).to_string()}>
                <caption class="sub-sr">{"Abonnierte Künstler"}</caption>
                <thead>
                    <tr aria-rowindex="1">
                        if p.manage { <th class="c-tick">{tick("Alle auswählen".into(), all, p.on_all.clone())}</th> }
                        <th scope="col" class="c-artist">{"Künstler"}</th>
                        <th scope="col" class="c-provider">{"Provider"}</th>
                        <th scope="col" class="c-status">{"Status"}</th>
                        <th scope="col" class="c-auto">{"Downloads"}</th>
                        <th scope="col" class="c-filter">{"Filter"}</th>
                        <th scope="col" class="c-date">{"Zuletzt geprüft"}</th>
                        <th scope="col" class="c-date c-next">{"Nächste Prüfung"}</th>
                        if p.manage { <th scope="col" class="c-actions">{"Aktionen"}</th> }
                    </tr>
                </thead>
                <tbody ref={body}>
                    { for gap("gap-top", first) }
                    { for p.subs[first..last].iter().enumerate().map(|(i, sub)| html! {
                        <Row key={sub.id.clone()} sub={sub.clone()} index={first + i + 2} manage={p.manage}
                            selected={p.selected.contains(&sub.id)} failure={p.failures.get(&sub.id).cloned()} on={p.on.clone()} />
                    }) }
                    { for gap("gap-bottom", total - last) }
                </tbody>
            </table>
        </div>
    }
}

#[derive(Properties, PartialEq)]
struct RowProps {
    sub: Rc<Sub>,
    index: usize,
    manage: bool,
    selected: bool,
    failure: Option<String>,
    on: OnOp,
}

#[component]
fn Row(p: &RowProps) -> Html {
    let s = &*p.sub;
    let confirming = use_state_eq(|| false);
    let cancel = use_node_ref();
    {
        // The button that opened the question is gone; "abbrechen" is the safe one to focus.
        let cancel = cancel.clone();
        use_effect_with(*confirming, move |_| {
            if let Some(button) = cancel.cast::<web_sys::HtmlElement>() {
                let _ = button.focus();
            }
        });
    }
    let op = |make: fn(&Sub) -> Op| {
        let sub = p.sub.clone();
        p.on.reform(move |_: MouseEvent| (sub.clone(), make(&sub)))
    };
    let confirm = |value: bool| {
        let confirming = confirming.setter();
        move |_: MouseEvent| confirming.set(value)
    };
    let onchange = {
        let sub = p.sub.clone();
        p.on.reform(move |e: Event| {
            let input: web_sys::HtmlInputElement = e.target_unchecked_into();
            let wanted = input.checked();
            // Shows the stored value until the server confirmed the new one.
            input.set_checked(sub.auto_download);
            (sub.clone(), Op::Update(json!({"auto_download": wanted})))
        })
    };
    let (tone, status) = match s.last_sync_status.as_str() {
        "success" => ("ok", "Erfolgreich"),
        "partial" => ("warn", "Teilweise"),
        "failed" => ("bad", "Fehlgeschlagen"),
        _ => ("", "Noch nicht geprüft"),
    };
    let href = format!(
        "/artists/{}?provider={}",
        crate::api::encode(&s.artist_source_id),
        crate::api::encode(&s.provider)
    );
    let filter = s.filter_text();
    let error = |text: &String, role: Option<&'static str>| html! { <p class="sub-error" title={text.clone()} {role}>{text}</p> };
    let pause = if s.enabled { "Pausieren" } else { "Fortsetzen" };
    html! {
        <tr aria-rowindex={p.index.to_string()} class={classes!("sub-row", p.selected.then_some("selected"), (!s.enabled).then_some("paused"))}>
            if p.manage {
                <td class="c-tick">{tick(format!("{} auswählen", s.artist_name), p.selected, op(|_| Op::Select))}</td>
            }
            <td class="c-artist">
                <div class="sub-artist">
                    <Cover name={s.artist_name.clone()} key={s.artist_image_url.clone().unwrap_or_default()} src={s.artist_image_url.clone()} />
                    <div>
                        <a {href} title={s.artist_name.clone()}>{&s.artist_name}</a>
                        <span class="sub-compact">{format!("{} · {}", s.provider, if !s.enabled { "Pausiert" } else { status })}</span>
                        { for s.last_error.as_ref().filter(|e| !e.is_empty()).map(|e| error(e, None)) }
                        { for p.failure.as_ref().map(|e| error(e, Some("alert"))) }
                    </div>
                </div>
            </td>
            <td class="c-provider">{badge("code", s.provider.clone())}</td>
            <td class="c-status">
                <div class="sub-badges">
                    if s.syncing { {badge("accent", "Wird geprüft")} } else { {badge(tone, status)} }
                    if !s.enabled { {badge("", "Pausiert")} }

                </div>
            </td>
            <td class="c-auto">
                if p.manage {
                    <label class="sub-check">
                        <input type="checkbox" checked={s.auto_download} {onchange} aria-label={format!("Automatische Downloads für {}", s.artist_name)} />
                        {if s.auto_download { "Aktiv" } else { "Aus" }}
                    </label>
                } else {
                    {if s.auto_download { "Automatisch" } else { "Manuell" }}
                }
            </td>
            <td class="c-filter" title={filter.clone()}>{filter}</td>
            <td class="c-date" title={s.last_sync_at.as_deref().map(date_time)}>
                {s.last_sync_at.as_deref().map_or("nie".into(), relative)}
            </td>
            <td class="c-date c-next" title={date_time(&s.next_sync_at)}>
                {if s.enabled { relative(&s.next_sync_at) } else { "pausiert".into() }}
            </td>
            if p.manage {
                <td class="c-actions">
                    if *confirming {
                        <button type="button" class="sub-btn small bad" aria-label={format!("{} wirklich entfernen", s.artist_name)} onclick={op(|_| Op::Delete)}>{"Wirklich entfernen"}</button>
                        <button ref={cancel} type="button" class="sub-btn small ghost" aria-label="Entfernen abbrechen" title="Abbrechen" onclick={confirm(false)}>{icon(CLOSE)}</button>
                    } else {
                        <button type="button" class={classes!("sub-btn", "small", "ghost", s.syncing.then_some("busy"))} disabled={s.syncing} aria-label="Jetzt prüfen" title="Jetzt prüfen" onclick={op(|_| Op::Sync)}>
                            {icon(REFRESH)}<span class="sub-wide">{"Jetzt prüfen"}</span>
                        </button>
                        <button type="button" class="sub-btn small ghost" aria-label={format!("Filter und Priorität für {}", s.artist_name)} title="Filter & Priorität" onclick={op(|_| Op::Edit)}>{icon(SETTINGS)}</button>
                        <button type="button" class="sub-btn small ghost sub-pause" title={pause} onclick={op(|s| Op::Update(json!({"enabled": !s.enabled})))}>{pause}</button>
                        <button type="button" class="sub-btn small ghost" aria-label={format!("{} entfernen", s.artist_name)} title="Abonnement entfernen" onclick={confirm(true)}>{icon(TRASH)}</button>
                    }
                </td>
            }
        </tr>
    }
}
