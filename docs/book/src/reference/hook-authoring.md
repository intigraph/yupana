# Advice for harness hook authors

A governed Yupana policy is data in the graph. One published policy reaches
every role and host using that projection. Start by choosing an existing
family that observes the event you care about. Use its selector to name the
evidence, its predicate to state what should match, and a `warn` effect to
advise. Write matching and nonmatching cases. For text rules, run them with
[`yupana rule-test`](cli.md#yupana-rule-test) against a test projection.

## Enable the advice

Install a build with the `quipu` feature and configure the
[pre-edit and pre-bash guards](policy-guard.md). Import
[the Turtle declaration](hook-authoring.ttl) through your governed graph
workflow with the parser base IRI set to `ONTOLOGY_NAMESPACE` from
`src/project_queries.rs`, including its trailing slash. This resolves the
relative prefix to the same namespace the projection queries.

The node is `a:policy_hook-authoring`. Nothing fires until the declaration
reaches the projection. Edit `a:retryAdvice` to change the message or omit
it for the built-in wording. The `warn` effect advises in both `advise` and
`enforce` modes. The agent can proceed. Other policies retain their own
decisions. Mode `off` disables this advice. Session markers suppress repeats
per file when a session ID and writable marker directory are available.

## Coverage

Edit, MultiEdit, Write and reconstructed Codex patches compare the proposed
file with the current file. The guard compares parsed `hooks` entries in
Claude settings (including local settings), Codex `hooks.json` and
`config.toml`, and equivalent Gemini, Cursor and GitHub hook configs.
Removing entries, reformatting JSON or changing only permissions or
environment variables is silent. Unreadable, oversized (over 1 MiB on disk)
or unparseable settings are skipped.

Script writes in harness hook directories such as `.claude/hooks/` qualify.
Elsewhere under `hooks/`, scripts need a recognizable event name such as
`pre-tool-use.sh`. Arbitrarily named scripts outside harness directories,
Git hooks, and ordinary application hooks are out of scope.

Bash analysis recognizes literal destinations in output redirects, heredocs,
`tee`, two-operand `cp` and `mv`, and simple `sed -i` substitutions.
A script destination alone can prompt advice when the output is unknown.
Settings require reconstructable content. Dynamic paths, shell wrappers,
directory changes, complex pipelines, generated settings, and other programs
that write files can escape detection. Commands are never executed.

Run `just test --features quipu --lib hook_authoring` to exercise this
family. It needs both file states, beyond what a text-rule sample supplies.
