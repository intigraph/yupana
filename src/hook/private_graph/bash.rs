//! Bind each payload to its own command. No shell evaluation or network I/O.
use super::{Mode, Outcome, Path, PrivatePolicy};
use crate::hook::pre_bash::combine_advisories as combine;
use crate::shell_command::Command;
use std::io::Read;
use url::Url;

mod http;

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
    let mut result = Outcome::Allow;
    for cmd in &parsed.commands {
        let Some((program, args)) = cmd.words.split_first() else {
            continue;
        };
        let program = basename(program);
        let outcome = match program {
            "curl" | "wget" => http::check(cmd, args, program == "wget", rules, mode, &mut files),
            "python" | "python3" | "node" => match inline_source(program, args, cmd) {
                Some(text) => inline(text, rules, mode),
                None => client(program, args, cmd, rules, mode, &mut files),
            },
            _ => client(program, args, cmd, rules, mode, &mut files),
        };
        result = combine(result, outcome);
    }
    result
}

fn inline_source<'a>(program: &str, args: &'a [String], cmd: &'a Command) -> Option<&'a str> {
    let flag = if program == "node" { "-e" } else { "-c" };
    if let Some(pair) = args.windows(2).find(|pair| pair[0] == flag) {
        return Some(&pair[1]);
    }
    if program != "node" && args.iter().all(|arg| arg.starts_with('-')) {
        return cmd.heredoc.as_deref();
    }
    None
}

// Inline programs are evidence only. Do not run an interpreter or resolve variables.
fn inline(text: &str, rules: &[PrivatePolicy], mode: Mode) -> Outcome {
    use regex::Regex;
    use std::sync::LazyLock;
    static URL: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#"(?i)https?://[^\s'"\x60)]+"#).unwrap());
    static PATH: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"/[a-zA-Z_]+(?:/[a-zA-Z_]+)*").unwrap());
    static REMOVE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)\b(clear|drop|delete)\b").unwrap());
    static WRITE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)\b(insert|load|add|copy|move)\b").unwrap());
    let removal = REMOVE.is_match(text) && !WRITE.is_match(text);
    if !PATH
        .find_iter(text)
        .filter_map(|p| super::route(p.as_str()))
        .any(|op| op != "update" || !removal)
    {
        return Outcome::Allow;
    }
    let origins = URL
        .find_iter(text)
        .filter_map(|m| Url::parse(m.as_str()).ok())
        .map(|url| url.origin().ascii_serialization())
        .collect::<std::collections::BTreeSet<_>>();
    let mut result = Outcome::Allow;
    for origin in origins {
        result = combine(
            result,
            super::evaluate(rules, mode, Some(&origin), "inline", Ok(text)),
        );
    }
    result
}

fn client(
    program: &str,
    args: &[String],
    cmd: &Command,
    rules: &[PrivatePolicy],
    mode: Mode,
    files: &mut Files<'_>,
) -> Outcome {
    let (name, args) = if matches!(program, "python" | "python3" | "uv") {
        let Some(i) = args.iter().position(|a| !a.starts_with('-') && a != "run") else {
            return Outcome::Allow;
        };
        (basename(&args[i]), &args[i + 1..])
    } else {
        (program, args)
    };
    let cli = matches!(name, "quipu" | "qp");
    if (!cli && !matches!(name, "ingest-episode.py" | "graph-extract"))
        || args.iter().any(|a| a == "--db" || a.starts_with("--db="))
    {
        return Outcome::Allow;
    }
    let mut words = args.iter();
    let mut origin = None;
    let mut operands = Vec::new();
    while let Some(word) = words.next() {
        let (key, attached) = word
            .split_once('=')
            .map_or((word.as_str(), None), |(k, v)| (k, Some(v)));
        if matches!(key, "--server" | "--endpoint" | "--url") {
            let Some(value) = attached.or_else(|| words.next().map(String::as_str)) else {
                return super::unknown("missing destination");
            };
            let Ok(url) = Url::parse(value) else {
                return super::unknown("unresolved destination");
            };
            let target = url.origin().ascii_serialization();
            if target.contains(['$', '\x60']) {
                return super::unknown("unresolved destination");
            }
            if !rules.iter().any(|r| r.origins.contains(&target)) {
                return Outcome::Allow;
            }
            origin = Some(target);
        } else {
            operands.push(word.as_str());
        }
    }
    let mut args = operands.as_slice();
    let op = if cli {
        if origin.is_none() {
            return Outcome::Allow;
        }
        let Some(index) = args.iter().position(|a| !a.starts_with('-')) else {
            return Outcome::Allow;
        };
        let Some(op) = super::operation(args[index]) else {
            return Outcome::Allow;
        };
        args = &args[index + 1..];
        op
    } else {
        if name == "graph-extract"
            && args
                .first()
                .is_some_and(|a| basename(a) == "ingest-episode.py")
        {
            args = &args[1..];
        }
        "ingest"
    };
    let body = if args
        .iter()
        .any(|arg| cmd.dynamic_words.iter().any(|word| word.as_str() == *arg))
    {
        Err("unresolved payload")
    } else {
        ingest(args, cmd, files, cli, op)
    };
    super::evaluate(
        rules,
        mode,
        origin.as_deref(),
        op,
        body.as_deref().map_err(|e| *e),
    )
}

fn ingest(args: &[&str], cmd: &Command, files: &mut Files<'_>, cli: bool, op: &str) -> Payload {
    let mut parts = Vec::new();
    let mut args = args.iter().copied();
    while let Some(arg) = args.next() {
        let value = match arg {
            "-" => cmd.heredoc.clone().ok_or("unreadable stdin")?,
            "--file" | "-f" => files.read(args.next().ok_or("missing file")?)?,
            "--graph" | "--update" | "--sparql" | "--data" | "-g" => {
                args.next().ok_or("missing option value")?.to_owned()
            }
            _ if arg.starts_with("--file=") => files.read(&arg[7..])?,
            _ if arg.starts_with('-') || arg.starts_with('{') || arg.starts_with("urn:") => {
                arg.to_owned()
            }
            _ if cli && (op == "update" || !files.root.join(arg).is_file()) => arg.to_owned(),
            _ => files.read(arg)?,
        };
        parts.push(value);
    }
    if let Some(body) = &cmd.heredoc {
        if !parts.contains(body) {
            parts.push(body.clone());
        }
    }
    Ok(parts.join("\n"))
}
