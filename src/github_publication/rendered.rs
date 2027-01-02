//! Judges the final body the way a reader on GitHub sees it.
//!
//! GitHub renders Markdown with cmark-gfm and then displays the HTML. `comrak`
//! is a port of cmark-gfm. Where the two may differ, or where the result depends
//! on a later GitHub step, the answer here is a refusal.
use super::html::{Open, Visible};
use super::lookalike::{claims_attribution, shows_signature};
use super::{MARK, PROJECT};
use comrak::nodes::{Node, NodeValue};
use comrak::{try_parse_document, Arena, Options};
use std::time::{Duration, Instant};

/// Far below the depth at which parsers stop nesting, each in its own way.
const DEEPEST: usize = 50;

/// Ordinary 1 MiB bodies take well under a second.
const PATIENCE: Duration = Duration::from_secs(20);

/// Direction overrides can show a text in the reverse order of its letters.
const OVERRIDES: [char; 2] = ['\u{202D}', '\u{202E}'];

/// True when the last block of `body` is the attribution of `name`, visible and
/// on its own, and nothing before it looks like another attribution.
pub(super) fn attributed_once(body: &str, name: &str) -> bool {
    judge(body, name).is_some()
}

fn judge(body: &str, name: &str) -> Option<()> {
    let prefix = body.strip_suffix(&format!("{MARK}`{name}`"))?;
    let separate = prefix.ends_with("\n\n") || prefix.ends_with("\r\n\r\n");
    // A lone carriage return ends a line in some parsers only.
    let lone_return = prefix.replace("\r\n", "").contains('\r');
    if !separate || lone_return || prefix.trim().is_empty() || prefix.contains('\0') {
        return None;
    }
    if prefix.contains(OVERRIDES) || claims_attribution(prefix) || shows_signature(prefix) {
        return None;
    }

    let mut options = Options::default();
    options.extension.autolink = true;
    options.extension.footnotes = true;
    options.extension.strikethrough = true;
    options.extension.table = true;
    options.extension.tasklist = true;
    let deadline = Instant::now() + PATIENCE;
    let arena = Arena::new();
    let root = try_parse_document(&arena, body, &options, &|| Instant::now() >= deadline).ok()?;

    let footer = root.last_child()?;
    if !is_footer(footer, name) {
        return None;
    }
    let seen = visible(root, footer)?;
    for text in [&seen.text, &seen.with_alt] {
        if text.contains(OVERRIDES) || claims_attribution(text) || shows_signature(text) {
            return None;
        }
    }
    // Math is displayed without the names of its commands.
    let plain = regex::Regex::new(r"\\[A-Za-z]+").ok()?;
    (!claims_attribution(&plain.replace_all(&seen.text, ""))).then_some(())
}

/// Exactly the paragraph that `MARK` and the name describe, and nothing else.
fn is_footer(block: Node<'_>, name: &str) -> bool {
    let mut parts = block.children();
    let mut next = |check: &dyn Fn(&NodeValue) -> bool| {
        parts
            .next()
            .filter(|part| check(&part.data().value))
            .is_some_and(|part| {
                let link = matches!(part.data().value, NodeValue::Link(_));
                part.children().count() == usize::from(link)
                    && part
                        .children()
                        .all(|c| matches!(&c.data().value, NodeValue::Text(t) if t == "Shantytown"))
            })
    };
    matches!(block.data().value, NodeValue::Paragraph)
        && next(&|v| matches!(v, NodeValue::Text(t) if t == "-- 🤖🏠 Sent by "))
        && next(&|v| matches!(v, NodeValue::Link(l) if l.url == PROJECT && l.title.is_empty()))
        && next(&|v| matches!(v, NodeValue::Text(t) if t == " agent "))
        && next(&|v| matches!(v, NodeValue::Code(c) if c.literal == name))
        && parts.next().is_none()
}

/// What a reader sees before `footer`. None when raw HTML may still be open, or
/// when a part of the document is displayed somewhere else.
fn visible<'a>(root: Node<'a>, footer: Node<'a>) -> Option<Visible> {
    use comrak::arena_tree::NodeEdge::{End, Start};
    let mut seen = Visible::default();
    let mut open = Open::default();
    // The nodes that contain the current one, numbered in document order.
    let mut path: Vec<usize> = Vec::new();
    let mut ticks = Backticks::default();
    for (number, edge) in root.traverse().enumerate() {
        let node = match edge {
            Start(node) if node.same_node(footer) => break,
            Start(node) => node,
            End(node) => {
                path.pop();
                if node.data().value.block() {
                    seen.push("\n");
                }
                continue;
            }
        };
        let parent = path.last().copied().unwrap_or_default();
        path.push(number);
        if path.len() > DEEPEST {
            return None;
        }
        let data = node.data();
        if data.value.block() {
            ticks = Backticks::default();
        }
        match &data.value {
            NodeValue::Text(text) => {
                ticks.stray |= text.contains('`');
                if node
                    .ancestors()
                    .any(|a| matches!(a.data().value, NodeValue::Image(_)))
                {
                    seen.with_alt.push_str(text);
                } else {
                    seen.push(text);
                }
            }
            NodeValue::Code(code) => {
                ticks.hides_tag |= code.literal.contains('<');
                seen.push(&code.literal);
            }
            NodeValue::CodeBlock(code) => seen.push(&code.literal),
            NodeValue::SoftBreak | NodeValue::LineBreak => seen.push("\n"),
            NodeValue::HtmlBlock(html) => open.read(&html.literal, parent, &mut seen)?,
            NodeValue::HtmlInline(html) => open.read(html, parent, &mut seen)?,
            NodeValue::Document
            | NodeValue::BlockQuote
            | NodeValue::List(_)
            | NodeValue::Item(_)
            | NodeValue::TaskItem(_)
            | NodeValue::Paragraph
            | NodeValue::Heading(_)
            | NodeValue::ThematicBreak(_)
            | NodeValue::Table(_)
            | NodeValue::TableRow(_)
            | NodeValue::TableCell
            | NodeValue::Emph(_)
            | NodeValue::Strong(_)
            | NodeValue::Strikethrough(_)
            | NodeValue::Link(_)
            | NodeValue::Image(_) => {}
            // GitHub displays footnotes after the last paragraph.
            _ => return None,
        }
        if ticks.stray && ticks.hides_tag {
            return None;
        }
    }
    open.is_empty().then_some(seen)
}

/// Older cmark-gfm versions stop reading code spans after an unmatched run of
/// backticks. What is code here can then be a raw tag on GitHub.
#[derive(Default)]
struct Backticks {
    stray: bool,
    hides_tag: bool,
}
