# Stop Check: Uncommitted and Unpushed Work

`yupana hook stop` runs on the harness's **`Stop`** event. It looks at every
git repository the session touched and records which of them still hold
uncommitted or unpushed work.

It is **report-only** and **off by default**. It prints nothing on stdout and
exits `0`, so it cannot hold a stop. It runs read-only git commands. It never
commits, pushes, stashes, resets, cleans or deletes anything in a repository.

## What is checked

**Which repositories.** While the check is on, the tool hooks remember the git
top level of:

- the directory of each shell call: the call's own `cwd` or `workdir` when the
  harness gives one, otherwise the session's `cwd`
- each repository that the text of a shell command reaches by path; see
  [Paths in a shell command](#paths-in-a-shell-command)
- each path named by `Edit`, `Write`, `MultiEdit`, `NotebookEdit` and
  `apply_patch`

A linked worktree is its own repository. Paths outside any repository are
skipped.

### Paths in a shell command

The command's text is read with the same shell parser as the other command
checks. Neither the command nor git is run. These paths are taken:

- the directory of `cd`, `pushd`, `git -C` (also repeated) and
  `git --work-tree`
- the target of an output redirection, `tee`, `sed -i`, `cp`, `mv` and
  `install`, and the files that `mv` moves away

A relative path resolves against the earlier directory changes of the same
command, each subshell on its own. The text is read in order, as if every `&&`
succeeded. `~` and `$HOME` are the home directory. A directory that does not
exist, a new file in such a directory, and a path outside any repository are
ignored. Text in quotes or in a heredoc is not a command.

**Unresolved paths.** A path with any other variable, a substitution or a glob
is not guessed, and neither is a relative path after such a directory change.
These are counted in `unresolved_paths`. The hooks before and after one call
count it once when the harness gives the call an id.

**Read only by command.** A repository is marked `read_only_by_command` when
every command that reached it clearly only read there, such as `git log`,
`git status`, `cat`, `ls`, `rg` or `sed -n 1,40p`, or when nothing ran there at
all. The directory a call starts in is treated the same way. Anything else
counts as touched: an unknown program, a script, a command that does not
parse, and a directory change that can fail or be skipped. One such command is
enough, and an edit always counts.

**What git says about each one.** What changed a file does not matter, so a
file written by a heredoc or a generator counts like any other:

- modified, staged and untracked files; files ignored by git never count
- commits on `HEAD` that no remote-tracking ref holds, under any branch name

| `upstream` | Meaning |
|---|---|
| `tracked` | the branch has an upstream |
| `no_upstream` | the branch has none; its commits count until some remote ref holds them |
| `upstream_gone` | an upstream is configured but its ref does not exist here |
| `detached` | `HEAD` is on no branch; its commits count the same way |
| `unborn` | there is no commit yet |
| `no_remote` | the repository has no remote, so commits are not counted |

**When each file changed.** A file is `session` if it changed after this
session first touched the repository, otherwise `older`. The later of its
content and inode change times decides. `age_seconds` is the age of its
content. A deleted file has no time and is `unknown`.

Git does not say who changed a file. `other_sessions` counts the other sessions
that touched the same checkout in the last day; when it is not zero, some of
the files can be theirs.

## Verdicts

| Verdict | Meaning |
|---|---|
| `clean` | git answered, and nothing outstanding remains after exemptions |
| `would_refuse` | at least one file, of any age, or one unpushed commit |
| `unknown` | the question was not answered |

An unanswered question is never counted as clean. The reasons are:

| `reason` | Cause |
|---|---|
| `timeout` | git passed `repo_timeout_ms` |
| `total_limit` | the check passed `total_timeout_ms` before finishing this repository |
| `git_failed`, `git_not_run`, `git_unparseable`, `output_limit` | git refused, is absent, gave an unknown answer, or printed over 8 MiB |
| `repository_missing` | the repository is no longer there |
| `no_touch_record` | no tool call of this session was recorded |
| `touch_record_unreadable`, `touch_record_truncated` | the session file is damaged, or the session touched over 64 repositories |
| `touch_record_incomplete` | a tool call could not be recorded, so a repository may be missing |
| `no_session`, `config_unreadable` | the payload has no session id, or the configuration does not parse |

The stop's verdict is the strongest of its repositories: `would_refuse`, then
`unknown`, then `clean`. Repositories that were only read are included.
`verdict_without_read_only` in the metrics record leaves them out.

## Configuration

```toml
[yupana.stop_check]
mode = "off"               # off | report
repo_timeout_ms = 2000     # all git reads of one repository
total_timeout_ms = 5000    # the whole check; at most 8000

[[yupana.stop_check.exempt]]
glob = "notes/**"          # repo-relative
reason = "local notes, never committed"
```

- **`off`** records no repositories and runs no git command. Each stop still
  writes one `stop_invoked` record, so a hook that is switched off can be told
  from one that is not wired.
- **`report`** records and reports.
- **Any other value** acts as `report` and is reported on stderr and in the
  record's `notes`. No value makes this version hold a stop.

The exemption list is empty by default. In a glob, `*` does not cross `/` and
`**` does. An entry with no reason, or with a glob that does not parse, exempts
nothing and is reported. Exempted files are counted with their entry's reason.

Set the table in the user configuration to cover every repository. A
repository's `.bobbin/config.toml` can override it for calls made there.

## Where the results are

**Metrics.** Each checked stop appends one `stop_check` record to the
[enforcement trace](enforcement-trace.md): `verdict`, `mode`, `duration_ms`,
`verdict_without_read_only`, `unresolved_paths`, `repositories_read_only`, the
file and commit counts, the number of repositories per verdict, and `repos`
with one entry per repository. It carries repository names but no paths and no
file names. To count what a refusing mode would have refused, without the
repositories that were only read:

```sh
jq -r 'select(.kind == "stop_check") | .verdict_without_read_only' \
  ~/.local/state/yupana/metrics.jsonl | sort | uniq -c
```

`session_files`, `older_files` and `unpushed` are separate, so the same records
also show how many stops hold only older files.

**The private report.** File names are only in
`stop-check/<session>.report.json`, beside the metrics spool. It lists up to
200 files per repository, this session's first, and is replaced at each stop.
`stop-check/<session>.json` holds the touched repositories. Both are readable
by their owner only, and are removed after 14 days without a stop.

Parallel calls of one session wait for each other, for at most three seconds.
A failure to record a touch never changes the tool call. It appends a
`stop_touch_failed` record, and the next call in that repository tries again.
It also marks the session's record as incomplete. From then on a stop of that
session is `unknown` with reason `touch_record_incomplete`, never `clean`.

## Coverage

The hook bundle wires `Stop` for Claude Code, Codex, OpenCode and Agy. What is
remembered depends on which tool hooks a harness runs:

| Harness | Shell calls | Edits |
|---|---|---|
| Claude Code | `post-bash` in the bundle | `pre-edit` and `post-edit` in the bundle |
| Codex | only where the host wires `pre-bash` | `apply_patch` through `pre-edit` in the bundle |
| OpenCode | only where the host wires `pre-bash` | `pre-edit` in the bundle |
| Agy | only where the host wires `pre-bash` | only where the host wires `pre-edit` |

Codex sends its shell calls under the name `Bash` with the payload Claude Code
uses, so a host that wires `pre-bash` for both covers both. The bundle leaves
`pre-bash` to the host. A Codex installation with only the bundle records its
patches but no shell call.

A session with no recorded call is `unknown` with `no_touch_record`.

The check does not see:

- a path that a shell command passes in any other way: `make -C`,
  `cargo --manifest-path`, `git clone`, `git worktree add`, `git --git-dir`,
  `GIT_DIR` and `GIT_WORK_TREE`, `touch`, `rm`, or the arguments of a script
- what a script, an alias or a function from outside the command does
- a repository or directory that the same command creates, where only
  `pre-bash` is wired: it does not exist yet when the hook runs
- writes made by MCP tools
- commits on branches other than the checked-out one, and stashes
- a push made after the last fetch by another clone; the check contacts no
  remote and reads the remote-tracking refs as they are

When the check is switched on during a session, the first touch is the first
call after that, so files changed earlier in the session are `older`. The same
happens to the first call's own files when only `post-bash` is wired and the
harness gives no `duration_ms`.

## Rollback

Set `mode = "off"` or remove the table. The next tool call and the next stop
use the new value. No repository state needs to be undone. The `stop-check`
directory can be deleted.
