use super::ui::{
    Cover, Dialog, Load, Select, icon, list, num, number, on_check, on_text, text, use_load,
};
use crate::api;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{collections::HashMap, rc::Rc};
use wasm_bindgen_futures::spawn_local;
use yew::prelude::*;

/// The languages the server recognises in lyrics.
const LANGUAGES: [(&str, &str); 9] = [
    ("de", "Deutsch"),
    ("en", "Englisch"),
    ("fr", "Französisch"),
    ("es", "Spanisch"),
    ("it", "Italienisch"),
    ("pt", "Portugiesisch"),
    ("nl", "Niederländisch"),
    ("tr", "Türkisch"),
    ("pl", "Polnisch"),
];

/// The rules of a smart playlist, with the field names of the API.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Rules {
    /// The server keeps a single genre or artist here; the editor moves it into the lists.
    #[serde(skip_serializing_if = "String::is_empty")]
    genre: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    artist_id: String,
    genres: Vec<String>,
    artist_ids: Vec<String>,
    languages: Vec<String>,
    year_from: i32,
    year_to: i32,
    favorites: bool,
    added_days: i32,
    sort: String,
    limit: i32,
}
impl Default for Rules {
    fn default() -> Self {
        Self {
            genre: String::new(),
            artist_id: String::new(),
            genres: Vec::new(),
            artist_ids: Vec::new(),
            languages: Vec::new(),
            year_from: 0,
            year_to: 0,
            favorites: false,
            added_days: 0,
            sort: "recent".into(),
            limit: 100,
        }
    }
}
impl Rules {
    fn load(value: &Value) -> Option<Self> {
        let mut rules = serde_json::from_value::<Option<Self>>(value.clone()).ok()??;
        for (single, many) in [
            (&mut rules.genre, &mut rules.genres),
            (&mut rules.artist_id, &mut rules.artist_ids),
        ] {
            if !single.is_empty() {
                many.insert(0, std::mem::take(single));
            }
        }
        Some(rules)
    }
    /// The chosen decade, "" for every year and "own" for any other range.
    fn decade(&self) -> String {
        match (self.year_from, self.year_to) {
            (0, 0) => String::new(),
            (from, to) if from % 10 == 0 && to == from + 9 => from.to_string(),
            _ => "own".into(),
        }
    }
    fn set_decade(&mut self, value: &str) {
        if value != "own" {
            self.year_from = value.parse().unwrap_or(0);
            self.year_to = if self.year_from == 0 {
                0
            } else {
                self.year_from + 9
            };
        }
    }
}
fn toggle(values: &mut Vec<String>, value: String) {
    match values.iter().position(|known| *known == value) {
        Some(index) => drop(values.remove(index)),
        None => values.push(value),
    }
}
fn chip(name: &str, onclick: Callback<MouseEvent>) -> Html {
    html! {
        <button key={name.to_owned()} type="button" class="chip on" aria-label={format!("{name} entfernen")} {onclick}>
            {name}{icon("close")}</button>
    }
}

#[derive(Properties, PartialEq)]
struct EditorProps {
    value: Option<Rules>,
    /// The chosen artists of the saved playlist, with their names.
    known: Vec<Value>,
    onchange: Callback<Option<Rules>>,
}
#[component(RuleEditor)]
fn rule_editor(props: &EditorProps) -> Html {
    let toggle = {
        let onchange = props.onchange.clone();
        on_check(move |on| onchange.emit(on.then(Rules::default)))
    };
    html! {
        <fieldset class="rules">
            <label class="check"><input type="checkbox" checked={props.value.is_some()} onchange={toggle} />
                {"Intelligente Playlist"}</label>
            if let Some(rules) = &props.value {
                <RuleFields rules={rules.clone()} known={props.known.clone()} onchange={props.onchange.reform(Some)} />
            }
        </fieldset>
    }
}

#[derive(Properties, PartialEq)]
struct FieldProps {
    rules: Rules,
    known: Vec<Value>,
    onchange: Callback<Rules>,
}
#[component(RuleFields)]
fn rule_fields(props: &FieldProps) -> Html {
    let query = use_state(String::new);
    // The search replaces its results, so the names of chosen artists are kept here.
    let names = use_state(|| {
        let pair = |artist: &Value| {
            (
                text(artist, "id").to_owned(),
                text(artist, "name").to_owned(),
            )
        };
        props.known.iter().map(pair).collect::<HashMap<_, _>>()
    });
    let (genres, _) = use_load("/library/genres".into());
    let (artists, _) = use_load(format!(
        "/library/artists?q={}&limit=30",
        api::encode(&query)
    ));
    let rules = &props.rules;
    let set = |change: fn(&mut Rules, String)| {
        let (rules, onchange) = (rules.clone(), props.onchange.clone());
        Callback::from(move |value: String| {
            let mut rules = rules.clone();
            change(&mut rules, value);
            onchange.emit(rules);
        })
    };
    let pair = |value: &str, label: &str| (value.to_owned(), label.to_owned());

    let mut genre_options = vec![pair("", "Genre hinzufügen …")];
    let loaded = genres.value();
    let all = loaded.as_deref().map(list).unwrap_or_default();
    let free = |name: &&str| !rules.genres.iter().any(|genre| genre == name);
    genre_options.extend(
        all.iter()
            .filter_map(Value::as_str)
            .filter(free)
            .map(|n| pair(n, n)),
    );

    let pick = set(|rules, id| toggle(&mut rules.artist_ids, id));
    let loaded = artists.value();
    let found = loaded.as_deref().map(list).unwrap_or_default();
    let artist = |artist: &Value| {
        let (id, name) = (
            text(artist, "id").to_owned(),
            text(artist, "name").to_owned(),
        );
        let on = rules.artist_ids.contains(&id);
        let cover = format!("/api/v1/library/artists/{}/cover/128", api::encode(&id));
        let count = num(artist, "track_count") as usize;
        let onclick = {
            let (id, name, names, pick) = (id.clone(), name.clone(), names.clone(), pick.clone());
            move |_: MouseEvent| {
                let mut next = (*names).clone();
                next.insert(id.clone(), name.clone());
                names.set(next);
                pick.emit(id.clone());
            }
        };
        html! {
            <li key={id}>
                <button type="button" class="artist-choice" aria-pressed={on.to_string()} {onclick}>
                    <Cover src={text(artist, "image_url").to_owned()} fallback={cover} alt="" />
                    <span><strong>{name}</strong><span class="muted">{format!("{} Titel", number(count))}</span></span>
                    <span class="state">{if on { "Ausgewählt" } else { "Hinzufügen" }}</span>
                </button>
            </li>
        }
    };
    let mut decades = vec![pair("", "Alle Jahre")];
    decades.extend(
        (195..=202)
            .rev()
            .map(|n| (format!("{n}0"), format!("{n}0er"))),
    );
    let decade = rules.decade();
    if !decades.iter().any(|(value, _)| *value == decade) {
        decades.push((
            decade.clone(),
            if decade == "own" {
                "Eigener Zeitraum".into()
            } else {
                format!("{decade}er")
            },
        ));
    }
    let year = |value: i32| {
        if value == 0 {
            String::new()
        } else {
            value.to_string()
        }
    };

    let mut days = vec![pair("0", "Jederzeit")];
    days.extend([7, 30, 90, 365].map(|d| (d.to_string(), format!("In den letzten {d} Tagen"))));
    if !["0", "7", "30", "90", "365"].contains(&rules.added_days.to_string().as_str()) {
        days.push((
            rules.added_days.to_string(),
            format!("In den letzten {} Tagen", rules.added_days),
        ));
    }
    let favorites = {
        let set = set(|rules, on| rules.favorites = on == "1");
        on_check(move |on| set.emit(if on { "1" } else { "" }.into()))
    };
    let limit = {
        let set = set(|rules, value| rules.limit = value.parse().unwrap_or(0));
        on_text(move |value| set.emit(value))
    };
    let failed = [&genres, &artists]
        .iter()
        .any(|state| matches!(&***state, Load::Failed(_)));
    html! {
        <>
            <p class="muted">{"Alle Bedingungen müssen passen, innerhalb einer Auswahl reicht ein Treffer. Neue passende Titel kommen automatisch dazu."}</p>
            <div class="field" role="group" aria-label="Künstler">
                <span>{"Künstler"}</span>
                if !rules.artist_ids.is_empty() {
                    <div class="chips">{for rules.artist_ids.iter().map(|id| {
                        let (id, pick) = (id.clone(), pick.clone());
                        let name = names.get(&id).map_or("Unbekannter Künstler", String::as_str);
                        html! { <span key={id.clone()}>{chip(name, pick.reform(move |_| id.clone()))}</span> }
                    })}</div>
                }
                <input type="search" aria-label="Künstler suchen" placeholder="Künstler suchen …" value={(*query).clone()}
                    onkeydown={|event: KeyboardEvent| if event.key() == "Enter" { event.prevent_default() }}
                    oninput={on_text({ let query = query.clone(); move |value| query.set(value) })} />
                <ul class="artist-choices" aria-label="Gefundene Künstler">{for found.iter().map(artist)}</ul>
                if matches!(&*artists, Load::Ready(_)) && found.is_empty() {
                    <p class="muted" role="status">{"Kein Künstler in deiner Bibliothek gefunden."}</p>
                }
            </div>
            <div class="field" role="group" aria-label="Genres">
                <span>{"Genres"}</span>
                if !rules.genres.is_empty() {
                    <div class="chips">{for rules.genres.iter().map(|genre| {
                        let value = genre.clone();
                        chip(genre, set(|rules, genre| toggle(&mut rules.genres, genre)).reform(move |_| value.clone()))
                    })}</div>
                }
                <Select label="Genre hinzufügen" value="" options={genre_options}
                    onchange={set(|rules, genre| if !genre.is_empty() { toggle(&mut rules.genres, genre) })} />
            </div>
            <div class="field" role="group" aria-label="Sprachen" aria-describedby="language-gap">
                <span>{"Sprachen"}</span>
                <div class="chips">{for LANGUAGES.iter().map(|(code, name)| {
                    let on = rules.languages.iter().any(|known| known == code);
                    html! { <button key={*code} type="button" class={classes!("chip", on.then_some("on"))} aria-pressed={on.to_string()}
                        onclick={set(|rules, code| toggle(&mut rules.languages, code)).reform(|_| (*code).to_owned())}>{*name}</button> }
                })}</div>
                <p class="muted hint" id="language-gap">{"Erkannt aus gespeicherten Songtexten. Titel ohne oder mit sehr kurzem Songtext fehlen bei einem Sprachfilter."}</p>
            </div>
            <div class="years">
                <label>{"Jahrzehnt"}<Select label="Jahrzehnt" value={decade} options={decades}
                    onchange={set(|rules, value| rules.set_decade(&value))} /></label>
                <label>{"Jahr von"}<input type="number" min="1" max="9999" placeholder="egal" value={year(rules.year_from)}
                    oninput={on_text({ let set = set(|rules, value| rules.year_from = value.parse().unwrap_or(0)); move |value| set.emit(value) })} /></label>
                <label>{"Jahr bis"}<input type="number" min="1" max="9999" placeholder="egal" value={year(rules.year_to)}
                    oninput={on_text({ let set = set(|rules, value| rules.year_to = value.parse().unwrap_or(0)); move |value| set.emit(value) })} /></label>
            </div>
            if rules.year_from != 0 || rules.year_to != 0 {
                <p class="muted hint">{"Titel ohne Jahresangabe fehlen bei einem Jahresfilter."}</p>
            }
            <label class="check"><input type="checkbox" checked={rules.favorites} onchange={favorites} />
                {"Nur meine Favoriten"}</label>
            <label>{"Hinzugefügt"}<Select label="Playlist-Zeitraum" value={rules.added_days.to_string()} options={days}
                onchange={set(|rules, value| rules.added_days = value.parse().unwrap_or(0))} /></label>
            <label>{"Sortierung"}<Select label="Playlist-Sortierung" value={rules.sort.clone()} options={vec![
                    pair("recent", "Zuletzt hinzugefügt"),
                    pair("title", "Titel A–Z"),
                    pair("frequent", "Am häufigsten gehört"),
                    pair("last_played", "Zuletzt gehört"),
                ]} onchange={set(|rules, value| rules.sort = value)} /></label>
            <label>{"Maximale Titelzahl"}<input type="number" min="1" max="500" required=true
                value={rules.limit.to_string()} oninput={limit} /></label>
            if failed { <p class="error" role="alert">{"Filter konnten nicht vollständig geladen werden."}</p> }
        </>
    }
}

#[derive(Properties, PartialEq)]
pub struct FormProps {
    /// The playlist to edit; a new one is created without it.
    #[prop_or_default]
    pub playlist: Option<Rc<Value>>,
    /// Runs after every saved step, so a later failure never hides an earlier change.
    pub onsaved: Callback<Value>,
    pub onclose: Callback<()>,
}
#[component(PlaylistForm)]
pub fn playlist_form(props: &FormProps) -> Html {
    let initial = |key: &str| {
        let value = props.playlist.as_ref().map(|p| text(p, key).to_owned());
        value.unwrap_or_default()
    };
    let name = use_state(|| initial("name"));
    let description = use_state(|| initial("description"));
    let rules = use_state(|| {
        let playlist = props.playlist.as_ref()?;
        Rules::load(&playlist["smart_rules"])
    });
    let busy = use_state(|| false);
    let error = use_state(|| None::<String>);
    let editing = props.playlist.is_some();
    let known = props
        .playlist
        .as_ref()
        .map(|p| list(&p["smart_artists"]).to_vec());

    let onsubmit = {
        let (name, description, rules) = (name.clone(), description.clone(), rules.clone());
        let (busy, error) = (busy.clone(), error.clone());
        let (playlist, onsaved, onclose) = (
            props.playlist.clone(),
            props.onsaved.clone(),
            props.onclose.clone(),
        );
        Callback::from(move |event: SubmitEvent| {
            event.prevent_default();
            if *busy || name.trim().is_empty() {
                return;
            }
            let mut body = json!({"name": name.trim(), "description": description.trim()});
            let rules = json!(*rules);
            let (busy, error) = (busy.clone(), error.clone());
            let (playlist, onsaved, onclose) = (playlist.clone(), onsaved.clone(), onclose.clone());
            busy.set(true);
            error.set(None);
            spawn_local(async move {
                let result = async {
                    let Some(playlist) = playlist else {
                        body["smart_rules"] = rules;
                        onsaved.emit(api::request("POST", "/playlists", Some(body)).await?);
                        return Ok(());
                    };
                    let path = format!("/playlists/{}", api::encode(text(&playlist, "id")));
                    onsaved.emit(api::request("PATCH", &path, Some(body)).await?);
                    let rules = json!({"smart_rules": rules});
                    let path = format!("{path}/rules");
                    onsaved.emit(api::request("PUT", &path, Some(rules)).await?);
                    Ok::<_, String>(())
                }
                .await;
                busy.set(false);
                match result {
                    Ok(()) => onclose.emit(()),
                    Err(message) => error.set(Some(message)),
                }
            });
        })
    };
    let (title, intro) = if editing {
        (
            "Playlist bearbeiten",
            "Passe den Namen und die Beschreibung deiner Playlist an.",
        )
    } else {
        (
            "Neue Playlist erstellen",
            "Gib deiner neuen Playlist einen Namen und eine optionale Beschreibung.",
        )
    };
    html! {
        <Dialog title={title} description={intro} error={(*error).clone()} busy={*busy} wide={rules.is_some()} onclose={props.onclose.clone()}>
            <form {onsubmit}>
                <div class="fields">
                    <label>{"Name *"}<input type="text" autofocus=true required=true maxlength="100"
                        placeholder="z.B. Rock Classics, Chillout..." value={(*name).clone()}
                        oninput={on_text({ let name = name.clone(); move |value| name.set(value) })} /></label>
                    <label>{"Beschreibung (optional)"}<input type="text" maxlength="500"
                        placeholder="Kurze Notiz oder Genre..." value={(*description).clone()}
                        oninput={on_text(move |value| description.set(value))} /></label>
                    <RuleEditor value={(*rules).clone()} known={known.unwrap_or_default()} onchange={Callback::from(move |value| rules.set(value))} />
                </div>
                <footer>
                    <button type="button" disabled={*busy} onclick={props.onclose.reform(|_| ())}>{"Abbrechen"}</button>
                    <button type="submit" class="primary" disabled={*busy || name.trim().is_empty()}>
                        {match (*busy, editing) { (true, _) => "Speichere …", (_, true) => "Speichern", _ => "Erstellen" }}</button>
                </footer>
            </form>
        </Dialog>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_server_rules_and_drops_none() {
        let rules = Rules::load(&json!({"sort":"title","limit":20,"genre":"Pop"})).unwrap();
        assert_eq!((rules.sort.as_str(), rules.limit), ("title", 20));
        assert!(!rules.favorites && rules.genre.is_empty() && rules.genres == ["Pop"]);
        assert!(Rules::load(&Value::Null).is_none());
    }

    #[test]
    fn decades_and_own_ranges() {
        let mut rules = Rules::default();
        assert_eq!(rules.decade(), "");
        rules.set_decade("1990");
        assert_eq!((rules.year_from, rules.year_to), (1990, 1999));
        assert_eq!(rules.decade(), "1990");
        rules.year_to = 2004;
        rules.set_decade("own");
        assert_eq!((rules.decade().as_str(), rules.year_to), ("own", 2004));
        rules.set_decade("");
        assert_eq!((rules.year_from, rules.year_to), (0, 0));
    }

    #[test]
    fn toggles_add_and_remove() {
        let mut values = vec!["a".to_owned()];
        toggle(&mut values, "b".into());
        toggle(&mut values, "a".into());
        assert_eq!(values, ["b"]);
    }
}
