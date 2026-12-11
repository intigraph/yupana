//! Repository identity for observed git transport commands.

use super::{Action, TargetClass};
use std::path::Path;

pub(super) fn attribute(words: &[&str], directory: Option<&Path>, action: &mut Action) {
    if words
        .first()
        .is_none_or(|w| w.rsplit('/').next() != Some("git"))
    {
        return;
    }
    let mut index = 1;
    while let Some(word) = words.get(index) {
        if !word.starts_with('-') {
            break;
        }
        index += if matches!(*word, "-C" | "-c" | "--git-dir" | "--work-tree") {
            2
        } else {
            1
        };
    }
    let Some(verb @ ("push" | "pull" | "fetch")) = words.get(index).copied() else {
        return;
    };
    action.verb = Some(verb.into());
    action.target = None;
    action.target_class = TargetClass::Unknown;
    let args = action.args.get_or_insert_default();
    args.remove("repo");
    let mut operands = words[index + 1..].iter().copied();
    let remote = loop {
        match operands.next() {
            Some("--") => break operands.next(),
            Some(
                "-o" | "--push-option" | "--receive-pack" | "--exec" | "--upload-pack" | "--depth"
                | "--deepen" | "--shallow-since" | "--shallow-exclude" | "--jobs" | "-j",
            ) => {
                operands.next();
            }
            Some(word) if word.starts_with('-') => continue,
            other => break other,
        }
    };
    // An implicit remote depends on branch configuration; do not guess origin.
    let Some(remote) = remote else { return };
    let url = directory.and_then(|root| {
        let mut command = vec!["remote", "get-url"];
        if verb == "push" {
            command.push("--push");
        }
        command.push(remote);
        crate::git::run(root, &command)
    });
    let repo = url.as_deref().and_then(slug).or_else(|| slug(remote));
    if let Some(repo) = repo {
        args.insert("repo".into(), repo.clone());
        action.target = Some(repo);
        action.target_class = TargetClass::Repo;
    }
}

fn slug(remote: &str) -> Option<String> {
    let remote = remote.trim();
    let path = if let Some((_, rest)) = remote.split_once("://") {
        rest.split_once('/')?.1
    } else {
        remote.split_once(':')?.1
    };
    let path = path
        .trim_end_matches('/')
        .strip_suffix(".git")
        .unwrap_or(path.trim_end_matches('/'));
    let parts: Vec<_> = path.split('/').collect();
    (parts.len() == 2
        && parts
            .iter()
            .all(|part| !part.is_empty() && !part.contains(['?', '#', ' '])))
    .then(|| path.to_string())
}
