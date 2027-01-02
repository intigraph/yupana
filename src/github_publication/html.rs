//! Reads the raw HTML that Markdown passes through to GitHub.
//!
//! This is not an HTML parser. It accepts the plain, closed form of the elements
//! that GitHub displays and gives up on everything else, so an accepted body
//! cannot leave an element open around the text that follows.
use std::collections::HashMap;
use std::sync::OnceLock;

/// Elements that GitHub displays and that need an end tag. Left out on purpose:
/// `bdo`, which can reverse text, and everything GitHub removes or that changes
/// how the following text is read.
const PAIRED: &[&str] = &[
    "a",
    "abbr",
    "b",
    "blockquote",
    "caption",
    "cite",
    "code",
    "dd",
    "del",
    "details",
    "dfn",
    "div",
    "dl",
    "dt",
    "em",
    "figcaption",
    "figure",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "i",
    "ins",
    "kbd",
    "li",
    "mark",
    "ol",
    "p",
    "picture",
    "pre",
    "q",
    "rp",
    "rt",
    "ruby",
    "s",
    "samp",
    "small",
    "span",
    "strike",
    "strong",
    "sub",
    "summary",
    "sup",
    "table",
    "tbody",
    "td",
    "tfoot",
    "th",
    "thead",
    "time",
    "tr",
    "tt",
    "ul",
    "var",
];

/// Elements that never have content.
const VOID: &[&str] = &["br", "hr", "img", "source", "wbr"];

/// Deeper nesting than any ordinary body has.
const DEEPEST: usize = 50;

/// The elements that are open, each with the Markdown node that opened it.
#[derive(Default)]
pub(super) struct Open(Vec<(&'static str, usize)>);

/// The text a reader sees. `with_alt` adds what is shown in some cases only: the
/// alternative text of images and the inside of comments.
#[derive(Default)]
pub(super) struct Visible {
    pub(super) text: String,
    pub(super) with_alt: String,
}

impl Visible {
    pub(super) fn push(&mut self, text: &str) {
        self.text.push_str(text);
        self.with_alt.push_str(text);
    }
}

impl Open {
    pub(super) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Read one raw HTML node under the Markdown node `parent`. None means that
    /// the effect on the following text is not certain.
    pub(super) fn read(&mut self, html: &str, parent: usize, out: &mut Visible) -> Option<()> {
        let mut rest = html;
        while let Some(at) = rest.find('<') {
            out.push(&decode(&rest[..at]));
            rest = &rest[at..];
            if let Some(comment) = rest.strip_prefix("<!--") {
                let (inside, after) = comment.split_once("-->")?;
                // HTML ends these early. Older Markdown versions do not take `--`
                // inside a comment, and would pass on the tags in it.
                let plain = !inside.starts_with('-') && !inside.contains("--");
                if inside.starts_with('>')
                    || inside.starts_with("->")
                    || inside.contains("--!>")
                    || (!plain && inside.contains('<'))
                {
                    return None;
                }
                out.with_alt.push_str(&decode(inside));
                rest = after;
            } else if let Some(tag) = rest.strip_prefix("</") {
                let (name, after) = split_name(tag);
                rest = after.trim_start_matches(SPACE).strip_prefix('>')?;
                // The same Markdown node must hold both ends. Otherwise an end
                // tag inside a table cell would not reach its start tag.
                let (open, holder) = self.0.pop()?;
                if !open.eq_ignore_ascii_case(name) || holder != parent {
                    return None;
                }
            } else if rest[1..].starts_with(|c: char| c.is_ascii_alphabetic()) {
                let (name, after) = split_name(&rest[1..]);
                let known = |list: &[&'static str]| {
                    list.iter().copied().find(|n| n.eq_ignore_ascii_case(name))
                };
                let (slash, after) = attributes(after, out)?;
                if let Some(name) = known(PAIRED) {
                    // HTML ignores the slash of `<div/>`.
                    if slash || self.0.len() >= DEEPEST {
                        return None;
                    }
                    self.0.push((name, parent));
                } else {
                    known(VOID)?;
                }
                rest = after;
            } else if rest[1..].starts_with(['!', '?']) {
                return None;
            } else {
                out.push("<");
                rest = &rest[1..];
            }
        }
        out.push(&decode(rest));
        Some(())
    }
}

const SPACE: [char; 4] = [' ', '\t', '\n', '\r'];

fn split_name(tag: &str) -> (&str, &str) {
    tag.split_at(
        tag.find(|c: char| !c.is_ascii_alphanumeric())
            .unwrap_or(tag.len()),
    )
}

/// The rest of a start tag: whether it ends in a slash, and what follows it.
fn attributes<'a>(mut rest: &'a str, out: &mut Visible) -> Option<(bool, &'a str)> {
    loop {
        let trimmed = rest.trim_start_matches(SPACE);
        if let Some(after) = trimmed.strip_prefix('>') {
            return Some((false, after));
        }
        if let Some(after) = trimmed.strip_prefix("/>") {
            return Some((true, after));
        }
        if trimmed.len() == rest.len() {
            return None; // Attributes need a space before them.
        }
        let end = trimmed
            .find(|c: char| !(c.is_ascii_alphanumeric() || "-_:.".contains(c)))
            .filter(|end| *end > 0)?;
        let (name, after) = trimmed.split_at(end);
        rest = after;
        let Some(value) = after.trim_start_matches(SPACE).strip_prefix('=') else {
            continue;
        };
        let value = value.trim_start_matches(SPACE);
        let quote = value.chars().next()?;
        let text = if matches!(quote, '"' | '\'') {
            let (text, after) = value[1..].split_once(quote)?;
            rest = after;
            text
        } else {
            let end = value.find(|c: char| SPACE.contains(&c) || "\"'=<>`".contains(c))?;
            let (text, after) = value.split_at(end);
            // `<a href=x/>`: the slash belongs to the value.
            if text.is_empty() || text.ends_with('/') {
                return None;
            }
            rest = after;
            text
        };
        if name.eq_ignore_ascii_case("alt") {
            out.with_alt.push_str(&decode(text));
        }
    }
}

/// Replace character references, with or without the final semicolon.
fn decode(text: &str) -> String {
    static NAMED: OnceLock<HashMap<&str, &str>> = OnceLock::new();
    let named = NAMED.get_or_init(|| {
        entities::ENTITIES
            .iter()
            .map(|e| (e.entity, e.characters))
            .collect()
    });
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let (decoded, length) = reference(rest, named).unwrap_or_else(|| ("&".into(), 1));
        out.push_str(&decoded);
        rest = &rest[length..];
    }
    out.push_str(rest);
    out
}

fn reference(text: &str, named: &HashMap<&str, &str>) -> Option<(String, usize)> {
    let run = |from: usize, ok: fn(&char) -> bool| {
        from + text[from..]
            .chars()
            .take_while(ok)
            .map(char::len_utf8)
            .sum::<usize>()
    };
    if text[1..].starts_with('#') {
        let hex = text[2..].starts_with(['x', 'X']);
        let start = if hex { 3 } else { 2 };
        let end = run(
            start,
            if hex {
                char::is_ascii_hexdigit
            } else {
                char::is_ascii_digit
            },
        );
        let code = u32::from_str_radix(&text[start..end], if hex { 16 } else { 10 }).ok();
        let decoded = code.and_then(char::from_u32).unwrap_or('\u{FFFD}');
        let end = end + usize::from(text[end..].starts_with(';'));
        return (end > start).then(|| (decoded.to_string(), end));
    }
    let end = run(1, char::is_ascii_alphanumeric);
    if text[end..].starts_with(';') {
        if let Some(found) = named.get(&text[..=end]) {
            return Some(((*found).to_string(), end + 1));
        }
    }
    // Old names work without a semicolon, as the longest known start of the run.
    (3..=end.min(7))
        .rev()
        .find_map(|n| named.get(&text[..n]).map(|found| ((*found).to_string(), n)))
}
