//! Inspect literal Bash destinations. Never execute commands or expand variables.
use super::{changed, read, target, Target};
use std::path::{Path, PathBuf};
use tree_sitter::Node;

pub(super) fn writes(command: &str, root: &Path) -> Vec<PathBuf> {
    let mut parser = tree_sitter::Parser::new();
    if parser
        .set_language(&tree_sitter_bash::LANGUAGE.into())
        .is_err()
    {
        return vec![];
    }
    let Some(tree) = parser.parse(command, None) else {
        return vec![];
    };
    let mut pending = vec![tree.root_node()];
    let mut found = vec![];
    while let Some(node) = pending.pop() {
        let mut cursor = node.walk();
        pending.extend(node.named_children(&mut cursor));
        match node.kind() {
            "file_redirect" => {
                let Some(dest) = node.child_by_field_name("destination") else {
                    continue;
                };
                let op = &command[node.start_byte()..dest.start_byte()];
                if !op.contains('>') {
                    continue;
                }
                let Some(name) = word(dest, command) else {
                    continue;
                };
                let path = root.join(name);
                if target(&path).is_none() {
                    continue;
                }
                let mut stmt = node.parent().unwrap();
                if stmt.kind() == "heredoc_redirect" {
                    stmt = stmt.parent().unwrap();
                }
                let body = stmt.child_by_field_name("body").unwrap_or(stmt);
                let data = heredoc(stmt, command).or_else(|| output(body, command, root));
                if written(&path, data, op.contains(">>")) {
                    found.push(path);
                }
            }
            "command" => {
                let Some(words) = words(node, command) else {
                    continue;
                };
                let args = &words[1..];
                let files: Vec<_> = args.iter().filter(|s| !s.starts_with('-')).collect();
                match words[0].rsplit('/').next().unwrap_or_default() {
                    "cp" | "mv" if files.len() == 2 => {
                        let source = root.join(files[0]);
                        let mut dest = root.join(files[1]);
                        if dest.is_dir() {
                            let Some(name) = source.file_name() else {
                                continue;
                            };
                            dest.push(name);
                        }
                        if target(&dest).is_some() && written(&dest, read(&source), false) {
                            found.push(dest);
                        }
                    }
                    "tee" => {
                        for file in files {
                            let path = root.join(file);
                            if target(&path).is_none() {
                                continue;
                            }
                            let data = node.parent().and_then(|p| match p.kind() {
                                "pipeline" => node
                                    .prev_named_sibling()
                                    .and_then(|n| output(n, command, root)),
                                "redirected_statement" => heredoc(p, command),
                                _ => None,
                            });
                            if written(
                                &path,
                                data,
                                args.iter().any(|a| a == "-a" || a == "--append"),
                            ) {
                                found.push(path);
                            }
                        }
                    }
                    "sed"
                        if args
                            .iter()
                            .any(|s| s.starts_with("-i") || s.starts_with("--in-place")) =>
                    {
                        if let [expr, paths @ ..] = files.as_slice() {
                            for file in paths {
                                let path = root.join(file);
                                if changed(&path, |old| substitute(expr, old)) {
                                    found.push(path);
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
    found.sort();
    found.dedup();
    found
}

fn written(path: &Path, data: Option<String>, append: bool) -> bool {
    // A redirect to a harness script is evidence even with dynamic stdin.
    // Settings always require two known, parseable states.
    let Some(data) = data else {
        return target(path) == Some(Target::Script);
    };
    changed(path, |old| {
        Some(if append { format!("{old}{data}") } else { data })
    })
}

fn word(node: Node<'_>, cmd: &str) -> Option<String> {
    let raw = &cmd[node.byte_range()];
    if !raw.starts_with('\'') && raw.contains(['$', '`']) {
        return None;
    }
    let mut parts = shell_words::split(raw).ok()?;
    (parts.len() == 1).then(|| parts.remove(0))
}

fn words(node: Node<'_>, cmd: &str) -> Option<Vec<String>> {
    let mut cursor = node.walk();
    std::iter::once(node.child_by_field_name("name")?)
        .chain(node.children_by_field_name("argument", &mut cursor))
        .map(|n| word(n, cmd))
        .collect()
}

fn output(node: Node<'_>, cmd: &str, root: &Path) -> Option<String> {
    let parts = words(node, cmd)?;
    let args = &parts[1..];
    match parts[0].as_str() {
        "echo" => Some(args.strip_prefix(&["-n".into()]).unwrap_or(args).join(" ")),
        "cat" if args.len() == 1 => read(&root.join(&args[0])),
        "printf" => match args {
            [fmt, data] if matches!(fmt.as_str(), "%s" | "%s\\n") => Some(data.clone()),
            [literal] if !literal.contains('%') => Some(literal.replace("\\n", "\n")),
            _ => None,
        },
        _ => None,
    }
}

fn heredoc(stmt: Node<'_>, cmd: &str) -> Option<String> {
    let mut cursor = stmt.walk();
    let redirect = stmt
        .named_children(&mut cursor)
        .find(|n| n.kind() == "heredoc_redirect")?;
    let mut cursor = redirect.walk();
    let body = redirect
        .named_children(&mut cursor)
        .find(|n| n.kind() == "heredoc_body")?;
    Some(cmd[body.byte_range()].to_owned())
}

// Model simple sed substitutions only. Ignore unsupported programs.
fn substitute(expr: &str, old: &str) -> Option<String> {
    let rest = expr.strip_prefix('s')?;
    let sep = rest.chars().next()?;
    let parts: Vec<_> = rest.split(sep).collect();
    let ["", from, to, flags] = parts.as_slice() else {
        return None;
    };
    if from.is_empty() || to.contains(['&', '\\']) || !matches!(*flags, "" | "g") {
        return None;
    }
    let pattern = regex::Regex::new(from).ok()?;
    Some(
        old.split_inclusive('\n')
            .map(|line| {
                let replacement = regex::NoExpand(to);
                if *flags == "g" {
                    pattern.replace_all(line, replacement)
                } else {
                    pattern.replace(line, replacement)
                }
            })
            .collect(),
    )
}
