//! Literal argv routing for shell execution wrappers. No input is executed.
use super::{Command, Effect, EffectKind, Parsed, PathWord};

const MAX_DEPTH: usize = 16;

pub(super) fn expand(parsed: &mut Parsed, depth: usize) {
    let commands = std::mem::take(&mut parsed.commands);
    // Routing changes how many commands there are, so each effect moves with
    // the command it stood before.
    let mut effects = std::mem::take(&mut parsed.effects).into_iter().peekable();
    for (index, command) in commands.into_iter().enumerate() {
        while let Some(effect) = effects.next_if(|effect| effect.before <= index) {
            keep(effect, parsed);
        }
        route(command, parsed, depth);
    }
    for effect in effects {
        keep(effect, parsed);
    }
}

fn keep(mut effect: Effect, out: &mut Parsed) {
    effect.before = out.commands.len();
    out.effects.push(effect);
}

/// A `cd` that a wrapper's own option performs before it runs the command.
fn change_directory(command: &Command, directory: &str, path: PathWord) -> Command {
    Command {
        #[cfg(feature = "quipu")]
        heredoc: None,
        #[cfg(feature = "quipu")]
        input: super::Input::default(),
        text: command.text.clone(),
        words: vec!["cd".into(), directory.into()],
        paths: vec![PathWord::literal("cd"), path],
        dynamic_words: command.dynamic_words.clone(),
        scope: command.scope.clone(),
        deferred: command.deferred,
        conditional: command.conditional,
        source_span: None,
    }
}

fn route(mut command: Command, out: &mut Parsed, depth: usize) {
    if depth >= MAX_DEPTH {
        out.incomplete = true;
        out.unresolved.push(command);
        return;
    }
    let Some(program) = command.words.first() else {
        return;
    };
    let program = program.rsplit('/').next().unwrap_or(program).to_owned();
    let mut at = 1;
    match program.as_str() {
        "env" | "sudo" | "command" | "timeout" | "xargs" => {
            // xargs supplies argv from input; even a literal template is only
            // partial evidence. It must never certify a protected landing.
            out.incomplete |= program == "xargs";
            while let Some(word) = command.words.get(at) {
                if word == "--" {
                    at += 1;
                    break;
                }
                if matches!(program.as_str(), "env" | "sudo")
                    && word.contains('=')
                    && !word.starts_with('-')
                {
                    at += 1;
                    continue;
                }
                if !word.starts_with('-') || word == "-" {
                    break;
                }
                // Introspection does not execute its operand.
                if (program == "command"
                    && word.starts_with('-')
                    && !word.starts_with("--")
                    && (word.contains('v') || word.contains('V')))
                    || (program == "sudo"
                        && matches!(word.as_str(), "-l" | "--list" | "-v" | "--validate"))
                    || matches!(word.as_str(), "--help" | "--version")
                {
                    return;
                }
                let attached_directory = if program == "env" {
                    word.strip_prefix("--chdir=")
                        .or_else(|| word.strip_prefix("-C").filter(|v| !v.is_empty()))
                } else if program == "sudo" {
                    word.strip_prefix("--chdir=")
                        .or_else(|| word.strip_prefix("-D").filter(|v| !v.is_empty()))
                } else {
                    None
                };
                if let Some(directory) = attached_directory {
                    let directory = directory.to_owned();
                    let option = &word[..word.len() - directory.len()];
                    let path = command.paths[at].after(option);
                    let path = path.unwrap_or_else(|| PathWord::literal(&directory));
                    command.scope.extend([usize::MAX - 1, out.commands.len()]);
                    command.source_span = None;
                    let change = change_directory(&command, &directory, path);
                    out.commands.push(change);
                    at += 1;
                    continue;
                }
                if program == "env" && matches!(word.as_str(), "-S" | "--split-string") {
                    let Some(value) = command.words.get(at + 1) else {
                        out.incomplete = true;
                        out.unresolved.push(command);
                        return;
                    };
                    match shell_words::split(value) {
                        Ok(mut split) if !value.contains('$') => {
                            // `env` splits without expanding anything.
                            let mut paths: Vec<_> =
                                split.iter().map(|word| PathWord::literal(word)).collect();
                            paths.extend(command.paths.iter().skip(at + 2).cloned());
                            split.extend(command.words.iter().skip(at + 2).cloned());
                            command.words = split;
                            command.paths = paths;
                            route(command, out, depth + 1);
                        }
                        _ => {
                            out.incomplete = true;
                            out.unresolved.push(command);
                        }
                    }
                    return;
                }
                if (program == "env" && matches!(word.as_str(), "-C" | "--chdir"))
                    || (program == "sudo" && matches!(word.as_str(), "-D" | "--chdir"))
                {
                    if let Some(directory) = command.words.get(at + 1).cloned() {
                        let path = command.paths[at + 1].clone();
                        command.scope.extend([usize::MAX - 1, out.commands.len()]);
                        command.source_span = None;
                        let change = change_directory(&command, &directory, path);
                        out.commands.push(change);
                        at += 2;
                        continue;
                    }
                }
                if program == "xargs" {
                    if matches!(word.as_str(), "-I" | "--replace") {
                        if let Some(value) = command.words.get(at + 1) {
                            command.dynamic_words.push(value.clone());
                        }
                    } else if let Some(value) = word
                        .strip_prefix("-I")
                        .or_else(|| word.strip_prefix("--replace="))
                    {
                        command.dynamic_words.push(value.to_string());
                    }
                }
                let takes_value = match program.as_str() {
                    "env" => matches!(
                        word.as_str(),
                        "-u" | "--unset" | "-C" | "--chdir" | "-S" | "--split-string"
                    ),
                    "sudo" => matches!(
                        word.as_str(),
                        "-u" | "--user"
                            | "-g"
                            | "--group"
                            | "-h"
                            | "--host"
                            | "-p"
                            | "--prompt"
                            | "-C"
                            | "--close-from"
                            | "-T"
                            | "--command-timeout"
                            | "-D"
                            | "--chdir"
                            | "-R"
                            | "--chroot"
                    ),
                    "timeout" => matches!(word.as_str(), "-s" | "--signal" | "-k" | "--kill-after"),
                    "xargs" => matches!(
                        word.as_str(),
                        "-a" | "--arg-file"
                            | "-d"
                            | "--delimiter"
                            | "-E"
                            | "-I"
                            | "--replace"
                            | "-L"
                            | "--max-lines"
                            | "-n"
                            | "--max-args"
                            | "-P"
                            | "--max-procs"
                            | "-s"
                            | "--max-chars"
                    ),
                    _ => false,
                };
                let known_switch = match program.as_str() {
                    "env" => matches!(
                        word.as_str(),
                        "-i" | "--ignore-environment" | "-0" | "--null"
                    ),
                    "sudo" => matches!(
                        word.as_str(),
                        "-n" | "--non-interactive"
                            | "-E"
                            | "--preserve-env"
                            | "-H"
                            | "--set-home"
                            | "-S"
                            | "--stdin"
                    ),
                    "command" => word == "-p",
                    "timeout" => matches!(
                        word.as_str(),
                        "--preserve-status" | "--foreground" | "-v" | "--verbose"
                    ),
                    "xargs" => matches!(
                        word.as_str(),
                        "-0" | "--null" | "-r" | "--no-run-if-empty" | "-t" | "--verbose"
                    ),
                    _ => false,
                };
                if !takes_value && !known_switch {
                    out.incomplete = true;
                    out.unresolved.push(command.clone());
                }
                // sudo's shell/login/chroot modes change execution context;
                // a same-spelled option on timeout/env has different semantics.
                if program == "sudo"
                    && matches!(
                        word.as_str(),
                        "-s" | "--shell" | "-i" | "--login" | "-R" | "--chroot"
                    )
                {
                    out.incomplete = true;
                    out.unresolved.push(command.clone());
                }
                at += if takes_value { 2 } else { 1 };
            }
            if program == "timeout" {
                at += 1;
            } // duration
            if at >= command.words.len() {
                out.incomplete = true;
                return;
            }
            command.words.drain(..at);
            command.paths.drain(..at);
            route(command, out, depth + 1);
        }
        "bash" | "sh" | "eval" => {
            let code = if program == "eval" {
                command.words.get(1..).unwrap_or_default().join(" ")
            } else {
                let mut code = None;
                while let Some(word) = command.words.get(at) {
                    if word == "--" || !word.starts_with('-') {
                        break;
                    }
                    if matches!(word.as_str(), "--help" | "--version")
                        || (!word.starts_with("--") && word[1..].contains('n'))
                    {
                        return;
                    }
                    if matches!(word.as_str(), "-o" | "-O" | "--rcfile" | "--init-file") {
                        at += 2;
                        continue;
                    }
                    if !word.starts_with("--") && word[1..].contains('c') {
                        code = command.words.get(at + 1).cloned();
                        break;
                    }
                    at += 1;
                }
                let Some(code) = code else {
                    // A script file or standard input.
                    out.effects.push(Effect {
                        before: out.commands.len(),
                        scope: command.scope,
                        what: EffectKind::Opaque,
                    });
                    return;
                };
                code
            };
            let inner = super::parse_at_depth(&code, depth + 1);
            out.incomplete |= inner.incomplete;
            out.partial |= inner.partial;
            for mut unresolved in inner.unresolved {
                unresolved.scope = command.scope.clone();
                unresolved.text = command.text.clone();
                out.unresolved.push(unresolved);
            }
            let shell_scope = out.commands.len();
            let within = |inner: Vec<usize>| {
                let mut scope = command.scope.clone();
                if program != "eval" {
                    // A shell's cd cannot change its caller. Use a namespace
                    // outside byte offsets for the synthetic execution scope.
                    scope.extend([usize::MAX, shell_scope]);
                }
                scope.extend(inner);
                scope
            };
            for mut effect in inner.effects {
                effect.before += shell_scope;
                effect.scope = within(effect.scope);
                out.effects.push(effect);
            }
            for mut child in inner.commands {
                child.scope = within(child.scope);
                child.text = command.text.clone();
                child.deferred |= command.deferred;
                child.conditional |= command.conditional;
                child.source_span = None;
                out.commands.push(child);
            }
        }
        _ => out.commands.push(command),
    }
}
