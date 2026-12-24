//! Tell the data that an ingest command posts from the values of its options.
use super::{Command, Files, Path, Payload};

const UNRESOLVED: &str = "unresolved payload";

/// What a command posts, each part apart so that JSON stays readable, and the
/// first reason why the rest is unknown.
#[derive(Default)]
pub(super) struct Posted {
    pub parts: Vec<String>,
    pub fault: Option<&'static str>,
}

impl Posted {
    /// Keep the content. True when some could be read.
    fn add(&mut self, part: Payload) -> bool {
        match part {
            Ok(text) => {
                let some = !text.is_empty();
                self.parts.push(text);
                some
            }
            Err(reason) => {
                self.fault.get_or_insert(reason);
                false
            }
        }
    }
}

/// The value that an option of the ingest script takes.
enum Value {
    /// Not posted from a file. Its text can still name a graph.
    Text,
    /// The posted file, or `-` for standard input.
    Data,
    /// A directory that holds a prepared request.
    Journal,
}

fn option(name: &str) -> Option<Value> {
    Some(match name {
        "--task"
        | "--client"
        | "--assert-distinct"
        | "--distinct-reason"
        | "--distinct-reasons"
        | "--directive-traceability-due-at"
        | "--graph"
        | "-g"
        | "--reason-file"
        | "--retracted-result"
        | "--update"
        | "--sparql"
        | "--data" => Value::Text,
        "--turtle" | "--file" | "-f" => Value::Data,
        "--recover" | "--reconcile" => Value::Journal,
        _ => return None,
    })
}

/// Everything redirected to standard input. Empty when nothing visible is.
fn stdin(cmd: &Command, files: &mut Files<'_>) -> Vec<Payload> {
    let mut input = Vec::from_iter(cmd.heredoc.clone().map(Ok));
    if let Some(path) = &cmd.input.file {
        input.push(match path.text(None).as_deref() {
            None => Err(UNRESOLVED),
            Some("/dev/null") => Ok(String::new()),
            Some(path) => files.read(path),
        });
    }
    input
}

/// `None` when the command posts nothing at all. `dynamic` recognizes a word
/// that holds an expansion.
pub(super) fn script(
    args: &[&str],
    dynamic: impl Fn(&str) -> bool,
    cmd: &Command,
    files: &mut Files<'_>,
) -> Option<Posted> {
    let mut posted = Posted::default();
    if args.iter().any(|arg| dynamic(arg)) {
        posted.fault = Some(UNRESOLVED);
    }
    let root = files.root;
    let input = stdin(cmd, files);
    let visible = !input.is_empty();
    // Some posted data could be read.
    let mut readable = false;
    for part in input {
        readable |= posted.add(part);
    }
    let mut data = |path: &str| match path {
        "-" if visible => Ok(String::new()),
        "-" => Err("unreadable stdin"),
        _ => files.read(path),
    };
    let mut not_a_file = false;
    let mut after_unknown = false;
    let mut options = true;
    let mut args = args.iter().copied();
    while let Some(arg) = args.next() {
        let loose = std::mem::take(&mut after_unknown);
        if options && arg == "--" {
            options = false;
        } else if options && arg.starts_with('-') && arg != "-" {
            let (name, attached) = arg
                .split_once('=')
                .map_or((arg, None), |(name, value)| (name, Some(value)));
            if matches!(name, "--help" | "--version" | "--survey-conventions") {
                return None;
            }
            let Some(kind) = option(name) else {
                posted.parts.push(arg.to_owned());
                after_unknown = attached.is_none();
                if let Some(path) = attached.filter(|path| root.join(path).is_file()) {
                    readable |= posted.add(data(path));
                }
                continue;
            };
            let Some(value) = attached.or_else(|| args.next()) else {
                posted.add(Err("missing option value"));
                continue;
            };
            match kind {
                Value::Text => posted.parts.push(value.to_owned()),
                Value::Data => readable |= posted.add(data(value)),
                Value::Journal => {
                    readable |= posted.add(journal(root, value).and_then(|path| data(&path)));
                }
            }
        } else if arg.starts_with('{') || arg.starts_with("urn:") {
            posted.parts.push(arg.to_owned());
        } else if loose && arg != "-" && !root.join(arg).is_file() {
            // It may be the value of that option or a posted file.
            posted.parts.push(arg.to_owned());
            not_a_file = true;
        } else {
            readable |= posted.add(data(arg));
        }
    }
    if not_a_file && !readable {
        posted.add(Err("unreadable posted file"));
    }
    Some(posted)
}

/// The path of the prepared request in a journal: its only entry, a regular
/// file. With any other content, which bytes are sent is not visible here.
fn journal(root: &Path, directory: &str) -> Payload {
    let bad = "unreadable journal";
    let directory = Path::new(directory);
    let mut entries = std::fs::read_dir(root.join(directory)).map_err(|_| bad)?;
    let (Some(Ok(only)), None) = (entries.next(), entries.next()) else {
        return Err(bad);
    };
    if !only.file_type().is_ok_and(|kind| kind.is_file()) {
        return Err(bad);
    }
    let path = directory.join(only.file_name()).into_os_string();
    path.into_string().map_err(|_| bad)
}

/// The payload of the remote command line client.
pub(super) fn client(
    args: &[&str],
    dynamic: impl Fn(&str) -> bool,
    cmd: &Command,
    files: &mut Files<'_>,
    op: &str,
) -> Posted {
    let mut posted = Posted::default();
    let body = if args.iter().any(|arg| dynamic(arg)) {
        Err(UNRESOLVED)
    } else {
        joined(args, cmd, files, op)
    };
    posted.add(body);
    posted
}

fn joined(args: &[&str], cmd: &Command, files: &mut Files<'_>, op: &str) -> Payload {
    let input = stdin(cmd, files);
    let mut parts = Vec::new();
    let mut args = args.iter().copied();
    while let Some(arg) = args.next() {
        let value = match arg {
            "-" if input.is_empty() => return Err("unreadable stdin"),
            "-" => continue,
            "--file" | "-f" => files.read(args.next().ok_or("missing file")?)?,
            "--graph" | "--update" | "--sparql" | "--data" | "-g" => {
                args.next().ok_or("missing option value")?.to_owned()
            }
            _ if arg.starts_with("--file=") => files.read(&arg[7..])?,
            _ if arg.starts_with('-') || op == "update" || !files.root.join(arg).is_file() => {
                arg.to_owned()
            }
            _ => files.read(arg)?,
        };
        parts.push(value);
    }
    for part in input {
        parts.push(part?);
    }
    Ok(parts.join("\n"))
}
