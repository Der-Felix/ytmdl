//! The fields of yt-dlp's JSON this adapter uses, and the choice of a stream.
use super::{Provider, Selected};
use serde_json::Value;
use std::cmp::Ordering;

/// Lowest named audio bitrate worth transferring a video for.
const MIN_COMBINED_KBPS: f64 = 48.0;

#[derive(Debug)]
pub(super) struct Info {
    pub id: String,
    pub title: String,
    pub track: String,
    pub artist: String,
    pub album: String,
    uploader: String,
    channel: String,
    pub duration_ms: i64,
    pub webpage_url: String,
    /// Kept for flat search results only. A full extraction can put an
    /// expiring stream address here.
    pub url: String,
    pub live: bool,
    pub formats: Vec<Format>,
}
#[derive(Debug)]
pub(super) struct Format {
    id: String,
    note: String,
    audio: String,
    video: String,
    container: String,
    protocol: String,
    abr: f64,
    tbr: f64,
    size: f64,
    sample_rate: i64,
    channels: i64,
    protected: bool,
}

fn text(v: &Value, key: &str) -> String {
    v[key].as_str().unwrap_or_default().trim().to_owned()
}
fn number(v: &Value, key: &str) -> f64 {
    v[key].as_f64().filter(|n| *n > 0.0).unwrap_or_default()
}

impl Info {
    pub fn read(v: &Value, flat: bool) -> Self {
        let first = |keys: &[&str]| {
            keys.iter()
                .map(|k| text(v, k))
                .find(|s| !s.is_empty())
                .unwrap_or_default()
        };
        Self {
            id: text(v, "id"),
            title: text(v, "title"),
            track: text(v, "track"),
            artist: first(&["artist", "creator", "album_artist"]),
            album: text(v, "album"),
            uploader: text(v, "uploader"),
            channel: text(v, "channel"),
            duration_ms: (number(v, "duration") * 1000.0 + 0.5) as i64,
            webpage_url: text(v, "webpage_url"),
            url: if flat { text(v, "url") } else { String::new() },
            live: v["is_live"] == true
                || matches!(v["live_status"].as_str(), Some("is_live" | "is_upcoming")),
            formats: v["formats"]
                .as_array()
                .map(|all| all.iter().map(Format::read).collect())
                .unwrap_or_default(),
        }
    }
    /// Only YouTube names its uploader in either field.
    pub fn uploader(&self, provider: Provider) -> &str {
        if self.uploader.is_empty() && provider != Provider::SoundCloud {
            &self.channel
        } else {
            &self.uploader
        }
    }
    pub fn display_title(&self) -> &str {
        if self.track.is_empty() {
            &self.title
        } else {
            &self.track
        }
    }
}

// A codec has three states: a name when the stream is present, "none" when it
// is absent, and no value when yt-dlp does not know.
fn absent(codec: &str) -> bool {
    codec.eq_ignore_ascii_case("none")
}
fn known(codec: &str) -> bool {
    !codec.is_empty() && !absent(codec)
}

/// Whether the packets fit a supported container without re-encoding.
fn extractable(codec: &str) -> bool {
    let name = codec.to_lowercase();
    let name = name.split('.').next().unwrap_or_default();
    matches!(name, "aac" | "mp4a" | "alac" | "mp3" | "vorbis" | "flac") || name.starts_with("opus")
}

impl Format {
    fn read(v: &Value) -> Self {
        let container = text(v, "container");
        Self {
            id: text(v, "format_id"),
            note: text(v, "format_note"),
            audio: text(v, "acodec"),
            video: text(v, "vcodec"),
            container: if container.is_empty() {
                text(v, "ext")
            } else {
                container.trim_end_matches("_dash").to_owned()
            },
            protocol: text(v, "protocol").to_lowercase(),
            abr: number(v, "abr"),
            tbr: number(v, "tbr"),
            size: Some(number(v, "filesize"))
                .filter(|n| *n > 0.0)
                .unwrap_or_else(|| number(v, "filesize_approx")),
            sample_rate: number(v, "asr") as i64,
            channels: number(v, "audio_channels") as i64,
            // yt-dlp says "maybe" when only some of the streams are protected
            // and offers such a format as playable.
            protected: !matches!(&v["has_drm"], Value::Null | Value::Bool(false))
                && v["has_drm"] != "maybe",
        }
    }
    /// An unknown codec stays eligible. The caller inspects the actual file.
    fn audio_only(&self) -> bool {
        !known(&self.video) && !absent(&self.audio) && (absent(&self.video) || known(&self.audio))
    }
    fn combined(&self) -> bool {
        known(&self.video) && known(&self.audio)
    }
    /// The ID becomes part of a selector expression.
    fn addressable(&self) -> bool {
        !self.id.is_empty()
            && self
                .id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
    }
    fn full_length(&self, provider: Provider) -> bool {
        provider != Provider::SoundCloud || !self.id.to_lowercase().ends_with("_preview")
    }
    fn extraction_allowed(&self) -> bool {
        let label = format!("{} {}", self.id, self.note).to_lowercase();
        self.combined()
            && self.addressable()
            && !["preview", "snippet", "sample", "clip", "teaser", "trailer"]
                .iter()
                .any(|m| label.contains(m))
            && !["mss", "ism", "rtmpe", "f4f", "f4m"]
                .iter()
                .any(|p| self.protocol.contains(p))
            && extractable(&self.audio)
            && (self.abr <= 0.0 || self.abr >= MIN_COMBINED_KBPS)
    }
    fn select(&self) -> Selected {
        let combined = self.combined();
        Selected {
            id: self.id.clone(),
            codec: self.audio.clone(),
            container: self.container.clone(),
            // The total of a combined stream is no audio bitrate.
            bitrate_kbps: if self.abr > 0.0 || combined {
                self.abr
            } else {
                self.tbr
            },
            sample_rate: self.sample_rate,
            channels: self.channels,
            filesize: self.size as u64,
            combined,
            video_codec: if combined {
                self.video.clone()
            } else {
                String::new()
            },
        }
    }
}

/// Opus, then a named codec, then bitrate, then size. Ties keep their order.
fn by_quality(a: &Selected, b: &Selected) -> Ordering {
    b.opus()
        .cmp(&a.opus())
        .then_with(|| a.codec.is_empty().cmp(&b.codec.is_empty()))
        .then_with(|| b.bitrate_kbps.total_cmp(&a.bitrate_kbps))
        .then_with(|| b.filesize.cmp(&a.filesize))
}
/// The smaller known cost first. Zero means unknown, never free.
fn cheaper(a: f64, b: f64) -> Ordering {
    (a <= 0.0).cmp(&(b <= 0.0)).then_with(|| a.total_cmp(&b))
}

pub(super) enum Choice {
    Stream(Selected),
    /// Nothing but previews or protected streams.
    None,
    /// Only combined streams are left, with `true` if none of them qualifies.
    Combined(bool),
}

/// Pick the stream to transfer. A combined one is the last resort: its video
/// is transferred and thrown away.
pub(super) fn choose(info: &Info, provider: Provider, allow_combined: bool) -> Choice {
    let mut audio: Vec<_> = info
        .formats
        .iter()
        .filter(|f| f.audio_only() && !f.protected && f.full_length(provider))
        .map(|f| {
            let mut stream = f.select();
            if !f.addressable() {
                stream.id.clear();
            }
            stream
        })
        .collect();
    audio.sort_by(by_quality);
    if let Some(best) = audio.into_iter().next() {
        return Choice::Stream(best);
    }
    if provider == Provider::SoundCloud {
        return Choice::None;
    }
    if !allow_combined {
        return Choice::Combined(false);
    }
    info.formats
        .iter()
        .filter(|f| !f.protected && f.extraction_allowed())
        .min_by(|a, b| {
            cheaper(a.size, b.size)
                .then_with(|| cheaper(a.tbr, b.tbr))
                .then_with(|| b.abr.total_cmp(&a.abr))
                .then_with(|| a.id.cmp(&b.id))
        })
        .map_or(Choice::Combined(true), |f| Choice::Stream(f.select()))
}

impl Selected {
    fn opus(&self) -> bool {
        self.codec.to_lowercase().starts_with("opus")
    }
    /// The chosen stream, then any audio only stream. There is no fallback to
    /// an unexamined combined stream or to a shortened preview.
    pub(super) fn selector(&self, provider: Provider) -> String {
        let full = match provider {
            Provider::SoundCloud => "[format_id!$=_preview]",
            _ => "",
        };
        let fallback = format!("bestaudio[acodec^=opus]{full}/bestaudio{full}");
        if self.id.is_empty() {
            fallback
        } else {
            format!("{}/{fallback}", self.id)
        }
    }
}
