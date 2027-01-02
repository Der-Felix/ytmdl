//! The player's state and every change to it. Nothing here touches the browser:
//! a change leaves a `Cmd` for the audio engine, so all of it is unit tested.
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet, VecDeque};
use std::rc::Rc;

/// A library track. Queue entries may carry `queueOrigin` ("user", "autoplay").
pub type Track = Rc<Value>;
pub type Queue = Rc<Vec<Track>>;

const HISTORY: usize = 100;
const AUTOPLAY_LOOKAHEAD: usize = 2;
const AUTOPLAY_BATCH: usize = 12;
pub const MAX_FILTERS: usize = 10;
/// 200 %. Everything above 1 is amplified ahead of the limiter.
pub const MAX_VOLUME: f64 = 2.;

pub fn id(t: &Value) -> &str {
    t["id"].as_str().unwrap_or_default()
}
pub fn text<'a>(t: &'a Value, key: &str) -> &'a str {
    t[key].as_str().unwrap_or_default()
}
pub fn seconds(t: &Value) -> f64 {
    t["duration_ms"].as_f64().filter(|d| *d > 0.).unwrap_or(0.) / 1000.
}
pub fn origin(t: &Value) -> &str {
    text(t, "queueOrigin")
}
pub fn artists(t: &Value) -> String {
    let names: Vec<&str> = t["artists"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|n| n.as_str().map(str::trim))
        .filter(|n| !n.is_empty())
        .collect();
    if names.is_empty() {
        text(t, "album_artist").to_owned()
    } else {
        names.join(" · ")
    }
}
/// The entry with the given origin; context entries ("") carry no mark at all.
fn mark(t: &Track, to: &str) -> Track {
    if origin(t) == to && t.get("queueOrigin").is_some() != to.is_empty() {
        return t.clone();
    }
    let mut t = (**t).clone();
    if let Some(map) = t.as_object_mut() {
        if to.is_empty() {
            map.remove("queueOrigin");
        } else {
            map.insert("queueOrigin".into(), to.into());
        }
    }
    Rc::new(t)
}
fn same_album(a: &Value, b: &Value) -> bool {
    a["release_id"] == b["release_id"] && a["album"] == b["album"]
}
/// Whether `b` follows `a` on the same release, so no fade may cut into it.
pub fn consecutive(a: &Value, b: &Value) -> bool {
    let n = |t: &Value, k: &str| t[k].as_i64().unwrap_or(0);
    let (disc, track) = (n(a, "disc_number"), n(a, "track_number"));
    !text(a, "release_id").is_empty()
        && a["release_id"] == b["release_id"]
        && ((n(b, "disc_number") == disc && n(b, "track_number") == track + 1)
            || (n(b, "disc_number") == disc + 1 && n(b, "track_number") == 1))
}

#[derive(Clone, Copy, PartialEq, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Repeat {
    #[default]
    Off,
    Queue,
    Track,
}
impl Repeat {
    pub fn parse(s: &str) -> Self {
        serde_json::from_value(s.into()).unwrap_or_default()
    }
    pub fn name(self) -> &'static str {
        ["off", "queue", "track"][self as usize]
    }
    pub fn label(self) -> &'static str {
        ["Aus", "Warteschlange", "Titel"][self as usize]
    }
}

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum Status {
    #[default]
    Idle,
    Playing,
    Paused,
    Buffering,
    Error,
}

/// What the engine has to do after a change.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum Cmd {
    #[default]
    None,
    /// Play the current track from `time`, even if it is the one loaded.
    Load,
    Play,
    Pause,
    Seek,
    /// Play the loaded track from its beginning.
    Restart,
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Filter {
    pub id: String,
    pub enabled: bool,
    #[serde(rename = "type")]
    pub kind: String,
    pub frequency: f64,
    pub gain: f64,
    pub q: f64,
}
impl Filter {
    pub fn new(id: String, kind: &str, frequency: f64, q: f64) -> Self {
        Self {
            id,
            enabled: true,
            kind: kind.into(),
            frequency,
            gain: 0.,
            q,
        }
    }
}
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Preset {
    pub id: String,
    pub name: String,
    pub values: [f64; 10],
    #[serde(default)]
    pub is_custom: bool,
}

pub const FREQUENCIES: [f64; 10] = [
    31., 62., 125., 250., 500., 1000., 2000., 4000., 8000., 16000.,
];
pub const FILTER_KINDS: [(&str, &str); 5] = [
    ("peaking", "Peaking"),
    ("lowshelf", "Low Shelf"),
    ("highshelf", "High Shelf"),
    ("lowpass", "Low Pass"),
    ("highpass", "High Pass"),
];
pub const PRESETS: [(&str, &str, [f64; 10]); 11] = [
    ("flat", "Flat", [0.; 10]),
    (
        "bass_boost",
        "Bass Boost",
        [5.5, 4.5, 3.5, 2., 0.5, 0., 0., 0., 0., 0.],
    ),
    (
        "bass_reduce",
        "Bass Reduce",
        [-5.5, -4.5, -3.5, -2., -0.5, 0., 0., 0., 0., 0.],
    ),
    (
        "treble_boost",
        "Treble Boost",
        [0., 0., 0., 0., 0., 0.5, 2., 3.5, 4.5, 5.5],
    ),
    (
        "treble_reduce",
        "Treble Reduce",
        [0., 0., 0., 0., 0., -0.5, -2., -3.5, -4.5, -5.5],
    ),
    (
        "vocal",
        "Vocal",
        [-1.5, -1., 0., 2., 3.5, 3., 2., 1., 0., -1.],
    ),
    (
        "rock",
        "Rock",
        [4.5, 3., 1.5, 0., -1., -0.5, 1.5, 3., 4., 4.5],
    ),
    ("pop", "Pop", [1.5, 2.5, 3.5, 2., 0., -1., 1., 2.5, 3.5, 3.]),
    (
        "electronic",
        "Electronic",
        [5., 4., 2., 0., -1.5, 1., 0.5, 2., 4., 4.5],
    ),
    (
        "classical",
        "Classical",
        [4., 3., 2., 1., -0.5, -0.5, 0., 1.5, 2.5, 3.],
    ),
    (
        "acoustic",
        "Acoustic",
        [3., 2., 1., 0.5, 1., 1.5, 2., 2.5, 3., 2.5],
    ),
];

/// Everything the engine is set to, kept across tracks and sessions.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Sound {
    pub volume: f64,
    pub muted: bool,
    pub playback_rate: f64,
    pub crossfade_seconds: f64,
    pub smart_album_transition: bool,
    pub eq_enabled: bool,
    pub eq_mode: String,
    pub selected_preset_id: String,
    pub graphic_bands: [f64; 10],
    pub parametric_filters: Vec<Filter>,
    pub preamp: f64,
    pub auto_headroom: bool,
    pub limiter_enabled: bool,
    pub normalization_enabled: bool,
    pub balance: f64,
    pub mono: bool,
    pub visualizer_mode: String,
}
impl Default for Sound {
    fn default() -> Self {
        let bands = [
            ("lowshelf", 80., 0.71),
            ("peaking", 250., 1.41),
            ("peaking", 1000., 1.41),
            ("peaking", 4000., 1.41),
            ("highshelf", 10000., 0.71),
        ];
        Self {
            volume: 1.,
            muted: false,
            playback_rate: 1.,
            crossfade_seconds: 0.,
            smart_album_transition: true,
            eq_enabled: true,
            eq_mode: "graphic".into(),
            selected_preset_id: "flat".into(),
            graphic_bands: [0.; 10],
            parametric_filters: bands
                .iter()
                .enumerate()
                .map(|(i, (kind, f, q))| Filter::new(format!("band-{}", i + 1), kind, *f, *q))
                .collect(),
            preamp: 0.,
            auto_headroom: true,
            limiter_enabled: true,
            normalization_enabled: false,
            balance: 0.,
            mono: false,
            visualizer_mode: "spectrum".into(),
        }
    }
}
impl Sound {
    /// Reads saved settings field by field: one broken value must not lose the rest.
    fn read(saved: &Value) -> Self {
        let mut good = serde_json::to_value(Self::default()).unwrap_or_default();
        let keys: Vec<String> = good
            .as_object()
            .into_iter()
            .flat_map(|o| o.keys().cloned())
            .collect();
        for key in keys {
            let Some(value) = saved.get(&key) else {
                continue;
            };
            let old = std::mem::replace(&mut good[&key], value.clone());
            if serde_json::from_value::<Self>(good.clone()).is_err() {
                good[&key] = old;
            }
        }
        let mut sound: Self = serde_json::from_value(good).unwrap_or_default();
        // A broken value must not come back as the loudest one.
        if sound.volume > MAX_VOLUME {
            sound.volume = 1.;
        }
        sound.clamp();
        sound
    }
    fn clamp(&mut self) {
        // Whole percent, so that steps of 0.05 meet 100 % exactly.
        self.volume = (self.volume.clamp(0., MAX_VOLUME) * 100.).round() / 100.;
        self.playback_rate = self.playback_rate.clamp(0.5, 2.);
        self.crossfade_seconds = self.crossfade_seconds.clamp(0., 12.);
        self.preamp = self.preamp.clamp(-12., 6.);
        self.balance = self.balance.clamp(-1., 1.);
        for gain in &mut self.graphic_bands {
            *gain = gain.clamp(-12., 12.);
        }
        self.parametric_filters.truncate(MAX_FILTERS);
        for f in &mut self.parametric_filters {
            if !FILTER_KINDS.iter().any(|(k, _)| *k == f.kind) {
                f.kind = "peaking".into();
            }
            f.frequency = f.frequency.clamp(20., 20000.);
            f.gain = f.gain.clamp(-18., 18.);
            f.q = f.q.clamp(0.1, 18.);
        }
    }
    /// Preamp in dB, lowered by the largest boost so the equalizer cannot clip.
    pub fn headroom(&self) -> f64 {
        let boost = if !self.auto_headroom || !self.eq_enabled {
            0.
        } else if self.eq_mode == "parametric" {
            self.parametric_filters
                .iter()
                .filter(|f| f.enabled)
                .map(|f| f.gain)
                .fold(0., f64::max)
        } else {
            self.graphic_bands.iter().copied().fold(0., f64::max)
        };
        self.preamp - boost
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct Notice {
    pub text: String,
    pub error: bool,
    /// Offers to bring the cleared queue back.
    pub undo: bool,
    pub link: Option<String>,
}

fn write_queue<S: serde::Serializer>(queue: &Queue, out: S) -> Result<S::Ok, S::Error> {
    out.collect_seq(queue.iter().map(|t| &**t))
}

/// Serializes to the format of the earlier web player, so saved queues carry over.
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct State {
    schema_version: u8,
    #[serde(serialize_with = "write_queue")]
    pub queue: Queue,
    /// The queue's context in its unshuffled order.
    #[serde(serialize_with = "write_queue")]
    original_queue: Queue,
    #[serde(rename = "queueIndex")]
    pub index: usize,
    /// What the queue was started from: `{kind, id, title}`.
    #[serde(rename = "queueContext")]
    pub context: Option<Value>,
    pub autoplay: bool,
    #[serde(rename = "currentTime")]
    pub time: f64,
    pub shuffle: bool,
    #[serde(rename = "repeatMode")]
    pub repeat: Repeat,
    #[serde(flatten)]
    pub sound: Sound,
    #[serde(skip)]
    pub duration: f64,
    #[serde(skip)]
    pub status: Status,
    #[serde(skip)]
    pub error: Option<String>,
    /// "off", minutes, "end_of_track" or "end_of_album".
    #[serde(skip)]
    pub sleep: String,
    #[serde(skip)]
    pub sleep_ends: f64,
    /// `{track, playedAt}`, latest first.
    #[serde(skip)]
    pub history: Rc<Vec<Value>>,
    #[serde(skip)]
    pub presets: Rc<Vec<Preset>>,
    #[serde(skip)]
    pub favorites: Rc<HashSet<String>>,
    #[serde(skip)]
    pub loudness: String,
    /// Whether the browser can amplify; without Web Audio 100 % is the most.
    #[serde(skip)]
    pub boost: bool,
    #[serde(skip)]
    pub notice: Option<Notice>,
    #[serde(skip)]
    pub cmd: Cmd,
}
impl Default for State {
    fn default() -> Self {
        Self {
            schema_version: 2,
            queue: Queue::default(),
            original_queue: Queue::default(),
            index: 0,
            context: None,
            autoplay: true,
            time: 0.,
            shuffle: false,
            repeat: Repeat::Off,
            sound: Sound::default(),
            duration: 0.,
            status: Status::Idle,
            error: None,
            sleep: "off".into(),
            sleep_ends: 0.,
            history: Rc::default(),
            presets: Rc::default(),
            favorites: Rc::default(),
            loudness: String::new(),
            boost: true,
            notice: None,
            cmd: Cmd::None,
        }
    }
}

fn read_queue(saved: &Value) -> Vec<Track> {
    saved
        .as_array()
        .into_iter()
        .flatten()
        .filter(|t| !id(t).trim().is_empty() && t["title"].is_string())
        .map(|t| {
            let t = Rc::new(t.clone());
            if matches!(origin(&t), "user" | "autoplay") {
                t
            } else {
                mark(&t, "")
            }
        })
        .collect()
}

impl State {
    /// A saved session. It always comes back paused.
    pub fn restore(saved: &Value, history: Vec<Value>, presets: Vec<Preset>) -> Self {
        let queue = read_queue(&saved["queue"]);
        let index = saved["queueIndex"].as_u64().unwrap_or(0) as usize;
        let mut s = Self {
            index: index.min(queue.len().saturating_sub(1)),
            queue: Rc::new(queue),
            original_queue: Rc::new(read_queue(&saved["originalQueue"])),
            context: Some(saved["queueContext"].clone())
                .filter(|c| !text(c, "title").trim().is_empty()),
            autoplay: saved["autoplay"] != false,
            time: saved["currentTime"].as_f64().unwrap_or(0.).max(0.),
            shuffle: saved["shuffle"] == true,
            repeat: Repeat::parse(text(saved, "repeatMode")),
            sound: Sound::read(saved),
            history: Rc::new(history),
            presets: Rc::new(presets),
            ..Self::default()
        };
        if let Some(t) = s.current() {
            s.duration = seconds(t);
            s.status = Status::Paused;
        }
        s
    }

    pub fn current(&self) -> Option<&Track> {
        self.queue.get(self.index)
    }
    /// Playing, or about to: the button shows pause.
    pub fn active(&self) -> bool {
        matches!(self.status, Status::Playing | Status::Buffering)
    }

    fn set_queue(&mut self, queue: Vec<Track>) {
        self.queue = Rc::new(queue);
        if !self.shuffle {
            self.original_queue = self.queue.clone();
        }
    }
    /// Makes `tracks` the queue without playing it.
    fn place(&mut self, tracks: &[Track], index: usize, context: Option<Value>) {
        self.shuffle = false;
        self.set_queue(tracks.iter().map(|t| mark(t, "")).collect());
        self.index = index.min(self.queue.len().saturating_sub(1));
        self.context = context;
        self.status = Status::Paused;
        self.cmd = Cmd::Pause;
        self.time = 0.;
        self.duration = self.current().map_or(0., |t| seconds(t));
        self.error = None;
    }
    pub fn start(&mut self, tracks: &[Track], index: usize, context: Option<Value>) {
        if !tracks.is_empty() {
            self.place(tracks, index, context);
            self.go(self.index);
        }
    }
    /// Takes over a queue from another device; sound settings stay as they are here.
    pub fn resume(&mut self, tracks: &[Track], index: usize, position: f64, repeat: Repeat) {
        if index >= tracks.len() || !position.is_finite() {
            return;
        }
        self.start(tracks, index, None);
        self.repeat = repeat;
        self.sleep("off", 0.);
        let end = if self.duration > 0. {
            (self.duration - 0.25).max(0.)
        } else {
            f64::MAX
        };
        self.time = position.clamp(0., end);
    }
    /// Plays the entry at `index` from its beginning.
    pub fn go(&mut self, index: usize) {
        let Some(track) = self.queue.get(index).cloned() else {
            return;
        };
        self.index = index;
        self.time = 0.;
        self.duration = seconds(&track);
        self.status = Status::Buffering;
        self.error = None;
        self.cmd = Cmd::Load;
        let mut history =
            vec![json!({"track": &*mark(&track, ""), "playedAt": super::js::iso_now()})];
        history.extend(
            self.history
                .iter()
                .filter(|h| id(&h["track"]) != id(&track))
                .cloned(),
        );
        history.truncate(HISTORY);
        self.history = Rc::new(history);
    }

    /// A late library page belongs after the initial rows, never ahead of them.
    pub fn extend_list(&mut self, expected: &std::rc::Weak<Vec<Track>>, rest: &[Track]) {
        if rest.is_empty() || !expected.ptr_eq(&Rc::downgrade(&self.queue)) {
            return;
        }
        let mut queue = self.queue.to_vec();
        queue.extend(rest.iter().map(|t| mark(t, "")));
        self.set_queue(queue);
    }
    /// Queues behind what the user queued before, ahead of the rest of the list.
    pub fn enqueue(&mut self, tracks: &[Track]) {
        if self.queue.is_empty() {
            return self.place(tracks, 0, None);
        }
        let mut at = self.index + 1;
        while self.queue.get(at).is_some_and(|t| origin(t) == "user") {
            at += 1;
        }
        let mut queue = self.queue.to_vec();
        queue.splice(at..at, tracks.iter().map(|t| mark(t, "user")));
        self.set_queue(queue);
    }
    /// Queues directly behind the current track; a track already queued moves there.
    pub fn play_next(&mut self, tracks: &[Track]) {
        let Some(current) = self.current().cloned() else {
            return self.place(tracks, 0, None);
        };
        let mut queue = self.queue.to_vec();
        let mut original = self.original_queue.to_vec();
        for track in tracks.iter().rev().filter(|t| id(t) != id(&current)) {
            if let Some(at) = queue.iter().position(|t| id(t) == id(track)) {
                queue.remove(at);
                self.index -= usize::from(at < self.index);
            }
            original.retain(|t| id(t) != id(track));
            queue.insert(self.index + 1, mark(track, "user"));
        }
        if self.shuffle {
            self.original_queue = Rc::new(original);
        }
        self.set_queue(queue);
    }
    /// Radio tracks replace the queue; a seed that already plays carries on.
    pub fn radio(&mut self, seed: Option<&Track>, tracks: &[Track], title: &str) {
        let rest = tracks
            .iter()
            .filter(|t| seed.is_none_or(|s| id(s) != id(t)));
        let queue: Vec<Track> = seed.into_iter().chain(rest).cloned().collect();
        let context = json!({"kind": "radio", "title": format!("Radio: {title}")});
        if seed
            .zip(self.current())
            .is_some_and(|(s, c)| id(s) == id(c))
        {
            self.shuffle = false;
            self.index = 0;
            self.context = Some(context);
            self.set_queue(queue.iter().map(|t| mark(t, "")).collect());
        } else {
            self.start(&queue, 0, Some(context));
        }
    }
    pub fn wants_autoplay(&self) -> bool {
        self.autoplay
            && self.repeat == Repeat::Off
            && self.sleep == "off"
            && self.active()
            && self.queue.len() - 1 - self.index <= AUTOPLAY_LOOKAHEAD
    }
    /// The last track the user chose; similar ones are looked up for it.
    pub fn autoplay_seed(&self) -> Option<&Track> {
        self.queue
            .iter()
            .rev()
            .find(|t| origin(t) != "autoplay")
            .or(self.queue.last())
    }
    pub fn append_autoplay(&mut self, tracks: &[Track], exclude: &[String]) {
        if self.queue.is_empty() || self.repeat != Repeat::Off {
            return;
        }
        let mut known: HashSet<&str> = self
            .queue
            .iter()
            .map(|t| id(t))
            .chain(exclude.iter().map(String::as_str))
            .collect();
        let added: Vec<Track> = tracks
            .iter()
            .filter(|t| known.insert(id(t)))
            .take(AUTOPLAY_BATCH)
            .map(|t| mark(t, "autoplay"))
            .collect();
        if !added.is_empty() {
            self.set_queue(self.queue.iter().cloned().chain(added).collect());
        }
    }

    pub fn remove(&mut self, index: usize) {
        let Some(removed) = self.queue.get(index).cloned() else {
            return;
        };
        if self.queue.len() == 1 {
            return self.clear();
        }
        let mut queue = self.queue.to_vec();
        queue.remove(index);
        self.forget(std::slice::from_ref(&removed));
        let active = self.active();
        self.set_queue(queue);
        if index < self.index {
            self.index -= 1;
        } else if index == self.index {
            // Removing the paused track must not start the one behind it.
            let next = index.min(self.queue.len() - 1);
            if active {
                self.go(next);
            } else {
                self.index = next;
                self.time = 0.;
                self.duration = self.current().map_or(0., |t| seconds(t));
                self.status = Status::Paused;
                self.error = None;
                self.cmd = Cmd::Pause;
            }
        }
    }
    fn forget(&mut self, tracks: &[Track]) {
        let mut original = self.original_queue.to_vec();
        for track in tracks {
            if let Some(at) = original.iter().position(|t| id(t) == id(track)) {
                original.remove(at);
            }
        }
        self.original_queue = Rc::new(original);
    }
    /// Moves an entry. In the upcoming part it joins the section it lands in:
    /// that of the entry before it, or "Als Nächstes" behind the current track.
    pub fn reorder(&mut self, from: usize, to: usize) {
        if from == to || from.max(to) >= self.queue.len() {
            return;
        }
        let mut queue = self.queue.to_vec();
        let track = queue.remove(from);
        queue.insert(to, track.clone());
        let old = self.index;
        if from == old {
            self.index = to;
        } else if from < old && to >= old {
            self.index -= 1;
        } else if from > old && to <= old {
            self.index += 1;
        }
        if from != old && to > self.index {
            let section = if to - 1 == self.index {
                "user"
            } else {
                origin(&queue[to - 1])
            };
            queue[to] = mark(&track, section);
        }
        self.set_queue(queue);
    }
    pub fn clear_upcoming(&mut self) {
        if self.index + 1 < self.queue.len() {
            let (kept, removed) = self.queue.split_at(self.index + 1);
            let (kept, removed) = (kept.to_vec(), removed.to_vec());
            self.forget(&removed);
            self.set_queue(kept);
        }
    }
    pub fn clear(&mut self) {
        self.shuffle = false;
        self.set_queue(Vec::new());
        self.index = 0;
        self.context = None;
        self.status = Status::Idle;
        self.time = 0.;
        self.duration = 0.;
        self.error = None;
        self.cmd = Cmd::Pause;
    }
    /// Undoes `clear`, unless something else was queued since.
    pub fn undo_clear(&mut self, before: &State) {
        if !self.queue.is_empty() {
            return;
        }
        self.queue = before.queue.clone();
        self.original_queue = before.original_queue.clone();
        self.index = before.index;
        self.context = before.context.clone();
        self.shuffle = before.shuffle;
        self.time = before.time;
        self.duration = before.duration;
        self.status = Status::Paused;
        if before.active() {
            self.play();
        }
    }

    /// Shuffle reorders the list only: the current track leads, queued tracks
    /// stay next and similar ones last. Turning it off restores the order.
    pub fn set_shuffle(&mut self, on: bool, mut random: impl FnMut() -> f64) {
        if on == self.shuffle {
            return;
        }
        let Some(current) = self.current().cloned() else {
            self.shuffle = on;
            return;
        };
        let upcoming = &self.queue[self.index + 1..];
        let pick = |from: &str| {
            upcoming
                .iter()
                .filter(|t| origin(t) == from)
                .cloned()
                .collect::<Vec<_>>()
        };
        let (user, auto) = (pick("user"), pick("autoplay"));
        let list: Vec<Track> = self
            .queue
            .iter()
            .filter(|t| origin(t).is_empty())
            .cloned()
            .collect();
        self.shuffle = on;
        if on {
            let mut pool: Vec<Track> = list
                .iter()
                .filter(|t| !Rc::ptr_eq(t, &current))
                .cloned()
                .collect();
            for i in (1..pool.len()).rev() {
                pool.swap(i, ((random() * (i + 1) as f64) as usize).min(i));
            }
            self.original_queue = Rc::new(list);
            self.index = 0;
            self.queue = Rc::new([vec![current], user, pool, auto].concat());
            return;
        }
        let mut pending: HashMap<&str, VecDeque<usize>> = HashMap::new();
        for (i, t) in list.iter().enumerate() {
            pending.entry(id(t)).or_default().push_back(i);
        }
        let mut order: Vec<usize> = self
            .original_queue
            .iter()
            .filter_map(|t| pending.get_mut(id(t)).and_then(VecDeque::pop_front))
            .collect();
        // Entries the remembered order does not know joined the list since.
        let mut rest: Vec<usize> = pending.into_values().flatten().collect();
        rest.sort_unstable();
        order.extend(rest);
        let mut ordered: Vec<Track> = order.into_iter().map(|i| list[i].clone()).collect();
        let place = |t: &Track| ordered.iter().position(|o| Rc::ptr_eq(o, t));
        // A queued track plays on behind the list track that came before it.
        let before = self.queue[..self.index]
            .iter()
            .rev()
            .find(|t| origin(t).is_empty());
        let (head, skip) = match place(&current) {
            Some(at) => (at, 1),
            None => (before.and_then(place).map_or(0, |at| at + 1), 0),
        };
        let tail = ordered.split_off(head).split_off(skip);
        self.index = head;
        self.set_queue([ordered, vec![current], user, tail, auto].concat());
    }

    /// The entry after this one, by order and repeat alone.
    fn step(&self) -> Option<usize> {
        let next = self.index + 1;
        if next < self.queue.len() {
            Some(next)
        } else {
            (self.repeat == Repeat::Queue && !self.queue.is_empty()).then_some(0)
        }
    }
    /// The entry that follows when the current track ends by itself.
    pub fn upcoming(&self) -> Option<usize> {
        let current = self.current()?;
        if self.sleep == "end_of_track" {
            return None;
        }
        // The album ends where the list does, before repeat can wrap around.
        if self.sleep == "end_of_album"
            && !self
                .queue
                .get(self.index + 1)
                .is_some_and(|t| same_album(t, current))
        {
            return None;
        }
        if self.repeat == Repeat::Track {
            Some(self.index)
        } else {
            self.step()
        }
    }
    pub fn next(&mut self, manual: bool) {
        if self.queue.is_empty() {
            return;
        }
        match if manual { self.step() } else { self.upcoming() } {
            Some(_) if !manual && self.repeat == Repeat::Track => self.restart(),
            Some(index) => self.go(index),
            None => {
                self.status = Status::Paused;
                self.time = 0.;
                self.cmd = Cmd::Pause;
                if !manual && self.sleep.starts_with("end_") {
                    self.sleep("off", 0.);
                }
            }
        }
    }
    pub fn previous(&mut self) {
        if self.time > 3. {
            self.restart();
        } else if self.index > 0 {
            self.go(self.index - 1);
        } else if self.repeat == Repeat::Queue {
            self.go(self.queue.len().saturating_sub(1));
        } else {
            self.go(0);
        }
    }
    fn restart(&mut self) {
        self.time = 0.;
        self.status = Status::Buffering;
        self.cmd = Cmd::Restart;
    }
    pub fn play(&mut self) {
        if self.current().is_some() && !self.active() {
            // A failed file has to be fetched again.
            self.cmd = if self.status == Status::Error {
                Cmd::Load
            } else {
                Cmd::Play
            };
            self.status = Status::Buffering;
            self.error = None;
        }
    }
    pub fn pause(&mut self) {
        if self.active() {
            self.status = Status::Paused;
            self.cmd = Cmd::Pause;
        }
    }
    pub fn toggle(&mut self) {
        if self.active() {
            self.pause()
        } else {
            self.play()
        }
    }
    pub fn seek(&mut self, to: f64) {
        if self.current().is_some() && to.is_finite() {
            self.time = to.clamp(
                0.,
                if self.duration > 0. {
                    self.duration
                } else {
                    f64::MAX
                },
            );
            self.cmd = Cmd::Seek;
        }
    }
    pub fn progress(&mut self, time: f64, duration: f64) {
        self.time = if time.is_finite() { time.max(0.) } else { 0. };
        if duration.is_finite() && duration > 0. {
            self.duration = duration;
        }
    }
    pub fn fail(&mut self, error: impl Into<String>) {
        self.status = Status::Error;
        self.error = Some(error.into());
    }

    pub fn sleep(&mut self, option: &str, now: f64) {
        self.sleep = option.into();
        self.sleep_ends = option
            .parse::<f64>()
            .map_or(0., |minutes| now + minutes * 60_000.);
    }
    /// Pauses once the sleep timer ran out.
    pub fn check_sleep(&mut self, now: f64) -> bool {
        let due = self.sleep_ends > 0. && now >= self.sleep_ends;
        if due {
            self.pause();
            self.sleep("off", 0.);
        }
        due
    }
    pub fn tune(&mut self, change: impl FnOnce(&mut Sound)) {
        change(&mut self.sound);
        self.sound.clamp();
    }
    pub fn preset(&mut self, wanted: &str) {
        let values = PRESETS
            .iter()
            .find(|p| p.0 == wanted)
            .map(|p| p.2)
            .or_else(|| {
                self.presets
                    .iter()
                    .find(|p| p.id == wanted)
                    .map(|p| p.values)
            });
        if let Some(values) = values {
            self.tune(|s| {
                s.graphic_bands = values;
                s.selected_preset_id = wanted.into();
            });
        }
    }
    pub fn save_preset(&mut self, name: &str, now: f64) {
        let id = format!("custom-{now:.0}");
        let values = self.sound.graphic_bands;
        let preset = Preset {
            id: id.clone(),
            name: name.trim().into(),
            values,
            is_custom: true,
        };
        self.presets = Rc::new(self.presets.iter().cloned().chain([preset]).collect());
        self.sound.selected_preset_id = id;
    }
    pub fn notify(&mut self, text: impl Into<String>, error: bool) {
        self.notice = Some(Notice {
            text: text.into(),
            error,
            undo: false,
            link: None,
        });
    }
}

/// Counts the time actually heard, so seeks and buffering never make a play.
#[derive(Default)]
pub struct Tracker {
    track: String,
    last: Option<f64>,
    heard: f64,
    heard_at: f64,
    done: bool,
    threshold: f64,
}
impl Tracker {
    /// Notes the progress at `now` (ms). True once per start, when it counts as a play.
    pub fn tick(&mut self, track: &str, playing: bool, now: f64, duration: f64, rate: f64) -> bool {
        if self.track != track {
            *self = Self {
                track: track.into(),
                ..Self::default()
            };
        }
        if playing {
            self.heard += self
                .last
                .map_or(0., |last| ((now - last) / 1000.).clamp(0., 1.));
            self.heard_at = now;
        }
        self.last = playing.then_some(now);
        if duration > 0. {
            self.threshold = (duration / 2. / rate.max(0.5)).min(30.);
        }
        let counts = playing && !self.done && duration > 0. && self.heard >= self.threshold;
        self.done |= counts;
        counts
    }
    /// The user moves on from `track`. A skip needs two seconds heard, no play
    /// counted yet, and no pause of more than three minutes before it.
    pub fn skip(&mut self, track: &str, playing: bool, now: f64) -> bool {
        let skipped = self.track == track
            && !self.done
            && self.heard >= 2.
            && (playing || now - self.heard_at <= 180_000.)
            && (self.threshold == 0. || self.heard < self.threshold);
        self.done |= skipped;
        skipped
    }
}

/// The timed lines of an LRC text, in order.
pub fn parse_lrc(raw: &str) -> Vec<(f64, String)> {
    fn stamp(s: &str) -> Option<f64> {
        let (minutes, rest) = s.split_once(':')?;
        let (secs, fraction) = rest.split_once('.').unwrap_or((rest, "0"));
        let digits = |s: &str, from, to| {
            (from..=to).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit())
        };
        if !digits(minutes, 1, 3) || !digits(secs, 2, 2) || !digits(fraction, 1, 3) {
            return None;
        }
        Some(
            minutes.parse::<f64>().ok()? * 60.
                + format!("{secs}.{fraction}").parse::<f64>().ok()?,
        )
    }
    let mut lines = Vec::new();
    for line in raw.lines() {
        let (mut times, mut words) = (Vec::new(), 0);
        for (at, _) in line.match_indices('[') {
            if let Some(end) = line[at..].find(']')
                && let Some(time) = stamp(&line[at + 1..at + end])
            {
                times.push(time);
                words = at + end + 1;
            }
        }
        lines.extend(
            times
                .into_iter()
                .map(|time| (time, line[words..].trim().to_owned())),
        );
    }
    lines.sort_by(|a, b| a.0.total_cmp(&b.0));
    lines
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Key {
    Toggle,
    Back,
    Forward,
    Previous,
    Next,
    Louder,
    Quieter,
    Mute,
    Shuffle,
    Repeat,
    Help,
}
/// The shortcut of a key press that no focused control claims for itself.
pub fn shortcut(key: &str, shift: bool, held: bool) -> Option<Key> {
    Some(match (key, shift) {
        // Holding Space would toggle on every repeat.
        (" ", false) if !held => Key::Toggle,
        ("ArrowLeft", false) => Key::Back,
        ("ArrowRight", false) => Key::Forward,
        ("ArrowLeft", true) => Key::Previous,
        ("ArrowRight", true) => Key::Next,
        // Plain ↑/↓ scroll the page.
        ("ArrowUp", true) => Key::Louder,
        ("ArrowDown", true) => Key::Quieter,
        ("m", false) | ("M", false) => Key::Mute,
        ("s", false) | ("S", false) => Key::Shuffle,
        ("r", false) | ("R", false) => Key::Repeat,
        // Shift is part of "?" on most layouts.
        ("?", _) => Key::Help,
        _ => return None,
    })
}

#[cfg(test)]
mod tests;
