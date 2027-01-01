//! Equalizer, sound settings and the visualizer.
use super::js;
use super::state::{FILTER_KINDS, FREQUENCIES, Filter, MAX_FILTERS, PRESETS, Sound};
use super::ui::{NameForm, chosen, number};
use super::{PLAYER, act, use_player};
use std::cell::Cell;
use std::rc::Rc;
use wasm_bindgen::prelude::*;
use yew::prelude::*;

fn tune(change: impl FnOnce(&mut Sound)) {
    act(|s| s.tune(change));
}
/// "+3,5", "0", "-2".
fn signed(value: f64) -> String {
    format!("{}{value}", if value > 0. { "+" } else { "" }).replace('.', ",")
}
fn hertz(hz: f64) -> String {
    if hz >= 1000. {
        format!("{} kHz", hz / 1000.)
    } else {
        format!("{hz} Hz")
    }
}

#[derive(Properties, PartialEq)]
struct SliderProps {
    label: AttrValue,
    /// The value as it is shown.
    shown: String,
    value: f64,
    min: f64,
    max: f64,
    step: f64,
    oninput: Callback<f64>,
}
#[component(Slider)]
fn slider(p: &SliderProps) -> Html {
    html! {
        <label class="player-slider">
            <span>{&p.label}</span><output>{&p.shown}</output>
            <input type="range" aria-label={p.label.clone()} min={p.min.to_string()} max={p.max.to_string()} step={p.step.to_string()}
                value={p.value.to_string()} aria-valuetext={p.shown.clone()} oninput={p.oninput.reform(|e: InputEvent| number(&e))} />
        </label>
    }
}
#[derive(Properties, PartialEq)]
struct SwitchProps {
    label: AttrValue,
    #[prop_or_default]
    hint: AttrValue,
    on: bool,
    flip: Callback<()>,
}
#[component(Switch)]
fn switch(p: &SwitchProps) -> Html {
    html! {
        <label class="player-switch">
            <input type="checkbox" checked={p.on} onchange={p.flip.reform(|_| ())} />
            <span>{&p.label}<small class="muted">{&p.hint}</small></span>
        </label>
    }
}

#[component(Equalizer)]
pub fn equalizer() -> Html {
    let sound = use_player(|s| s.sound.clone());
    let presets = use_player(|s| s.presets.clone());
    let naming = use_state(|| false);
    let parametric = sound.eq_mode == "parametric";
    let mode = |mode: &'static str| move |_: MouseEvent| tune(|s| s.eq_mode = mode.into());
    let pressed = |on: bool| if on { "true" } else { "false" };
    let name = |open: bool| {
        let naming = naming.clone();
        move |_: MouseEvent| naming.set(open)
    };
    let save = {
        let naming = naming.clone();
        Callback::from(move |name: String| {
            act(|s| s.save_preset(&name, js_sys::Date::now()));
            naming.set(false);
        })
    };
    let option = |id: &str, name: &str| {
        html! { <option value={id.to_owned()} selected={id == sound.selected_preset_id}>{name}</option> }
    };
    html! {
        <div class="player-sound">
            <Switch label="Equalizer" on={sound.eq_enabled} flip={|()| tune(|s| s.eq_enabled = !s.eq_enabled)} />
            <div class="row">
                <button type="button" aria-pressed={pressed(!parametric)} onclick={mode("graphic")}>{"10-Band"}</button>
                <button type="button" aria-pressed={pressed(parametric)} onclick={mode("parametric")}>{"Parametrisch"}</button>
            </div>
            if parametric {
                <p class="muted">{"Filter mit Frequenz, Gain und Güte (Q)."}</p>
                {for sound.parametric_filters.iter().map(|f| html! { <Band key={f.id.clone()} filter={f.clone()} /> })}
                <button type="button" disabled={sound.parametric_filters.len() >= MAX_FILTERS} onclick={|_| {
                    let id = format!("filter-{:.0}", js_sys::Date::now());
                    tune(|s| s.parametric_filters.push(Filter::new(id, "peaking", 1000., 1.)));
                }}>{"Filter hinzufügen"}</button>
            } else {
                <div class="row">
                    <label>{"Preset"}
                        <select onchange={|e: Event| act(|s| s.preset(&chosen(&e)))}>
                            <optgroup label="Werkspresets">{for PRESETS.iter().map(|(id, name, _)| option(id, name))}</optgroup>
                            if !presets.is_empty() {
                                <optgroup label="Eigene Presets">{for presets.iter().map(|p| option(&p.id, &p.name))}</optgroup>
                            }
                            if sound.selected_preset_id == "custom" { {option("custom", "Benutzerdefiniert")} }
                        </select>
                    </label>
                    <button type="button" onclick={name(!*naming)}>{"Als Preset speichern"}</button>
                    <button type="button" onclick={|_| act(|s| s.preset("flat"))}>{"Zurücksetzen"}</button>
                </div>
                if *naming { <NameForm label="Name des Presets" button="Speichern" onsubmit={save} /> }
                <div class="player-bands">
                    {for FREQUENCIES.iter().zip(sound.graphic_bands).enumerate().map(|(i, (hz, gain))| html! {
                        <label>
                            <output>{signed(gain)}</output>
                            <input type="range" min="-12" max="12" step="0.5" value={gain.to_string()}
                                aria-label={format!("Band {}", hertz(*hz))} aria-valuetext={format!("{} dB", signed(gain))}
                                oninput={move |e: InputEvent| tune(|s| {
                                    s.graphic_bands[i] = number(&e);
                                    s.selected_preset_id = "custom".into();
                                })} />
                            <span>{hertz(*hz)}</span>
                        </label>
                    })}
                </div>
            }
        </div>
    }
}

#[derive(Properties, PartialEq)]
struct BandProps {
    filter: Filter,
}
#[component(Band)]
fn band(p: &BandProps) -> Html {
    let f = &p.filter;
    let change = |apply: fn(&mut Filter, f64)| {
        let id = f.id.clone();
        Callback::from(move |to: f64| {
            tune(|s| {
                if let Some(f) = s.parametric_filters.iter_mut().find(|f| f.id == id) {
                    apply(f, to)
                }
            });
        })
    };
    let kind = {
        let id = f.id.clone();
        move |e: Event| {
            let kind = chosen(&e);
            tune(|s| {
                if let Some(f) = s.parametric_filters.iter_mut().find(|f| f.id == id) {
                    f.kind = kind
                }
            });
        }
    };
    let remove = {
        let id = f.id.clone();
        move |_: MouseEvent| tune(|s| s.parametric_filters.retain(|f| f.id != id))
    };
    html! {
        <fieldset class="player-band">
            <legend class="player-hidden">{format!("Filter bei {}", hertz(f.frequency))}</legend>
            <div class="row">
                <select aria-label="Filtertyp" onchange={kind}>
                    {for FILTER_KINDS.iter().map(|(id, name)| html! { <option value={*id} selected={*id == f.kind}>{*name}</option> })}
                </select>
                <Switch label="Aktiv" on={f.enabled} flip={change(|f, _| f.enabled = !f.enabled).reform(|()| 0.)} />
                <button type="button" class="danger" onclick={remove}>{"Löschen"}</button>
            </div>
            <Slider label="Frequenz" shown={hertz(f.frequency)} value={f.frequency} min={20.} max={20000.} step={10.}
                oninput={change(|f, v| f.frequency = v)} />
            <Slider label="Gain" shown={format!("{} dB", signed(f.gain))} value={f.gain} min={-12.} max={12.} step={0.5}
                oninput={change(|f, v| f.gain = v)} />
            <Slider label="Güte (Q)" shown={format!("{:.2}", f.q).replace('.', ",")} value={f.q} min={0.1} max={18.} step={0.1}
                oninput={change(|f, v| f.q = v)} />
        </fieldset>
    }
}

#[component(Audio)]
pub fn audio() -> Html {
    let s = use_player(|s| s.sound.clone());
    let loudness = use_player(|s| s.loudness.clone());
    let fade = if s.crossfade_seconds == 0. {
        "Aus".to_owned()
    } else {
        format!("{} s", s.crossfade_seconds)
    };
    let side = s.balance.abs() * 100.;
    let balance = match s.balance {
        0. => "Mitte".to_owned(),
        b if b < 0. => format!("L {side:.0} %"),
        _ => format!("R {side:.0} %"),
    };
    html! {
        <div class="player-sound">
            <Switch label="Lautstärke angleichen" on={s.normalization_enabled}
                hint="Passt die Wiedergabe pro Titel an. Aktuelle und nächste Titel werden einmal gemessen; Audiodateien bleiben unverändert."
                flip={|()| tune(|s| s.normalization_enabled = !s.normalization_enabled)} />
            if s.normalization_enabled {
                <p class="muted" role="status">
                    {if loudness.is_empty() { "Wird beim Abspielen gemessen." } else { &**loudness }}</p>
            }
            <Slider label="Überblendung zwischen Liedern" shown={fade} value={s.crossfade_seconds} min={0.} max={12.} step={1.}
                oninput={|v| tune(|s| s.crossfade_seconds = v)} />
            <Switch label="Album-Reihenfolge erhalten" on={s.smart_album_transition}
                hint="Keine Überblendung zwischen aufeinanderfolgenden Titeln desselben Albums."
                flip={|()| tune(|s| s.smart_album_transition = !s.smart_album_transition)} />
            <Slider label="Vorverstärkung" shown={format!("{} dB", signed(s.preamp))} value={s.preamp} min={-12.} max={6.} step={0.5}
                oninput={|v| tune(|s| s.preamp = v)} />
            <Switch label="Auto Headroom" on={s.auto_headroom}
                hint="Senkt die Vorverstärkung bei angehobenen Bändern, damit nichts übersteuert."
                flip={|()| tune(|s| s.auto_headroom = !s.auto_headroom)} />
            <Switch label="Limiter" on={s.limiter_enabled} hint="Schützt ab -0,5 dBFS vor Übersteuerung."
                flip={|()| tune(|s| s.limiter_enabled = !s.limiter_enabled)} />
            <Switch label="Mono" on={s.mono} hint="Spielt auf beiden Seiten die Summe aus links und rechts."
                flip={|()| tune(|s| s.mono = !s.mono)} />
            <Slider label="Balance" shown={balance} value={s.balance} min={-1.} max={1.} step={0.05}
                oninput={|v| tune(|s| s.balance = v)} />
            <label>{"Visualizer"}
                <select onchange={|e: Event| { let mode = chosen(&e); tune(|s| s.visualizer_mode = mode) }}>
                    {for [("off", "Aus"), ("spectrum", "Spektrum"), ("waveform", "Oszilloskop")].iter().map(|(id, name)| html! {
                        <option value={*id} selected={*id == s.visualizer_mode}>{*name}</option>
                    })}
                </select>
            </label>
        </div>
    }
}

const WIDTH: f64 = 320.;
const HEIGHT: f64 = 40.;
const BARS: usize = 28;
fn draw(brush: &js::Brush, wave: bool) {
    let Some(analyser) = PLAYER.with(|p| p.borrow().engine.as_ref().and_then(|e| e.analyser()))
    else {
        return;
    };
    let mut data = [0u8; 256];
    brush.clear(0., 0., WIDTH, HEIGHT);
    brush.set_fill("#7ee2b8");
    if wave {
        analyser.samples(&mut data);
        let step = WIDTH / data.len() as f64;
        for (i, v) in data.iter().enumerate() {
            brush.rect(
                i as f64 * step,
                f64::from(*v) / 256. * HEIGHT,
                step + 0.5,
                1.5,
            );
        }
    } else {
        analyser.frequencies(&mut data);
        let step = WIDTH / BARS as f64;
        for i in 0..BARS {
            let bin = ((i as f64 / BARS as f64).powf(1.5) * data.len() as f64 * 0.7) as usize;
            let height = (f64::from(data[bin]) / 255. * HEIGHT).max(2.);
            brush.rect(i as f64 * step, HEIGHT - height, step - 3., height);
        }
    }
}
/// Draws while music plays. Without motion where the system asks for less.
#[component(Visualizer)]
pub fn visualizer() -> Html {
    let mode = use_player(|s| s.sound.visualizer_mode.clone());
    let playing = *use_player(|s| s.active());
    let node = use_node_ref();
    {
        let node = node.clone();
        use_effect_with(((*mode).clone(), playing), move |(mode, playing)| {
            let running = Rc::new(Cell::new(*playing && mode != "off"));
            let canvas: Option<js::Canvas> = node.get().map(|n| n.unchecked_into());
            if running.get()
                && let Some(brush) = canvas.and_then(|c| c.context("2d"))
            {
                frame(running.clone(), Rc::new(brush), mode == "waveform");
            }
            move || running.set(false)
        });
    }
    if *mode == "off" {
        return Html::default();
    }
    html! { <canvas ref={node} class="player-visualizer" width={WIDTH.to_string()} height={HEIGHT.to_string()} aria-hidden="true" /> }
}
fn frame(running: Rc<Cell<bool>>, brush: Rc<js::Brush>, wave: bool) {
    let next = Closure::once_into_js(move || {
        if running.get() {
            draw(&brush, wave);
            frame(running, brush, wave);
        }
    });
    if let Some(window) = web_sys::window() {
        let _ = window.request_animation_frame(next.unchecked_ref());
    }
}
