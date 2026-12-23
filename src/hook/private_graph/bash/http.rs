//! Parse HTTP client options without opening files until the target matches.
use super::super::{evaluate, route, unknown};
use super::{combine, Command, Files, Mode, Outcome, Payload, PrivatePolicy, Url};

#[derive(Default)]
struct Request<'a> {
    urls: Vec<&'a str>,
    data: Vec<(&'a str, &'a str)>,
    query: Vec<&'a str>,
    posting: bool,
    config: bool,
}

fn short(arg: &str) -> (&str, Option<&str>) {
    // The first option taking an operand terminates the cluster.
    for (i, ch) in arg.char_indices().skip(1) {
        if "AbcCdeEFHKmouUQrtTwxyzXDY".contains(ch) {
            let rest = &arg[i + 1..];
            return (&arg[i..=i], (!rest.is_empty()).then_some(rest));
        }
    }
    ("", None)
}

fn parse(args: &[String], wget: bool) -> Request<'_> {
    let mut req = Request::default();
    let mut words = args.iter().map(String::as_str);
    while let Some(arg) = words.next() {
        if arg == "--" {
            req.urls.extend(words);
            break;
        }
        if !arg.starts_with('-') {
            req.urls.push(arg);
            continue;
        }
        let (flag, attached) = if !wget && !arg.starts_with("--") {
            short(arg)
        } else {
            arg.split_once('=')
                .map_or((arg, None), |(k, v)| (k, Some(v)))
        };
        let mut value = || attached.or_else(|| words.next()).unwrap_or_default();
        match flag {
            "d" | "--data" | "--data-binary" | "--data-ascii" | "--data-raw"
            | "--data-urlencode" | "--json" | "T" | "--upload-file" | "F" | "--form"
            | "--form-string" | "--post-data" | "--post-file" | "--body-data" | "--body-file" => {
                req.data.push((flag, value()))
            }
            "--url-query" => req.query.push(value()),
            "--url" => req.urls.push(value()),
            "K" | "--config" => {
                req.config = true;
                value();
            }
            "X" | "--request" | "--method" => {
                req.posting = matches!(
                    value().to_ascii_uppercase().as_str(),
                    "POST" | "PUT" | "PATCH"
                );
            }
            "--header" | "--output" | "--user" | "--user-agent" | "--cookie" | "--proxy"
            | "--connect-timeout" | "--max-time" | "--retry" | "--referer" | "--resolve"
            | "--cacert" | "--cert" | "-O" | "-o" => {
                value();
            }
            other if other.len() == 1 => {
                value();
            }
            _ => {}
        }
    }
    req
}

fn dynamic(cmd: &Command, value: &str) -> bool {
    value.contains(['$', '\x60']) && cmd.dynamic_words.iter().any(|word| word.ends_with(value))
}

fn posted(req: &Request<'_>, cmd: &Command, files: &mut Files<'_>) -> Payload {
    if req.config {
        return Err("unreadable client config");
    }
    if req.posting && req.data.iter().all(|(_, value)| value.is_empty()) {
        return Err("missing posted body");
    }
    let mut body = String::new();
    for &(flag, value) in &req.data {
        if dynamic(cmd, value) {
            return Err("unresolved payload");
        }
        let file = match flag {
            "--data-raw" | "--form-string" | "--post-data" | "--body-data" => None,
            "T" | "--upload-file" | "--post-file" | "--body-file" => Some(value),
            "F" | "--form" => value
                .split_once('=')
                .and_then(|(_, v)| v.strip_prefix(['@', '<']))
                .map(|v| v.split(';').next().unwrap_or_default()),
            "--data-urlencode" => value
                .split_once('@')
                .filter(|(k, _)| !k.contains('='))
                .map(|(_, v)| v),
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

fn destination(req: &Request<'_>, url: &Url, cmd: &Command, files: &mut Files<'_>) -> Payload {
    let mut query = url.query().unwrap_or_default().to_string();
    for value in &req.query {
        if dynamic(cmd, value) {
            return Err("unresolved URL query");
        }
        query.push('&');
        if let Some(path) = value.strip_prefix('@') {
            query.push_str(&files.read(path)?);
        } else {
            query.push_str(value.trim_start_matches('+'));
        }
    }
    Ok(url::form_urlencoded::parse(query.as_bytes())
        .filter(|(key, _)| matches!(key.as_ref(), "graph" | "using-graph-uri" | "destination"))
        .map(|(_, v)| v.into_owned())
        .collect::<Vec<_>>()
        .join(" "))
}

fn request(
    req: &Request<'_>,
    cmd: &Command,
    rules: &[PrivatePolicy],
    mode: Mode,
    files: &mut Files<'_>,
) -> Outcome {
    let mut result = if req.config && req.urls.is_empty() {
        unknown("unreadable client config")
    } else {
        Outcome::Allow
    };
    let mut body = None;
    for raw in &req.urls {
        let url = if raw.contains("://") {
            Url::parse(raw)
        } else {
            Url::parse(&format!("http://{raw}"))
        };
        let unresolved = dynamic(cmd, raw);
        let Ok(url) = url else {
            if unresolved {
                result = combine(result, unknown("unresolved destination"))
            }
            continue;
        };
        let origin = url.origin().ascii_serialization();
        if !rules.iter().any(|r| r.origins.contains(&origin)) {
            if unresolved && origin.contains(['$', '\x60']) {
                result = combine(result, unknown("unresolved destination"))
            }
            continue;
        }
        let Some(op) = route(url.path()) else {
            if unresolved && url.path().contains(['$', '\x60']) {
                result = combine(result, unknown("unresolved destination"))
            }
            continue;
        };
        let text = body.get_or_insert_with(|| posted(req, cmd, files));
        let decorated;
        let dest = if unresolved && url.query().is_some_and(|q| q.contains(['$', '\x60'])) {
            Err("unresolved URL query")
        } else {
            destination(req, &url, cmd, files)
        };
        let payload = match (text.as_deref(), dest) {
            (Err(reason), _) => Err(*reason),
            (_, Err(reason)) => Err(reason),
            (Ok(text), Ok(dest)) if dest.is_empty() => Ok(text),
            (Ok(text), Ok(dest)) => {
                decorated = if op == "update" {
                    serde_json::json!({"update":text,"destination":dest}).to_string()
                } else {
                    format!("{dest} {text}")
                };
                Ok(decorated.as_str())
            }
        };
        result = combine(result, evaluate(rules, mode, Some(&origin), &op, payload));
    }
    result
}

pub(super) fn check(
    cmd: &Command,
    args: &[String],
    wget: bool,
    rules: &[PrivatePolicy],
    mode: Mode,
    files: &mut Files<'_>,
) -> Outcome {
    args.split(|a| !wget && matches!(a.as_str(), "--next" | "-:"))
        .fold(Outcome::Allow, |acc, part| {
            combine(acc, request(&parse(part, wget), cmd, rules, mode, files))
        })
}
