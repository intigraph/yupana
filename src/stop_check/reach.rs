//! Which directories and files one shell command reaches by path.
//!
//! Read from the command's text with the shared shell parser. Nothing is run
//! and nothing is guessed: a path that depends on a variable other than
//! `HOME`, a substitution or a glob is counted and left out.

use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};

use super::programs;
use crate::shell_command::{self, Command, EffectKind, PathWord};

/// What one command reaches.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Reached {
    /// Existing directories, and files the command writes. True when the
    /// command clearly only reads there.
    pub places: BTreeMap<PathBuf, bool>,
    /// Paths whose value the text does not say.
    pub unresolved: u64,
}

/// `base` is the directory the call starts in; it is always a place.
pub(super) fn read(source: &str, base: &Path, home: Option<&str>) -> Reached {
    let parsed = shell_command::parse(source);
    let mut walk = Walk {
        home,
        // A command that was not read whole may do anything anywhere.
        clear: !parsed.partial && parsed.unresolved.is_empty(),
        places: BTreeMap::from([(base.to_path_buf(), true)]),
        unresolved: 0,
        shells: BTreeMap::from([(Vec::new(), Shell::at(base))]),
    };
    if !walk.clear {
        walk.mark(base, false);
    }
    let mut effects = parsed.effects.iter().peekable();
    for (index, command) in parsed.commands.iter().enumerate() {
        while let Some(effect) = effects.next_if(|effect| effect.before <= index) {
            walk.effect(&effect.scope, &effect.what);
        }
        walk.command(command);
    }
    for effect in effects {
        walk.effect(&effect.scope, &effect.what);
    }
    Reached {
        places: walk.places,
        unresolved: walk.unresolved,
    }
}

/// The directories of one shell or subshell. `None` is a directory the text
/// does not name.
#[derive(Clone)]
struct Shell {
    here: Option<PathBuf>,
    previous: Option<PathBuf>,
    stack: Vec<Option<PathBuf>>,
}

impl Shell {
    fn at(base: &Path) -> Self {
        Self {
            here: Some(base.to_path_buf()),
            previous: None,
            stack: Vec::new(),
        }
    }
}

struct Walk<'a> {
    home: Option<&'a str>,
    clear: bool,
    places: BTreeMap<PathBuf, bool>,
    unresolved: u64,
    shells: BTreeMap<Vec<usize>, Shell>,
}

impl Walk<'_> {
    /// The state of the innermost shell that has one of its own.
    fn shell(&self, scope: &[usize]) -> &Shell {
        (0..=scope.len())
            .rev()
            .find_map(|depth| self.shells.get(&scope[..depth]))
            .expect("the outermost shell is always there")
    }

    fn mark(&mut self, path: &Path, read_only: bool) {
        let read_only = read_only && self.clear;
        self.places
            .entry(path.to_path_buf())
            .and_modify(|known| *known &= read_only)
            .or_insert(read_only);
    }

    /// A directory something runs in. One that does not exist is ignored.
    fn directory(&mut self, path: Option<&Path>, read_only: bool) {
        if let Some(path) = path {
            if self.places.contains_key(path) || path.is_dir() {
                self.mark(path, read_only);
            }
        }
    }

    /// Files a command writes. A file may be new, but its directory exists.
    /// False when one of them is not known.
    fn written(&mut self, targets: &[PathWord], here: Option<&Path>) -> bool {
        let mut all = true;
        for target in targets {
            let Some(path) = self.resolve(target, here) else {
                all = false;
                continue;
            };
            if path.exists() || path.parent().is_some_and(Path::is_dir) {
                self.mark(&path, false);
            }
        }
        all
    }

    fn resolve(&mut self, word: &PathWord, here: Option<&Path>) -> Option<PathBuf> {
        let path = word.text(self.home).and_then(|text| {
            let path = PathBuf::from(text);
            if path.is_absolute() {
                Some(path)
            } else {
                here.map(|here| here.join(path))
            }
        });
        self.unresolved += u64::from(path.is_none());
        path
    }

    fn effect(&mut self, scope: &[usize], what: &EffectKind) {
        let here = self.shell(scope).here.clone();
        let known = match what {
            EffectKind::Write(target) => {
                self.written(std::slice::from_ref(target), here.as_deref())
            }
            EffectKind::Opaque => false,
        };
        if !known {
            self.directory(here.as_deref(), false);
        }
    }

    fn command(&mut self, command: &Command) {
        let here = self.shell(&command.scope).here.clone();
        let here = here.as_deref();
        let program = command.paths.first().and_then(|word| word.text(self.home));
        let program = program.as_deref().unwrap_or_default();
        let program = program.rsplit('/').next().unwrap_or_default();
        let args = command.paths.get(1..).unwrap_or_default();
        match program {
            "cd" | "pushd" | "popd" => self.change(program, args, command),
            "git" => self.git(args, here),
            _ => {
                let read_only = match programs::written_files(program, args) {
                    Some(targets) => !targets.is_empty() && self.written(&targets, here),
                    None => programs::only_reads(program, args),
                };
                self.directory(here, read_only);
            }
        }
    }

    fn change(&mut self, program: &str, args: &[PathWord], command: &Command) {
        let mut shell = self.shell(&command.scope).clone();
        let text = |word: &PathWord| word.text(None).unwrap_or_default();
        let target = args
            .iter()
            .find(|word| text(word) == "-" || !text(word).starts_with('-'));
        let next = match (program, target) {
            ("popd", _) if args.is_empty() => match shell.stack.pop() {
                Some(next) => next,
                // An empty stack: the command fails and nothing changes.
                None => return,
            },
            ("cd", None) => self.resolve(&PathWord::literal(""), self.home.map(Path::new)),
            ("cd", Some(word)) if text(word) == "-" => {
                self.unresolved += u64::from(shell.previous.is_none());
                shell.previous.clone()
            }
            ("pushd", None) if args.is_empty() => match shell.stack.pop() {
                Some(next) => {
                    shell.stack.push(shell.here.clone());
                    next
                }
                None => return,
            },
            ("cd" | "pushd", Some(word)) if program == "cd" || !text(word).starts_with('+') => {
                if program == "pushd" {
                    shell.stack.push(shell.here.clone());
                }
                let here = shell.here.clone();
                self.resolve(word, here.as_deref())
            }
            // A numbered entry of a stack this command did not build whole.
            _ => {
                self.unresolved += 1;
                None
            }
        }
        .map(|path| normalize(&path));

        // When the change may not happen, what follows may run where it was.
        let certain = !command.conditional && !command.deferred;
        if !certain || !next.as_deref().is_some_and(Path::is_dir) {
            self.directory(shell.here.as_deref(), false);
        }
        self.directory(next.as_deref(), certain);
        shell.previous = std::mem::replace(&mut shell.here, next);
        self.shells.insert(command.scope.clone(), shell);
    }

    fn git(&mut self, args: &[PathWord], here: Option<&Path>) {
        let mut directory = here.map(Path::to_path_buf);
        let mut work_tree = None;
        let mut clear = true;
        let mut at = 0;
        while let Some(word) = args.get(at) {
            let text = word.text(self.home);
            let text = text.as_deref().unwrap_or_default();
            if !text.starts_with('-') {
                break;
            }
            let value = args.get(at + 1);
            at += 1;
            match text {
                "-C" => {
                    if let Some(value) = value {
                        directory = self.resolve(value, directory.as_deref());
                    }
                    at += 1;
                }
                "--work-tree" => {
                    work_tree = value.cloned();
                    at += 1;
                }
                // These can name another repository or run another program.
                "--git-dir" | "-c" | "--config-env" | "--namespace" | "--exec-path" => {
                    clear = false;
                    at += usize::from(text != "--exec-path");
                }
                "-p"
                | "-P"
                | "--paginate"
                | "--no-pager"
                | "--no-optional-locks"
                | "--no-replace-objects"
                | "--literal-pathspecs" => {}
                _ => match word.after("--work-tree=") {
                    Some(value) => work_tree = Some(value),
                    None => clear = false,
                },
            }
        }
        let read_only = clear && programs::git_only_reads(&args[at.min(args.len())..]);
        if let Some(tree) = work_tree {
            let tree = self.resolve(&tree, directory.as_deref());
            self.directory(tree.as_deref(), read_only);
        }
        self.directory(directory.as_deref(), read_only);
    }
}

/// `cd` takes `..` off the name, not off what a link points to.
fn normalize(path: &Path) -> PathBuf {
    let mut normal = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                normal.pop();
            }
            _ => normal.push(part),
        }
    }
    normal
}

#[cfg(test)]
#[path = "reach_test.rs"]
mod reach_test;
