//! What a program does with its arguments, as far as the text says: the files
//! it writes, and whether it clearly only reads. When it is not clear, the
//! answer is always that it may write.

use crate::shell_command::PathWord;

/// Options and operands of one command line.
struct Parsed {
    options: Vec<(String, Option<PathWord>)>,
    operands: Vec<PathWord>,
}

impl Parsed {
    /// `short` and `long` name the options that take a value. Short options
    /// can be joined, and the rest of the word is then the value.
    fn new(args: &[PathWord], short: &str, long: &[&str]) -> Self {
        let mut parsed = Self {
            options: Vec::new(),
            operands: Vec::new(),
        };
        let mut args = args.iter();
        while let Some(word) = args.next() {
            // An unknown word keeps its place as an operand.
            let text = word.text(Some("~")).unwrap_or_default();
            if text == "--" {
                parsed.operands.extend(args.cloned());
                break;
            }
            if text.starts_with("--") {
                let (name, attached) = text.split_once('=').unwrap_or((&text, ""));
                let value = if attached.is_empty() && long.contains(&name) {
                    args.next().cloned()
                } else {
                    word.after(&format!("{name}="))
                };
                parsed.options.push((name.to_string(), value));
            } else if text.len() > 1 && text.starts_with('-') {
                for (at, flag) in text.char_indices().skip(1) {
                    let rest = &text[at + flag.len_utf8()..];
                    let valued = short.contains(flag);
                    let value = match (valued, rest) {
                        (true, "") => args.next().cloned(),
                        (true, rest) => word.after(&text[..text.len() - rest.len()]),
                        _ => None,
                    };
                    parsed.options.push((format!("-{flag}"), value));
                    // What follows `sed -i` is a suffix, not more options.
                    if valued || flag == 'i' {
                        break;
                    }
                }
            } else {
                parsed.operands.push(word.clone());
            }
        }
        parsed
    }

    fn has(&self, names: &[&str]) -> bool {
        self.options
            .iter()
            .any(|(n, _)| names.contains(&n.as_str()))
    }

    fn value(&self, names: &[&str]) -> Option<&PathWord> {
        let mut options = self.options.iter().rev();
        options.find_map(|(n, value)| value.as_ref().filter(|_| names.contains(&n.as_str())))
    }
}

/// The files `program` writes, for the programs whose arguments say so.
/// `None` for any other program. A list that is empty was not understood.
pub(super) fn written_files(program: &str, args: &[PathWord]) -> Option<Vec<PathWord>> {
    match program {
        "tee" => Some(Parsed::new(args, "", &[]).operands),
        "sed" => {
            let parsed = Parsed::new(args, "efl", &["--expression", "--file", "--line-length"]);
            if !parsed.has(&["-i", "--in-place"]) {
                return None;
            }
            let script = parsed.has(&["-e", "-f", "--expression", "--file"]);
            let mut files = parsed.operands;
            // BSD sed takes the suffix as its own, usually empty, word.
            files.retain(|file| file.text(None).as_deref() != Some(""));
            Some(files.into_iter().skip(usize::from(!script)).collect())
        }
        "cp" | "mv" | "install" => {
            let short = if program == "install" { "Stmog" } else { "St" };
            let long = [
                "--target-directory",
                "--suffix",
                "--mode",
                "--owner",
                "--group",
            ];
            let mut parsed = Parsed::new(args, short, &long);
            if program == "install" && parsed.has(&["-d", "--directory"]) {
                return Some(parsed.operands);
            }
            let target = parsed.value(&["-t", "--target-directory"]).cloned();
            let target = match target {
                Some(target) => target,
                None if parsed.operands.len() > 1 => parsed.operands.pop()?,
                None => return Some(Vec::new()),
            };
            // Moving a file away changes the place it came from.
            let mut written = if program == "mv" {
                parsed.operands
            } else {
                Vec::new()
            };
            written.push(target);
            Some(written)
        }
        _ => None,
    }
}

/// Whether `program` clearly changes no file.
pub(super) fn only_reads(program: &str, args: &[PathWord]) -> bool {
    let none = |bad: fn(&str) -> bool| {
        args.iter()
            .all(|arg| arg.text(Some("~")).is_none_or(|text| !bad(&text)))
    };
    let all_known = args.iter().all(PathWord::is_known);
    match program {
        ":" | "true" | "false" | "echo" | "printf" | "pwd" | "exit" | "sleep" | "test" | "ls"
        | "cat" | "head" | "tail" | "wc" | "grep" | "egrep" | "fgrep" | "stat" | "du" | "df"
        | "diff" | "cmp" | "cut" | "tr" | "jq" | "basename" | "dirname" | "realpath"
        | "readlink" | "which" | "type" | "date" | "seq" | "nl" | "md5sum" | "sha256sum" => true,
        "rg" => none(|arg| arg.starts_with("--pre")),
        "sort" => all_known && none(|arg| arg.starts_with('-') && arg.contains(['o', 'T'])),
        "find" => {
            all_known
                && none(|arg| {
                    ["-exec", "-ok", "-delete", "-fprint", "-fls"]
                        .iter()
                        .any(|action| arg.starts_with(action))
                })
        }
        // Only the form that prints lines by number; a script can write.
        "sed" => {
            let parsed = Parsed::new(args, "", &[]);
            let script = parsed.operands.first().and_then(|word| word.text(None));
            parsed.options.iter().all(|(name, _)| name == "-n")
                && script.is_some_and(|script| {
                    let mut chars = script.chars();
                    chars.all(|c| c.is_ascii_digit() || ",;$p ".contains(c))
                })
        }
        _ => false,
    }
}

/// Whether a git command, given from its subcommand on, clearly changes
/// neither files nor commits.
pub(super) fn git_only_reads(args: &[PathWord]) -> bool {
    let texts: Option<Vec<String>> = args.iter().map(|arg| arg.text(Some("~"))).collect();
    let Some(texts) = texts else {
        return false;
    };
    let words: Vec<&str> = texts.iter().map(String::as_str).collect();
    let Some((subcommand, rest)) = words.split_first() else {
        return false;
    };
    let writes = |arg: &&str| {
        ["--output", "--ext-diff", "--open-files-in-pager", "-O"]
            .iter()
            .any(|option| arg.starts_with(option))
    };
    if rest.iter().any(writes) {
        return false;
    }
    match *subcommand {
        "status" | "log" | "show" | "diff" | "rev-parse" | "rev-list" | "ls-files" | "ls-tree"
        | "ls-remote" | "cat-file" | "blame" | "grep" | "describe" | "shortlog" | "merge-base"
        | "name-rev" | "for-each-ref" | "show-ref" | "check-ignore" | "count-objects"
        | "version" => true,
        "branch" => rest.iter().all(|arg| {
            [
                "--show-current",
                "--all",
                "--remotes",
                "-a",
                "-r",
                "-v",
                "-vv",
                "-av",
                "-avv",
            ]
            .contains(arg)
        }),
        "remote" => matches!(rest, [] | ["-v" | "--verbose"] | ["get-url", ..]),
        "stash" => matches!(rest, ["list" | "show", ..]),
        "worktree" => matches!(rest, ["list", ..]),
        _ => false,
    }
}
