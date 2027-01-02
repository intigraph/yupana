//! Pre-action guard shared by shell and MCP writes. Never echo inputs.
use super::pre_edit::Outcome;
use crate::{policy::Mode, project_private::PrivatePolicy};
use serde_json::Value;
use std::path::Path;
mod bash;
#[cfg(test)]
mod tests;

fn unknown(reason: &str) -> Outcome {
    Outcome::Notify(format!(
        "yupana: private graph write NOT EVALUATED ({reason})"
    ))
}

fn suffix(name: &str) -> &str {
    let tool = name.rsplit("__").next().unwrap_or_default();
    tool.strip_prefix("quipu_")
        .or_else(|| tool.strip_prefix("knowledge_"))
        .unwrap_or(tool)
}

fn operation(op: &str) -> Option<&str> {
    matches!(
        op,
        "episode"
            | "knot"
            | "update"
            | "import"
            | "set"
            | "ingest"
            | "events"
            | "overlay_write"
            | "mapping_apply"
            | "merge_apply"
            | "align_apply"
            | "share"
            | "import_promote"
            | "reconcile_mentions"
    )
    .then_some(op)
}

fn route(path: &str) -> Option<String> {
    let path = path
        .split(['?', '#'])
        .next()?
        .trim_matches('/')
        .to_ascii_lowercase();
    let nested = path.replace('/', "_");
    operation(&nested)
        .or_else(|| operation(path.rsplit('/').next()?))
        .map(str::to_owned)
}

pub(crate) fn check_bash(payload: &str, command: &str) -> Outcome {
    if ![
        "curl",
        "wget",
        "python",
        "node",
        "quipu",
        "qp",
        "ingest-episode.py",
        "graph-extract",
    ]
    .iter()
    .any(|client| command.contains(client))
    {
        return Outcome::Allow;
    }
    let Ok(input) = serde_json::from_str::<Value>(payload) else {
        return unknown("unreadable input");
    };
    project(&input, |rules, mode, root| {
        bash::evaluate(command, root, rules, mode)
    })
}

fn check_mcp(payload: &str) -> Outcome {
    let Ok(input) = serde_json::from_str::<Value>(payload) else {
        return unknown("unreadable input");
    };
    let Some(tool) = input["tool_name"].as_str().filter(|s| !s.is_empty()) else {
        return unknown("missing tool name");
    };
    let args = &input["tool_input"];
    let endpoint;
    let (op, body) = if suffix(tool) == "tool" {
        let Some(path) = args["endpoint"].as_str().filter(|s| !s.trim().is_empty()) else {
            return project(&input, |_, _, _| unknown("missing or invalid endpoint"));
        };
        let Some(write) = route(path) else {
            return Outcome::Allow;
        };
        endpoint = write;
        (endpoint.as_str(), &args["input"])
    } else if let Some(write) = operation(suffix(tool)) {
        (write, args)
    } else {
        return Outcome::Allow;
    };
    project(&input, |rules, mode, _| {
        if !body.is_object() && !body.is_string() {
            return unknown("unreadable arguments");
        }
        let serialized = body.to_string();
        evaluate(
            rules,
            mode,
            None,
            op,
            Ok(body.as_str().unwrap_or(&serialized)),
        )
    })
}

pub(crate) fn run() {
    crate::metrics::emit("pre_mcp_invoked", &[]);
    let payload = std::io::read_to_string(std::io::stdin()).unwrap_or_default();
    match super::pre_bash::combine_advisories(check_mcp(&payload), super::github::mcp(&payload)) {
        Outcome::Allow => {}
        Outcome::Notify(message) => println!("{}", super::system_message(&message)),
        Outcome::Deny(reason) => println!("{}", super::deny_envelope(&reason)),
    }
}

fn project(input: &Value, apply: impl FnOnce(&[PrivatePolicy], Mode, &Path) -> Outcome) -> Outcome {
    let root = input["cwd"].as_str().map_or_else(
        || std::env::current_dir().unwrap_or_default(),
        std::path::PathBuf::from,
    );
    let Ok(config) = crate::config::YupanaConfig::resolve(None, &root) else {
        return unknown("unreadable config");
    };
    let mode = config.policy.effective_private_graph_mode();
    if mode.is_silent() || !config.quipu.enabled {
        return Outcome::Allow;
    }
    let mut registry = crate::project::ProjectionRegistry::new(&config.quipu.endpoint);
    // No reachable catalogue means no rule to apply: no verdict, so it is
    // counted and logged, never said per call (session start says it once).
    if config.quipu.endpoint.is_empty() {
        return super::unknown_quietly("private_graph_unknown", "no Quipu endpoint");
    }
    if let Err(e) = super::daemon_projection::projected(&config, &mut registry) {
        eprintln!("yupana: private graph write NOT EVALUATED: projection unavailable ({e})");
        return super::unknown_quietly("private_graph_unknown", e);
    }
    match registry.private_policies.as_deref() {
        None => super::unknown_quietly(
            "private_graph_unknown",
            "projection lacks private graph catalogue",
        ),
        Some([]) => Outcome::Allow,
        Some(rules) => apply(rules, mode, &root),
    }
}

// MCP and ingest scripts use an implicit server. An explicit HTTP target must
// match the policy's exact normalized origin.
fn evaluate(
    rules: &[PrivatePolicy],
    mode: Mode,
    origin: Option<&str>,
    op: &str,
    body: Result<&str, &str>,
) -> Outcome {
    if mode.is_silent() {
        return Outcome::Allow;
    }
    let mut outcome = Outcome::Allow;
    for rule in rules
        .iter()
        .filter(|r| origin.is_none_or(|o| r.origins.contains(o)))
    {
        let Ok(names) = regex::RegexSet::new(&rule.patterns) else {
            return unknown("invalid projected patterns");
        };
        let message = match body {
            Ok(text) if !private_write(&names, op, text) => continue,
            Ok(_) => format!("yupana: private graph write. {}", rule.advice),
            Err(reason) => format!(
                "yupana: private graph write NOT EVALUATED ({reason}). {}",
                rule.advice
            ),
        };
        let next = if rule.blocks(mode) {
            Outcome::Deny(message)
        } else {
            Outcome::Notify(message)
        };
        outcome = super::pre_bash::combine_advisories(outcome, next);
    }
    outcome
}

fn private_write(names: &regex::RegexSet, op: &str, text: &str) -> bool {
    let json = serde_json::from_str::<Value>(text).ok();
    let matches = || {
        names.is_match(text)
            || json
                .as_ref()
                .is_some_and(|v| names.is_match(&v.to_string()))
    };
    if op != "update" {
        return matches();
    }
    let mut args = json
        .as_ref()
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let update = ["update", "sparql", "query"]
        .into_iter()
        .find_map(|key| args.remove(key));
    let source = update.as_ref().and_then(Value::as_str).unwrap_or(text);
    let Ok(parsed) = spargebra::SparqlParser::new().parse_update(source) else {
        return matches();
    };
    use spargebra::GraphUpdateOperation as Op;
    if parsed.operations.is_empty() {
        return matches();
    }
    let mut writes = false;
    for operation in &parsed.operations {
        match operation {
            Op::Clear { .. } | Op::Drop { .. } | Op::DeleteData { .. } => continue,
            Op::DeleteInsert { insert, .. } => {
                if insert.is_empty() {
                    continue;
                }
                if insert.iter().any(|quad| names.is_match(&quad.to_string())) {
                    return true;
                }
            }
            _ if names.is_match(&operation.to_string()) => return true,
            _ => {}
        }
        writes = true;
    }
    writes && names.is_match(&Value::Object(args).to_string())
}
