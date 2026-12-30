//! Early refusal only. Neither hook carries protected author evidence.
use super::pre_edit::Outcome;
use crate::{
    github_publication::{Publication, Refusal},
    policy::Mode,
};
use serde_json::Value;

pub(super) fn bash(payload: &str, command: &str) -> Outcome {
    if !command.contains("gh")
        || !crate::shell_command::parse(command)
            .commands
            .iter()
            .any(|c| !c.deferred && gh_send(&c.words))
    {
        return Outcome::Allow;
    }
    // Repository flags, local remotes and file references cannot prove final bytes or destination.
    let input: Value = serde_json::from_str(payload).unwrap_or_default();
    check(&input, None)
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
    let Some(tool) = input["tool_name"]
        .as_str()
        .and_then(|s| s.strip_prefix("mcp__github__"))
    else {
        return Outcome::Allow;
    };
    let args = &input["tool_input"];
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
    // These adapters address owner/repo directly. Never extract an author
    // or an approval from tool arguments, even when the footer looks valid.
    check(&input, Some(args))
}

fn check(input: &Value, args: Option<&Value>) -> Outcome {
    let root = input["cwd"].as_str().map_or_else(
        || std::env::current_dir().unwrap_or_default(),
        std::path::PathBuf::from,
    );
    let Ok(config) = crate::config::YupanaConfig::resolve(None, &root) else {
        return Outcome::Notify("yupana: GitHub policy configuration unavailable".into());
    };
    let mode = config.policy.mode;
    if !config.policy.shantytown_github || mode.is_silent() || !config.quipu.enabled {
        return Outcome::Allow;
    }
    let mut registry = crate::project::ProjectionRegistry::new(&config.quipu.endpoint);
    if config.quipu.endpoint.is_empty()
        || super::daemon_projection::projected(&config, &mut registry).is_err()
    {
        return Outcome::Notify("yupana: GitHub policies unavailable".into());
    }
    let Some(rules) = registry.github_policies else {
        return Outcome::Allow;
    };
    let request = Publication {
        destination: args.and_then(|a| Some((a["owner"].as_str()?, a["repo"].as_str()?))),
        author: "",
        body: args.and_then(|a| a["body"].as_str()).unwrap_or_default(),
    };
    let reason = match rules.check(&request,None) {
        Ok(())=>return Outcome::Allow,
        Err(Refusal::ExternalAttribution|Refusal::OperatorConsent)=>"external GitHub publication requires operator approval for this send and no attribution",
        Err(Refusal::Destination)=>"unverified GitHub destination, refer to operator",
        Err(Refusal::Identity|Refusal::Attribution)=>"GitHub publication requires verified agent attribution",
    };
    if mode == Mode::Enforce {
        Outcome::Deny(reason.into())
    } else {
        Outcome::Notify(reason.into())
    }
}
