//! Bind each payload to its own command. No shell evaluation or network I/O.
use super::{Mode, Outcome, Path, PrivatePolicy};
use crate::shell_command::Command;
use std::io::Read;
use url::Url;

const FILE_LIMIT: usize = 8;
const BYTE_LIMIT: u64 = 1_048_576;
type Payload = Result<String, &'static str>;

struct Files<'a> {
    root: &'a Path,
    count: usize,
}
impl Files<'_> {
    fn read(&mut self, path: &str) -> Payload {
        self.count += 1;
        if self.count > FILE_LIMIT {
            return Err("8-file limit exceeded");
        }
        let path = self.root.join(path);
        let bad = "unreadable posted file";
        if !path.is_file() {
            return Err(bad);
        }
        let mut bytes = Vec::new();
        std::fs::File::open(path)
            .map_err(|_| bad)?
            .take(BYTE_LIMIT + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| bad)?;
        if bytes.len() as u64 > BYTE_LIMIT {
            return Err("1 MiB file limit exceeded");
        }
        String::from_utf8(bytes).map_err(|_| bad)
    }
}

fn basename(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or_default()
}

pub(super) fn evaluate(command: &str, root: &Path, rules: &[PrivatePolicy], mode: Mode) -> Outcome {
    if mode == Mode::Off || rules.is_empty() {
        return Outcome::Allow;
    }
    let parsed = crate::shell_command::parse(command);
    let mut files = Files { root, count: 0 };
    let mut result = if parsed.incomplete {
        super::unknown("incomplete shell syntax")
    } else {
        Outcome::Allow
    };
    for cmd in &parsed.commands {
        let Some((program, args)) = cmd.words.split_first() else {
            continue;
        };
        let program = basename(program);
        let outcome = if program == "curl" {
            curl(cmd, args, rules, mode, &mut files)
        } else {
            let script = if matches!(program, "python" | "python3" | "uv") {
                args.iter()
                    .position(|a| !a.starts_with('-') && a != "run")
                    .map(|i| (basename(&args[i]), &args[i + 1..]))
            } else {
                Some((program, args))
            };
            let Some((name, args)) = script else { continue };
            if !matches!(name, "ingest-episode.py" | "graph-extract")
                || args.iter().any(|a| a == "--db" || a.starts_with("--db="))
            {
                continue;
            }
            let args = match args.split_first() {
                Some((script, rest))
                    if name == "graph-extract" && basename(script) == "ingest-episode.py" =>
                {
                    rest
                }
                _ => args,
            };
            let origin = args.iter().enumerate().find_map(|(i, arg)| {
                let (flag, attached) = arg
                    .split_once('=')
                    .map_or((arg.as_str(), None), |(k, v)| (k, Some(v)));
                if !matches!(flag, "--server" | "--url" | "--endpoint") {
                    return None;
                }
                let value = attached.or_else(|| args.get(i + 1).map(String::as_str))?;
                Url::parse(value)
                    .ok()
                    .map(|url| url.origin().ascii_serialization())
            });
            if origin
                .as_ref()
                .is_some_and(|o| !rules.iter().any(|r| r.origins.contains(o)))
            {
                continue;
            }
            let body = ingest(args, cmd, &mut files);
            super::evaluate(
                rules,
                mode,
                origin.as_deref(),
                "ingest",
                body.as_deref().map_err(|e| *e),
            )
        };
        result = crate::hook::pre_bash::combine_advisories(result, outcome);
    }
    result
}

fn ingest(args: &[String], cmd: &Command, files: &mut Files<'_>) -> Payload {
    let mut body = cmd.heredoc.clone().unwrap_or_default();
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        if matches!(
            arg.as_str(),
            "--graph" | "--server" | "--endpoint" | "--url"
        ) {
            body.push_str(args.next().ok_or("missing option value")?);
        } else if arg == "-" {
            if cmd.heredoc.is_none() {
                return Err("unreadable stdin");
            }
        } else if let Some(file) = arg.strip_prefix("--file=") {
            body.push_str(&files.read(file)?);
        } else if arg.starts_with('-') || arg.starts_with('{') || arg.starts_with("urn:") {
            body.push_str(arg);
        } else {
            body.push_str(&files.read(arg)?);
        }
        body.push('\n');
    }
    Ok(body)
}

fn target(arg: &str) -> Option<Url> {
    let url = if arg.contains("://") {
        Url::parse(arg)
    } else {
        Url::parse(&format!("http://{arg}"))
    }
    .ok()?;
    let path = url.path().trim_end_matches('/').rsplit('/').next()?;
    matches!(
        path,
        "episode" | "knot" | "update" | "import" | "ingest" | "set" | "events"
    )
    .then_some(url)
}

fn curl(
    cmd: &Command,
    args: &[String],
    rules: &[PrivatePolicy],
    mode: Mode,
    files: &mut Files<'_>,
) -> Outcome {
    let mut targets = Vec::new();
    let mut data = Vec::new();
    let mut args = args.iter().map(String::as_str);
    while let Some(arg) = args.next() {
        let (flag, value) = arg
            .split_once('=')
            .filter(|_| arg.starts_with("--"))
            .map_or((arg, None), |(k, v)| (k, Some(v)));
        match flag {
            "-d" | "--data" | "--data-binary" | "--data-ascii" | "--data-raw"
            | "--data-urlencode" | "--json" | "-T" | "--upload-file" => {
                data.push((flag, value.or_else(|| args.next()).unwrap_or("")));
            }
            "-H" | "--header" | "-o" | "--output" | "-X" | "--request" | "-u" | "--user" | "-A"
            | "--user-agent" => {
                if value.is_none() {
                    args.next();
                }
            }
            "--url" => targets.extend(value.or_else(|| args.next()).and_then(target)),
            _ if arg.starts_with("-d") => data.push(("-d", &arg[2..])),
            _ if !arg.starts_with('-') => targets.extend(target(arg)),
            _ => {}
        }
    }
    targets.retain(|url| {
        rules
            .iter()
            .any(|r| r.origins.contains(&url.origin().ascii_serialization()))
    });
    if targets.is_empty() {
        return Outcome::Allow;
    }
    let body = posted(&data, cmd, files);
    let mut result = Outcome::Allow;
    for url in targets {
        let origin = url.origin().ascii_serialization();
        let op = url
            .path()
            .trim_end_matches('/')
            .rsplit('/')
            .next()
            .unwrap_or_default();
        let destination = url
            .query_pairs()
            .filter(|(k, _)| matches!(k.as_ref(), "graph" | "using-graph-uri" | "destination"))
            .map(|(_, v)| v.into_owned())
            .collect::<Vec<_>>()
            .join(" ");
        let decorated;
        let payload = match &body {
            Err(reason) => Err(*reason),
            Ok(text) if destination.is_empty() => Ok(text.as_str()),
            Ok(text) => {
                decorated = if op == "update" {
                    serde_json::json!({"update":text,"destination":destination}).to_string()
                } else {
                    format!("{destination} {text}")
                };
                Ok(decorated.as_str())
            }
        };
        let outcome = super::evaluate(rules, mode, Some(&origin), op, payload);
        result = crate::hook::pre_bash::combine_advisories(result, outcome);
    }
    result
}

fn posted(data: &[(&str, &str)], cmd: &Command, files: &mut Files<'_>) -> Payload {
    if data.is_empty() {
        return Ok(cmd.heredoc.clone().unwrap_or_default());
    }
    let mut body = String::new();
    for &(flag, value) in data {
        let file = match flag {
            "--data-raw" => None,
            "-T" | "--upload-file" => Some(value),
            _ => value.strip_prefix('@'),
        };
        match file {
            Some("-") => body.push_str(cmd.heredoc.as_deref().ok_or("unreadable stdin")?),
            Some(path) => body.push_str(&files.read(path)?),
            None => body.push_str(value),
        }
    }
    Ok(body)
}
