use super::{
    Act, Load, Overlay, Page,
    format::{
        MIX_GROUPS, duration, genre_first, list, mix_group, mix_label, n, s, sorted, tracks_of,
    },
    tracks::TrackTable,
    ui::{Cover, artwork, empty, failure, icon, release_cover, skeleton},
    use_load,
};
use crate::api::encode;
use serde_json::Value;
use yew::prelude::*;

#[derive(Properties, PartialEq)]
pub struct MixProps {
    pub mix: Value,
}

/// Up to four covers; two or three repeat until the collage is full.
fn collage(mix: &Value) -> Html {
    let releases = list(&mix["cover_release_ids"]);
    let urls: Vec<String> = if releases.is_empty() {
        let ids = list(&mix["cover_track_ids"]);
        ids.iter().filter_map(Value::as_str).map(artwork).collect()
    } else {
        releases
            .iter()
            .enumerate()
            .filter_map(|(i, id)| {
                let hash = mix["cover_hashes"][i].as_str().unwrap_or_default();
                Some(release_cover(id.as_str()?, hash))
            })
            .collect()
    };
    let count = if urls.len() > 1 { 4 } else { urls.len() };
    html! {
        <span class={classes!("listen-collage", (count > 1).then_some("many"))} aria-hidden="true">
            if count == 0 { { icon("sparkles") } }
            { for urls.into_iter().cycle().take(count).map(|src| html! { <Cover {src} /> }) }
        </span>
    }
}

/// The cover links to the mix, the button plays it right away.
#[component(MixCard)]
pub fn mix_card(props: &MixProps) -> Html {
    let page = use_context::<Page>().expect("listen page");
    let mix = &props.mix;
    let (id, title) = (s(mix, "id"), s(mix, "title"));
    let busy = page.busy.as_deref() == Some(id);
    let play = {
        let mix = mix.clone();
        page.act
            .reform(move |_: MouseEvent| Act::PlayMix(mix.clone()))
    };
    html! {
        <article class="card listen-mix">
            <a class="listen-mix-cover" href={format!("/mixes/{}", encode(id))}>
                { collage(mix) }
                <span class="listen-mix-name">
                    <span>{ mix_label(mix) }</span>
                    <strong>{ title }</strong>
                </span>
            </a>
            <p class="muted">{ s(mix, "description") }</p>
            <div class="listen-mix-foot">
                <span class="muted listen-small">{ format!("{} Titel", n(mix, "track_count")) }</span>
                <button type="button" class="listen-round primary" aria-label={format!("{title} abspielen")} aria-busy={busy.to_string()} disabled={busy} onclick={play}>
                    { icon(if busy { "busy" } else { "play" }) }
                </button>
            </div>
        </article>
    }
}

fn today() -> String {
    let options = js_sys::Object::new();
    for (key, value) in [("weekday", "long"), ("day", "numeric"), ("month", "long")] {
        let _ = js_sys::Reflect::set(&options, &key.into(), &value.into());
    }
    js_sys::Date::new_0()
        .to_locale_date_string("de-DE", &options)
        .into()
}

/// "Für dich": the day's mixes.
#[component(Overview)]
pub fn overview() -> Html {
    let page = use_context::<Page>().expect("listen page");
    let (state, retry) = use_load("/library/mixes".into());
    html! {
        <>
            <header class="listen-head">
                <h1>{ icon("sparkles") }{ "Für dich" }</h1>
                <p class="muted">{ "Täglich neu gemischt aus deiner Mediathek und deinem Hörverlauf · " }<span>{ today() }</span></p>
            </header>
            if !page.play_error.is_empty() { <p class="error" role="alert">{ &page.play_error }</p> }
            { match &state {
                Load::Loading => html! { <section>{ skeleton("Mixe werden zusammengestellt", "listen-mix-grid", 8) }</section> },
                Load::Failed(error) => failure("Mixe konnten nicht geladen werden", error, &retry),
                _ if state.is_empty() => empty("sparkles", "Noch keine Mixe",
                    "Mixe entstehen aus der Musik in deiner Mediathek und aus dem, was du hörst. Jeder Mix braucht mindestens zehn passende Titel – mit mehr Musik und Hörverlauf erscheinen sie hier und wechseln täglich.",
                    html! { <a class="listen-button" href="/library">{ "Zur Bibliothek" }</a> }),
                Load::Ready(data) => {
                    let mixes = genre_first(list(data));
                    MIX_GROUPS.iter().map(|(group, title)| {
                        let mixes: Vec<_> = mixes.iter().filter(|m| mix_group(m) == *group).cloned().collect();
                        html! {
                            if !mixes.is_empty() {
                                <section aria-label={*title}>
                                    <div class="listen-section-head"><h2>{ *title }</h2></div>
                                    <div class="listen-mix-grid">
                                        { for mixes.into_iter().map(|mix| html! { <MixCard key={s(&mix, "id").to_owned()} mix={mix.clone()} /> }) }
                                    </div>
                                </section>
                            }
                        }
                    }).collect::<Html>()
                }
            } }
        </>
    }
}

#[derive(Properties, PartialEq)]
pub struct DetailProps {
    pub id: String,
}

/// One mix with its tracks.
#[component(Detail)]
pub fn detail(props: &DetailProps) -> Html {
    let page = use_context::<Page>().expect("listen page");
    let (state, retry) = use_load(format!("/library/mixes/{}", encode(&props.id)));
    let sort = use_state(|| (String::new(), false));

    let name = match &state {
        Load::Ready(mix) => s(mix, "title").to_owned(),
        _ => String::new(),
    };
    use_effect_with(name, |name| {
        let document = web_sys::window().and_then(|w| w.document());
        if let Some(document) = document.filter(|_| !name.is_empty()) {
            document.set_title(&format!("{name} · YTMDL"));
        }
    });

    let back = html! { <a class="listen-back" href="/mixes">{ icon("left") }{ "Für dich" }</a> };
    let mix = match &state {
        Load::Ready(mix) => mix,
        Load::Loading => {
            return html! {
                <>
                    { back }
                    <section>{ skeleton("Mix wird geladen", "listen-detail-wait", 8) }</section>
                </>
            };
        }
        // The API helper passes on only the message, which Go and Rust start alike.
        Load::Failed(error) if error.starts_with("Mix nicht gefunden") => {
            return html! {
                <>
                    { back }
                    { empty("sparkles", "Diesen Mix gibt es heute nicht",
                        "Mixe werden täglich neu zusammengestellt. Öffne die Übersicht, um die aktuellen Mixe zu sehen.",
                        html! { <a class="listen-button" href="/mixes">{ "Zu deinen Mixen" }</a> }) }
                </>
            };
        }
        Load::Failed(error) => {
            return html! { <>{ back }{ failure("Mix konnte nicht geladen werden", error, &retry) }</> };
        }
    };

    let mut tracks = tracks_of(mix);
    for track in &mut tracks {
        if let Some(Value::Object(patch)) = page.patches.get(s(track, "id")) {
            for (key, value) in patch {
                track[key.as_str()] = value.clone();
            }
        }
    }
    let tracks = sorted(tracks, &sort.0, sort.1);
    let total = tracks.iter().map(|t| n(t, "duration_ms")).sum();
    let with_tracks = |make: fn(Vec<Value>) -> Act| {
        let (act, tracks) = (page.act.clone(), tracks.clone());
        Callback::from(move |_: MouseEvent| act.emit(make(tracks.clone())))
    };
    let save = {
        let title = s(mix, "title").to_owned();
        let ids: Vec<String> = tracks.iter().map(|t| s(t, "id").into()).collect();
        page.act
            .reform(move |_: MouseEvent| Act::Open(Overlay::Save(title.clone(), ids.clone())))
    };
    let none = tracks.is_empty();
    html! {
        <>
            { back }
            <header class="card listen-hero">
                <div class="listen-hero-cover">{ collage(mix) }</div>
                <div class="listen-hero-text">
                    <p class="listen-label">{ mix_label(mix) }</p>
                    <h1>{ s(mix, "title") }</h1>
                    <p class="muted">{ s(mix, "description") }</p>
                    <p class="muted listen-small">{ format!("{} Titel · {}", tracks.len(), duration(total)) }</p>
                    <div class="listen-actions">
                        <button type="button" class="primary" disabled={none} onclick={with_tracks(|t| Act::Play(t, 0))}>{ icon("play") }{ "Abspielen" }</button>
                        <button type="button" disabled={none} onclick={with_tracks(Act::Shuffle)}>{ icon("shuffle") }{ "Zufällig" }</button>
                        <button type="button" disabled={none} onclick={with_tracks(Act::Enqueue)}>{ icon("queue") }{ "Zur Warteschlange" }</button>
                        <button type="button" disabled={none} onclick={save}>{ icon("playlist") }{ "Als Playlist speichern" }</button>
                    </div>
                </div>
            </header>
            if none {
                { empty("sparkles", "Keine Titel mehr verfügbar", "Die Titel dieses Mixes sind nicht mehr in der Mediathek.", html! {}) }
            } else {
                <section aria-label="Titel">
                    <TrackTable {tracks} sort={sort.0.clone()} descending={sort.1}
                        onsort={Callback::from(move |next| sort.set(next))} />
                </section>
            }
        </>
    }
}
