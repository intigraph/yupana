//! Judges the final body the way a reader on GitHub sees it.
//!
//! GitHub renders Markdown with cmark-gfm and then displays the HTML. `comrak`
//! is a port of cmark-gfm. Where the two may differ, or where the result depends
//! on a later GitHub step, the answer here is a refusal.
use super::html::{blank, Open};
use super::visible::{aside, Visible};
use super::{MARK, PROJECT};
use comrak::nodes::{Node, NodeValue};
use comrak::{try_parse_document, Arena, Options};
use std::time::{Duration, Instant};

/// Far below the depth at which parsers stop nesting, each in its own way.
const DEEPEST: usize = 50;

/// Ordinary 1 MiB bodies take well under a second.
const PATIENCE: Duration = Duration::from_secs(20);

/// Code blocks that GitHub draws as a picture, so that their text is not in view.
const DRAWN: [&str; 4] = ["mermaid", "geojson", "topojson", "stl"];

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
    // The source itself too: a copy of the footer is refused even as code.
    let mut source = Visible::default();
    source.push(prefix)?;
    source.finish()?;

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
    visible(root, footer)?.finish()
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
    // The nodes that contain the current one: each with its number in document
    // order, and with the position of its text.
    let mut path: Vec<(usize, usize)> = Vec::new();
    let mut ticks = Backticks::default();
    for (number, edge) in root.traverse().enumerate() {
        let node = match edge {
            Start(node) if node.same_node(footer) => break,
            Start(node) => node,
            End(node) => {
                let (_, start) = path.pop()?;
                if smaller(&node.data().value) {
                    seen.grow();
                }
                match &node.data().value {
                    NodeValue::Table(_) => seen.table(start)?,
                    NodeValue::Link(link) => {
                        seen.refer(&link.url)?;
                    }
                    NodeValue::Image(_) | NodeValue::Strikethrough(_) => seen.sure(),
                    value if value.block() => seen.push("\n\n")?,
                    _ => {}
                }
                continue;
            }
        };
        let parent = path.last().map_or(0, |(parent, _)| *parent);
        path.push((number, seen.position()));
        if path.len() > DEEPEST {
            return None;
        }
        let data = node.data();
        if data.value.block() {
            ticks = Backticks::default();
        }
        match &data.value {
            NodeValue::SoftBreak | NodeValue::HtmlBlock(_) | NodeValue::HtmlInline(_) => {}
            NodeValue::Text(text) if blank(text) => {}
            _ => open.content()?,
        }
        if smaller(&data.value) {
            seen.shrink()?;
        }
        match &data.value {
            NodeValue::Text(text) => {
                ticks.stray |= text.contains('`');
                seen.push(text)?;
            }
            NodeValue::Code(code) => {
                ticks.hides_tag |= code.literal.contains('<');
                seen.push(&code.literal)?;
            }
            NodeValue::CodeBlock(code) => {
                let language = code.info.split_whitespace().next().unwrap_or_default();
                if language.eq_ignore_ascii_case("math") {
                    // One formula, also over blank lines.
                    let formula = code.literal.replace('\n', " ");
                    seen.push_unsure(&format!("${formula}$"))?;
                } else if DRAWN.iter().any(|d| language.eq_ignore_ascii_case(d)) {
                    seen.push_unsure(&code.literal)?;
                } else {
                    seen.push(&code.literal)?;
                }
            }
            NodeValue::Link(link) => {
                aside(&link.title)?;
                seen.refer(&link.url)?;
            }
            NodeValue::Image(image) => {
                aside(&image.title)?;
                seen.refer(&image.url)?;
                seen.unsure();
            }
            NodeValue::Strikethrough(_) => seen.unsure(),
            NodeValue::SoftBreak | NodeValue::LineBreak => seen.push("\n")?,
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
            | NodeValue::Strong(_) => {}
            // GitHub displays footnotes after the last paragraph.
            _ => return None,
        }
        if ticks.stray && ticks.hides_tag {
            return None;
        }
    }
    open.is_empty().then_some(seen)
}

/// The Markdown forms of the elements in `SMALLER`.
fn smaller(value: &NodeValue) -> bool {
    match value {
        NodeValue::Code(_) | NodeValue::CodeBlock(_) => true,
        NodeValue::Heading(heading) => heading.level >= 4,
        _ => false,
    }
}

/// Older cmark-gfm versions stop reading code spans after an unmatched run of
/// backticks. What is code here can then be a raw tag on GitHub.
#[derive(Default)]
struct Backticks {
    stray: bool,
    hides_tag: bool,
}
