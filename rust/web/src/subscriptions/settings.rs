//! Settings of one subscription.
use super::{model::*, ui::*};
use crate::api;
use serde_json::{Value, json};
use std::rc::Rc;
use wasm_bindgen_futures::spawn_local;
use yew::prelude::*;

#[derive(Properties, PartialEq)]
pub struct SettingsProps {
    pub sub: Rc<Sub>,
    pub on_save: Callback<Value>,
    pub on_close: Callback<()>,
}

#[component]
pub fn SettingsDialog(p: &SettingsProps) -> Html {
    let s = &p.sub;
    let auto = use_state(|| s.auto_download);
    let appearances = use_state(|| s.include_appearances);
    let priority = use_state(|| s.download_priority.clone().unwrap_or_else(|| "low".into()));
    let filter = use_state(|| {
        s.release_filter.unwrap_or(Filter {
            albums: true,
            singles: true,
            eps: true,
            live: true,
            compilations: true,
            remixes: true,
        })
    });
    // A subscription that follows the server-wide setting reports it as its effective value.
    let global = use_state(|| {
        s.include_appearances
            .is_none()
            .then_some(s.effective_include_appearances)
            .flatten()
    });
    {
        let (global, own) = (global.setter(), s.include_appearances.is_some());
        use_effect_with((), move |_| {
            if own {
                spawn_local(async move {
                    if let Ok(settings) = api::get("/settings").await {
                        global.set(Some(
                            settings["subscription_include_appearances"]
                                .as_bool()
                                .unwrap_or(true),
                        ));
                    }
                });
            }
        });
    }
    let setting = match *global {
        Some(true) => "Wie in den Einstellungen (an)",
        Some(false) => "Wie in den Einstellungen (aus)",
        None => "Wie in den Einstellungen",
    };
    let save = {
        let (save, close) = (p.on_save.clone(), p.on_close.clone());
        let update = json!({
            "auto_download": *auto,
            "download_priority": *priority,
            "release_filter": *filter,
            "include_appearances": *appearances,
        });
        move |_: MouseEvent| {
            save.emit(update.clone());
            close.emit(());
        }
    };
    type Field = fn(&mut Filter) -> &mut bool;
    let types: [(&str, Field); 6] = [
        ("Alben", |f| &mut f.albums),
        ("Singles", |f| &mut f.singles),
        ("EPs", |f| &mut f.eps),
        ("Live-Aufnahmen", |f| &mut f.live),
        ("Compilations", |f| &mut f.compilations),
        ("Remixe", |f| &mut f.remixes),
    ];
    html! {
        <Dialog title="Abonnement-Einstellungen" on_close={p.on_close.clone()}
            text={format!("Legen Sie fest, welche Veröffentlichungen von {} automatisch heruntergeladen werden sollen.", s.artist_name)}
            footer={html! { <>
                <button type="button" class="sub-btn ghost" onclick={p.on_close.reform(|_| ())}>{"Abbrechen"}</button>
                <button type="button" class="sub-btn main" onclick={save}>{"Speichern"}</button>
            </> }}>
            {checkbox("Neue Titel automatisch herunterladen", *auto, Callback::from({ let auto = auto.setter(); move |on| auto.set(on) }))}
            <div class="sub-field">
                <label>{"Beteiligungen laden:"}
                    <Select describedby="sub-appearances-help"
                        value={match *appearances { None => "setting", Some(true) => "always", Some(false) => "never" }}
                        options={options(&[("setting", setting), ("always", "Immer laden"), ("never", "Nie laden")])}
                        onchange={let set = appearances.setter(); move |v: String| set.set(match v.as_str() { "always" => Some(true), "never" => Some(false), _ => None })} />
                </label>
                <p id="sub-appearances-help" class="sub-muted">{"Lädt auch Alben anderer Künstler, an denen dieser Künstler beteiligt ist."}</p>
            </div>
            <label class="sub-field">{"Auftragspriorität:"}
                <Select value={(*priority).clone()}
                    options={options(&[("low", "Niedrig (Standard für Abos)"), ("normal", "Normal"), ("high", "Hoch"), ("very_high", "Sehr hoch")])}
                    onchange={let set = priority.setter(); move |v| set.set(v)} />
            </label>
            <fieldset class="sub-types">
                <legend>{"Erlaubte Release-Typen:"}</legend>
                { for types.map(|(label, field)| {
                    let mut next = *filter;
                    let on = *field(&mut next);
                    *field(&mut next) = !on;
                    let set = filter.setter();
                    checkbox(label, on, Callback::from(move |_| set.set(next)))
                }) }
            </fieldset>
        </Dialog>
    }
}
