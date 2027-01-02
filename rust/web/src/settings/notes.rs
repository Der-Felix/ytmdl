//! Release notes: a small Markdown subset rendered as elements, never as raw HTML.
use yew::prelude::*;

#[derive(Debug, PartialEq)]
enum Inline {
    Text(String),
    Bold(String),
    Code(String),
    Link(String, String),
}

fn is_web(url: &str) -> bool {
    url.starts_with("https://") || url.starts_with("http://")
}

/// Reads one token at the start of `rest` and returns it with the bytes it used.
fn token(rest: &str) -> Option<(Inline, usize)> {
    if let Some(body) = rest.strip_prefix("**") {
        let end = body
            .find('*')
            .filter(|end| *end > 0 && body[*end..].starts_with("**"))?;
        return Some((Inline::Bold(body[..end].into()), end + 4));
    }
    if let Some(body) = rest.strip_prefix('`') {
        let end = body.find('`').filter(|end| *end > 0)?;
        return Some((Inline::Code(body[..end].into()), end + 2));
    }
    if let Some(body) = rest.strip_prefix('[') {
        let middle = body.find(']').filter(|end| *end > 0)?;
        let target = body[middle + 1..].strip_prefix('(')?;
        let end = target
            .find(|c: char| c == ')' || c.is_whitespace())
            .filter(|end| target[*end..].starts_with(')'))?;
        let url = &target[..end];
        return is_web(url).then(|| {
            (
                Inline::Link(body[..middle].into(), url.into()),
                middle + end + 4,
            )
        });
    }
    if is_web(rest) {
        let end = rest
            .find(|c: char| c == '<' || c.is_whitespace())
            .unwrap_or(rest.len());
        let url = rest[..end].trim_end_matches(['.', ',', ';', ':', '!', '?', ')', ']']);
        return Some((Inline::Link(url.into(), url.into()), url.len()));
    }
    None
}

fn inline(source: &str) -> Vec<Inline> {
    let mut tokens = Vec::new();
    let mut plain = String::new();
    let mut rest = source;
    while let Some(first) = rest.chars().next() {
        if let Some((found, used)) = token(rest) {
            if !plain.is_empty() {
                tokens.push(Inline::Text(std::mem::take(&mut plain)));
            }
            tokens.push(found);
            rest = &rest[used..];
        } else {
            plain.push(first);
            rest = &rest[first.len_utf8()..];
        }
    }
    if !plain.is_empty() {
        tokens.push(Inline::Text(plain));
    }
    tokens
}

fn render(source: &str) -> Html {
    inline(source)
        .into_iter()
        .map(|token| match token {
            Inline::Text(text) => html! { {text} },
            Inline::Bold(text) => html! { <strong>{text}</strong> },
            Inline::Code(text) => html! { <code>{text}</code> },
            Inline::Link(text, url) => {
                html! { <a href={url} target="_blank" rel="noopener noreferrer">{text}</a> }
            }
        })
        .collect()
}

#[derive(Debug, PartialEq)]
enum Block {
    Heading(u8, String),
    Paragraph(String),
    Code(Vec<String>),
    /// The first number of an ordered list, and each item with whether it is nested.
    List(Option<u32>, Vec<(bool, String)>),
}

/// Splits "- text" or "3. text" into the number, if any, and the text.
fn list_item(line: &str) -> Option<(Option<u32>, &str)> {
    let line = line.trim_start();
    let (number, rest) = match line.strip_prefix(['-', '*']) {
        Some(rest) => (None, rest),
        None => {
            let digits = line
                .find(|c: char| !c.is_ascii_digit())
                .filter(|end| *end > 0)?;
            (
                Some(line[..digits].parse().ok()?),
                line[digits..].strip_prefix(['.', ')'])?,
            )
        }
    };
    rest.starts_with(char::is_whitespace)
        .then(|| (number, rest.trim_start()))
}

fn blocks(source: &str) -> Vec<Block> {
    let mut blocks: Vec<Block> = Vec::new();
    let mut code: Option<Vec<String>> = None;
    // Whether the next line may continue the last paragraph or list.
    let mut open = false;
    for line in source.lines() {
        if line.trim().starts_with("```") {
            match code.take() {
                Some(lines) => blocks.push(Block::Code(lines)),
                None => code = Some(Vec::new()),
            }
            open = false;
            continue;
        }
        if let Some(lines) = &mut code {
            lines.push(line.into());
            continue;
        }
        if line.trim().is_empty() {
            open = false;
            continue;
        }
        let level = line.bytes().take_while(|byte| *byte == b'#').count();
        if (1..=3).contains(&level) && line[level..].starts_with(' ') {
            blocks.push(Block::Heading(level as u8, line[level..].trim().into()));
            open = false;
            continue;
        }
        let last = blocks.last_mut().filter(|_| open);
        if let Some((number, text)) = list_item(line) {
            let item = (line.starts_with(char::is_whitespace), text.to_owned());
            match last {
                Some(Block::List(start, items)) if start.is_some() == number.is_some() => {
                    items.push(item)
                }
                _ => blocks.push(Block::List(number, vec![item])),
            }
        } else {
            match last {
                Some(Block::List(_, items)) if line.starts_with("  ") => {
                    let text = &mut items.last_mut().unwrap().1;
                    text.push(' ');
                    text.push_str(line.trim());
                }
                Some(Block::Paragraph(text)) => {
                    text.push(' ');
                    text.push_str(line.trim());
                }
                _ => blocks.push(Block::Paragraph(line.trim().into())),
            }
        }
        open = true;
    }
    if let Some(lines) = code.filter(|lines| !lines.is_empty()) {
        blocks.push(Block::Code(lines));
    }
    blocks
}

#[derive(Properties, PartialEq)]
pub struct NotesProps {
    pub content: String,
}

#[component]
pub fn ReleaseNotes(props: &NotesProps) -> Html {
    let expanded = use_state(|| false);
    let content = props.content.trim();
    if content.is_empty() {
        return Html::default();
    }
    let long = content.lines().count() > 9 || content.chars().count() > 450;
    let toggle = {
        let expanded = expanded.clone();
        move |_: MouseEvent| expanded.set(!*expanded)
    };
    html! {
        <div>
            <strong class="muted">{"Release Notes:"}</strong>
            <div class={classes!("st-notes", (long && !*expanded).then_some("st-clip"))}>
                { for blocks(content).iter().map(|block| match block {
                    Block::Heading(1, text) => html! { <h3>{render(text)}</h3> },
                    Block::Heading(2, text) => html! { <h4>{render(text)}</h4> },
                    Block::Heading(_, text) => html! { <h5>{render(text)}</h5> },
                    Block::Paragraph(text) => html! { <p>{render(text)}</p> },
                    Block::Code(lines) => html! { <pre><code>{lines.join("\n")}</code></pre> },
                    Block::List(start, items) => {
                        let items = items.iter().map(|(nested, text)| html! {
                            <li class={nested.then_some("st-nested")}>{render(text)}</li>
                        });
                        match start {
                            Some(start) => html! { <ol start={start.to_string()}>{for items}</ol> },
                            None => html! { <ul>{for items}</ul> },
                        }
                    }
                }) }
            </div>
            if long {
                <button type="button" aria-expanded={expanded.to_string()} onclick={toggle}>
                    {if *expanded { "Weniger anzeigen" } else { "Mehr anzeigen" }}
                </button>
            }
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inline_tokens() {
        assert_eq!(
            inline("Ä **fett** `x` [Doku](https://a.test/b) und https://c.test/d). Ende"),
            vec![
                Inline::Text("Ä ".into()),
                Inline::Bold("fett".into()),
                Inline::Text(" ".into()),
                Inline::Code("x".into()),
                Inline::Text(" ".into()),
                Inline::Link("Doku".into(), "https://a.test/b".into()),
                Inline::Text(" und ".into()),
                Inline::Link("https://c.test/d".into(), "https://c.test/d".into()),
                Inline::Text("). Ende".into()),
            ]
        );
        for plain in [
            "[x](javascript:alert(1))",
            "**offen",
            "`offen",
            "[x] (y)",
            "****",
            "[",
            "<b>x</b>",
        ] {
            assert_eq!(inline(plain), vec![Inline::Text(plain.into())]);
        }
    }

    #[test]
    fn block_structure() {
        let source = "# Titel\r\nZeile eins\r\nZeile zwei\n\n- a\n  weiter\n  - b\n3. drei\n4. vier\n```\n# roh\n```\nEnde\n```\noffen";
        assert_eq!(
            blocks(source),
            vec![
                Block::Heading(1, "Titel".into()),
                Block::Paragraph("Zeile eins Zeile zwei".into()),
                Block::List(None, vec![(false, "a weiter".into()), (true, "b".into())]),
                Block::List(
                    Some(3),
                    vec![(false, "drei".into()), (false, "vier".into())]
                ),
                Block::Code(vec!["# roh".into()]),
                Block::Paragraph("Ende".into()),
                Block::Code(vec!["offen".into()]),
            ]
        );
    }
}
