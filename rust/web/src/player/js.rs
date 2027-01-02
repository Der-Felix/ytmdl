//! Browser interfaces the crate's `web-sys` features leave out, and clocks.
use js_sys::{Function, Promise};
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;
use web_sys::{Element, HtmlMediaElement};

#[wasm_bindgen]
extern "C" {
    #[derive(Clone)]
    pub type AudioContext;
    #[wasm_bindgen(constructor, catch)]
    pub fn new() -> Result<AudioContext, JsValue>;
    #[wasm_bindgen(method, getter, js_name = currentTime)]
    pub fn now(this: &AudioContext) -> f64;
    #[wasm_bindgen(method, getter)]
    pub fn state(this: &AudioContext) -> String;
    #[wasm_bindgen(method, getter)]
    pub fn destination(this: &AudioContext) -> AudioNode;
    #[wasm_bindgen(method, catch)]
    pub fn resume(this: &AudioContext) -> Result<Promise, JsValue>;
    #[wasm_bindgen(method, catch, js_name = createMediaElementSource)]
    pub fn source(this: &AudioContext, deck: &HtmlMediaElement) -> Result<AudioNode, JsValue>;
    #[wasm_bindgen(method, js_name = createGain)]
    pub fn gain(this: &AudioContext) -> AudioNode;
    #[wasm_bindgen(method, js_name = createBiquadFilter)]
    pub fn filter(this: &AudioContext) -> AudioNode;
    #[wasm_bindgen(method, js_name = createStereoPanner)]
    pub fn panner(this: &AudioContext) -> AudioNode;
    #[wasm_bindgen(method, js_name = createDynamicsCompressor)]
    pub fn compressor(this: &AudioContext) -> AudioNode;
    #[wasm_bindgen(method, js_name = createAnalyser)]
    pub fn analyser(this: &AudioContext) -> AudioNode;

    /// Any Web Audio node; each getter exists on the kinds of node that have it.
    #[derive(Clone)]
    pub type AudioNode;
    #[wasm_bindgen(method)]
    pub fn connect(this: &AudioNode, to: &AudioNode);
    #[wasm_bindgen(method)]
    pub fn disconnect(this: &AudioNode);
    #[wasm_bindgen(method, setter, js_name = channelCount)]
    pub fn set_channels(this: &AudioNode, count: u32);
    #[wasm_bindgen(method, setter, js_name = channelCountMode)]
    pub fn set_channel_mode(this: &AudioNode, mode: &str);
    #[wasm_bindgen(method, setter, js_name = type)]
    pub fn set_kind(this: &AudioNode, kind: &str);
    #[wasm_bindgen(method, getter, js_name = gain)]
    pub fn level(this: &AudioNode) -> AudioParam;
    #[wasm_bindgen(method, getter)]
    pub fn frequency(this: &AudioNode) -> AudioParam;
    #[wasm_bindgen(method, getter, js_name = Q)]
    pub fn q(this: &AudioNode) -> AudioParam;
    #[wasm_bindgen(method, getter)]
    pub fn pan(this: &AudioNode) -> AudioParam;
    #[wasm_bindgen(method, getter)]
    pub fn threshold(this: &AudioNode) -> AudioParam;
    #[wasm_bindgen(method, getter)]
    pub fn knee(this: &AudioNode) -> AudioParam;
    #[wasm_bindgen(method, getter)]
    pub fn ratio(this: &AudioNode) -> AudioParam;
    #[wasm_bindgen(method, getter)]
    pub fn attack(this: &AudioNode) -> AudioParam;
    #[wasm_bindgen(method, getter)]
    pub fn release(this: &AudioNode) -> AudioParam;
    #[wasm_bindgen(method, js_name = getByteFrequencyData)]
    pub fn frequencies(this: &AudioNode, out: &mut [u8]);
    #[wasm_bindgen(method, js_name = getByteTimeDomainData)]
    pub fn samples(this: &AudioNode, out: &mut [u8]);

    pub type AudioParam;
    #[wasm_bindgen(method, js_name = setValueAtTime)]
    pub fn set_at(this: &AudioParam, value: f64, at: f64);
    #[wasm_bindgen(method, js_name = linearRampToValueAtTime)]
    pub fn ramp(this: &AudioParam, value: f64, at: f64);
    #[wasm_bindgen(method, js_name = cancelScheduledValues)]
    pub fn cancel(this: &AudioParam, from: f64);

    pub type MediaSession;
    #[wasm_bindgen(method, setter, js_name = metadata)]
    pub fn set_metadata(this: &MediaSession, metadata: Option<&MediaMetadata>);
    #[wasm_bindgen(method, setter, js_name = playbackState)]
    pub fn set_state(this: &MediaSession, state: &str);
    #[wasm_bindgen(method, catch, js_name = setActionHandler)]
    pub fn on(this: &MediaSession, action: &str, run: Option<&Function>) -> Result<(), JsValue>;
    #[wasm_bindgen(method, catch, js_name = setPositionState)]
    pub fn set_position(this: &MediaSession, state: &JsValue) -> Result<(), JsValue>;

    pub type MediaMetadata;
    #[wasm_bindgen(constructor, catch)]
    pub fn describe(init: &JsValue) -> Result<MediaMetadata, JsValue>;

    pub type Dialog;
    #[wasm_bindgen(method, catch, js_name = showModal)]
    pub fn show_modal(this: &Dialog) -> Result<(), JsValue>;
    #[wasm_bindgen(method)]
    pub fn close(this: &Dialog);

    pub type Canvas;
    #[wasm_bindgen(method, js_name = getContext)]
    pub fn context(this: &Canvas, kind: &str) -> Option<Brush>;
    pub type Brush;
    #[wasm_bindgen(method, setter, js_name = fillStyle)]
    pub fn set_fill(this: &Brush, color: &str);
    #[wasm_bindgen(method, js_name = clearRect)]
    pub fn clear(this: &Brush, x: f64, y: f64, w: f64, h: f64);
    #[wasm_bindgen(method, js_name = fillRect)]
    pub fn rect(this: &Brush, x: f64, y: f64, w: f64, h: f64);
}

pub fn get(from: &JsValue, key: &str) -> JsValue {
    js_sys::Reflect::get(from, &key.into()).unwrap_or(JsValue::UNDEFINED)
}
pub fn object(entries: &[(&str, JsValue)]) -> JsValue {
    let object = js_sys::Object::new();
    for (key, value) in entries {
        let _ = js_sys::Reflect::set(&object, &(*key).into(), value);
    }
    object.into()
}
pub fn media_session() -> Option<MediaSession> {
    let session = get(web_sys::window()?.navigator().as_ref(), "mediaSession");
    session.is_object().then(|| session.unchecked_into())
}
pub async fn settle(promise: Result<Promise, JsValue>) -> Result<(), String> {
    let error = match promise {
        Ok(promise) => JsFuture::from(promise).await.err(),
        Err(error) => Some(error),
    };
    error.map_or(Ok(()), |e| {
        Err(get(&e, "name").as_string().unwrap_or_default())
    })
}
pub fn closest(target: Option<web_sys::EventTarget>, selector: &str) -> Option<Element> {
    target?.dyn_into::<Element>().ok()?.closest(selector).ok()?
}
pub fn document() -> Option<web_sys::Document> {
    web_sys::window()?.document()
}

/// Milliseconds since the page opened; never jumps with the system clock.
pub fn ticks() -> f64 {
    web_sys::window()
        .and_then(|w| w.performance())
        .map_or_else(js_sys::Date::now, |p| p.now())
}
/// A random event id. A repeated request reuses it, so the server counts once.
pub fn event_id() -> String {
    (0..4)
        .map(|_| format!("{:08x}", (js_sys::Math::random() * 4294967296.) as u32))
        .collect()
}
#[cfg(target_arch = "wasm32")]
pub fn iso_now() -> String {
    js_sys::Date::new_0().to_iso_string().into()
}
#[cfg(not(target_arch = "wasm32"))]
pub fn iso_now() -> String {
    "2027-01-01T00:00:00.000Z".into()
}
