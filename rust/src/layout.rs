//! Relative library paths for the original and current naming conventions.
//! Actual filesystem access must still use the confined library handle.
use sha2::{Digest, Sha256};
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Scheme {
    Legacy,
    Fullwidth,
}
#[derive(Default)]
pub struct TrackPath<'a> {
    pub artist: &'a str,
    pub album: &'a str,
    pub kind: &'a str,
    pub year: i32,
    pub title: &'a str,
    pub disc: i32,
    pub discs: i32,
    pub number: i32,
}
fn fallback<'a>(s: &'a str, default: &'a str) -> &'a str {
    if s.trim().is_empty() {
        default
    } else {
        s.trim()
    }
}
fn reserved(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    matches!(name.as_str(), "con" | "prn" | "aux" | "nul")
        || matches!(
            name.as_bytes(),
            [b'c', b'o', b'm', b'1'..=b'9'] | [b'l', b'p', b't', b'1'..=b'9']
        )
}
fn bounded(value: &str, chars: usize, bytes: usize) -> &str {
    let n = value
        .char_indices()
        .nth(chars)
        .map_or(value.len(), |(i, _)| i);
    value[..value.floor_char_boundary(n.min(bytes))].trim_matches([' ', '.'])
}
impl Scheme {
    pub fn component(self, name: &str) -> String {
        let text: String = name
            .chars()
            .filter_map(|c| match c {
                '\0' | '\u{feff}' | '\u{200b}' | '\u{200e}' | '\u{200f}' | '\u{202e}' => None,
                '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => match self {
                    Scheme::Legacy => Some(if matches!(c, '/' | '\\' | ':') {
                        '-'
                    } else {
                        '_'
                    }),
                    Scheme::Fullwidth => char::from_u32(u32::from(c) + 0xfee0),
                },
                c if c.is_control() => Some(' '),
                _ => Some(c),
            })
            .collect();
        let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
        let base = bounded(text.trim_matches([' ', '.']), 120, 240);
        let stem = base.rsplit_once('.').map_or(base, |(stem, _)| stem);
        if base.is_empty() || reserved(stem) {
            format!("_{base}")
        } else {
            base.into()
        }
    }
    pub fn filename(self, title: &str, ext: &str) -> String {
        let mut extension: String = ext
            .chars()
            .filter(|c| c.is_alphanumeric())
            .filter_map(|c| c.to_lowercase().next())
            .take(16)
            .collect();
        if !extension.is_empty() {
            extension.insert(0, '.')
        }
        let component = self.component(title);
        let base = bounded(
            &component,
            120 - extension.chars().count(),
            240 - extension.len(),
        );
        let prefix = if base.is_empty() || reserved(base) {
            "_"
        } else {
            ""
        };
        format!("{prefix}{base}{extension}")
    }
    pub fn relative(self, t: &TrackPath<'_>, ext: &str) -> String {
        let artist = self.component(fallback(t.artist, "Unknown Artist"));
        let mut album = String::new();
        if t.year > 0 {
            album.push_str(&format!("{:04} - ", t.year))
        }
        album.push_str(fallback(t.album, "Unknown Album"));
        album.push_str(match t.kind {
            "single" => " [Single]",
            "ep" => " [EP]",
            "live" => " [Live]",
            "compilation" => " [Compilation]",
            "remix" => " [Remix]",
            _ => "",
        });
        let mut title = String::new();
        if t.number > 0 {
            if t.discs > 1 {
                title.push_str(&t.disc.max(1).to_string());
                if self == Scheme::Fullwidth {
                    title.push('-')
                }
            }
            title.push_str(&format!("{:02} - ", t.number));
        }
        title.push_str(fallback(t.title, "Unknown Title"));
        format!(
            "{artist}/{}/{}",
            self.component(&album),
            self.filename(&title, ext)
        )
    }
}
pub fn disambiguate(file: &str, provider: &str, id: &str) -> String {
    let (provider, id) = (provider.trim(), id.trim());
    let suffix = if provider.is_empty() || id.is_empty() {
        String::new()
    } else {
        let digest = Sha256::digest(format!("{provider}\0{id}"));
        format!(" [source-{}]", hex::encode(&digest[..8]))
    };
    let (base, ext) = file.split_at(file.rfind('.').unwrap_or(file.len()));
    let cut = base.floor_char_boundary(120usize.saturating_sub(suffix.len() + ext.len()));
    format!("{}{suffix}{ext}", &base[..cut])
}

use regex::Regex;
use std::{collections::HashSet, sync::LazyLock};
static FEAT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\s+(?:feat\.?|ft\.?|featuring|w/)\s+").unwrap());
static JOIN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\s*(?:,|&|;|\+|/|\bx\b|\band\b|\bund\b|\bwith\b|\bvs\.?\b)\s*").unwrap()
});
fn clean<'a>(names: impl Iterator<Item = &'a str>) -> Vec<&'a str> {
    let mut seen = HashSet::new();
    names
        .map(str::trim)
        .filter(|s| !s.is_empty() && seen.insert(s.to_lowercase()))
        .collect()
}
pub fn split_credit(name: &str) -> Vec<&str> {
    clean(FEAT.split(name.trim()).flat_map(|part| JOIN.split(part)))
}
pub fn normalize_credits(names: &[String]) -> Vec<String> {
    clean(names.iter().flat_map(|s| FEAT.split(s.trim())))
        .into_iter()
        .map(str::to_owned)
        .collect()
}
/// Only split ambiguous artist names when structured credits corroborate the
/// complete sequence. A confirmed joint act keeps its original spelling.
pub fn album_artist(provider: &str, credits: &[String]) -> String {
    let names = clean(credits.iter().flat_map(|c| FEAT.split(c.trim())));
    let provider = provider.trim();
    if provider.is_empty() {
        return names
            .first()
            .copied()
            .unwrap_or("Unknown Artist")
            .to_owned();
    }
    if let Some(name) = names
        .iter()
        .find(|s| s.to_lowercase() == provider.to_lowercase())
    {
        return (*name).to_owned();
    }
    let parts = clean(FEAT.split(provider));
    if names.len() > 1 {
        let split = clean(parts.iter().flat_map(|s| JOIN.split(s)));
        if names
            .iter()
            .map(|s| s.to_lowercase())
            .eq(split.iter().map(|s| s.to_lowercase()))
        {
            return names[0].to_owned();
        }
    }
    if parts.len() > 1 {
        parts[0].to_owned()
    } else {
        provider.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn single_disc_and_invalid_extension() {
        let t = TrackPath {
            number: 4,
            title: "../A",
            ..Default::default()
        };
        assert_eq!(
            Scheme::Fullwidth.relative(&t, ".M/4A"),
            "Unknown Artist/Unknown Album/04 - ..／A.m4a"
        );
        assert_eq!(Scheme::Legacy.filename("lpt1", ""), "_lpt1");
    }
}
