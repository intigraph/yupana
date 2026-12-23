//! Compare proposed writes without executing shell commands or changing files.
use super::{pre_edit::Outcome, HookInput};
use crate::{config::YupanaConfig, policy::Mode, project_hook_authoring::HookAdvice};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

mod bash;
#[cfg(test)]
mod tests;

const DEFAULT: &str = "Consider a governed Yupana policy. It is data in the graph, reaches every role and host, and text rules can be tested with yupana rule-test. Start with a selector, predicate and effect in docs/book/src/reference/hook-authoring.md. You can proceed.";
pub(super) const PREFIX: &str = "Yupana hook authoring";

#[derive(PartialEq, Eq)]
enum Target {
    Script,
    Settings,
}

fn harness(name: &str) -> bool {
    matches!(
        name,
        ".claude" | ".codex" | ".gemini" | ".cursor" | ".github" | "claude" | "codex"
    )
}

fn target(path: &Path) -> Option<Target> {
    if path
        .components()
        .any(|c| c.as_os_str() == ".git" || c.as_os_str() == ".githooks")
    {
        return None;
    }
    let parent = path.parent()?;
    let dir = parent.file_name()?.to_str()?;
    let file = path.file_name()?.to_str()?;
    if harness(dir)
        && matches!(
            file,
            "settings.json" | "settings.local.json" | "hooks.json" | "config.toml"
        )
        || parent.ends_with(".github/hooks") && file.ends_with(".json")
    {
        return Some(Target::Settings);
    }
    let hooks = parent.ancestors().find(|p| p.ends_with("hooks"))?;
    let known = hooks
        .parent()
        .and_then(Path::file_name)
        .and_then(std::ffi::OsStr::to_str)
        .is_some_and(harness);
    let stem = path
        .file_stem()?
        .to_str()?
        .to_ascii_lowercase()
        .replace(['-', '_'], "");
    let event = [
        "pretooluse",
        "posttooluse",
        "sessionstart",
        "sessionend",
        "userpromptsubmit",
        "permissionrequest",
        "subagentstop",
        "precompact",
    ]
    .iter()
    .any(|e| stem.starts_with(e));
    let script = matches!(
        path.extension().and_then(std::ffi::OsStr::to_str),
        None | Some("sh" | "bash" | "py" | "js" | "mjs" | "cjs" | "ts" | "rb" | "ps1" | "zsh")
    );
    (script && (known || event)).then_some(Target::Script)
}

// A pure deletion leaves a subset, even inside nested matcher groups.
// Consume each retained array element once, so a duplicate addition counts.
fn subset(new: &Value, old: &Value) -> bool {
    match (new, old) {
        (Value::Object(n), Value::Object(o)) => n
            .iter()
            .all(|(k, v)| o.get(k).is_some_and(|prev| subset(v, prev))),
        (Value::Array(n), Value::Array(o)) => {
            let mut remaining: Vec<_> = o.iter().collect();
            n.iter().all(|v| {
                let Some(index) = remaining
                    .iter()
                    .position(|p| *p == v)
                    .or_else(|| remaining.iter().position(|p| subset(v, p)))
                else {
                    return false;
                };
                remaining.swap_remove(index);
                true
            })
        }
        _ => new == old,
    }
}

fn hooks(path: &Path, text: &str) -> Option<Value> {
    let config: Value = if path.ends_with("config.toml") {
        toml::from_str(text).ok()?
    } else {
        serde_json::from_str(text).ok()?
    };
    Some(
        config
            .as_object()?
            .get("hooks")
            .cloned()
            .unwrap_or_default(),
    )
}

fn read(path: &Path) -> Option<String> {
    let meta = path.metadata().ok()?;
    if !meta.is_file() || meta.len() > 1024 * 1024 {
        return None;
    }
    std::fs::read_to_string(path).ok()
}

fn changed(path: &Path, proposed: impl FnOnce(&str) -> Option<String>) -> bool {
    let Some(kind) = target(path) else {
        return false;
    };
    let old = match path.try_exists() {
        Ok(false) => None,
        Ok(true) => match read(path) {
            Some(s) => Some(s),
            None => return false,
        },
        Err(_) => return false,
    };
    let Some(new) = proposed(old.as_deref().unwrap_or_default()) else {
        return false;
    };
    if new.trim().is_empty() || old.as_ref() == Some(&new) {
        return false;
    }
    if kind == Target::Script {
        return true;
    }
    let before = match old {
        None => Value::Null,
        Some(s) => match hooks(path, &s) {
            Some(v) => v,
            None => return false,
        },
    };
    let Some(after) = hooks(path, &new) else {
        return false;
    };
    has_entry(&after) && !subset(&after, &before)
}

fn has_entry(value: &Value) -> bool {
    match value {
        Value::Object(map) => map.values().any(has_entry),
        Value::Array(items) => items.iter().any(has_entry),
        Value::Null => false,
        Value::String(s) => !s.is_empty(),
        _ => true,
    }
}

fn candidates(input: &HookInput, root: &Path, command: Option<&str>) -> Vec<PathBuf> {
    if let Some(cmd) = command {
        return bash::writes(cmd, root);
    }
    if !matches!(
        input.tool_name.as_deref(),
        Some("Write" | "Edit" | "MultiEdit" | "apply_patch")
    ) {
        return vec![];
    }
    let Some(file) = &input.tool_input.file_path else {
        return vec![];
    };
    let path = root.join(file);
    if changed(&path, |old| {
        super::pre_edit::proposed_buffer(input, Some(old))
    }) {
        vec![path]
    } else {
        vec![]
    }
}

fn evaluate(
    policies: &[HookAdvice],
    mode: Mode,
    input: &HookInput,
    root: &Path,
    command: Option<&str>,
) -> Outcome {
    let Some(policy) = policies.first().filter(|_| mode != Mode::Off) else {
        return Outcome::Allow;
    };
    let mut messages = Vec::new();
    for path in candidates(input, root, command) {
        let key = format!(
            "hook-authoring-{}",
            hex::encode(Sha256::digest(path.as_os_str().as_encoded_bytes()))
        );
        if super::first_notice_for_session(input.session_id.as_deref(), &key) {
            messages.push(format!(
                "{PREFIX} ({}): {}",
                path.display(),
                policy.retry.as_deref().unwrap_or(DEFAULT)
            ));
        }
    }
    if messages.is_empty() {
        Outcome::Allow
    } else {
        Outcome::Notify(messages.join("\n"))
    }
}

pub(super) fn check(
    config: &YupanaConfig,
    input: &HookInput,
    root: &Path,
    command: Option<&str>,
) -> Outcome {
    if config.policy.mode == Mode::Off || !config.quipu.enabled || config.quipu.endpoint.is_empty()
    {
        return Outcome::Allow;
    }
    if command.is_none()
        && !input
            .tool_input
            .file_path
            .as_ref()
            .is_some_and(|p| target(&root.join(p)).is_some())
    {
        return Outcome::Allow;
    }
    let mut registry = crate::project::ProjectionRegistry::new(&config.quipu.endpoint);
    if let Err(e) = super::daemon_projection::projected(config, &mut registry) {
        eprintln!("yupana: hook advice unavailable ({e})");
        return Outcome::Allow;
    }
    evaluate(
        &registry.hook_advice,
        config.policy.mode,
        input,
        root,
        command,
    )
}

pub(super) fn bash_advice(
    outcome: Outcome,
    input: Option<&HookInput>,
    root: &Path,
    cmd: &str,
) -> Outcome {
    if matches!(outcome, Outcome::Deny(_))
        || !["hooks", "settings.", "config.toml"]
            .iter()
            .any(|s| cmd.contains(s))
    {
        return outcome;
    }
    let Some(input) = input else { return outcome };
    let Ok(config) = YupanaConfig::resolve(None, root) else {
        return outcome;
    };
    super::pre_bash::combine_advisories(outcome, check(&config, input, root, Some(cmd)))
}
