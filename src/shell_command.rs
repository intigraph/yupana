//! Shared syntax evidence for command policies. Never executes or expands input.
//!
//! The grammar identifies command positions, so quoted prose and heredoc bodies
//! cannot masquerade as commands. The lexical word decoder removes quotes only;
//! expansions remain syntax, not claimed runtime values.

use tree_sitter::{Node, Parser};

#[derive(Debug, Clone)]
pub(crate) struct Command {
    pub text: String,
    pub words: Vec<String>,
    /// `words`, one for one, read as paths.
    pub paths: Vec<PathWord>,
    #[cfg(feature = "quipu")]
    pub heredoc: Option<String>,
    #[cfg(feature = "quipu")]
    pub input: Input,
    pub dynamic_words: Vec<String>,
    /// Nested execution environments; directory changes do not escape them.
    pub scope: Vec<usize>,
    /// A function definition is syntax evidence for guards, not an execution
    /// attempt for traces. Consumers choose how to handle this distinction.
    pub deferred: bool,
    /// In a branch, a loop or the right side of `||`: it may not run at all.
    pub conditional: bool,
    /// Position in the original source. Expanded shell code has no such span.
    pub source_span: Option<(usize, usize)>,
}

/// Something a shell does that is not one of the listed commands.
#[derive(Debug, Clone)]
pub(crate) struct Effect {
    /// It happens before the command at this index.
    pub before: usize,
    pub scope: Vec<usize>,
    pub what: EffectKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum EffectKind {
    /// Output is redirected to this file.
    Write(PathWord),
    /// Something runs here that the text does not show, such as a script file.
    Opaque,
}

#[derive(Debug, Default)]
pub(crate) struct Parsed {
    pub commands: Vec<Command>,
    pub effects: Vec<Effect>,
    /// The text is not valid shell or is nested too deeply, so commands may
    /// be missing or misread. Unlike `incomplete`, an expansion alone does not
    /// set it.
    pub partial: bool,
    /// A partial tree is evidence of uncertainty, never a successful full parse.
    pub incomplete: bool,
    /// Execution indirection exceeded the literal resolver; keep its context.
    pub unresolved: Vec<Command>,
}

pub(crate) fn parse(source: &str) -> Parsed {
    parse_at_depth(source, 0)
}

fn parse_at_depth(source: &str, depth: usize) -> Parsed {
    let mut parser = Parser::new();
    if parser
        .set_language(&tree_sitter_bash::LANGUAGE.into())
        .is_err()
    {
        return Parsed {
            incomplete: true,
            partial: true,
            ..Parsed::default()
        };
    }
    let Some(tree) = parser.parse(source, None) else {
        return Parsed {
            incomplete: true,
            partial: true,
            ..Parsed::default()
        };
    };
    let mut result = Parsed {
        incomplete: tree.root_node().has_error(),
        partial: tree.root_node().has_error(),
        ..Parsed::default()
    };
    visit(
        tree.root_node(),
        source.as_bytes(),
        &[],
        Position::default(),
        &mut result,
    );
    wrappers::expand(&mut result, depth);
    result
}

/// Nesting read before the rest is left out. Without a bound, deep nesting
/// overflows the stack and kills the hook.
const MAX_NESTING: usize = 250;

#[derive(Debug, Clone, Copy, Default)]
struct Position<'t> {
    depth: usize,
    deferred: bool,
    conditional: bool,
    /// The grammar hangs the redirections of `a && b > f` on the whole list.
    /// They are carried down to `b`, which they belong to.
    redirected: Option<Node<'t>>,
}

fn visit<'t>(node: Node<'t>, bytes: &[u8], scope: &[usize], at: Position<'t>, result: &mut Parsed) {
    if at.depth > MAX_NESTING {
        result.incomplete = true;
        result.partial = true;
        return;
    }
    let mut nested = scope.to_vec();
    let at = Position {
        depth: at.depth + 1,
        deferred: at.deferred || node.kind() == "function_definition",
        conditional: at.conditional
            || matches!(
                node.kind(),
                "if_statement"
                    | "case_statement"
                    | "while_statement"
                    | "for_statement"
                    | "c_style_for_statement"
            ),
        redirected: at.redirected,
    };
    if node.kind() == "list" {
        for (part, at) in chain(node, at) {
            visit(part, bytes, scope, at, result);
        }
        return;
    }
    // Opened by the shell around the command, so in its own scope.
    for redirected in at.redirected.into_iter().chain([node]) {
        if redirected != node || list_body(node).is_none() {
            paths::redirections(redirected, bytes, scope, result);
        }
    }
    if matches!(
        node.kind(),
        "subshell" | "command_substitution" | "process_substitution" | "function_definition"
    ) {
        nested.push(node.start_byte());
    }
    if node.kind() == "command" {
        let mut words = Vec::new();
        let mut paths = Vec::new();
        if let Some(name) = node.child_by_field_name("name") {
            decode_word(name, bytes, &mut words, &mut result.incomplete);
            paths.push(paths::decode(name, bytes));
        }
        let mut cursor = node.walk();
        for arg in node.children_by_field_name("argument", &mut cursor) {
            decode_word(arg, bytes, &mut words, &mut result.incomplete);
            paths.push(paths::decode(arg, bytes));
        }
        let mut cursor = node.walk();
        let dynamic_words = node
            .child_by_field_name("name")
            .into_iter()
            .chain(node.children_by_field_name("argument", &mut cursor))
            .filter(|node| dynamic(*node))
            .flat_map(|node| {
                let text = node.utf8_text(bytes).unwrap_or_default();
                match shell_words::split(text) {
                    Ok(words) if words.len() == 1 => words,
                    _ => vec![text.to_string()],
                }
            })
            .collect();
        // Looked up once: the search starts at the root, so it is slow in a
        // long chain.
        #[cfg(feature = "quipu")]
        let statement = node.parent().filter(|p| p.kind() == "redirected_statement");
        #[cfg(feature = "quipu")]
        let heredoc = statement.and_then(|parent| {
            let mut cursor = parent.walk();
            let redirect = parent
                .named_children(&mut cursor)
                .find(|n| n.kind() == "heredoc_redirect")?;
            let body = redirect
                .named_children(&mut cursor)
                .find(|n| n.kind() == "heredoc_body")?;
            body.utf8_text(bytes).ok().map(str::to_owned)
        });
        let command = Command {
            #[cfg(feature = "quipu")]
            heredoc,
            #[cfg(feature = "quipu")]
            input: input::read([Some(node), statement, at.redirected], bytes),
            text: node.utf8_text(bytes).unwrap_or_default().to_string(),
            words,
            paths,
            dynamic_words,
            scope: nested.clone(),
            deferred: at.deferred,
            conditional: at.conditional,
            source_span: Some((node.start_byte(), node.end_byte())),
        };
        // Keep dynamic names in execution order as opaque words. Consumers may
        // recognize evidence without claiming to know their expanded value.
        result.commands.push(command);
    }
    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        // Each side of a pipeline has its own environment. Treating its `cd`
        // as a change to the caller's cwd would fabricate repository evidence.
        let mut child_scope = nested.clone();
        if node.kind() == "pipeline" {
            child_scope.push(child.start_byte());
        }
        let mut child_at = at;
        child_at.redirected = list_body(node).filter(|body| *body == child).map(|_| node);
        visit(child, bytes, &child_scope, child_at, result);
    }
}

/// The list that a statement redirects, when that is what it redirects.
fn list_body(node: Node<'_>) -> Option<Node<'_>> {
    node.child_by_field_name("body")
        .filter(|body| node.kind() == "redirected_statement" && body.kind() == "list")
}

/// The parts of `a && b || c` in order. The grammar nests a list once for each
/// operator, so a long one is walked here instead of by recursion.
fn chain<'t>(list: Node<'t>, at: Position<'t>) -> Vec<(Node<'t>, Position<'t>)> {
    let plain = Position {
        redirected: None,
        ..at
    };
    let mut parts = Vec::new();
    let mut next = Some((list, at.redirected));
    while let Some((list, mut redirected)) = next.take() {
        let mut cursor = list.walk();
        let either = list.children(&mut cursor).any(|c| c.kind() == "||");
        let mut children: Vec<Node<'t>> = list.named_children(&mut cursor).collect();
        let first = (!children.is_empty()).then(|| children.remove(0));
        for child in children.into_iter().rev() {
            let at = Position {
                conditional: at.conditional || either,
                redirected: redirected.take(),
                ..plain
            };
            parts.push((child, at));
        }
        let Some(first) = first else { break };
        if first.kind() == "list" {
            next = Some((first, None));
        } else if let Some(body) = list_body(first) {
            let mut cursor = first.walk();
            let around: Vec<Node<'t>> = first.named_children(&mut cursor).collect();
            let around = around.into_iter().rev().filter(|child| *child != body);
            parts.extend(around.map(|child| (child, plain)));
            next = Some((body, Some(first)));
        } else {
            parts.push((first, plain));
        }
    }
    parts.reverse();
    parts
}

fn decode_word(node: Node<'_>, bytes: &[u8], words: &mut Vec<String>, incomplete: &mut bool) {
    let text = node.utf8_text(bytes).unwrap_or_default();
    if dynamic(node) {
        *incomplete = true;
    }
    match shell_words::split(text) {
        Ok(decoded) if decoded.len() == 1 => words.extend(decoded),
        _ => {
            // Keep opaque syntax in its original argument position. Dropping it
            // could turn its next operand into a flag, repository or ref.
            words.push(text.to_string());
            *incomplete = true;
        }
    }
}

fn dynamic(node: Node<'_>) -> bool {
    if matches!(
        node.kind(),
        "simple_expansion"
            | "expansion"
            | "arithmetic_expansion"
            | "command_substitution"
            | "process_substitution"
            | "extglob_pattern"
            | "brace_expression"
    ) {
        return true;
    }
    let mut cursor = node.walk();
    let found = node.named_children(&mut cursor).any(dynamic);
    found
}

#[cfg(test)]
#[path = "shell_command_test.rs"]
mod tests;

#[path = "shell_command_paths.rs"]
mod paths;
pub(crate) use paths::PathWord;

#[cfg(feature = "quipu")]
#[path = "shell_command_input.rs"]
mod input;
#[cfg(feature = "quipu")]
use input::Input;

#[path = "shell_command_wrappers.rs"]
mod wrappers;
