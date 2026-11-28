//! Literal mutation operands. Payloads, credentials and free text stay out.

use super::{Action, TargetClass};
use std::collections::BTreeMap;

#[path = "options.rs"]
mod options;

pub(super) fn resolve(words: &[&str]) -> Option<Action> {
    let program = words.first()?.rsplit('/').next()?;
    match program {
        "gh" => gh(&words[1..]),
        "sd" => seed(&words[1..]),
        "ssh" => ssh(&words[1..]),
        "curl" | "http" | "https" => http(
            program,
            &words[1..],
            std::env::var("QUIPU_SERVER").ok().as_deref(),
        ),
        _ => None,
    }
}

fn action(verb: &str, target: &str, args: BTreeMap<String, String>) -> Action {
    let mut action = Action::new(verb, target, TargetClass::Repo);
    action.args = Some(args);
    action
}

fn gh(words: &[&str]) -> Option<Action> {
    let parsed = options::parse(
        words,
        &[
            "-R",
            "--repo",
            "-X",
            "--method",
            "-H",
            "--header",
            "-f",
            "-F",
            "--field",
            "--raw-field",
            "--input",
            "--body",
            "--body-file",
            "-b",
            "--title",
            "-t",
            "--base",
            "--head",
            "--label",
            "--assignee",
            "--reviewer",
            "--project",
            "--milestone",
            "--match-head-commit",
            "--subject",
            "--author-email",
            "--template",
            "--hostname",
            "--jq",
            "--json",
            "--cache",
            "--preview",
        ],
        &[
            "--squash",
            "--merge",
            "--rebase",
            "--auto",
            "--disable-auto",
            "--delete-branch",
            "--admin",
            "--draft",
            "--fill",
            "--fill-first",
            "--fill-verbose",
            "--web",
            "--approve",
            "--request-changes",
            "--comment",
            "--edit-last",
            "--delete-last",
            "--create-if-none",
            "--yes",
            "--silent",
            "--include",
            "--paginate",
            "--slurp",
            "--verbose",
        ],
    )?;
    let operands = &parsed.operands;
    let mut args = BTreeMap::new();
    let mut repo = parsed.value(&["-R", "--repo"]).map(str::to_string);
    if let Some(repo) = &repo {
        if repo.split('/').count() != 2
            || !repo
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "-_./".contains(c))
        {
            return None;
        }
        args.insert("repo".into(), repo.clone());
    }
    match operands.first().copied()? {
        "pr" => {
            let verb = *operands.get(1)?;
            if !["create", "merge", "close", "comment", "review", "edit"].contains(&verb) {
                return None;
            }
            // Numeric position only: a title/body/branch must never become PR evidence.
            let pr = operands
                .get(2)
                .filter(|value| value.chars().all(|c| c.is_ascii_digit()));
            if let Some(pr) = pr {
                args.insert("pr".into(), (*pr).to_string());
            }
            // A URL selector names its own repository. Never substitute the
            // hook cwd for an explicit foreign PR URL.
            if let Some(selector) = operands.get(2).filter(|value| value.contains("://")) {
                let url = url::Url::parse(selector).ok()?;
                let parts: Vec<_> = url.path_segments()?.collect();
                if parts.len() != 4 || parts[2] != "pull" || parts[3].parse::<u64>().ok()? == 0 {
                    return None;
                }
                let slug = format!("{}/{}", parts[0], parts[1]);
                args.insert("repo".into(), slug.clone());
                args.insert("pr".into(), parts[3].into());
                repo = Some(slug);
            }
            let mut resolved = Action::unknown();
            resolved.verb = Some(verb.into());
            if let Some(repo) = repo {
                resolved.target = Some(repo);
                resolved.target_class = TargetClass::Repo;
            }
            if !args.is_empty() {
                resolved.args = Some(args);
            }
            Some(resolved)
        }
        "api" => {
            let method = parsed.value(&["-X", "--method"]).unwrap_or_else(|| {
                if parsed
                    .value(&["-f", "-F", "--field", "--raw-field", "--input"])
                    .is_some()
                {
                    "POST"
                } else {
                    "GET"
                }
            });
            if !["POST", "PUT", "PATCH", "DELETE"].contains(&method.to_uppercase().as_str()) {
                return None;
            }
            let path = operands
                .get(1)?
                .trim_start_matches('/')
                .split(['?', '#'])
                .next()?;
            let parts: Vec<_> = path.split('/').collect();
            if parts.first() != Some(&"repos") || parts.len() < 3 {
                return None;
            }
            let repo = format!("{}/{}", parts[1], parts[2]);
            args.insert("repo".into(), repo.clone());
            if parts.get(3) == Some(&"pulls") {
                if let Some(pr) = parts
                    .get(4)
                    .filter(|v| v.chars().all(|c| c.is_ascii_digit()))
                {
                    args.insert("pr".into(), (*pr).into());
                }
            }
            Some(action(&method.to_lowercase(), &repo, args))
        }
        _ => None,
    }
}

fn seed(words: &[&str]) -> Option<Action> {
    let parsed = options::parse(
        words,
        &[
            "--quipu",
            "--graph",
            "--actor",
            "--session",
            "--model",
            "--harness",
            "--agent-name",
            "--type",
            "--priority",
            "--assignee",
            "--title",
            "--description",
            "--description-file",
            "--notes",
            "--notes-file",
            "--file",
            "--reason",
            "--reason-file",
            "--if-revision",
            "--status",
            "--id",
        ],
        &[
            "--json",
            "--result-json",
            "--replace-text",
            "--dry-run",
            "--quiet",
            "-q",
        ],
    )?;
    let words = &parsed.operands;
    let (verb, at) = match words.first().copied()? {
        "create" => ("create", 1),
        "update" => ("update", 1),
        "close" => ("close", 1),
        "comments" if words.get(1) == Some(&"add") => ("comment", 2),
        _ => return None,
    };
    let item = if verb == "create" {
        let Some(item) = parsed.value(&["--id"]) else {
            let mut resolved = Action::unknown();
            resolved.verb = Some(verb.into());
            return Some(resolved);
        };
        item
    } else {
        *words.get(at)?
    };
    // A create title is not an item identifier. This arm abstains until an
    // explicit identifier exists rather than spooling the title as a target.
    if !item.contains('-')
        || !item
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-._".contains(c))
    {
        return None;
    }
    let mut args = BTreeMap::new();
    args.insert("item".into(), item.into());
    let mut resolved = action(verb, item, args);
    resolved.target_class = TargetClass::Item;
    Some(resolved)
}

fn ssh(words: &[&str]) -> Option<Action> {
    let mut index = 0;
    while let Some(word) = words.get(index) {
        if *word == "--" {
            index += 1;
            break;
        }
        if !word.starts_with('-') {
            break;
        }
        // OpenSSH options whose next argument is data, never the destination.
        if [
            "-B", "-b", "-c", "-D", "-E", "-e", "-F", "-I", "-i", "-J", "-L", "-l", "-m", "-O",
            "-o", "-p", "-Q", "-R", "-S", "-W", "-w",
        ]
        .contains(word)
        {
            words.get(index + 1)?;
            index += 2;
        } else if word.len() > 2
            || [
                "-4", "-6", "-A", "-a", "-C", "-f", "-G", "-g", "-K", "-k", "-M", "-N", "-n", "-q",
                "-s", "-T", "-t", "-V", "-v", "-X", "-x", "-Y", "-y",
            ]
            .contains(word)
        {
            index += 1;
        } else {
            return None;
        }
    }
    let host = words.get(index)?.rsplit('@').next()?;
    if host.is_empty()
        || !host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || ".-_".contains(c))
    {
        return None;
    }
    Some(Action::new("ssh", host, TargetClass::Host))
}

pub(super) fn http(program: &str, words: &[&str], endpoint: Option<&str>) -> Option<Action> {
    let mut valued = vec![
        "-X",
        "--request",
        "-H",
        "--header",
        "-d",
        "--data",
        "--data-raw",
        "--data-binary",
        "--json",
        "--cacert",
        "--cert",
        "--key",
        "--max-time",
        "--connect-timeout",
        "-o",
        "--output",
        "-u",
        "--user",
    ];
    let mut switches = vec![
        "-s",
        "-S",
        "-sS",
        "--silent",
        "--show-error",
        "-f",
        "--fail",
        "--fail-with-body",
        "-L",
        "--location",
        "-i",
        "--include",
        "--compressed",
    ];
    // curl takes a body after --json; HTTPie uses it as a mode switch.
    if program != "curl" {
        valued.retain(|flag| *flag != "--json");
        switches.extend(["--json", "-j"]);
    }
    let parsed = options::parse(words, &valued, &switches)?;
    let url = parsed
        .operands
        .iter()
        .find_map(|word| url::Url::parse(word).ok())?;
    // Only the deployment's configured Quipu endpoint is evidence of a Quipu
    // request; a random server with a similarly named path is not one.
    let endpoint = url::Url::parse(endpoint?).ok()?;
    if url.origin() != endpoint.origin() || !url.username().is_empty() || url.password().is_some() {
        return None;
    }
    let path = url.path();
    if ![
        "/update",
        "/episode",
        "/knot",
        "/set",
        "/retract",
        "/graph/create",
        "/graph/delete",
    ]
    .contains(&path)
    {
        return None;
    }
    let explicit = if program == "curl" {
        parsed.value(&["-X", "--request"]).map(str::to_string)
    } else {
        parsed
            .operands
            .iter()
            .find(|w| ["POST", "PUT", "PATCH", "DELETE", "GET", "HEAD"].contains(w))
            .map(|w| (*w).to_string())
    };
    let body = parsed
        .value(&["-d", "--data", "--data-raw", "--data-binary", "--json"])
        .map(str::to_string);
    let http_fields = program != "curl"
        && parsed.operands.iter().any(|word| {
            word.split_once('=').is_some_and(|(key, value)| {
                !key.is_empty()
                    && key
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || "_-".contains(c))
                    && !value.starts_with('=')
            })
        });
    let method = explicit.unwrap_or_else(|| {
        if body.is_some() || http_fields {
            "POST"
        } else {
            "GET"
        }
        .into()
    });
    if !["POST", "PUT", "PATCH", "DELETE"].contains(&method.to_uppercase().as_str()) {
        return None;
    }
    let mut resolved = Action::unknown();
    resolved.verb = Some(method.to_lowercase());
    let mut args = BTreeMap::new();
    // No query strings, usernames, authorization flags or arbitrary payloads.
    args.insert("endpoint".into(), path.into());
    if let Some(graph) = body
        .and_then(|body| serde_json::from_str::<serde_json::Value>(&body).ok())
        .and_then(|value| {
            value
                .get("graph")
                .and_then(|v| v.as_str())
                .map(str::to_string)
        })
        .or_else(|| {
            parsed
                .operands
                .iter()
                .find_map(|word| word.strip_prefix("graph=").map(str::to_string))
        })
    {
        if url::Url::parse(&graph).is_ok() {
            resolved.target = Some(graph.clone());
            resolved.target_class = TargetClass::Graph;
            args.insert("graph".into(), graph);
        }
    }
    resolved.args = Some(args);
    Some(resolved)
}
