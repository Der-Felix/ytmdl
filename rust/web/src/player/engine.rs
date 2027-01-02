//! Two audio elements that take turns, and the sound processing behind them.
//! The playing deck is the active one; the other holds the next track, so a
//! crossfade can overlap both. Events and promises come back through
//! `super::{on_media, on_played, on_faded, on_fade_end}`.
use super::js::{self, AudioContext, AudioNode, AudioParam};
use super::state::{FREQUENCIES, MAX_FILTERS, Sound};
use gloo_events::EventListener;
use gloo_timers::callback::Timeout;
use std::collections::HashMap;
use wasm_bindgen_futures::spawn_local;
use web_sys::HtmlAudioElement;

const EVENTS: [&str; 9] = [
    "loadedmetadata",
    "durationchange",
    "timeupdate",
    "play",
    "playing",
    "pause",
    "waiting",
    "ended",
    "error",
];
/// The limiter while the volume is above 100 %. Its threshold, and the makeup gain
/// Web Audio adds by itself: 0.6 of the reduction at full scale, 1 dB * (1 - 1/20).
const BOOST_CEILING: f64 = -1.;
const BOOST_MAKEUP: f64 = 0.57;
/// Loudness measurements kept in the browser; the server remembers them all.
const MEASUREMENTS: usize = 200;

struct Graph {
    ctx: AudioContext,
    loudness: [AudioNode; 2],
    fade: [AudioNode; 2],
    preamp: AudioNode,
    mono: AudioNode,
    graphic: Vec<AudioNode>,
    parametric: Vec<AudioNode>,
    balance: AudioNode,
    limiter: AudioNode,
    analyser: AudioNode,
    master: AudioNode,
}
impl Graph {
    fn new(decks: &[HtmlAudioElement; 2]) -> Option<Self> {
        let ctx = AudioContext::new().ok()?;
        let source = [ctx.source(&decks[0]).ok()?, ctx.source(&decks[1]).ok()?];
        let bands = |n| (0..n).map(|_| ctx.filter()).collect::<Vec<_>>();
        let g = Self {
            loudness: [ctx.gain(), ctx.gain()],
            fade: [ctx.gain(), ctx.gain()],
            preamp: ctx.gain(),
            mono: ctx.gain(),
            graphic: bands(FREQUENCIES.len()),
            parametric: bands(MAX_FILTERS),
            balance: ctx.panner(),
            limiter: ctx.compressor(),
            analyser: ctx.analyser(),
            master: ctx.gain(),
            ctx,
        };
        for deck in 0..2 {
            source[deck].connect(&g.loudness[deck]);
            g.loudness[deck].connect(&g.fade[deck]);
            g.fade[deck].connect(&g.preamp);
        }
        g.preamp.connect(&g.mono);
        g.mono.set_channel_mode("explicit");
        let mut last = &g.mono;
        for node in g.graphic.iter().chain(&g.parametric).chain([&g.balance]) {
            last.connect(node);
            last = node;
        }
        for (i, (node, hz)) in g.graphic.iter().zip(FREQUENCIES).enumerate() {
            node.set_kind(match i {
                0 => "lowshelf",
                9 => "highshelf",
                _ => "peaking",
            });
            g.set(node.frequency(), hz);
            g.set(node.q(), 1.41);
        }
        g.set(g.limiter.ratio(), 20.);
        g.set(g.limiter.attack(), 0.003);
        g.set(g.limiter.release(), 0.1);
        g.limiter.connect(&g.analyser);
        g.analyser.connect(&g.master);
        g.master.connect(&g.ctx.destination());
        Some(g)
    }
    fn set(&self, param: AudioParam, value: f64) {
        param.set_at(value, self.ctx.now());
    }
    fn apply(&self, s: &Sound) {
        // Amplified ahead of the limiter, so the limiter holds the peaks.
        let boosted = s.volume > 1.;
        let volume = match s.volume {
            _ if s.muted => 0.,
            _ if boosted => linear(-BOOST_MAKEUP),
            volume => volume,
        };
        self.set(self.master.level(), volume);
        self.set(self.preamp.level(), linear(s.headroom()) * s.volume.max(1.));
        let (ceiling, knee) = if boosted {
            (BOOST_CEILING, 0.)
        } else {
            (-0.5, 3.)
        };
        self.set(self.limiter.threshold(), ceiling);
        self.set(self.limiter.knee(), knee);
        // One channel is the mean of both; the nodes behind it play it on both sides.
        self.mono.set_channels(if s.mono { 1 } else { 2 });
        let graphic = s.eq_enabled && s.eq_mode != "parametric";
        for (node, gain) in self.graphic.iter().zip(s.graphic_bands) {
            self.set(node.level(), if graphic { gain } else { 0. });
        }
        let parametric = s.eq_enabled && s.eq_mode == "parametric";
        for (i, node) in self.parametric.iter().enumerate() {
            match s
                .parametric_filters
                .get(i)
                .filter(|f| parametric && f.enabled)
            {
                Some(f) => {
                    node.set_kind(&f.kind);
                    self.set(node.frequency(), f.frequency);
                    self.set(node.level(), f.gain);
                    self.set(node.q(), f.q);
                }
                None => {
                    // Pass filters ignore the gain, so the kind has to go too.
                    node.set_kind("peaking");
                    self.set(node.level(), 0.);
                }
            }
        }
        self.set(self.balance.pan(), s.balance);
        self.balance.disconnect();
        self.balance.connect(if s.limiter_enabled || boosted {
            &self.limiter
        } else {
            &self.analyser
        });
    }
}
fn linear(db: f64) -> f64 {
    10f64.powf(db / 20.)
}

enum Fade {
    None,
    /// Waiting for the next deck to start.
    Starting,
    Running {
        _end: Timeout,
    },
}

pub struct Engine {
    decks: [HtmlAudioElement; 2],
    active: usize,
    graph: Option<Graph>,
    /// False once the browser refused the graph.
    pub boost: bool,
    sound: Sound,
    rate_check: Option<Timeout>,
    crossfade: f64,
    /// Where to start, until the deck knows its duration.
    start: Option<f64>,
    next: Option<String>,
    /// The track to prepare once the outgoing deck is free.
    deferred: Option<String>,
    fade: Fade,
    /// Ignores promises of plays and fades that were replaced meanwhile.
    plays: u32,
    fades: u32,
    loudness: HashMap<String, f64>,
    _events: Vec<EventListener>,
}
impl Engine {
    pub fn new() -> Option<Self> {
        let decks = [HtmlAudioElement::new().ok()?, HtmlAudioElement::new().ok()?];
        let mut events = Vec::new();
        for (i, deck) in decks.iter().enumerate() {
            deck.set_preload("auto");
            for kind in EVENTS {
                events.push(EventListener::new(deck, kind, move |_| {
                    super::on_media(i, kind)
                }));
            }
        }
        Some(Self {
            decks,
            active: 0,
            graph: None,
            boost: true,
            sound: Sound::default(),
            rate_check: None,
            crossfade: 0.,
            start: None,
            next: None,
            deferred: None,
            fade: Fade::None,
            plays: 0,
            fades: 0,
            loudness: HashMap::new(),
            _events: events,
        })
    }
    fn deck(&self) -> &HtmlAudioElement {
        &self.decks[self.active]
    }
    fn other(&self) -> &HtmlAudioElement {
        &self.decks[1 - self.active]
    }
    pub fn is_active(&self, deck: usize) -> bool {
        self.active == deck
    }
    pub fn paused(&self) -> bool {
        self.deck().paused()
    }
    pub fn ended(&self) -> bool {
        self.deck().ended()
    }
    /// A delayed media event must not make a seek or a stall look like playback.
    pub fn advancing_past(&self, position: f64) -> bool {
        let deck = self.deck();
        !deck.paused()
            && !deck.ended()
            && !deck.seeking()
            && deck.ready_state() >= web_sys::HtmlMediaElement::HAVE_FUTURE_DATA
            && deck.current_time() > position
    }
    /// Position and duration, once the deck stands where it should start.
    pub fn progress(&mut self) -> Option<(f64, f64)> {
        let (time, duration) = (self.deck().current_time(), self.deck().duration());
        if let Some(start) = self.start {
            if duration.is_nan() || duration <= 0. {
                return None;
            }
            self.start = None;
            if (time - start).abs() > 0.25 {
                self.deck().set_current_time(start);
                return Some((start, duration));
            }
        }
        Some((time, duration))
    }

    /// Created on the first play, which a click or key press allows to sound.
    fn wake(&mut self) {
        if self.graph.is_none() {
            self.graph = Graph::new(&self.decks);
            self.boost = self.graph.is_some();
            self.apply(None);
            self.level(self.active);
        }
        if let Some(g) = &self.graph
            && g.ctx.state() != "running"
        {
            let resumed = g.ctx.resume();
            spawn_local(async move {
                let _ = js::settle(resumed).await;
            });
        }
    }
    pub fn apply(&mut self, sound: Option<&Sound>) {
        if let Some(sound) = sound {
            if sound.playback_rate != self.sound.playback_rate {
                self.end_overlap();
                self.check_rate_change(sound.playback_rate);
            }
            self.sound = sound.clone();
        }
        for deck in &self.decks {
            rate(deck, self.sound.playback_rate);
            // The element's own level multiplies with the graph's, and it ends at 1.
            let plain = self.graph.is_none();
            deck.set_volume(if plain { self.sound.volume.min(1.) } else { 1. });
            deck.set_muted(plain && self.sound.muted);
        }
        if let Some(g) = &self.graph {
            g.apply(&self.sound);
        }
        self.match_loudness();
    }
    // WebKit can leave a buffered stream practically stationary after a speed
    // change. Re-seek once at the actual position, never resume a paused deck.
    fn check_rate_change(&mut self, speed: f64) {
        self.rate_check = None;
        if self.paused() || self.ended() {
            return;
        }
        let deck = self.deck().clone();
        let start = deck.current_time();
        self.rate_check = Some(Timeout::new(1500, move || {
            let now = deck.current_time();
            if !deck.paused()
                && !deck.ended()
                && !deck.seeking()
                && deck.ready_state() >= web_sys::HtmlMediaElement::HAVE_FUTURE_DATA
                && (0.0..0.5 * speed).contains(&(now - start))
            {
                let _ = deck.pause();
                deck.set_current_time(now);
                let resumed = deck.play();
                spawn_local(async move {
                    let _ = js::settle(resumed).await;
                });
            }
        }));
    }
    pub fn set_crossfade(&mut self, seconds: f64) {
        self.crossfade = seconds;
    }
    pub fn set_loudness(&mut self, url: String, db: f64) {
        if self.loudness.len() >= MEASUREMENTS {
            self.loudness.clear();
        }
        self.loudness.insert(url, db.clamp(-24., 6.));
        self.match_loudness();
    }
    fn match_loudness(&self) {
        let Some(g) = &self.graph else { return };
        for (deck, node) in self.decks.iter().zip(&g.loudness) {
            let db = deck
                .get_attribute("src")
                .filter(|_| self.sound.normalization_enabled)
                .and_then(|url| self.loudness.get(&url).copied());
            g.set(node.level(), linear(db.unwrap_or(0.)));
        }
    }
    /// Only `deck` is heard.
    fn level(&self, deck: usize) {
        if let Some(g) = &self.graph {
            for (i, node) in g.fade.iter().enumerate() {
                node.level().cancel(g.ctx.now());
                g.set(node.level(), if i == deck { 1. } else { 0. });
            }
        }
    }

    pub fn load(&mut self, url: &str, at: f64) {
        self.cancel_fade();
        let _ = self.other().remove_attribute("src");
        self.start = (at > 0.).then_some(at);
        self.deck().set_src(url);
        rate(self.deck(), self.sound.playback_rate);
        self.play();
        self.match_loudness();
    }
    pub fn play(&mut self) {
        self.wake();
        self.plays += 1;
        let (play, started) = (self.plays, self.deck().play());
        spawn_local(async move { super::on_played(play, js::settle(started).await) });
    }
    /// Whether a settled play is still the latest request.
    pub fn is_latest(&self, play: u32) -> bool {
        self.plays == play
    }
    pub fn pause(&mut self) {
        self.rate_check = None;
        self.plays += 1;
        self.end_overlap();
        for deck in &self.decks {
            let _ = deck.pause();
        }
    }
    pub fn seek(&mut self, to: f64) {
        self.rate_check = None;
        self.end_overlap();
        let duration = self.deck().duration();
        if duration > 0. {
            self.start = None;
            self.deck().set_current_time(to.clamp(0., duration));
        } else {
            self.start = Some(to);
        }
    }

    /// Readies the next track on the silent deck.
    pub fn preload(&mut self, url: Option<String>) {
        if matches!(self.fade, Fade::Running { .. }) {
            self.deferred = url;
            return;
        }
        if self.next == url {
            return;
        }
        self.cancel_fade();
        match &url {
            Some(url) => {
                self.other().set_src(url);
                rate(self.other(), self.sound.playback_rate);
                self.match_loudness();
            }
            None => {
                let _ = self.other().remove_attribute("src");
            }
        }
        self.next = url;
    }
    /// Starts the next deck when the current one has only the fade left.
    pub fn fade_if_due(&mut self, duration: f64) {
        let (deck, next) = (self.deck(), self.other());
        let left = (duration - deck.current_time()) / self.sound.playback_rate;
        let running = self
            .graph
            .as_ref()
            .is_some_and(|g| g.ctx.state() == "running");
        if self.crossfade <= 0.
            || !running
            || !matches!(self.fade, Fade::None)
            || self.next.is_none()
            || deck.paused()
            || next.ready_state() < 3
            || duration.is_nan()
            || duration <= self.crossfade * 2.
            || !(left > 0. && left <= self.crossfade)
        {
            return;
        }
        next.set_current_time(0.);
        let started = next.play();
        self.fades += 1;
        self.fade = Fade::Starting;
        let fade = self.fades;
        spawn_local(async move { super::on_faded(fade, js::settle(started).await.is_ok()) });
    }
    /// The next deck plays: it becomes the active one while the old fades out.
    /// Returns its address, or nothing if the fade was given up.
    pub fn begin_fade(&mut self, fade: u32, started: bool, duration: f64) -> Option<String> {
        if fade != self.fades || !matches!(self.fade, Fade::Starting) {
            return None;
        }
        let (deck, rate) = (self.deck(), self.sound.playback_rate);
        let left = ((duration - deck.current_time()) / rate).min(self.crossfade);
        if !started || left <= 0. {
            // The current track plays on; its end loads the next one.
            self.cancel_fade();
            return None;
        }
        if let Some(g) = &self.graph {
            let now = g.ctx.now();
            for (i, node) in g.fade.iter().enumerate() {
                let (from, to) = if i == self.active { (1., 0.) } else { (0., 1.) };
                node.level().cancel(now);
                node.level().set_at(from, now);
                node.level().ramp(to, now + left);
            }
        }
        self.active = 1 - self.active;
        self.start = None;
        let end = Timeout::new((left * 1000.) as u32, move || super::on_fade_end(fade));
        self.fade = Fade::Running { _end: end };
        self.next.take()
    }
    pub fn finish_fade(&mut self, fade: u32) {
        if fade == self.fades && matches!(self.fade, Fade::Running { .. }) {
            let deferred = self.deferred.take();
            self.cancel_fade();
            let _ = self.other().remove_attribute("src");
            self.preload(deferred);
        }
    }
    pub fn cancel_fade(&mut self) {
        self.rate_check = None;
        self.fades += 1;
        let _ = self.other().pause();
        self.fade = Fade::None;
        self.deferred = None;
        self.next = None;
        self.level(self.active);
    }
    /// Ends an overlap early but keeps the next track ready.
    fn end_overlap(&mut self) {
        if !matches!(self.fade, Fade::None) {
            let upcoming = self.deferred.take().or(self.next.take());
            self.cancel_fade();
            self.preload(upcoming);
        }
    }
    /// Silent and empty again, as before the first track.
    pub fn stop(&mut self) {
        self.pause();
        self.cancel_fade();
        self.start = None;
        for deck in &self.decks {
            let _ = deck.remove_attribute("src");
            deck.load();
        }
    }

    pub fn analyser(&self) -> Option<AudioNode> {
        self.graph.as_ref().map(|g| g.analyser.clone())
    }
}
/// A new source falls back to the default rate, so both are set.
fn rate(deck: &HtmlAudioElement, rate: f64) {
    if deck.default_playback_rate() != rate {
        deck.set_default_playback_rate(rate);
    }
    if deck.playback_rate() != rate {
        deck.set_playback_rate(rate);
    }
}
