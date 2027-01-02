//! Early refusal only. Neither hook carries protected author evidence.
use super::pre_edit::Outcome;
use crate::{
    github_publication::{Publication, Refusal},
    policy::Mode,
};
use serde_json::Value;

pub(super) fn bash(command: &str) -> Outcome {
    if !command.contains("gh")
        || !crate::shell_command::parse(command)
            .commands
            .iter()
            .any(|c| !c.deferred && gh_send(&c.words))
    {
        return Outcome::Allow;
    }
    // Repository flags, local remotes and file references cannot prove final bytes or destination.
    check(None, "")
}

fn gh_send(words: &[String]) -> bool {
    let Some((program, args)) = words.split_first() else {
        return false;
    };
    if program.rsplit('/').next() != Some("gh") {
        return false;
    }
    let mut args = args.iter().map(String::as_str).peekable();
    while let Some(flag) = args.peek().copied() {
        match flag {
            "-R" | "--repo" => {
                args.next();
                args.next();
            }
            s if s.starts_with("--repo=") || s.starts_with("-R") => {
                args.next();
            }
            _ => break,
        }
    }
    match (args.next(), args.next()) {
        (Some("pr" | "issue"), Some("create" | "comment")) | (Some("pr"), Some("review")) => true,
        (Some("pr" | "issue"), Some("edit" | "close" | "reopen")) => args.any(|s| {
            matches!(s, "-b" | "--body" | "--body-file" | "-c" | "--comment")
                || s.starts_with("--body=")
                || s.starts_with("--body-file=")
                || s.starts_with("--comment=")
        }),
        _ => false,
    }
}

pub(super) fn mcp(payload: &str) -> Outcome {
    let Ok(input) = serde_json::from_str::<Value>(payload) else {
        return Outcome::Allow;
    };
    let Some(name) = input["tool_name"].as_str() else {
        return Outcome::Allow;
    };
    let args = &input["tool_input"];
    let (destination, body) = if let Some(tool) = name.strip_prefix("mcp__codex_apps__github_") {
        // The base repository receives a PR, regardless of head_repo.
        let (repository, text) = match tool {
            "create_issue" | "create_pull_request" => ("repository_full_name", "body"),
            "update_issue" | "update_pull_request" if args.get("body").is_some() => {
                ("repository_full_name", "body")
            }
            "add_review_to_pr" => ("repo_full_name", "review"),
            "add_comment_to_issue"
            | "reply_to_review_comment"
            | "update_issue_comment"
            | "update_review_comment" => ("repo_full_name", "comment"),
            _ => return Outcome::Allow,
        };
        (
            args[repository]
                .as_str()
                .and_then(|slug| slug.split_once('/')),
            args[text].as_str(),
        )
    } else if let Some(tool) = name.strip_prefix("mcp__github__") {
        let send = match tool {
            "create_pull_request"
            | "create_issue"
            | "add_issue_comment"
            | "create_pull_request_review"
            | "add_comment_to_pending_review"
            | "submit_pending_pull_request_review"
            | "add_reply_to_pull_request_comment"
            | "update_issue_comment" => true,
            "update_pull_request" | "update_issue" => args.get("body").is_some(),
            "issue_write" => args["method"] == "create" || args.get("body").is_some(),
            "pull_request_review_write" => {
                matches!(args["method"].as_str(), Some("create" | "submit_pending"))
            }
            _ => false,
        };
        if !send {
            return Outcome::Allow;
        }
        (
            args["owner"].as_str().zip(args["repo"].as_str()),
            args["body"].as_str(),
        )
    } else {
        return Outcome::Allow;
    };
    check(destination, body.unwrap_or_default())
}

fn check(destination: Option<(&str, &str)>, body: &str) -> Outcome {
    // A checkout cannot opt a standalone user in or disable a managed hook.
    let Some(path) = crate::config::user_config_path().filter(|p| p.is_absolute() && p.exists())
    else {
        return Outcome::Allow;
    };
    let Ok(config) = crate::config::YupanaConfig::load_from(&path) else {
        return Outcome::Notify("yupana: GitHub policy configuration unavailable".into());
    };
    let mode = config.policy.mode;
    if !config.policy.shantytown_github || mode.is_silent() || !config.quipu.enabled {
        return Outcome::Allow;
    }
    // No reachable pair means no rule to apply: no verdict, so it is counted
    // and logged, never said per call. Session start reports an unreachable
    // projection once, but not a missing endpoint or a missing pair.
    if config.quipu.endpoint.is_empty() {
        return super::unknown_quietly("github_policy_unknown", "no Quipu endpoint");
    }
    let mut registry = crate::project::ProjectionRegistry::new(&config.quipu.endpoint);
    if let Err(e) = super::daemon_projection::projected(&config, &mut registry) {
        eprintln!("yupana: GitHub publication NOT EVALUATED: projection unavailable ({e})");
        return super::unknown_quietly("github_policy_unknown", e);
    }
    let Some(rules) = registry.github_policies else {
        return super::unknown_quietly("github_policy_unknown", "projection lacks the rule pair");
    };
    let request = Publication {
        destination,
        author: "",
        body,
    };
    let reason = match rules.check(&request, None) {
        Ok(()) => return Outcome::Allow,
        Err(Refusal::ExternalAttribution | Refusal::OperatorConsent) => {
            "External GitHub publication requires one-use operator consent and no attribution"
        }
        Err(Refusal::Destination) => "Unverified GitHub destination, refer to operator",
        Err(Refusal::Identity | Refusal::Attribution) => {
            "GitHub publication requires verified agent attribution"
        }
    };
    if mode == Mode::Enforce {
        Outcome::Deny(reason.into())
    } else {
        Outcome::Notify(reason.into())
    }
}
