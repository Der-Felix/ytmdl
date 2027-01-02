use super::ui::{Dialog, Load, Select, list, on_check, on_text, text, use_load};
use crate::api;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::rc::Rc;
use wasm_bindgen_futures::spawn_local;
use yew::prelude::*;

/// The rules of a smart playlist, with the field names of the API.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Rules {
    genre: String,
    artist_id: String,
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
            favorites: false,
            added_days: 0,
            sort: "recent".into(),
            limit: 100,
        }
    }
}

#[derive(Properties, PartialEq)]
struct EditorProps {
    value: Option<Rules>,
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
                <RuleFields rules={rules.clone()} onchange={props.onchange.reform(Some)} />
            }
        </fieldset>
    }
}

#[derive(Properties, PartialEq)]
struct FieldProps {
    rules: Rules,
    onchange: Callback<Rules>,
}
#[component(RuleFields)]
fn rule_fields(props: &FieldProps) -> Html {
    let query = use_state(String::new);
    let (genres, _) = use_load("/library/genres".into());
    let (artists, _) = use_load(format!(
        "/library/artists?q={}&limit=50",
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

    let mut genre_options = vec![pair("", "Alle Genres")];
    let loaded = genres.value();
    let names = loaded.as_deref().map(list).unwrap_or_default();
    if !rules.genre.is_empty() && !names.iter().any(|name| *name == rules.genre) {
        // Keeps a saved genre selected that the library no longer lists.
        genre_options.push(pair(&rules.genre, &rules.genre));
    }
    genre_options.extend(names.iter().filter_map(Value::as_str).map(|n| pair(n, n)));

    let mut artist_options = vec![pair("", "Alle Künstler")];
    let loaded = artists.value();
    let found = loaded.as_deref().map(list).unwrap_or_default();
    if !rules.artist_id.is_empty() && !found.iter().any(|a| text(a, "id") == rules.artist_id) {
        artist_options.push(pair(&rules.artist_id, "Gewählter Künstler"));
    }
    artist_options.extend(found.iter().map(|a| pair(text(a, "id"), text(a, "name"))));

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
            <p class="muted">{"Alle gewählten Bedingungen müssen passen. Die Titel aktualisieren sich bei jedem Öffnen."}</p>
            <label>{"Genre"}<Select label="Playlist-Genre" value={rules.genre.clone()} options={genre_options}
                onchange={set(|rules, value| rules.genre = value)} /></label>
            <label>{"Künstler suchen"}<input type="search" placeholder="Name eingeben" value={(*query).clone()}
                oninput={on_text({ let query = query.clone(); move |value| query.set(value) })} /></label>
            <Select label="Playlist-Künstler" value={rules.artist_id.clone()} options={artist_options}
                onchange={set(|rules, value| rules.artist_id = value)} />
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
        serde_json::from_value::<Option<Rules>>(playlist["smart_rules"].clone()).ok()?
    });
    let busy = use_state(|| false);
    let error = use_state(|| None::<String>);
    let editing = props.playlist.is_some();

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
        <Dialog title={title} description={intro} error={(*error).clone()} busy={*busy} onclose={props.onclose.clone()}>
            <form {onsubmit}>
                <div class="fields">
                    <RuleEditor value={(*rules).clone()} onchange={Callback::from(move |value| rules.set(value))} />
                    <label>{"Name *"}<input type="text" autofocus=true required=true maxlength="100"
                        placeholder="z.B. Rock Classics, Chillout..." value={(*name).clone()}
                        oninput={on_text({ let name = name.clone(); move |value| name.set(value) })} /></label>
                    <label>{"Beschreibung (optional)"}<input type="text" maxlength="500"
                        placeholder="Kurze Notiz oder Genre..." value={(*description).clone()}
                        oninput={on_text(move |value| description.set(value))} /></label>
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
        let rules: Rules = serde_json::from_value(json!({"sort":"title","limit":20})).unwrap();
        assert_eq!((rules.sort.as_str(), rules.limit), ("title", 20));
        assert!(!rules.favorites && rules.genre.is_empty());
        assert!(
            serde_json::from_value::<Option<Rules>>(Value::Null)
                .unwrap()
                .is_none()
        );
    }
}
