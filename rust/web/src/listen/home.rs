use super::{
    Act, Load, Page,
    format::{ago, artists, duration, list, mix_order, n, s},
    mixes::MixCard,
    tracks::{ArtistLink, menu_events},
    ui::{Cover, empty, failure, icon, release_cover, skeleton, track_cover},
    use_load,
};
use crate::api::encode;
use serde_json::Value;
use yew::prelude::*;

/// The player's session, as it keeps it in this browser. The player saves it
/// every few seconds; until it has, a session with another track is left out.
fn last_session(user: &str, current: &str) -> Option<(Value, usize, usize, f64)> {
    let user = if user.is_empty() { "default" } else { user };
    let raw = web_sys::window()?
        .local_storage()
        .ok()??
        .get_item(&format!("ytmdl.player.v2.{user}.state"))
        .ok()??;
    let state: Value = serde_json::from_str(&raw).ok()?;
    let queue = state["queue"].as_array()?;
    let index = state["queueIndex"].as_u64().unwrap_or(0) as usize;
    let track = queue
        .get(index)
        .filter(|t| !s(t, "title").is_empty() && (current.is_empty() || s(t, "id") == current))?;
    Some((
        track.clone(),
        index,
        queue.len(),
        state["currentTime"].as_f64().unwrap_or(0.0),
    ))
}

// Only retain the last four cards in this tab. The server still decides
// membership and track order on every visit and when a card is opened.
pub(super) const PREVIEW: &str = "ytmdl.home.mixes.v1";

fn saved_preview(user: &str) -> Option<Load> {
    let store = web_sys::window()?.session_storage().ok()??;
    let (owner, saved, cards): (String, f64, Vec<Value>) =
        serde_json::from_str(&store.get_item(PREVIEW).ok()??).ok()?;
    let age = js_sys::Date::now() - saved;
    (!user.is_empty()
        && owner == user
        && (0.0..300_000.0).contains(&age)
        && (1..=4).contains(&cards.len()))
    .then_some(Load::Ready(Value::Array(cards)))
}

#[hook]
fn use_preview(user: String) -> (Load, Callback<()>) {
    let saved = use_memo(user.clone(), |user| saved_preview(user));
    let (fresh, retry) = use_load("/library/mixes?preview=1".into());
    use_effect_with((user, fresh.clone()), |(user, fresh)| {
        if let Load::Ready(cards) = fresh
            && let Some(store) = web_sys::window().and_then(|w| w.session_storage().ok().flatten())
        {
            if user.is_empty() || list(cards).is_empty() {
                let _ = store.remove_item(PREVIEW);
            } else {
                let data = serde_json::json!([user, js_sys::Date::now(), cards]);
                let _ = store.set_item(PREVIEW, &data.to_string());
            }
        }
    });
    let display = match fresh {
        Load::Loading => (*saved).clone().unwrap_or(Load::Loading),
        other => other,
    };
    (display, retry)
}

/// Each section loads on its own and disappears when it has nothing; one that
/// fails says so in place. Only a library with nothing at all gets the one
/// empty state.
#[component(Home)]
pub fn home() -> Html {
    let page = use_context::<Page>().expect("listen page");
    let session = use_memo((page.user.clone(), page.now.clone()), |(user, now)| {
        last_session(user, &now.0)
    });
    let (mixes, retry_mixes) = use_preview(page.user.clone());
    let (history, retry_history) = use_load("/history?sort=recent".into());
    let (releases, retry_releases) =
        use_load("/library/releases?in_library=true&sort=recent&order=desc&limit=6".into());

    let nothing =
        session.is_none() && mixes.is_empty() && history.is_empty() && releases.is_empty();
    html! {
        <>
            <header class="listen-head home-intro">
                <svg class="soundwave" aria-hidden="true" viewBox="0 0 360 100" fill="none" stroke="currentColor" stroke-width="3" stroke-linecap="round">
                    {for (0..60).map(|i| {
                        let t = f64::from(i);
                        let amplitude = 3. + (t*0.16).sin().abs() * (16. + 24.*(t*0.39).cos().abs());
                        let x = (i*6+3).to_string();
                        html! {<line x1={x.clone()} x2={x} y1={(50.-amplitude).to_string()} y2={(50.+amplitude).to_string()} />}
                    })}
                </svg>
                <h1>{ "Hören" }</h1>
                <p class="muted">{ "Weiterhören, deine Mixe und was neu in der Mediathek ist." }</p>
            </header>
            if nothing {
                { empty("headphones", "Hier gibt es noch nichts zu hören",
                    "Deine Mediathek ist noch leer. Über die Suche findest du Künstler und Alben und lädst sie herunter – danach erscheinen hier deine Musik, Mixe und dein Verlauf.",
                    html! { <a class="listen-button primary" href="/search">{ icon("download") }{ "Zur Suche" }</a> }) }
            } else {
                if let Some((track, index, total, position)) = &*session {
                    { resume(track, *index, *total, (!page.now.1).then_some(*position)) }
                }
                if !mixes.is_empty() {
                    { section("listen-mixes", "Deine Mixe", Some(("/mixes", "Alle Mixe")), match &mixes {
                        Load::Loading => skeleton("Mixe werden geladen", "listen-mix-row", 4),
                        Load::Failed(error) => failure("Mixe konnten nicht geladen werden", error, &retry_mixes),
                        Load::Ready(data) => html! {
                            <>
                                if !page.play_error.is_empty() { <p class="error" role="alert">{ &page.play_error }</p> }
                                <div class="listen-mix-row">
                                    { for mix_order(list(data)).into_iter().take(4).map(|mix| html! {
                                        <MixCard key={s(&mix, "id").to_owned()} mix={mix.clone()} />
                                    }) }
                                </div>
                            </>
                        },
                    }) }
                }
                if !history.is_empty() {
                    { section("listen-history", "Zuletzt gehört", None, match &history {
                        Load::Loading => skeleton("Verlauf wird geladen", "listen-history", 4),
                        Load::Failed(error) => failure("Verlauf konnte nicht geladen werden", error, &retry_history),
                        Load::Ready(data) => recent(&page, data),
                    }) }
                }
                if !releases.is_empty() {
                    { section("listen-new", "Neu in der Mediathek", Some(("/library", "Bibliothek")), match &releases {
                        Load::Loading => skeleton("Neuzugänge werden geladen", "listen-release-row", 6),
                        Load::Failed(error) => failure("Neuzugänge konnten nicht geladen werden", error, &retry_releases),
                        Load::Ready(data) => html! {
                            <ul class="listen-release-row">{ for list(data).into_iter().map(|r| release(&page, r)) }</ul>
                        },
                    }) }
                }
            }
        </>
    }
}

fn section(
    id: &'static str,
    title: &str,
    link: Option<(&'static str, &str)>,
    content: Html,
) -> Html {
    html! {
        <section aria-labelledby={id}>
            <div class="listen-section-head">
                <h2 {id}>{ title }</h2>
                if let Some((href, label)) = link {
                    <a {href}>{ label }{ icon("right") }</a>
                }
            </div>
            { content }
        </section>
    }
}

fn resume(track: &Value, index: usize, total: usize, position: Option<f64>) -> Html {
    let length = n(track, "duration_ms");
    let about = [artists(track), s(track, "album").into()];
    let about: Vec<_> = about.into_iter().filter(|p| !p.is_empty()).collect();
    section(
        "listen-continue",
        "Weiterhören",
        None,
        html! {
            <div class="card listen-resume">
                <Cover src={track_cover(track)} fallback={s(track, "cover_url").to_owned()} />
                <div class="listen-resume-text">
                    <p class="listen-title">{ s(track, "title") }</p>
                    <p class="muted listen-line">{ about.join(" · ") }</p>
                    if total > 1 {
                        <p class="muted listen-small">{ format!("Titel {} von {total} in der Warteschlange", index + 1) }</p>
                    }
                    if let Some(position) = position.filter(|p| length > 0 && *p >= 1.0) {
                        <div class="listen-progress">
                            <progress aria-label="Position im Titel" max={length.to_string()} value={(position * 1000.0).to_string()} />
                            <span class="muted listen-small">{ format!("{} / {}", duration((position * 1000.0) as i64), duration(length)) }</span>
                        </div>
                    }
                </div>
                if !s(track, "id").is_empty() && crate::player::now_playing()["track_id"] == track["id"] {
                    <button class="listen-button primary" type="button" onclick={|_|crate::player::toggle()}>
                        {if position.is_some() {"Fortsetzen"}else{"Pause"}}
                    </button>
                }
                <a class="listen-button" href="/player">{"Zum Player"}</a>
            </div>
        },
    )
}

fn recent(page: &Page, data: &Value) -> Html {
    let tracks: Vec<Value> = list(data).into_iter().take(8).collect();
    let now = js_sys::Date::now();
    html! {
        <ul class="card listen-history">
            { for tracks.iter().enumerate().map(|(index, track)| {
                let title = s(track, "title");
                let played = js_sys::Date::parse(s(track, "last_played_at"));
                let play = {
                    let (act, tracks) = (page.act.clone(), tracks.clone());
                    Callback::from(move |_: MouseEvent| act.emit(Act::Play(tracks.clone(), index)))
                };
                let (open, context) = menu_events(&page.act, track);
                html! {
                    <li key={s(track, "id").to_owned()} oncontextmenu={context}>
                        <span class="listen-thumb">
                            <Cover src={track_cover(track)} fallback={s(track, "cover_url").to_owned()} />
                            { icon("play") }
                        </span>
                        <span class="listen-row-text">
                            // The button covers the row; the link and the menu sit above it.
                            <button type="button" class="listen-stretch" aria-label={format!("{title} abspielen")} onclick={play}>{ title }</button>
                            <span class="muted listen-line"><ArtistLink track={track.clone()} /></span>
                        </span>
                        if played.is_finite() {
                            <span class="muted listen-small listen-when">{ ago((now - played) / 1000.0) }</span>
                        }
                        <button type="button" class="listen-more" aria-haspopup="dialog" aria-label={format!("Weitere Aktionen für {title}")} onclick={open}>{ icon("more") }</button>
                    </li>
                }
            }) }
        </ul>
    }
}

fn release(page: &Page, release: Value) -> Html {
    let (id, title) = (
        s(&release, "id").to_owned(),
        s(&release, "title").to_owned(),
    );
    let artist = s(&release, "album_artist").to_owned();
    let busy = page.busy.as_deref() == Some(id.as_str());
    let (src, fallback) = (
        release_cover(&id, s(&release, "cover_hash")),
        s(&release, "cover_url").to_owned(),
    );
    let play = {
        let act = page.act.clone();
        Callback::from(move |_: MouseEvent| act.emit(Act::PlayRelease(release.clone())))
    };
    html! {
        <li key={id.clone()} class="listen-release">
            <a href={format!("/library/releases/{}", encode(&id))}>
                <Cover {src} {fallback} />
                <span class="listen-title">{ &title }</span>
                <span class="muted listen-line">{ artist }</span>
            </a>
            <div>
                <button type="button" class="listen-round primary" aria-label={format!("„{title}“ abspielen")} aria-busy={busy.to_string()} disabled={busy} onclick={play}>
                    { icon(if busy { "busy" } else { "play" }) }
                </button>
            </div>
        </li>
    }
}
