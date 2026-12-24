//! What a word names as a path, and where a command redirects its output.
//! Nothing is expanded except the home directory: any other value that only a
//! running shell would know stays unknown.

use tree_sitter::Node;

use super::{Effect, EffectKind, Parsed};

/// Stands for the home directory inside a decoded word.
const HOME: char = '\u{1}';

/// One word read as a path. `None` when it depends on a variable other than
/// `HOME`, a substitution or a glob.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PathWord(Option<String>);

impl PathWord {
    pub fn literal(text: &str) -> Self {
        Self(Some(text.to_string()))
    }

    /// The text, with the home directory put in.
    pub fn text(&self, home: Option<&str>) -> Option<String> {
        let text = self.0.as_deref()?;
        if text.contains(HOME) {
            home.map(|home| text.replace(HOME, home))
        } else {
            Some(text.to_string())
        }
    }

    pub fn is_known(&self) -> bool {
        self.0.is_some()
    }

    /// The path after an attached option such as `--work-tree=`. `None` when
    /// the word is known not to start with it.
    pub fn after(&self, prefix: &str) -> Option<Self> {
        match &self.0 {
            Some(text) => text.strip_prefix(prefix).map(Self::literal),
            None => Some(Self(None)),
        }
    }
}

pub(super) fn decode(node: Node<'_>, bytes: &[u8]) -> PathWord {
    PathWord(known(node, bytes))
}

fn known(node: Node<'_>, bytes: &[u8]) -> Option<String> {
    let text = node.utf8_text(bytes).ok()?;
    let mut spans = Spans::default();
    if text.contains(HOME) || !spans.collect(node, bytes) {
        return None;
    }
    // The spans are in order and apart, so a long word stays cheap.
    let within = |spans: &[(usize, usize)], at: usize| {
        let next = spans.partition_point(|(_, end)| *end <= at);
        spans.get(next).copied().filter(|(start, _)| *start <= at)
    };
    let mut marked = String::with_capacity(text.len());
    let mut chars = text.char_indices().peekable();
    while let Some((offset, c)) = chars.next() {
        let at = node.start_byte() + offset;
        if let Some((start, _)) = within(&spans.home, at) {
            if start == at {
                marked.push(HOME);
            }
            continue;
        }
        if within(&spans.quoted, at).is_none() {
            match c {
                '*' | '?' | '[' | '{' => return None,
                '~' if offset == 0 => {
                    if !matches!(chars.peek(), None | Some((_, '/'))) {
                        return None;
                    }
                    marked.push(HOME);
                    continue;
                }
                '\\' => {
                    marked.push(c);
                    marked.extend(chars.next().map(|(_, escaped)| escaped));
                    continue;
                }
                _ => {}
            }
        }
        marked.push(c);
    }
    match shell_words::split(&marked) {
        Ok(mut words) if words.len() == 1 => words.pop(),
        _ => None,
    }
}

/// Byte ranges of `$HOME` and of quoted text inside one word.
#[derive(Default)]
struct Spans {
    home: Vec<(usize, usize)>,
    quoted: Vec<(usize, usize)>,
}

impl Spans {
    /// False when the word holds anything only a running shell could expand.
    fn collect(&mut self, node: Node<'_>, bytes: &[u8]) -> bool {
        let span = (node.start_byte(), node.end_byte());
        match node.kind() {
            "simple_expansion" | "expansion" => {
                let home = matches!(node.utf8_text(bytes), Ok("$HOME" | "${HOME}"));
                self.home.push(span);
                return home;
            }
            "arithmetic_expansion"
            | "command_substitution"
            | "process_substitution"
            | "extglob_pattern"
            | "brace_expression"
            | "ansi_c_string"
            | "translated_string" => return false,
            "raw_string" | "string" => self.quoted.push(span),
            _ => {}
        }
        let mut cursor = node.walk();
        let mut children = node.named_children(&mut cursor);
        children.all(|child| self.collect(child, bytes))
    }
}

/// Record the files that `node`'s own redirections write.
pub(super) fn redirections(node: Node<'_>, bytes: &[u8], scope: &[usize], result: &mut Parsed) {
    let mut cursor = node.walk();
    for redirect in node
        .named_children(&mut cursor)
        .filter(|child| child.kind() == "file_redirect")
    {
        let mut inner = redirect.walk();
        let operator = redirect
            .children(&mut inner)
            .find(|child| !child.is_named())
            .map_or("", |child| child.kind());
        let mut inner = redirect.walk();
        let mut targets = redirect.children_by_field_name("destination", &mut inner);
        let mut push = |what| {
            result.effects.push(Effect {
                before: result.commands.len(),
                scope: scope.to_vec(),
                what,
            });
        };
        let first = targets.next();
        if let Some(target) = first.filter(|_| operator.contains('>')) {
            // `2>&1` names a descriptor, and `> >(cmd)` a pipe.
            let descriptor = operator == ">&" && target.kind() == "number";
            if !descriptor && target.kind() != "process_substitution" {
                push(EffectKind::Write(decode(target, bytes)));
            }
        }
        // The grammar puts operands that follow a redirection here, so the
        // command was not seen whole.
        if targets.next().is_some() {
            push(EffectKind::Opaque);
        }
    }
}
