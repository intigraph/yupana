//! Grammar-backed observation only; never used to make policy decisions.

use super::{Action, TargetClass};
use crate::landing::{RefTarget, RepoRef};

/// Resolve every simple command, retaining unknown siblings. Quoted text and
/// heredoc bodies are data, not commands. Runtime expansions are never evaluated.
#[must_use]
pub fn resolve_records(source: &str) -> Vec<Action> {
    let root = std::env::current_dir().unwrap_or_default();
    resolve_records_at(source, &root)
}

/// Resolve repository context from the hook cwd and scoped literal directories.
#[must_use]
pub fn resolve_records_at(source: &str, root: &std::path::Path) -> Vec<Action> {
    let parsed = crate::shell_command::parse(source);
    let mut actions = Vec::new();
    let mut directories = std::collections::BTreeMap::new();
    directories.insert(Vec::<usize>::new(), Some(root.to_path_buf()));
    for command in parsed.commands {
        let mut scope = command.scope.clone();
        let directory = loop {
            if let Some(directory) = directories.get(&scope) {
                break directory.clone();
            }
            if scope.pop().is_none() {
                break None;
            }
        };
        if command.words.first().is_some_and(|word| word == "cd") && !command.deferred {
            let next = if command.dynamic_words.is_empty()
                && command.words.len() == 2
                && !command.words[1].starts_with(['-', '~'])
            {
                directory.as_ref().map(|root| root.join(&command.words[1]))
            } else {
                None
            };
            directories.insert(command.scope.clone(), next);
        }
        if command.deferred || !command.dynamic_words.is_empty() {
            actions.push(Action::unknown());
            continue;
        }
        let words: Vec<&str> = command.words.iter().map(String::as_str).collect();
        let directory = git_directory(&words, directory);
        let mut action =
            mutations::resolve(&words).unwrap_or_else(|| super::resolve(&command.text));
        let mut args = action.args.take().unwrap_or_default();
        if let Some(landing) = crate::landing::resolve(&command.text) {
            let is_git = words
                .first()
                .is_some_and(|word| word.rsplit('/').next() == Some("git"));
            if !landing.parse_incomplete && (is_git || action.verb.is_some()) {
                if is_git {
                    action.verb = Some(landing.verb.as_str().into());
                }
                match landing.repo {
                    RepoRef::Slug(repo) => {
                        args.entry("repo".into()).or_insert(repo);
                    }
                    RepoRef::Url(repo) => {
                        if let Some(repo) = super::repo_name(&repo) {
                            args.entry("repo".into()).or_insert(repo);
                        }
                    }
                    RepoRef::Remote(remote) => {
                        let repo = directory
                            .as_deref()
                            .and_then(|root| crate::git::run(root, &["remote", "get-url", &remote]))
                            .and_then(|url| crate::git::repo_name_from_url(url.trim()));
                        if let Some(repo) = repo {
                            args.entry("repo".into()).or_insert(repo);
                        }
                    }
                    RepoRef::Cwd => {
                        if let Some(repo) =
                            directory.as_deref().and_then(crate::git::origin_repo_name)
                        {
                            args.entry("repo".into()).or_insert(repo);
                        }
                    }
                }
                if let RefTarget::Named(git_ref) = landing.git_ref {
                    args.insert("git_ref".into(), git_ref);
                }
            }
        }
        if words
            .first()
            .is_some_and(|word| word.rsplit('/').next() == Some("gh"))
            && action.verb.is_some()
            && !args.contains_key("repo")
        {
            if let Some(repo) = directory.as_deref().and_then(crate::git::origin_repo_name) {
                args.insert("repo".into(), repo);
            }
        }
        if words.first().is_some_and(|word| {
            word.rsplit('/').next() == Some("gh")
                || (word.rsplit('/').next() == Some("git")
                    && action.verb.as_deref() == Some("push"))
        }) {
            if let Some(repo) = args.get("repo") {
                action.target = Some(repo.clone());
                action.target_class = TargetClass::Repo;
            } else {
                action.target = None;
                action.target_class = TargetClass::Unknown;
            }
        }
        if let Some(target) = &action.target {
            let field = match action.target_class {
                TargetClass::Host => Some("host"),
                TargetClass::Service => Some("service"),
                _ => None,
            };
            if let Some(field) = field {
                args.insert(field.into(), target.clone());
            }
        }
        if !args.is_empty() {
            action.args = Some(args);
        }
        actions.push(action);
    }
    if actions.is_empty() || parsed.incomplete || !parsed.unresolved.is_empty() {
        actions.push(Action::unknown());
    }
    actions
}

#[path = "mutations.rs"]
mod mutations;

fn git_directory(
    words: &[&str],
    mut directory: Option<std::path::PathBuf>,
) -> Option<std::path::PathBuf> {
    if words
        .first()
        .is_none_or(|word| word.rsplit('/').next() != Some("git"))
    {
        return directory;
    }
    let mut index = 1;
    while let Some(word) = words.get(index) {
        if *word == "-C" {
            index += 1;
            directory = directory.map(|root| root.join(words.get(index).copied().unwrap_or("")));
        } else if let Some(value) = word.strip_prefix("-C") {
            directory = directory.map(|root| root.join(value));
        } else if word.starts_with("--git-dir")
            || word.starts_with("--work-tree")
            || *word == "-c"
            || word.starts_with("--config-env")
        {
            return None;
        } else if !word.starts_with('-') {
            break;
        }
        index += 1;
    }
    directory
}

#[cfg(test)]
#[path = "record_tests.rs"]
mod tests;
