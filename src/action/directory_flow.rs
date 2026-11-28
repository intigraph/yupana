//! Possible cwd at an attempted command, conditioned on shell control flow.
//! No command is executed and no filesystem success is presumed.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};
use tree_sitter::{Node, Parser};

type States = BTreeSet<Option<PathBuf>>;
type Contexts = BTreeMap<(usize, usize), Option<PathBuf>>;

struct Outcomes {
    success: States,
    failure: States,
}

impl Outcomes {
    fn either(states: States) -> Self {
        Self {
            success: states.clone(),
            failure: states,
        }
    }

    fn all(self) -> States {
        union(self.success, self.failure)
    }
}

fn unknown() -> States {
    [None].into()
}

fn bounded(states: impl IntoIterator<Item = Option<PathBuf>>) -> States {
    let mut result = States::new();
    for state in states {
        result.insert(state);
        if result.len() > 64 {
            return unknown();
        }
    }
    result
}

fn union(left: States, right: States) -> States {
    bounded(left.into_iter().chain(right))
}

pub(super) fn contexts(source: &str, root: &Path) -> Contexts {
    let mut parser = Parser::new();
    let mut contexts = Contexts::new();
    if parser
        .set_language(&tree_sitter_bash::LANGUAGE.into())
        .is_err()
    {
        return contexts;
    }
    let Some(tree) = parser.parse(source, None) else {
        return contexts;
    };
    if tree.root_node().has_error() {
        return contexts;
    }
    evaluate(
        tree.root_node(),
        source,
        [Some(root.to_path_buf())].into(),
        &mut contexts,
        0,
    );
    contexts
}

fn children(node: Node<'_>) -> Vec<Node<'_>> {
    let mut cursor = node.walk();
    node.named_children(&mut cursor)
        .filter(|child| child.kind() != "comment")
        .collect()
}

fn evaluate(
    node: Node<'_>,
    source: &str,
    input: States,
    contexts: &mut Contexts,
    depth: usize,
) -> Outcomes {
    if depth > 64 {
        return Outcomes::either(unknown());
    }
    let next = depth + 1;
    match node.kind() {
        "program" | "compound_statement" | "command_substitution" | "process_substitution" => {
            let mut result = Outcomes::either(input);
            for child in children(node) {
                result = evaluate(child, source, result.all(), contexts, next);
            }
            result
        }
        "list" => {
            let parts = children(node);
            if parts.len() != 2 {
                return Outcomes::either(unknown());
            }
            let left = evaluate(parts[0], source, input, contexts, next);
            let mut cursor = node.walk();
            let and = node.children(&mut cursor).any(|child| child.kind() == "&&");
            if and {
                let right = evaluate(parts[1], source, left.success, contexts, next);
                Outcomes {
                    success: right.success,
                    failure: union(left.failure, right.failure),
                }
            } else {
                let right = evaluate(parts[1], source, left.failure, contexts, next);
                Outcomes {
                    success: union(left.success, right.success),
                    failure: right.failure,
                }
            }
        }
        "subshell" | "pipeline" => {
            // Pipeline stages and subshells cannot change their caller's cwd.
            if node.kind() == "pipeline" {
                for child in children(node) {
                    evaluate(child, source, input.clone(), contexts, next);
                }
            } else {
                let mut state = input.clone();
                for child in children(node) {
                    state = evaluate(child, source, state, contexts, next).all();
                }
            }
            Outcomes::either(input)
        }
        "redirected_statement" => node.child_by_field_name("body").map_or_else(
            || Outcomes::either(input.clone()),
            |body| evaluate(body, source, input.clone(), contexts, next),
        ),
        "negated_command" => {
            let Some(child) = children(node).first().copied() else {
                return Outcomes::either(unknown());
            };
            let result = evaluate(child, source, input, contexts, next);
            Outcomes {
                success: result.failure,
                failure: result.success,
            }
        }
        "function_definition" => Outcomes::either(input),
        "command" => command(node, source, input, contexts, next),
        // Loops, conditionals and unsupported shell constructs may change cwd.
        // Preserve their descendant observations, but never invent a join path.
        _ => {
            for child in children(node) {
                evaluate(child, source, unknown(), contexts, next);
            }
            Outcomes::either(unknown())
        }
    }
}

fn command(
    node: Node<'_>,
    source: &str,
    input: States,
    contexts: &mut Contexts,
    depth: usize,
) -> Outcomes {
    let certain = if input.len() == 1 {
        input.first().cloned().flatten()
    } else {
        None
    };
    contexts.insert((node.start_byte(), node.end_byte()), certain);
    nested_substitutions(node, source, &input, contexts, depth);
    let Some(name) = node
        .child_by_field_name("name")
        .and_then(|name| name.utf8_text(source.as_bytes()).ok())
    else {
        return Outcomes::either(unknown());
    };
    if name == "cd" {
        let Some(text) = node.utf8_text(source.as_bytes()).ok() else {
            return Outcomes::either(unknown());
        };
        let Ok(words) = shell_words::split(text) else {
            return Outcomes::either(unknown());
        };
        let literal = words.len() == 2
            && words[0] == "cd"
            && !words[1].starts_with(['-', '~'])
            && !text.contains(['$', '`']);
        let success = if literal {
            bounded(input.iter().map(|cwd| {
                let path = Path::new(&words[1]);
                if path.is_absolute() {
                    Some(normalize(path))
                } else {
                    cwd.as_ref().map(|cwd| normalize(&cwd.join(path)))
                }
            }))
        } else {
            unknown()
        };
        return Outcomes {
            success,
            failure: input,
        };
    }
    let program = name.rsplit('/').next().unwrap_or(name);
    if [
        "git",
        "gh",
        "sd",
        "ssh",
        "scp",
        "ansible",
        "ansible-playbook",
        "systemctl",
        "pct",
        "docker",
        "podman",
        "curl",
        "http",
        "https",
        "env",
        "sudo",
        "timeout",
        "xargs",
        "bash",
        "sh",
        "dash",
        "zsh",
        "echo",
        "printf",
        "pwd",
        "true",
        "false",
        ":",
        "cat",
        "tee",
        "rg",
    ]
    .contains(&program)
    {
        Outcomes::either(input)
    } else {
        Outcomes::either(unknown())
    }
}

fn nested_substitutions(
    node: Node<'_>,
    source: &str,
    input: &States,
    contexts: &mut Contexts,
    depth: usize,
) {
    if depth > 64 {
        return;
    }
    for child in children(node) {
        if matches!(
            child.kind(),
            "command_substitution" | "process_substitution"
        ) {
            evaluate(child, source, input.clone(), contexts, depth + 1);
        } else {
            nested_substitutions(child, source, input, contexts, depth + 1);
        }
    }
}

fn normalize(path: &Path) -> PathBuf {
    let mut normalized = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                normalized.pop();
            }
            _ => normalized.push(part.as_os_str()),
        }
    }
    normalized
}
