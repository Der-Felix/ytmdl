//! Lyrics text of a Genius song page. Only tags, attributes and common
//! character references are understood, which is all the lyrics containers need.

const CHALLENGE: [&str; 7] = [
    "attention required! | cloudflare",
    "just a moment...",
    "checking your browser",
    "please enable javascript",
    "security check",
    "verify you are human",
    "cf-chl-bypass",
];
const MAX_DEPTH: usize = 512;

/// The page asks for a human or a browser instead of showing a song.
#[derive(Debug, PartialEq)]
pub(super) struct Challenge;

struct Tag<'a> {
    name: String,
    close: bool,
    empty: bool,
    attrs: Vec<(&'a str, &'a str)>,
}
impl Tag<'_> {
    fn has(&self, key: &str, test: impl Fn(&str) -> bool) -> bool {
        self.attrs
            .iter()
            .any(|(k, v)| k.eq_ignore_ascii_case(key) && test(v))
    }
}
/// Reads the tag behind a `<`. None when the page ends inside it.
fn tag(text: &str) -> Option<(Tag<'_>, &str)> {
    let (close, text) = match text.strip_prefix('/') {
        Some(rest) => (true, rest),
        None => (false, text),
    };
    let space = |c: char| c.is_ascii_whitespace();
    let end = text.find(|c| space(c) || matches!(c, '/' | '>'))?;
    let mut tag = Tag {
        name: text[..end].to_ascii_lowercase(),
        close,
        empty: false,
        attrs: Vec::new(),
    };
    let mut rest = &text[end..];
    loop {
        rest = rest.trim_start_matches(space);
        if let Some(rest) = rest.strip_prefix('>') {
            return Some((tag, rest));
        }
        if let Some(tail) = rest.strip_prefix('/') {
            tag.empty = tail.starts_with('>');
            rest = tail;
            continue;
        }
        // A leading equals sign belongs to the name, so every round advances.
        let end = rest
            .char_indices()
            .find(|(i, c)| space(*c) || matches!(c, '/' | '>') || (*c == '=' && *i > 0))?
            .0;
        let key = &rest[..end];
        rest = rest[end..].trim_start_matches(space);
        let mut value = "";
        if let Some(tail) = rest.strip_prefix('=') {
            let tail = tail.trim_start_matches(space);
            if let Some(quote) = tail.chars().next().filter(|c| matches!(c, '"' | '\'')) {
                (value, rest) = tail[1..].split_once(quote)?;
            } else {
                let end = tail.find(|c| space(c) || c == '>')?;
                (value, rest) = tail.split_at(end);
            }
        }
        tag.attrs.push((key, value));
    }
}
fn entity(name: &str) -> Option<char> {
    Some(match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => '\u{a0}',
        "lsquo" => '‘',
        "rsquo" => '’',
        "ldquo" => '“',
        "rdquo" => '”',
        "ndash" => '–',
        "mdash" => '—',
        "hellip" => '…',
        // shortcut: other named references stay as written, extend once Genius sends them.
        _ => {
            let number = name.strip_prefix('#')?;
            let code = match number.strip_prefix(['x', 'X']) {
                Some(hex) => u32::from_str_radix(hex, 16),
                None => number.parse(),
            };
            char::from_u32(code.ok()?).filter(|c| *c != '\0')?
        }
    })
}
fn decode(mut text: &str, out: &mut String) {
    while let Some((before, rest)) = text.split_once('&') {
        out.push_str(before);
        let end = rest.bytes().take(10).position(|b| b == b';');
        match end.and_then(|n| Some((entity(&rest[..n])?, n))) {
            Some((c, n)) => {
                out.push(c);
                text = &rest[n + 1..];
            }
            None => {
                out.push('&');
                text = rest;
            }
        }
    }
    out.push_str(text);
}
fn challenge(text: &str) -> bool {
    let text = text.to_lowercase();
    CHALLENGE.iter().any(|mark| text.contains(mark))
}
/// Trims every line and keeps at most one blank line in a row.
fn clean(text: &str) -> String {
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let mut out = String::new();
    let mut blank = false;
    for line in text.lines().map(str::trim) {
        if line.is_empty() {
            blank = true;
            continue;
        }
        if !out.is_empty() {
            out.push_str(if blank { "\n\n" } else { "\n" });
        }
        out.push_str(line);
        blank = false;
    }
    out
}

#[derive(Default)]
struct Reader {
    /// Open elements. The flag marks those without lyrics in them.
    stack: Vec<(String, bool)>,
    /// Where the current container sits in the stack.
    container: Option<usize>,
    found: bool,
    text: String,
    parts: Vec<String>,
}
impl Reader {
    fn reading(&self) -> bool {
        self.container.is_some() && !self.stack.last().is_some_and(|(_, skip)| *skip)
    }
    fn finish(&mut self) {
        let text = std::mem::take(&mut self.text);
        if !text.trim().is_empty() {
            self.parts.push(text.trim().to_owned());
        }
        self.container = None;
    }
    fn close(&mut self, name: &str) {
        let Some(at) = self.stack.iter().rposition(|(open, _)| open == name) else {
            return;
        };
        while self.stack.len() > at {
            let reading = self.reading();
            let (name, _) = self.stack.pop().unwrap_or_default();
            if reading
                && matches!(name.as_str(), "p" | "div")
                && !self.text.is_empty()
                && !self.text.ends_with('\n')
            {
                self.text.push('\n');
            }
            if self.container == Some(self.stack.len()) {
                self.finish();
            }
        }
    }
    fn open(&mut self, tag: Tag<'_>) {
        if tag.name == "br" && self.reading() {
            self.text.push('\n');
        }
        let void = matches!(
            tag.name.as_str(),
            "area"
                | "base"
                | "br"
                | "col"
                | "embed"
                | "hr"
                | "img"
                | "input"
                | "link"
                | "meta"
                | "source"
                | "track"
                | "wbr"
        );
        if void || tag.empty {
            return;
        }
        let modern = tag.has("data-lyrics-container", |v| v == "true");
        // Pages from before the containers had a single div of this class.
        let legacy = !self.found
            && tag.name == "div"
            && tag.has("class", |v| v.contains("lyrics") && !v.contains("header"));
        if self.container.is_none() && (modern || legacy) {
            self.container = Some(self.stack.len());
            self.found = true;
        }
        let skip = self.stack.last().is_some_and(|(_, skip)| *skip)
            || tag.has("data-exclude-from-selection", |v| v == "true")
            || matches!(
                tag.name.as_str(),
                "svg" | "button" | "form" | "header" | "footer" | "nav" | "aside"
            );
        self.stack.push((tag.name, skip));
    }
}

/// None when the page has no usable lyrics.
pub(super) fn lyrics(page: &str) -> Result<Option<String>, Challenge> {
    let mut reader = Reader::default();
    let mut rest = page;
    while !rest.is_empty() {
        let at = rest.find('<').unwrap_or(rest.len());
        if reader.reading() {
            decode(&rest[..at], &mut reader.text);
        }
        let Some(tail) = rest.get(at + 1..) else {
            break;
        };
        if let Some(comment) = tail.strip_prefix("!--") {
            rest = comment.split_once("-->").map_or("", |(_, rest)| rest);
            continue;
        }
        if tail.starts_with(['!', '?']) {
            rest = tail.split_once('>').map_or("", |(_, rest)| rest);
            continue;
        }
        let name = tail.strip_prefix('/').unwrap_or(tail);
        if !name.starts_with(|c: char| c.is_ascii_alphabetic()) {
            if reader.reading() {
                reader.text.push('<');
            }
            rest = tail;
            continue;
        }
        let Some((tag, after)) = tag(tail) else { break };
        rest = after;
        if tag.close {
            reader.close(&tag.name);
        } else if matches!(
            tag.name.as_str(),
            "script" | "style" | "noscript" | "textarea" | "iframe" | "title"
        ) {
            // Markup in these is text. Their end tag is then ignored as unopened.
            let end = rest
                .match_indices("</")
                .map(|(i, _)| i)
                .find(|i| {
                    rest.get(i + 2..i + 2 + tag.name.len())
                        .is_some_and(|name| name.eq_ignore_ascii_case(&tag.name))
                })
                .unwrap_or(rest.len());
            if tag.name == "title" {
                let mut title = String::new();
                decode(&rest[..end], &mut title);
                if challenge(&title) {
                    return Err(Challenge);
                }
            }
            rest = &rest[end..];
        } else {
            reader.open(tag);
            if reader.stack.len() > MAX_DEPTH {
                return Ok(None);
            }
        }
    }
    reader.finish();
    let text = clean(&reader.parts.join("\n\n"));
    if text.chars().count() < 30 {
        return Ok(None);
    }
    if challenge(&text) {
        return Err(Challenge);
    }
    Ok(Some(text))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn containers_in_order() {
        let page = r#"<!doctype html><html><head><title>Invented &ndash; Page</title>
            <script>if (a < b) { "<div data-lyrics-container='true'>script" }</script></head>
            <body><h1>Heading</h1><!-- <div data-lyrics-container="true">comment</div> -->
            <div class="Box" data-lyrics-container="true"><div data-exclude-from-selection="true">Count<div>er</div></div>[Part 1]<br/>Invented &amp; first line<br><a href="/x"><span>Linked &#x27;second&#39; line</span></a><script>hidden()</script><svg><path d="a"/>drawn</svg></div>
            <div>Advert</div>
            <DIV Data-Lyrics-Container=true>[Part 2]<BR>  1 < 2 &unknown; a&b  <br><br><br><br>Last</DIV><p>After</p></body></html>"#;
        assert_eq!(
            lyrics(page).unwrap().unwrap(),
            "[Part 1]\nInvented & first line\nLinked 'second' line\n\n[Part 2]\n1 < 2 &unknown; a&b\n\nLast"
        );
    }
    #[test]
    fn legacy_page_and_open_end() {
        let page = "<div class='header-lyrics'>no</div><div class='lyrics'><p>An invented first line</p><p>and a second one";
        assert_eq!(
            lyrics(page).unwrap().unwrap(),
            "An invented first line\nand a second one"
        );
    }
    #[test]
    fn pages_without_lyrics() {
        for page in [
            "",
            "<",
            "<div",
            "<div data-lyrics-container=\"true",
            "<p>This page has plenty of text but no container at all.</p>",
            "<div data-lyrics-container=\"true\">Too short</div>",
        ] {
            assert_eq!(lyrics(page), Ok(None), "{page}");
        }
        let deep = "<div data-lyrics-container=\"true\">".repeat(100_000);
        assert_eq!(lyrics(&deep), Ok(None));
    }
    #[test]
    fn challenges() {
        for page in [
            "<title>Just a moment...</title><div data-lyrics-container=\"true\">Invented text that is long enough to count.</div>",
            "<div data-lyrics-container=\"true\">First VERIFY you are human, then read on.</div>",
        ] {
            assert_eq!(lyrics(page), Err(Challenge), "{page}");
        }
    }
}
