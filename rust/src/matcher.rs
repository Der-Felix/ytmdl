//! Candidate scoring and recording-version checks. No media access.
mod patterns;
mod score;
use patterns::*;
pub use score::{Recording, Score, isrc, rank, score, similarity};
use std::collections::HashSet;
#[derive(Debug, Default)]
pub struct Title {
    pub base: String,
    pub versions: u32,
    pub featured: Vec<String>,
    symbol: String,
}
pub fn versions(bits: u32) -> String {
    NAMES
        .iter()
        .enumerate()
        .filter(|(i, _)| bits & (1 << i) != 0)
        .map(|(_, n)| *n)
        .collect::<Vec<_>>()
        .join("+")
}
fn fold_text(s: &str) -> String {
    let mut result = String::new();
    for c in s.chars() {
        if let Some(sub) = fold(c.to_lowercase().next().unwrap_or(c)) {
            if c.is_uppercase() {
                result.push_str(&sub.to_ascii_uppercase())
            } else {
                result.push_str(sub)
            }
            continue;
        }
        let c = match c {
            '‘' | '’' | '‚' | '‛' => '\'',
            '“' | '”' | '„' => '"',
            '–' | '—' | '―' | '−' => '-',
            '×' => 'x',
            '\u{a0}' => ' ',
            '\u{200b}' | '\u{feff}' => continue,
            c if unicode_normalization::char::is_combining_mark(c) => continue,
            c => c,
        };
        result.push(c)
    }
    result
}
fn clean(s: &str) -> String {
    s.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}
pub fn artist(s: &str) -> String {
    let name = fold_text(s);
    clean(&ARTICLE.replace(name.trim(), ""))
}
pub fn artists(names: &[String]) -> String {
    let mut keys: Vec<_> = names
        .iter()
        .flat_map(|name| SPLIT.split(name))
        .map(clean)
        .filter(|name| !name.is_empty())
        .collect();
    keys.sort();
    keys.dedup();
    keys.join("|")
}
fn classify(s: &str) -> u32 {
    VERSIONS
        .iter()
        .filter(|(_, r)| r.is_match(s))
        .fold(0, |bits, (flag, _)| bits | flag)
}
fn noise(s: &str) -> bool {
    NOISE
        .iter()
        .any(|r| r.is_match(s) && clean(&r.replace_all(s, " ")).is_empty())
}
fn feature(s: &str) -> Option<Vec<String>> {
    let capture = FEATURE.captures(s)?;
    Some(
        SPLIT
            .split(&capture[2])
            .map(clean)
            .filter(|a| !a.is_empty())
            .collect(),
    )
}
fn separate(raw: &str) -> (String, Vec<String>) {
    let mut outside = String::new();
    let mut segments = Vec::new();
    let mut segment = String::new();
    let mut end = None;
    for c in raw.chars() {
        if end == Some(c) {
            segments.push(std::mem::take(&mut segment));
            outside.push(' ');
            end = None;
        } else if end.is_some() {
            segment.push(c)
        } else {
            end = match c {
                '(' => Some(')'),
                '[' => Some(']'),
                '{' => Some('}'),
                _ => {
                    outside.push(c);
                    None
                }
            };
        }
    }
    if end.is_some() {
        segments.push(segment)
    }
    let mut dash = outside.split(" - ");
    let mut head = dash.next().unwrap_or_default().to_owned();
    for part in dash.map(str::trim) {
        if classify(part) != 0 || noise(part) || FEATURE.is_match(part) {
            segments.push(part.to_owned())
        } else {
            head.push(' ');
            head.push_str(part)
        }
    }
    (head, segments)
}
pub fn analyze(raw: &str, legacy: bool) -> Title {
    let (mut head, segments) = separate(&fold_text(raw));
    let mut result = Title {
        symbol: head.split_whitespace().collect(),
        ..Default::default()
    };
    let mut keep = Vec::new();
    for s in segments {
        let text = s.trim();
        if let Some(names) = feature(text) {
            result.featured.extend(names);
            continue;
        }
        let bits = classify(text);
        if bits != 0 {
            result.versions |= bits
        } else if !noise(text) {
            keep.push(s)
        }
    }
    loop {
        let n = head.len();
        for (flag, re) in TRAILING.iter() {
            let re = if legacy && *flag == 2 { &*LEGACY } else { re };
            if let Some(m) = re.find(&head) {
                head.truncate(m.start());
                result.versions |= *flag;
            }
        }
        if n == head.len() {
            break;
        }
    }
    if let Some(m) = INLINE.find(&head) {
        if let Some(names) = feature(m.as_str().trim()) {
            result.featured.extend(names)
        }
        head.truncate(m.start());
    }
    for s in keep {
        head.push(' ');
        head.push_str(&s)
    }
    for re in NOISE.iter() {
        head = re.replace_all(&head, " ").into_owned()
    }
    result.base = clean(&head);
    let mut seen = HashSet::new();
    result.featured.retain(|v| seen.insert(v.clone()));
    result
}
