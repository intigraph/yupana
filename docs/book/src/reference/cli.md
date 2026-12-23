# CLI Commands

```text
USAGE:
    yupana <COMMAND>

COMMANDS:
    serve       Run the MCP server (stdio; --http for streamable-HTTP)
    daemon      Run the resident-graph daemon (FR-31; see Resident Daemon)
    analyze     Build the base graph for a path and print a summary
    refs        Find the definition sites of a symbol by name
    callers     Direct callers and callees of a symbol
    communities Densely-connected symbol clusters (deterministic Louvain, FR-9)
    impact      Blast radius; --cochange reconciles against history (FR-11)
    dataflow    Local data dependence, or opt-in Rust CPG flow across calls
    export      Emit the referential structure as Turtle (bobbin: ontology)
    hook        Harness hook adapter (post-edit / pre-edit / post-read / stop)
    verify      Verdict on a proposed edit buffer (FR-23/FR-24)
    audit-rule  Replay an explicit structural rule on supplied source, offline
    rule-test   Run governed text rules on sample cases, no side effects [quipu feature]
    promote     Promote a commit's structural facts into Quipu    [Phase 4]
    verifier    Show the verdict-signing public key to register  [quipu feature]
    verdicts    Drain the local signed-verdict spool into quipu  [quipu feature]
    status      Show base commit, tiers, and configuration
    completions Generate shell completions
    help        Print help

GLOBAL FLAGS:
    --json      Machine-readable output
    --quiet     Suppress non-essential output
    --verbose   Raise the default log level to debug (RUST_LOG still wins)
    --tenant    Tenant/session id (default: single-tenant)
    --config    Path to config file (replaces discovery; must exist)
```

`--config <path>` **replaces** config discovery rather than adding to it: it
loads exactly that file over the compiled defaults, and the ambient
`.bobbin/config.toml` is not consulted (FR-29 ranks a flag above project and
user config). A `--config` path that does not exist is a loud error, never a
silent fall-back to discovery — so pointing the pre-edit guard at a scope file
with a mistyped path fails visibly instead of quietly enforcing the wrong scope.

`--verbose` raises the default tracing level from `info` to `debug`. `RUST_LOG`,
when set, still wins and can target individual modules, so the precedence is
`RUST_LOG` > `--verbose` > the `info` default.

## Examples

```bash
yupana analyze src
yupana analyze src --at main     # structure of the tree at a baseline commit (FR-13)
yupana refs authenticate src --json
yupana status                    # resolves base_ref to a commit SHA (in a git repo)
yupana impact authenticate src --hops 5   # lookup is by bare symbol name, not file::symbol
yupana communities src --json         # symbol clusters, largest-first
yupana verify --file src/auth.rs --buffer /tmp/edited.rs
yupana promote --dry-run                  # would this projection conform? writes nothing
yupana promote --to $QUIPU --commit HEAD  # the write; --to is what authorizes it
```

## `yupana promote` — what authorizes the write

**`--to` is the only thing that authorizes a promotion.** A configured
`[yupana.quipu] endpoint` is deliberately *not* enough, and a bare `yupana promote`
refuses even where one is set — naming the endpoint it found and both remedies:

```console
$ yupana promote
Error: refusing to promote into a DISCOVERED endpoint: http://quipu.example
  `[yupana.quipu] endpoint` is configured so the pre-edit guard can READ the rule
  catalogue. It does not authorize a write, and a promotion is a live graph write
  with no undo.
  To write there, say so:        yupana promote --to http://quipu.example
  To check it without writing:   yupana promote --dry-run
```

That asymmetry is the point. The endpoint key is set once, deployment-wide, so
the *guard* can read the governed rule catalogue on every edit — a READ. Letting
it double as a write target meant a bare `promote` from any checkout in scope of
that config posted tens of thousands of triples into the live graph, and there is
no undo (`/episode/retract` is episode-scoped and does not unwind a promotion).
It was found by an operator who ran it expecting a dry run (aegis-o2h97). One
config supplying both a read capability and a write capability is the defect;
requiring the write to be spelled out on the command line is the fix.

The MCP `yupana_promote` tool keeps its own fallback to the configured endpoint:
there the target comes from a server an operator deliberately started and pointed
somewhere, not from whatever config happens to be ambient in an agent's shell.

### Named graph destinations

`promote --to <url> --graph <iri>` selects an existing committed named graph.
Omitting `--graph` preserves the ROOT destination. Empty, relative and malformed
graph IRIs refuse before any HTTP request; an unknown or non-writable graph is
refused by Quipu. This option does not create graphs or authorize a write without
`--to`.

Graph selection applies to full snapshot replacement, `--subset` and `--append`.
It changes only the request's destination: entity IRIs, repository identity,
snapshot keys, authored valid time and provenance retain their existing meaning.
`--dry-run` still sends nothing. Selecting a graph does not enable per-branch
modeling, migrate an existing snapshot or configure separate writable stores.
Migration and the readers' datasets must be qualified before changing a scheduled
producer's target. Existing library and MCP callers that omit a graph keep ROOT.

### Quipu write credentials

Promotion, share writes and disk-impact hook observations use the same credential
order: a nonempty, trimmed `QUIPU_AUTH_TOKEN`, then `QUIPU_AUTH_TOKEN_FILE`, then
`~/.config/quipu/token`. An explicit file that is missing or unreadable does not
fall back to another file. The former legacy token path is used only when selected
explicitly. Obtain an accepted token from the service administrator; Tambo can
install and verify it without rotating the server credential.

A missing, unreadable, invalid or rejected credential disables later writes to
that server for the session. Deliberate CLI writes emit one diagnostic; disk
hooks instead record a `quipu_auth_failure` event with its reason and scope in
the metrics spool, without printing to stdout or stderr. With a harness session ID,
a private marker under the Yupana state directory carries that refusal across
hook processes. Without a session ID, or when the marker cannot be persisted,
the diagnostic or event states that suppression is process only. Repair the credential and
start a new session before retrying. Public reads remain available.

**Loopback lab targets.** `yupana promote --to` a loopback URL (`localhost`,
`127.0.0.0/8` or `[::1]`) with no credential installed writes without an
`Authorization` header, so an open-write lab server needs no placeholder token.
This applies only when the credential is absent: an installed token is still
sent, and an unreadable or invalid one still refuses. If the loopback server
answers HTTP 401, the error names the missing credential. Every other target,
including production Quipu, still requires a credential. The host is parsed
exactly, so `localhost.example.com` or a URL with userinfo is not loopback.
Share writes and disk hooks are unchanged.

`yupana status` reports the credential state and suppression state without
printing a token or making a write. `configured_acceptance_unproven` means a
credential was found, not that the server accepted it; use `tambo doctor` for
an authenticated verification.

## `yupana promote --owner` — enrolled owner transport

Legacy `/knot` remains the default. Select the owner route explicitly:

```sh
yupana promote --owner --to https://quipu.example \
  --owner-pins /private/enrollment/owner-pins.json \
  --owner-credential-file /private/credentials/code-promote \
  --owner-custody /private/attempts --replace-snapshot
```

The pin file is enrollment output, never discovered or refreshed by promotion.
Its version 1 JSON object contains `endpoint` (matching `--to`), `graph`,
`catalog_revision` and `owner_generation` (unsigned integers), and `policy`.
Missing, malformed or conflicting pins refuse before transmission. If `--graph`
is also supplied it must match the pinned graph. The credential file contains
only the scoped bearer; ambient credentials are ignored. A changed owner
instance requires trusted grant re-enrollment and new enrollment output.

The same validation, deterministic additive chunks, atomic repository snapshot,
and per-file subset snapshots feed `/owner/knot`. Every attempt gets a new v2
write ID and persists the exact original request and pins in custody before its
single send. Custody contains no bearer. Redirects, automatic write retries and
fallback to legacy are disabled. Status must confirm the same ID and commit
receipt before a chunk is counted as complete. Only an attempt still admitted
may be sealed; committed or finished attempts are never sealed.

Use an existing private custody directory. A concurrent command or retained
crash lock refuses; an unresolved original attempt prevents a later promotion
from inventing a new ID for the same uncertain effect. Inspect its exact status
with the retained original request, pins and credential before releasing custody.
Confirmed finished/sealed records remain as evidence. A lost valid-time receipt
can still require inspection after a confirmed commit; an error is never proof
that nothing was written. Earlier confirmed chunks can remain after a later
failure. `--owner` cannot be combined with `--dry-run` or `--list-keys`; use those
read-only modes separately to inspect the projection without credentials.

## `yupana promote --dry-run` — validate without writing

`--dry-run` extracts the projection and runs the **same** SHACL gate a real
promotion runs, then stops. It needs no target — validation is in-process — and
reports the graph a real run *would* have written to:

```console
$ yupana promote --dry-run
  DRY RUN — conforms. WROTE NOTHING.
    would post: 4041881 bytes of Turtle in 4 chunk(s)
    would target: http://quipu.example/knot
```

A non-conforming projection produces the identical refusal (and identical
retained payload) that `promote` would produce, so a dry run cannot green-light
something the write path would reject.

## `yupana promote` — diagnosing a refusal

A promotion is all-or-nothing: one SHACL violation refuses the whole commit and
writes nothing. So the refusal has to say enough to act on, because the
projection it refused is generated on the fly and would otherwise be gone.

```console
$ yupana promote --to $QUIPU
  REFUSED — promotion did not pass SHACL, wrote nothing:
    - MaxCount(1) not satisfied — on …/code/yupana/src%2Fmcp%2Fstate_tools.rs::StateIngestRequest (path …/symbolKind)
    payload retained at: /tmp/yupana-promote-yupana-promote-yupana-45c7b660….ttl
```

Two things make that actionable, and both are load-bearing:

- **The violation names its focus node and property path.** A bare
  `MaxCount(1) not satisfied` is true of every `maxCount` shape in the file and
  identifies nothing.
- **The refused projection is written to disk**, so you can read the document
  that failed. Parse errors are positional (`line 8656`) and the line MOVES
  between runs because the content is regenerated — without the payload, the one
  fact the error gives you is unusable.

HTTP 4xx refusals also report the response body, for example
`status 400; response: {"error":"write guard refused: namespace ownership"}`.
The diagnostic reads at most 4 KiB, redacts the configured bearer, and replaces
terminal control characters with spaces. An oversized or unreadable body gets
an explicit bounded diagnostic instead. HTTP 401 keeps its credential-specific
handling; no 4xx refusal is retried. A guard refusal is distinct from SHACL
validation, and a successful offline validation does not authorize a write.

The dump also lands on an invalid-Turtle failure and on a partial chunked write.
It goes to `$YUPANA_PROMOTE_DUMP_DIR`, else the system temp dir.

The name carries the repo and the resolved commit, so a scheduled promotion
refusing the same commit hour after hour overwrites **one** file. A *different*
failing commit gets its own dump — the SHA is what tells you which projection
you are holding, and reusing one name would overwrite the payload you were still
reading. So the bound is distinct failing commits, not runs.

Retention is best-effort: a promotion that is already failing never fails
*differently* because a dump could not be written.

## `yupana status`

Reports the resolved baseline, the tiers this binary serves, and — the part a
script gates on — **the state of the policy rule plane**.

```console
$ yupana status
  policy      : mode=advise  scope=none for this tenant
  mode source : ~/.config/bobbin/config.toml
  tamper state: TAMPER-EVIDENT, NOT TAMPER-PROOF — a local agent can alter policy; a clean report is no evidence that tampering was prevented
  rule set    : 7 projected from quipu (0 structural, 7 text) + 0 local
  rule digest : sha256:3fb9f179b9229755 (unsigned)
```

`rule digest` answers *which* rule set is live, not just how many rules there
are: two hosts showing different digests are enforcing different policy, which
the counts alone cannot reveal. It is computed over the fields that decide
enforcement (rule identity, pattern, tier, exemptions), so a rationale typo does
not churn it. It is **not** a version — there is no signed rule set yet, and
`verification` reports `unsigned` to say so rather than implying provenance
yupana does not have.

`mode source` identifies the layer that set the effective mode. If a
workspace-writable `.bobbin/config.toml` lowers a user policy (for example,
`enforce` to `off`), status calls it out as **LOWERED** and exits non-zero. This
does not claim that a local agent was prevented from changing a local file: the
surface is deliberately **tamper-evident, not tamper-proof**. Read a clean
report as “no evidence of tampering”, never as proof it was prevented.

### Exit codes

| Code | Meaning |
|---|---|
| `0` | Rule plane `loaded`, `empty`, or `off` |
| `3` | Rule plane **`degraded`** — the rules could not be projected |
| `4` | Workspace config lowered the user's policy mode |

Exit `3` is the one that matters. In that state the guard **fails open** on
every edit: nothing is enforced, and before this had an exit code the condition
printed in red and exited `0`, so nothing could gate on it and a human had to
happen to look. `empty` and `off` deliberately exit `0` — a graph with no rules
is a true, quiet answer, and failing on it would make the code useless in every
tree that has no governed policy yet.

`status` reads the durable projection cache first, with the same endpoint and
TTL checks as the guard. A valid cache makes no Quipu requests: `attempts` is
`0`, `cache_age_secs` reports its age, and counts and digest describe that
cached rule set. A missing, expired, corrupt or mismatched cache triggers one
live projection attempt, which writes through to the cache on success. Failed
live reads remain `degraded` unless a servable cache becomes available.
Use `yupana refresh-projection` to force a live check; routine status bursts
should not refresh the full catalogue or retry against an overloaded server.

## `yupana refresh-projection`

Fetch the complete governed-policy catalogue from the configured Quipu endpoint
and atomically refresh the durable `projection.json` used by short-lived hooks:

```sh
yupana refresh-projection
```

This command always contacts Quipu, even when the existing cache is fresh. Run
it from a timer outside the edit path, with a cache TTL comfortably longer than
the timer interval. It works while `[yupana.quipu] enabled = false`, allowing an
operator to bootstrap and verify the cache before enabling the guard. A failed
projection leaves the prior cache unchanged and exits non-zero; success is not
reported unless the new timestamp can be read back.

## `yupana refs`

Definition sites of a symbol, by name, from the same graph `callers`, `impact`
and `communities` read — so every language this build has a grammar for is
searched, not just Rust. (Grammars beyond Rust need the `langs-extra` feature;
`yupana status` lists what a given binary can parse.)

```console
$ yupana refs derive_agents
quipu.py:1 derive_agents (function) [TreeSitter]
```

A zero result says **which** kind of nothing it is, because the two are not the
same fact:

```console
$ yupana refs no_such_symbol           # a populated graph, name genuinely absent
no definition found for no_such_symbol (searched 412 symbol(s))

$ yupana refs anything ./docs          # nothing here was parseable at all
no definition found for anything (nothing parseable under ./docs — the graph is
empty, so this is not evidence the symbol is absent)
```

Under `--json` the same distinction is `count` against `searched_symbols`, and
the answer carries its `tier` whether or not it found anything (FR-3):

```json
{
  "symbol": "derive_agents",
  "count": 1,
  "definitions": [
    {
      "file": "quipu.py",
      "name": "derive_agents",
      "kind": "function",
      "start_line": 1,
      "end_line": 2,
      "tier": "treesitter"
    }
  ],
  "searched_symbols": 412,
  "tier": "treesitter"
}
```

### Resolving by position

Name lookup over-connects on common names — `build`, `new`, `write`. When you
are reading code you know *where* you are, not which of the twelve it is, so
point at it instead (FR-4):

```console
$ yupana refs build                 # by name: ambiguous
a.rs:3 build (function) [TreeSitter]
a.rs:7 build (function) [TreeSitter]

$ yupana refs --at a.rs:7           # by position: the one you pointed at
a.rs:7 build (function) [TreeSitter]
```

`--at FILE:LINE` resolves to the **innermost symbol enclosing that line** and
answers with that symbol alone — it does not re-expand to every symbol sharing
its name, which would restore the ambiguity the position was given to remove.
`FILE` is relative to the search path; with `--at`, the positional argument is
the search path rather than a symbol name.

A column is accepted by builds carrying the `lsp` feature:

```console
$ yupana refs --at a.rs:3:9
a.rs:3:4-3:9 [Lsp]
```

The LSP adapter supports Rust (`rust-analyzer`) and TypeScript/JavaScript
(`typescript-language-server --stdio`) behind the same protocol client. Servers
are optional. If no server or resolvable build is available, Yupana degrades to
the **name-based** tree-sitter result and labels the response `treesitter`; it
never accepts the column and quietly answers at line precision. Without the
`lsp` build feature, `FILE:LINE:COL` remains a loud refusal.

Library consumers can retain `extract::lsp::Session` to reuse one initialized
server per workspace and language. Its `locations` method accepts definitions,
references and type definitions; `hover`, `document_symbols` and
`workspace_symbols` preserve the standard LSP result payloads. Each returned
`Precise<T>` includes `tier: lsp`. Unsupported languages return no session,
while missing servers or protocol failures return errors for the caller's
explicit tree-sitter fallback. No fallback is labeled LSP.

Retained sessions read saved contents on demand and send `didChange` before
querying an edited file. Dropping the session terminates and reaps its server.
They perform no work per keystroke. The one-shot CLI still starts a cold server;
the warm-server performance target applies to retained sessions, not cold
startup. Each capability's first request has a 30-second cold deadline because
servers may initialize semantic indexes lazily; later requests have a five-second
ceiling, while the measured warm p95 target remains below one second.
A bounded `ContentModified` retry handles indexing without resetting
the request deadline, and unrelated server notifications cannot extend it.

The LSP CI arm installs rust-analyzer and a pinned TypeScript language server.
Real-server tests cover definitions, references, type definitions, hover,
document/workspace symbols and saved-file updates. They report 20-query warm
p95 measurements for definitions and references in both languages and require
less than one second. Local tests report a skip when a server is absent;
protocol fakes validate transport behavior, not language-server performance.

A position that resolves to nothing explains which kind of nothing it is,
rather than borrowing the vocabulary of "no such symbol":

```console
$ yupana refs --at a.rs:3
no symbol encloses a.rs:3 — it falls between definitions (a blank line, an
import, a top-level comment). `a.rs` defines: one:1-1, two:5-5
```

`refs` answers "where is this **defined**". For "what **reaches** this", use
`yupana callers`; for the transitive form, `yupana impact`.

## `yupana verifier` and `yupana verdicts`

Both require the `quipu` feature. The guard signs a verdict the moment a
constraint fires and appends it locally; these are the registration and the
drain. Full field list and the reasoning in
[The Enforcement Trace](enforcement-trace.md).

```bash
yupana verifier --key-path yupana-signing.pk8   # public key to register in quipu
yupana verdicts --to http://localhost:7878    # drain the spool
```

`yupana verifier` is the **deliberate key-creation act** — it mints the signing key
if absent. The hook path never does: a signing identity materialising from an
agent's edit is not something that should happen quietly.

`yupana verdicts` truncates the spool only when every verdict was accepted, so a
partial drain leaves the remainder intact rather than losing it.

## `yupana verify`

Checks a *proposed* buffer against the graph Yupana already holds and returns a
boolean verdict plus violations (FR-23/FR-24). Exits **non-zero** when the buffer
has violations, so scripts and CI can gate on it.

```console
$ yupana verify --file src/a.rs --buffer /tmp/proposed.rs
violations src/a.rs [TreeSitter]
  ghost:2 `ghost` is called here but is defined nowhere in this buffer or the
          project graph, and is not brought into scope by a `use`.
  takes_two:2 `takes_two` is called with 1 argument(s) but is defined at line 1
          taking 2.
```

Only violations the edit *introduces* are reported: the file's current contents
are the baseline, so pre-existing breakage is not blamed on this edit.

**Read the `unchecked` list before trusting a clean verdict.** At the tree-sitter
tier there is no type information and no name resolution, so:

| Violation (FR-23) | At this tier |
|---|---|
| `identifier-does-not-exist` | free calls only, and only ones the edit introduces |
| `wrong-arity` | free calls resolving to exactly one known definition |
| `unresolved-import` | bodiless `mod foo;` with no sibling file |
| `type-violation` | **not checked** — needs the LSP tier |

The bias is against false positives throughout: method calls, path-qualified
calls, imports, locals, closures, and function-typed parameters are all left
alone rather than guessed at. `ok: true` means "nothing this tier can see is
wrong", not "this compiles".

`yupana status` resolves the configured `base_ref` (default `main`) to a concrete
commit via the system `git`; outside a git repository the base commit shows as
unresolved and Yupana falls back to the working tree.

`yupana analyze --at <ref>` builds the summary from the **git tree** at a baseline
commit (FR-13) rather than the working copy — the shared read-only base the
Phase-3 resident graph will hold. It reads blob content at the ref (never the
working tree), and degrades to an empty result outside a repo or for an
unresolved ref.

`yupana communities` partitions the call graph into densely-connected symbol
clusters using deterministic Louvain (FR-9) — the same partition on every run,
no RNG. Communities are ordered largest-first; members carry a `tier` tag.
Quipu runs community detection over *committed* facts; Yupana computes it live
over the hot graph.

Commands marked with a phase print a notice until their engine lands; see the
[Specification](../design/specification.md) §12.

## `yupana exemplar`

Drafts the raw material of a governed policy from an observed instance —
policy-by-example, yupana's half. Point it at the offending text (with the file
it appeared in, so the Selector can name the structural context), or at a
verdict spool to read the newest denial:

```bash
yupana exemplar "ABC-123" --file src/a.rs
yupana exemplar --spool ~/.local/state/yupana/verdicts.jsonl --policy no-ticket-in-comment
```

The output is JSON for quipu's drafting scaffold: a Selector draft (the
enclosing node kind as a tree-sitter query) and predicate candidates at each
viable tier — the exact token(s) for membership (the only hard-capable tier),
a generated narrowing pattern **offered for human approval**, and the
exemplar's embedding as a similarity anchor with a suggested threshold that
quipu's backtest replaces. Nothing emitted is a policy; quipu's
definition-time placement check remains the refusal authority.

## `yupana rule-test`

Runs recorded cases for governed text rules through the engine the pre-edit
guard uses, `textrules::evaluate_in`, with the same path and repo exemptions.
It exists for enforcement-readiness checks. A rule's cases have to be proven by
the enforcer itself, because another regex engine can disagree with it.

```bash
echo '[{"rule":"textrule_patent-application-number","text":"filed as 63/123,456","expect":"match"},
       {"rule":"textrule_patent-application-number","text":"release 63.1","expect":"no-match"}]' \
  | yupana rule-test
```

Each case is `{rule, text, expect, path?, repo?}`. `expect` is `match` or
`no-match`. `path` defaults to `rule-test-case.txt`, and a missing `repo`
means unresolved, which exempts nothing. The rules come from the projection
cache the hook serves (`--projection` overrides it), and the report states
that cache's age.

The verb writes nothing: no verdict spool, no metrics line, no cache refresh
and no quipu request.

Each case is `pass`, `fail`, or `unknown`. A case is `unknown` when its rule is
absent from the projection or does not compile, because the guard fails open on
such a rule. `unknown` is never a pass.

Exit codes: `0` all cases pass · `1` any case fails · `2` nothing failed but
something is unknown, or there were no cases.

## `yupana audit-rule`

Reads one JSON object from stdin: `rule`, `path` (repository relative), and
`source` (the full file text). `rule` uses the structural rule fields below.
An auditor supplies the blob from the exact commit it is checking; this command
never reads the working tree or chooses a policy from the local projection.

```bash
printf '%s\n' '{"rule":{"name":"todo-ticket","language":"rust","query":"(line_comment) @c","match_type":"must-match","pattern":"[A-Z]+-[0-9]+","gate":"TODO"},"path":"src/example.rs","source":"// TODO fix this\nfn f() {}"}' | yupana audit-rule
```

The JSON response has `schema_version: 1`, the supplied `rule` name and `path`,
`verdict`, `violations`, and `errors`. Exit codes are `0` for `satisfied`, `1` for
`unsatisfied`, and `2` for `unknown`. Unsupported grammars, malformed selectors,
regexes or globs, invalid source syntax, out-of-scope paths, and invalid input
are unknown. A path outside the rule's language returns `not_applicable` and
exit `0`, using Yupana's existing path-to-language classifier. Requests are limited to 16 MiB. An empty selector result follows
the existing structural semantics: `must-exist` fails, while `must-match` and
`must-not-match` are satisfied.

Replay calls the existing tree-sitter rule evaluator after strict validation.
It does not alter interactive hooks' best-effort behavior. This command writes
no state, metrics, cache, or verdict spool and makes no network calls. It does
not authenticate policy provenance, commit identity, or signed exceptions;
those remain the auditor's responsibility.

## Rust CPG dataflow (`cpg` feature)

Build with `just build --features cpg`. The ordinary `dataflow` command keeps its
intra-procedural, `treesitter` result in every build. Opt in explicitly:

```bash
yupana dataflow main ./src --interprocedural --var input --forward --hops 32 --json
yupana dataflow main ./src --interprocedural --json
```

The CPG mode emits JSON (also without `--json`). Without `--var`, it returns
control-dependence edges for the selected function. Each edge carries
`relation: "bobbin:controlDependsOn"`, `tier: "cpg"`, statement IDs, and the
statement/condition lines. A CFG postdominator calculation handles branches,
merges, early returns, and unlabeled `while`/`loop`, `break`, and `continue`.
It does not infer control dependence from lexical nesting alone. An unsupported
control construct or a region unable to reach an exit omits that function's
control facts with a diagnostic. Calls are modeled with normal return behavior;
unwinding and diverging callees are not modeled.

With `--var`, the same reply adds explicit value-flow reachability across
lexically resolved bare calls and unique `crate::...` calls between Rust free
functions. Argument-to-parameter and return-to-result edges connect the functions.
Call-site matching prevents the return of one invocation from contaminating a
second invocation. `--forward` follows source to sink; the default follows
dependencies backwards. Each reached value has a `cpg` tier, qualified function,
source line, distance, and a witness `path`. Use `$return` to start from a
function's return value. No implicit flow from a branch condition is added to
the explicit value-flow graph; control edges are reported separately.

A simple function name must resolve uniquely. Ambiguous selectors report the
exact file/scope/byte IDs to use. Bindings are declaration-scoped, so shadowed
locals and same-named functions remain separate. A variable name selects all
matching bindings inside the selected function; use its exact value ID to
select one. IDs refer to the current source snapshot and can change after edits.

This is a bounded source approximation, **not a safety verdict**. Local assignments
are flow-insensitive; path feasibility, heap aliases, sanitizer semantics,
exceptions, macros, closures, async, traits/method dispatch and imported aliases
are not resolved. Unsupported constructs, syntax errors and unresolved calls are
reported in `diagnostics`; unknown calls do not invent argument-to-return edges.
A missing path cannot prove absence of a real flow. `truncated` reports exhausted
hop/state budgets (maximum 256 hops and 50,000 traversal states), including
recursive paths. Control extraction also bounds CFG size (2,048 blocks and
10,000 AST descendants per function), reporting omissions in `diagnostics`.
`truncated: false` does not remove the model's limitations.

The analysis is on-demand over Rust source, honoring source selection and ignore
rules. It does not require a build or launch an external CPG engine. These CPG
facts are served through the query response; the ordinary referential Turtle
export and resident daemon `/dataflow` remain their existing tree-sitter surfaces.
A build without `cpg` refuses `--interprocedural` with an explicit error.

## `import-scip` — source-bound offline navigation

Read an existing SCIP protobuf with an indexing-time source/revision binding.
See [Offline SCIP navigation](offline-scip.md) for the binding format, coverage
and refusal behavior. This command emits JSON and does not activate an index
in the daemon.
