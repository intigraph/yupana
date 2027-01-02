//! Reads the raw HTML that Markdown passes through to GitHub.
//!
//! This is not an HTML parser. It accepts the plain, closed form of the elements
//! that GitHub displays and gives up on everything else, so an accepted body
//! cannot leave an element open around the text that follows.
use super::lookalike::turns_text;
use super::visible::{aside, Visible};
use std::collections::HashMap;
use std::sync::OnceLock;

/// Elements that GitHub displays and that need an end tag. Left out on purpose:
/// `bdo` and `bdi`, which can reverse text; `rp`, which hides it; `ruby`, `rt`
/// and `tfoot`, which show it elsewhere; and everything GitHub removes or that
/// changes how the following text is read. See `Open::place` for the others
/// that can move text.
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

/// Attributes that cannot hide, move or reverse text. Some have more conditions
/// in `attributes`.
const PERMITTED: [&str; 13] = [
    "align", "alt", "colspan", "height", "href", "media", "open", "rowspan", "src", "srcset",
    "start", "title", "width",
];

/// Where `align` sets the lines of a text. Elsewhere it can move a whole block.
const ALIGNED: [&str; 13] = [
    "div", "h1", "h2", "h3", "h4", "h5", "h6", "p", "tbody", "td", "th", "thead", "tr",
];

/// One open element.
struct Element {
    name: &'static str,
    /// The Markdown node that opened it.
    holder: usize,
    /// The last thing in it so far: an element, or "" for text.
    last: Option<&'static str>,
    /// It is a link to the project.
    refers: bool,
    /// Where its text starts.
    start: usize,
}

/// The elements that are open, the innermost one last.
#[derive(Default)]
pub(super) struct Open(Vec<Element>);

impl Open {
    pub(super) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Something other than an element follows. Loose content in a table would be
    /// displayed in front of the table.
    pub(super) fn content(&mut self) -> Option<()> {
        if let Some(around) = self.0.last_mut() {
            around.last = Some("");
            if matches!(around.name, "table" | "thead" | "tbody" | "tr") {
                return None;
            }
        }
        Some(())
    }

    /// The element `name` follows. None where HTML would move or drop it.
    fn place(&mut self, name: &'static str) -> Option<()> {
        let around = self.0.last().map_or("", |e| e.name);
        let last = self.0.last().and_then(|e| e.last);
        let fits = match name {
            // These are displayed first, wherever they are written.
            "summary" => around == "details" && last.is_none(),
            "caption" => around == "table" && last.is_none(),
            "thead" => around == "table" && matches!(last, None | Some("caption")),
            "tbody" => around == "table",
            "tr" => matches!(around, "table" | "thead" | "tbody"),
            "td" | "th" => around == "tr",
            "source" => around == "picture",
            _ => return self.content().map(|()| self.follow(name)),
        };
        self.follow(name);
        fits.then_some(())
    }

    fn follow(&mut self, name: &'static str) {
        if let Some(around) = self.0.last_mut() {
            around.last = Some(name);
        }
    }

    fn open(
        &mut self,
        name: &'static str,
        holder: usize,
        refers: bool,
        out: &mut Visible,
    ) -> Option<()> {
        if self.0.len() >= DEEPEST {
            return None;
        }
        let start = out.position();
        match name {
            // Its summary is in view, the rest only after a click.
            "details" => out.unsure(),
            "summary" => out.sure(),
            _ => {}
        }
        self.0.push(Element {
            name,
            holder,
            last: None,
            refers,
            start,
        });
        Some(())
    }

    fn close(&mut self, name: &str, holder: usize, out: &mut Visible) -> Option<()> {
        // The same Markdown node must hold both ends. Otherwise an end tag inside
        // a table cell would not reach its start tag.
        let element = self.0.pop()?;
        if !element.name.eq_ignore_ascii_case(name) || element.holder != holder {
            return None;
        }
        if element.refers {
            out.refer_to_project();
        }
        match element.name {
            "details" => out.sure(),
            "summary" => out.unsure(),
            "caption" | "td" | "th" => out.push("\n")?,
            // The outermost table covers the ones inside it.
            "table" if self.0.iter().all(|e| e.name != "table") => out.table(element.start)?,
            _ => {}
        }
        Some(())
    }

    fn text(&mut self, text: &str, out: &mut Visible) -> Option<()> {
        let text = decode(text);
        if !blank(&text) {
            self.content()?;
        }
        out.push(&text)
    }

    /// Read one raw HTML node under the Markdown node `parent`. None means that
    /// the effect on the following text is not certain.
    pub(super) fn read(&mut self, html: &str, parent: usize, out: &mut Visible) -> Option<()> {
        let mut rest = html;
        while let Some(at) = rest.find('<') {
            self.text(&rest[..at], out)?;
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
                aside(&decode(inside))?;
                rest = after;
            } else if let Some(tag) = rest.strip_prefix("</") {
                let (name, after) = split_name(tag);
                rest = after.trim_start_matches(SPACE).strip_prefix('>')?;
                self.close(name, parent, out)?;
            } else if rest[1..].starts_with(|c: char| c.is_ascii_alphabetic()) {
                let (name, after) = split_name(&rest[1..]);
                let known = |list: &[&'static str]| {
                    list.iter().copied().find(|n| n.eq_ignore_ascii_case(name))
                };
                let paired = known(PAIRED);
                let name = paired.or_else(|| known(VOID))?;
                self.place(name)?;
                let (tag, after) = attributes(name, after, out)?;
                if paired.is_some() {
                    // HTML ignores the slash of `<div/>`.
                    if tag.slash {
                        return None;
                    }
                    self.open(name, parent, tag.refers, out)?;
                }
                rest = after;
            } else if rest[1..].starts_with(['!', '?']) {
                return None;
            } else {
                self.text("<", out)?;
                rest = &rest[1..];
            }
        }
        self.text(rest, out)
    }
}

const SPACE: [char; 4] = [' ', '\t', '\n', '\r'];

/// True when HTML ignores `text` between the parts of a table.
pub(super) fn blank(text: &str) -> bool {
    text.trim_matches(SPACE).is_empty()
}

fn split_name(tag: &str) -> (&str, &str) {
    tag.split_at(
        tag.find(|c: char| !c.is_ascii_alphanumeric())
            .unwrap_or(tag.len()),
    )
}

#[derive(Default)]
struct Tag {
    /// It ends in a slash.
    slash: bool,
    refers: bool,
}

/// The attributes of the element `element`, and what follows its start tag.
fn attributes<'a>(element: &str, mut rest: &'a str, out: &mut Visible) -> Option<(Tag, &'a str)> {
    let mut tag = Tag::default();
    loop {
        let trimmed = rest.trim_start_matches(SPACE);
        if let Some(after) = trimmed.strip_prefix('>') {
            return Some((tag, after));
        }
        if let Some(after) = trimmed.strip_prefix("/>") {
            tag.slash = true;
            return Some((tag, after));
        }
        if trimmed.len() == rest.len() {
            return None; // Attributes need a space before them.
        }
        let end = trimmed
            .find(|c: char| !(c.is_ascii_alphanumeric() || "-_:.".contains(c)))
            .filter(|end| *end > 0)?;
        let (name, after) = trimmed.split_at(end);
        let name = name.to_ascii_lowercase();
        if !PERMITTED.contains(&name.as_str()) {
            return None;
        }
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
        let text = decode(text);
        match name.as_str() {
            "alt" => out.push_unsure(&text)?,
            "title" => aside(&text)?,
            "href" | "src" | "srcset" => tag.refers |= out.refer(&text)?,
            // A table or image at one side floats out of the order of the text.
            "align" if !ALIGNED.contains(&element) && !text.eq_ignore_ascii_case("center") => {
                return None
            }
            _ if text.contains(turns_text) => return None,
            _ => {}
        }
    }
}

/// What HTML shows for the numbers 128 to 159, which are control characters.
const WINDOWS_1252: &str = "€\u{81}‚ƒ„…†‡ˆ‰Š‹Œ\u{8D}Ž\u{8F}\u{90}‘’“”•–—˜™š›œ\u{9D}žŸ";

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
        let decoded = match code {
            Some(code @ 0x80..=0x9F) => WINDOWS_1252.chars().nth(code as usize - 0x80),
            Some(0) | None => None,
            Some(code) => char::from_u32(code),
        }
        .unwrap_or('\u{FFFD}');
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
