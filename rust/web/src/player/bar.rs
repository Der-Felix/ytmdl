//! The bar at the bottom edge, and the controls it shares with the large player.
use super::queue::QueuePanel;
use super::state::{Key, Repeat, Status, id, text};
use super::ui::{Cover, IconButton, Modal, artist_link, clock, icon, length, number};
use super::{act, control, toggle_favorite, use_player};
use yew::prelude::*;

/// Shuffle, previous, play, next and repeat.
#[component(Transport)]
pub fn transport() -> Html {
    let status = *use_player(|s| s.status);
    let (shuffle, repeat) = *use_player(|s| (s.shuffle, s.repeat));
    let (active, loading) = (
        matches!(status, Status::Playing | Status::Buffering),
        status == Status::Buffering,
    );
    html! {
        <div class="player-transport">
            <IconButton icon="shuffle" class="player-mode" label="Zufallswiedergabe" pressed={shuffle}
                onclick={|()| control(Key::Shuffle)} />
            <IconButton icon="previous" label="Vorheriger Titel" onclick={|()| control(Key::Previous)} />
            // While a track loads the button stays "pause": it calls the start off.
            <IconButton icon={if active { "pause" } else { "play" }}
                class={classes!("player-play", loading.then_some("loading"))}
                label={if active { "Pause" } else { "Wiedergabe" }} onclick={|()| control(Key::Toggle)} />
            <IconButton icon="next" label="Nächster Titel" onclick={|()| control(Key::Next)} />
            <IconButton icon={if repeat == Repeat::Track { "repeat-one" } else { "repeat" }}
                class={classes!("player-mode", (repeat != Repeat::Off).then_some("on"))}
                label={format!("Wiederholen: {}", repeat.label())} onclick={|()| control(Key::Repeat)} />
        </div>
    }
}

/// Follows the position, so a step of it redraws only this.
#[component(SeekBar)]
pub fn seek_bar() -> Html {
    let (time, duration) = *use_player(|s| (s.time, s.duration));
    // While the handle is dragged the position does not pull it back.
    let dragged = use_state(|| None::<f64>);
    let shown = dragged.unwrap_or(time);
    let oninput = {
        let dragged = dragged.clone();
        Callback::from(move |e: InputEvent| dragged.set(Some(number(&e))))
    };
    let onchange = {
        let dragged = dragged.clone();
        Callback::from(move |e: Event| {
            let to = e
                .target_unchecked_into::<web_sys::HtmlInputElement>()
                .value();
            dragged.set(None);
            act(|s| s.seek(to.parse().unwrap_or(s.time)));
        })
    };
    html! {
        <div class="player-seek">
            <span>{clock(shown)}</span>
            <input type="range" min="0" max={format!("{:.1}", if duration > 0. { duration } else { 1. })} step="0.1"
                value={format!("{shown:.1}")} disabled={duration <= 0.} aria-label="Fortschritt"
                aria-valuetext={format!("{} von {}", clock(shown), length(duration))} {oninput} {onchange} />
            <span>{length(duration)}</span>
        </div>
    }
}

#[component(Volume)]
pub fn volume() -> Html {
    let (volume, muted) = *use_player(|s| (s.sound.volume, s.sound.muted));
    let heard = if muted { 0. } else { volume };
    html! {
        <div class="player-volume">
            <IconButton icon={if heard == 0. { "muted" } else { "volume" }} pressed={muted}
                label="Stummschalten" onclick={|()| control(Key::Mute)} />
            <input type="range" min="0" max="1" step="0.01" value={format!("{heard:.2}")} aria-label="Lautstärke"
                aria-valuetext={format!("{:.0} %", heard * 100.)}
                oninput={|e: InputEvent| act(|s| s.tune(|s| { s.volume = number(&e); s.muted = false; }))} />
        </div>
    }
}

#[component(Heart)]
pub fn heart() -> Html {
    let track = use_player(|s| {
        s.current()
            .map(|t| (id(t).to_owned(), s.favorites.contains(id(t))))
    });
    let Some((track, on)) = (*track).clone() else {
        return Html::default();
    };
    html! {
        <IconButton icon="heart" class="player-heart" pressed={on} onclick={move |()| toggle_favorite(track.clone())}
            label={if on { "Aus Favoriten entfernen" } else { "Zu Favoriten hinzufügen" }} />
    }
}

#[component(Bar)]
pub fn bar() -> Html {
    let track = use_player(|s| s.current().cloned());
    let count = *use_player(|s| s.queue.len());
    let open = use_state(|| false);
    let Some(track) = (*track).clone() else {
        return Html::default();
    };
    let toggle = |to: bool| {
        let open = open.clone();
        Callback::from(move |()| open.set(to))
    };
    html! {<>
        <aside class="player-bar" aria-label="Audioplayer">
            <div class="player-now">
                <a href="/player" aria-label="Player öffnen" tabindex="-1"><Cover track={track.clone()} size={128} /></a>
                <div class="player-names">
                    <a class="player-title" href="/player" title={text(&track, "title").to_owned()}>{text(&track, "title")}</a>
                    <span class="muted">{artist_link(&track)}</span>
                </div>
                <Heart />
            </div>
            <div class="player-middle"><Transport /><SeekBar /></div>
            <div class="player-side">
                <Volume />
                <IconButton icon="queue" label={format!("Warteschlange öffnen, {count} Titel")} onclick={toggle(true)} />
                <a class="player-button player-expand" href="/player" title="Player öffnen" aria-label="Player öffnen">
                    {icon("expand")}</a>
            </div>
        </aside>
        if *open {
            <Modal title="Warteschlange" class="player-drawer" onclose={toggle(false)}>
                <QueuePanel />
                <a href="/player?tab=queue" onclick={toggle(false).reform(|_: MouseEvent| ())}>{"Im Player öffnen"}</a>
            </Modal>
        }
    </>}
}
