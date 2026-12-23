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
                req.data.push((flag, value()));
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

fn posted(req: &Request<'_>, cmd: &Command, files: &mut Files<'_>, update: bool) -> Payload {
    if req.config {
        return Err("unreadable client config");
    }
    if req.posting && req.data.iter().all(|(_, value)| value.is_empty()) {
        return Err("missing posted body");
    }
    let mut body = String::new();
    for (index, &(flag, value)) in req.data.iter().enumerate() {
        if update && index > 0 {
            body.push('&');
        }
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
        let contents;
        let part = match file {
            Some("-") => cmd.heredoc.as_deref().ok_or("unreadable stdin")?,
            Some(path) => {
                contents = files.read(path)?;
                &contents
            }
            None => value,
        };
        // curl encodes the value, including literal '+', '%' and '&' in SPARQL.
        if update && flag == "--data-urlencode" {
            let separator = if file.is_some() { '@' } else { '=' };
            if let Some((name, inline)) = value.split_once(separator) {
                if !name.is_empty() {
                    body.push_str(name);
                    body.push('=');
                    let data = if file.is_some() { part } else { inline };
                    body.extend(url::form_urlencoded::byte_serialize(data.as_bytes()));
                    continue;
                }
            }
        }
        body.push_str(part);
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

fn update_body(text: &str, mut destination: String) -> Payload {
    // A raw SPARQL literal or comment can itself contain "&update=".
    let mut source = None;
    if text.split_once('=').is_some_and(|(key, _)| {
        key.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-._%+".contains(&b))
    }) {
        let fields = url::form_urlencoded::parse(text.as_bytes());
        if fields.clone().any(|(key, _)| key == "update") {
            for (key, value) in fields {
                if key == "update" {
                    if source.replace(value).is_some() {
                        return Err("ambiguous update fields");
                    }
                } else {
                    destination.push(' ');
                    destination.push_str(&key);
                    destination.push('=');
                    destination.push_str(&value);
                }
            }
        }
    }
    if source.is_none() && destination.is_empty() {
        return Ok(text.to_owned());
    }
    let update = source.as_deref().unwrap_or(text);
    Ok(serde_json::json!({"update":update,"destination":destination}).to_string())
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
    let mut bodies = [None, None];
    for raw in &req.urls {
        let url = if raw.contains("://") {
            Url::parse(raw)
        } else {
            Url::parse(&format!("http://{raw}"))
        };
        let unresolved = dynamic(cmd, raw);
        let Ok(url) = url else {
            if unresolved {
                result = combine(result, unknown("unresolved destination"));
            }
            continue;
        };
        let origin = url.origin().ascii_serialization();
        if !rules.iter().any(|r| r.origins.contains(&origin)) {
            if unresolved && origin.contains(['$', '\x60']) {
                result = combine(result, unknown("unresolved destination"));
            }
            continue;
        }
        let Some(op) = route(url.path()) else {
            if unresolved && url.path().contains(['$', '\x60']) {
                result = combine(result, unknown("unresolved destination"));
            }
            continue;
        };
        let update = op == "update";
        let text =
            bodies[usize::from(update)].get_or_insert_with(|| posted(req, cmd, files, update));
        let dest = if unresolved && url.query().is_some_and(|q| q.contains(['$', '\x60'])) {
            Err("unresolved URL query")
        } else {
            destination(req, &url, cmd, files)
        };
        let payload = match (text.as_deref(), dest) {
            (Err(reason), _) => Err(*reason),
            (_, Err(reason)) => Err(reason),
            (Ok(text), Ok(dest)) if update => update_body(text, dest),
            (Ok(text), Ok(dest)) if dest.is_empty() => Ok(text.to_owned()),
            (Ok(text), Ok(dest)) => Ok(format!("{dest} {text}")),
        };
        let payload = match &payload {
            Ok(body) => Ok(body.as_str()),
            Err(reason) => Err(*reason),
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
