# The Pre-Edit Policy Guard — Integration Contract

`yupana hook pre-edit` is a Claude Code **`PreToolUse`** hook that can **deny** an
edit whose blast radius or target path exceeds the calling agent's capability
scope (spec §5.8, FR-25/FR-30).

This page is the **normative contract** for harness integrators (Gas Town
shantytown emits this hook per role/card). It is versioned with the binary: if
any clause below changes, the change lands here in the same commit.

Blocking is **opt-in and off by default**. A wrong hard-deny is worse than no
guard at all.

## Shared path exemptions

Text rules can link to shared path selections with `aegis:exemptionSelector`.
The target is a governed `aegis:Selector` with `aegis:name`, an
`aegis:evidenceSource` describing repo-relative paths, and one or more
`aegis:exemptPathRegex` strings. Several rules can share one selector, so its
paths are maintained in one place.

The reader combines a rule's local `exemptPathRegex` values with the values
on its explicitly linked selectors as regex alternatives. Selectors are read
once per refresh; nested selector links are not followed. A rule with no link
inherits nothing. This lets a liveness canary remain applicable everywhere
while other rules share guard implementation or fixture exceptions.

A missing selector regex, invalid target IRI, empty regex, or malformed shared
regex fails projection and follows the guard's existing projection-error path.
It never silently becomes an exemption for every file. Deploy compatible
readers before replacing local regex values with links, and verify the same
paths remain governed after migration. This support does not change a rule's
enforcement tier or the host's mode.

## (a) Input — the payload on stdin

The hook reads one JSON object on stdin, the standard Claude Code `PreToolUse`
payload:

```json
{
  "session_id": "abc123",
  "transcript_path": "/home/agent/.claude/projects/.../session.jsonl",
  "cwd": "/home/agent/work/repo",
  "permission_mode": "default",
  "hook_event_name": "PreToolUse",
  "tool_name": "Edit",
  "tool_input": {
    "file_path": "/home/agent/work/repo/src/graph/blast.rs",
    "old_string": "...",
    "new_string": "..."
  }
}
```

Yupana reads `cwd`, `tool_name`, and `tool_input`; everything else is ignored but
tolerated. `tool_input` shape by tool:

| Tool | Fields Yupana uses |
|---|---|
| `Edit` | `file_path`, `old_string`, `new_string` |
| `Write` | `file_path`, `content` |
| `MultiEdit` | `file_path`, `edits[].old_string`, `edits[].new_string` |
| `apply_patch` | `command` (complete native patch; see Native Codex edits) |

For the file-oriented tools, every field is optional as far as the parser is
concerned. A payload that does not identify a supported edit is allowed. A
recognized `apply_patch` request must reconstruct every target before policy
evaluation; an unknown reconstruction is denied even for an unrecognized language.

## (b) Output — allow and deny

**ALLOW: exit `0` with empty stdout.** This is the overwhelmingly common path.

The guard **never emits `permissionDecision: "allow"`.** That value suppresses
the user's *own* permission prompt, and a structural guard has no business
granting permission it was not asked about. The guard may only ever *subtract*
permission, never add it. Staying silent leaves Claude Code's normal permission
flow exactly as it found it.

**DENY: exit `0` and print this object on stdout:**

```json
{
  "hookSpecificOutput": {
    "hookEventName": "PreToolUse",
    "permissionDecision": "deny",
    "permissionDecisionReason": "yupana: edit to src/graph/blast.rs exceeds the blast-radius ceiling for tenant `polecat-3` (impacts 47 symbols across 12 files; ceiling is 25/10). Narrow the change, or request a wider capability scope."
  }
}
```

`permissionDecisionReason` is fed back to the model, so it is written for a
model to act on: what was exceeded, by how much, and what to do instead.

**Yupana never exits `2`.** Exit `2` is Claude Code's fail-*closed* channel
(block, stderr to the model). Reserving it means no Yupana crash path can ever
hard-block an agent — a panic exits `101`, which Claude Code treats as a
non-blocking error and the tool call proceeds.

That guarantee covers Yupana's own code, and argument parsing happens before any
of it runs. A Yupana that predates a hook subcommand answers it with the argument
parser's "invalid value" error and exit `2` — so **staleness fails closed even
though absence fails open.** Since this version, an unparseable `yupana hook …`
invocation degrades to a silent allow instead (exit `0`, empty stdout, one
line in the hook log). Binaries older than that fix cannot be repaired retroactively,
which is why the invocation in (d) is written to be skew-proof on its own.

## (c) Latency — the sub-100ms budget

The hook is synchronous in the agent's loop (FR-31). Yupana enforces its **own**
wall-clock deadline, `[yupana.policy] deadline_ms` (default **100**). When the
deadline expires, the in-flight analysis is abandoned and the edit is
**allowed**.

Do not rely on the harness `timeout` field for this: it is expressed in whole
seconds and defaults to ten minutes — three orders of magnitude past the budget.
Set it anyway as a backstop (`"timeout": 5`), but the real deadline is Yupana's.

100ms is a deadline, not a measured latency. Without the resident daemon
([Resident Daemon](daemon.md), FR-31; opt-in, `[yupana.serve] use_daemon` defaults
to `false`) the guard builds the call graph per invocation and will exceed 100ms
on large trees — which, by the rule above, means it fails open. That is the
intended degradation, not a bug: on big repos the guard has teeth only once the
daemon serves it.

## (d) Availability failures fail open

Availability failures allow the edit so an unavailable guard does not brick the
fleet. A recognized native patch whose complete contents cannot be reconstructed
is refused instead: the edit tool must not apply unchecked targets.

| Failure | Result |
|---|---|
| `yupana` not on `PATH` | silent with the wrapper below (exit `127` → non-blocking error without it) → edit proceeds |
| `yupana` too old to know the subcommand | exit `2` → **would block**; see below |
| Yupana panics | exit `101` → non-blocking error → edit proceeds |
| Deadline exceeded | exit `0`, silent → edit proceeds |
| Daemon unreachable, unparseable payload | exit `0`, silent (hook log) → edit proceeds |
| Unreadable config | exit `0` + configuration-error line → edit proceeds |
| quipu unprojectable, cache servable | exit `0` → **rules still evaluated**, verdict marked STALE |
| quipu unprojectable, no servable cache | exit `0`, silent per call; said once at session start → edit proceeds |
| Policy says deny | exit `0` + deny JSON → **edit blocked** |
| Recognized `apply_patch` cannot be reconstructed | exit `0` + deny JSON → **entire patch blocked** |

### Failing open is a LAST resort, not the first response to a slow quipu

Fail-open is non-negotiable, but it is not free, and for one failure it was
being reached far too eagerly. The governed plane projects its rule catalogue
from quipu over HTTP, and the hook is a short-lived process **per edit** — so
before aegis-0upyu every edit by every agent issued a live `/query`, and any
one that could not complete in the 2s budget dropped that edit straight to
"allow".

Measured 2026-08-04 on this fleet: **5.2% of all pre-edit invocations, and 19%
of one day's**, failed open on projection timeouts alone. The failure
self-interferes — quipu serves `/query` effectively one at a time, so heavy
graph work is exactly what starves the guard that reads the graph, and the
guard was least available precisely when it mattered most.

The guard now keeps a **durable projection cache** (`projection.json`, beside
`metrics.jsonl` under `$XDG_STATE_HOME/yupana`, overridable with
`$YUPANA_PROJECTION_CACHE_PATH`). Every successful projection writes it; a failed
one serves it. The contract around it is what keeps a cache from becoming its
own silent failure:

- a cache-served verdict is **STALE, never fresh**, and states the cache's AGE
  in seconds — "stale" alone cannot distinguish a slow quipu from a week-old
  catalogue, and those warrant opposite reactions;
- past `[yupana.quipu] projection_cache_ttl_secs` (default 3600, `0` disables
  serving) the cache is **refused** and the guard fails open loudly. A retired
  rule that keeps firing from disk is worse than no rule, because it is
  unfalsifiable from the outside;
- a cache written against a **different endpoint** is refused outright, rather
  than enforcing another deployment's policy while claiming to enforce this
  one's;
- **`served_from_cache` and `fail_open` are different record kinds** and must
  stay that way. One is the guard enforcing last-known policy; the other is the
  guard not running. Collapsing them is what made a soak count unguarded edits
  as clean ones.

Text-rule refresh separates catalogue membership from property retrieval. It
discovers every `TextRule` subclass through the explicit subclass path, then
reads each subject's properties directly. It reconstructs the original query's
required and optional bindings before decoding, including every distinct label,
rationale and exemption. This avoids expensive whole-store optional joins as
the graph grows. Repository landing lookup starts from `landingPolicy` before
checking the repository type; its selected fields and filters are unchanged.

A text-rule hit is reported in at most 300 characters. The report names the
rule id, the matched token, its class and its label, then the rationale
(`rdfs:comment`). A rationale that does not fit is cut to its first sentence
and followed by `Full rationale: Quipu <rule> (rdfs:comment).` The rule id and
the token are never shortened. The full text stays in Quipu.

These reads do not extend the HTTP deadline or the cache TTL. A failed or
explicitly truncated text-catalogue read fails the refresh and preserves the
prior cache. Like the other independently fetched policy planes, discovery and
subject reads do not share a transactional snapshot; a concurrent graph edit
can be reflected across successive refreshes.

### Replay exposure faithfully

A `guard` metrics record produced by the governed plane includes `exposure` and
`repo` alongside `session` and `rule`. These are the same values used for the
decision and emitted on the `governed` record: `public`, `internal`, or `unknown`
for a matching text rule, and `n/a` when exposure was not evaluated. The repo is
the edited file's repository, with `unresolved` when no name was resolved. Other
guard decisions omit both fields. Path recording remains opt-in.

The Dogwood converter preserves these fields. Replay can score rule and exposure
on one session-attributed action; it must not join records by agent and timestamp
or interpret a missing field in older traffic as public exposure.

### Invoke it so version skew cannot block the fleet

The process-error rows above fail open except version skew, which is what
you get by rolling the hook out ahead of the binary, which is the normal
ordering of a deploy. Invoke the guard through this wrapper rather than bare:

```sh
command -v yupana >/dev/null 2>&1 || exit 0
out=$(yupana hook pre-edit) || exit 0
printf '%s' "$out"
```

The first line makes a host without yupana silent: without it the shell itself
prints `yupana: command not found` on every tool call, before `|| exit 0` can
turn the exit into an allow. `|| exit 0` converts *every* non-zero exit — `2`
stale, `101` panic — into an allow. Capturing first and printing only on success also means
a Yupana that dies mid-write contributes **nothing** to stdout, so a truncated
run can never be parsed as a permission decision. Emitting the command bare is
safe only once every host is known to be past the skew fix; the wrapper is safe
now, and stays correct afterwards.

### No verdict, no output

A hook runs on every tool call, and what it prints is shown to the agent and to
the operator watching it on every one of them. So a hook that has **no
verdict** prints **nothing** and exits `0`: no warning, no status line, no
repeated `UNKNOWN`. A verdict still speaks — a deny, an advise-mode violation,
a governed warning with its rule.

- **Diagnostics go to the hook log.** Every `yupana hook …` process points its
  stderr at `$YUPANA_HOOK_LOG`, else `$XDG_STATE_HOME/yupana/hook.log`, else
  `~/.local/state/yupana/hook.log` (rotated at 1 MiB). The reason a guard
  failed open, served from cache, or could not measure an edit is kept there,
  and counted in the metrics spool. `yupana status` shows the last lines of the
  log when asked. Set `YUPANA_HOOK_STDERR=inherit` to keep stderr on the
  terminal while debugging a hook by hand.
- **A state the operator must know is said once, at session start, in one
  line** — never per tool call. `yupana hook session-start` emits it as a
  `systemMessage` when the governed policy cannot be projected (the guard is
  not enforcing it this session) or the Quipu credential is missing:

  ```json
  { "systemMessage": "yupana: governed policy unavailable, so the guard is NOT enforcing it this session; Quipu credential missing or unreadable. Details: `yupana status`." }
  ```

- **A broken local configuration still speaks**, because it is a finding about
  the setup the operator must fix: an unreadable config, malformed globs,
  tripwires or rules that do not compile.

What each no-verdict state used to put in front of the agent, and what it does
now (Claude Code and Codex, `mode = "enforce"` with Quipu configured unless the
row says otherwise):

| State | Before | Now |
|---|---|---|
| Binary absent | `bash: yupana: command not found` on stderr, every call | nothing (`command -v` wrapper) |
| Quipu unreachable | pre-edit `systemMessage` "policy guard failed open … UNGUARDED", post-edit `additionalContext` "trajectory NOT EVALUATED", pre-bash stderr, pre-mcp `systemMessage` "private graph write NOT EVALUATED" on every call | nothing per call; one session-start line |
| Quipu slow (budget exhausted) | as unreachable, after the budget | nothing per call; one session-start line |
| No token | as unreachable | nothing per call; one session-start line naming the credential |
| Projection cache stale or absent | as unreachable | nothing per call; one session-start line |
| Policy mode off | nothing | nothing |
| Not a git repository | as unreachable | nothing per call; one session-start line |
| Unknown tenant | "no capability scope applies to tenant …" advisory | nothing; counted as `scope` with `provenance: unknown` |
| Blast radius unmeasured, deadline exceeded | "blast-radius rules were NOT EVALUATED" advisory | nothing; the guard record carries rule `unmeasured` |
| Resident guard daemon down | "the resident guard daemon is DOWN" advisory | nothing; counted as `guard_daemon_absent` |
| Poll, hold, memory, admission projection failed | "… NOT EVALUATED … loudly fail-open" | nothing; counted per plane |

## Registration

```json
{
  "hooks": {
    "PreToolUse": [
      {
        "matcher": "Edit|Write|MultiEdit",
        "hooks": [
          { "type": "command", "command": "command -v yupana >/dev/null 2>&1 || exit 0; out=$(yupana hook pre-edit) || exit 0; printf %s \"$out\"", "timeout": 5 }
        ]
      }
    ]
  }
}
```

The tenant whose scope applies is resolved from `--tenant`, falling back to the
`BOBBIN_ROLE` environment variable. Shantytown sets `BOBBIN_ROLE` per agent, so
one hook registration serves every role.

## Policy configuration

Policy lives in the shared `.bobbin/config.toml` under `[yupana.policy]`, with the
usual resolution order (project > user > defaults).

```toml
[yupana.policy]
# off     — the guard is inert (default)
# observe — record what the two scope checks would refuse; tell nobody
# advise  — compute and report violations, but never deny
# enforce — deny violations
mode = "off"
deadline_ms = 100
notify_on_fail_open = true

# Per-tenant capability scopes, keyed by tenant/role id.
[yupana.policy.scopes.polecat-3]
allow_paths = ["src/**", "tests/**"]
deny_paths = ["src/config.rs"]
max_impacted_symbols = 25
max_impacted_files = 10
```

A tenant with no scope entry is unconstrained — unless the work-item scope
rung is armed (`[yupana.policy] work_item_scope = "advise" | "enforce"`), in
which case the guard falls back to the OBSERVED scope of the agent's tracked
work item (the paths prior work on it touched, projected from quipu), and an
unknown scope is recorded (a `scope` metric with `provenance: unknown`) and
says nothing: no scope was evaluated, so there is no verdict. An item
with no observed ground of its own is scoped to its parent's — the **derived**
rung, which never hard-denies at any setting (an inference must not block) and
which answers `Allow` for an in-ground edit rather than falling through to
"unguarded". See the Configuration Reference and
`docs/work-scoped-governance.md`. `deny_paths` beats `allow_paths`.
Path patterns are globs matched against the repo-relative path.

With `mode = "advise"` the guard reports what it *would* have denied via
`systemMessage` and never blocks — run a new scope in `advise` for a while
before promoting it to `enforce`.

**An advise run is visible to the operator, not to the agent.** `systemMessage`
surfaces in the user's pane; it does not enter the model's context, and the tool
result of an advised edit is indistinguishable from an unguarded one. Confirmed
by running the same violating edit in both modes on a live pane: `advise`
returned an ordinary success to the model, `enforce` returned the reason.

Two consequences when staging a scope. Agents will not self-correct during an
advise run, so the violation counts you collect are the *uncorrected* rate —
which is what you want for sizing a ceiling. And "agents behaved no differently
under advise" is not evidence that they saw the advisory; they did not. Only
`enforce` puts the reason in front of the model.

The **work-item scope** advise rung is the exception: its out-of-ground notice
is delivered where the agent *can* read it — as `PostToolUse`
`additionalContext` on the post-edit hook, the channel that reaches the model
without blocking. The edit has landed, nothing is prevented, and the agent is
told before its next action that it stepped outside its item's ground — along
with what the graph knows about where it went (which work items' commits
touched that path before, and how each turned out). Silent whenever it cannot
speak honestly: no plate, no scope for the item, an unreachable store, or an
edit inside the ground. An unknown scope is UNKNOWN, not a deviation.

### Observe: collect the data without changing the work

`advise` tells somebody. That changes how an agent works, so an advise run cannot
measure what agents do on their own. `observe` ranks between `off` and `advise`.
It writes a record for each edit or command that a scope check would refuse. It
never blocks, and it writes nothing to stdout or stderr.

```toml
[yupana.policy]
mode = "advise"                  # the other guards keep their mode
work_item_scope = "observe"
action_scope = "observe"
```

Only `work_item_scope` and `action_scope` can observe. Each one still runs at the
lower of its own mode and `mode`.

- **`mode = "observe"`** is safe. The two scope checks can record, and every other
  guard that reads `mode` behaves as `off`: policy rules, tripwires, governed
  policies, blast radius, the buffer verifier and the landing check. A landing
  then writes no certification record. The observed and derived grounds come from
  the local projection cache only, so a missing cache means no record.
- **`poll_mode`, `private_graph_mode` and `config_drift`** accept `"observe"` and
  behave as `off`. They are separate from `mode`: `config_drift` advises by
  default, also under `mode = "observe"`.
- **A declared path scope** normally follows `mode`. With
  `work_item_scope = "observe"` and `mode = "advise"`, a path outside of it is
  recorded and not reported. Under `mode = "enforce"` it is still refused, because
  starting to observe must not remove a boundary. Blast-radius ceilings always
  follow `mode`.
- **The session briefing** says only that the ground is informational.

A scope check records an edit or command only when no earlier guard already
decided it, the same as under `advise`.

One observed edit is one `scope` line in the metrics spool:

| Field | Meaning |
| --- | --- |
| `result` | `observe` |
| `provenance` | `declared`, `observed` or `derived`: which scope the path was outside of |
| `rule` | `allow_paths`, or `deny_paths:<pattern>` |
| `item` | the tracked work item, when one is known |
| `parent` | the parent whose ground was used; `derived` only |
| `path_class` | `source`, `test`, `docs`, `config`, `other`, or `outside` the root |

One observed command is one `action_scope` line with `result`, `provenance`
(always `declared`), `rule` (`allow_targets`, or `deny_targets:<pattern>`),
`item`, and the `class` and `target` of the action. Both kinds also carry `ts`,
`agent` and `tenant`. The path itself is not in the record; see
`metrics.record_paths`.

**No record does not mean permitted.** An edit with no applicable scope, a scope
whose path patterns do not compile, and a command whose target is not clear from
its syntax could not be judged. They leave no record, so do not count them as
allowed.

An older build refuses the word `observe` as a configuration error. Set the
value back to `off` before you install one.

## Tripwires — boundaries with declared effects

A **tripwire** (`[[yupana.policy.tripwires]]`) is the local-config slice of the
governance plane's *Binding / Gate* primitive: it attaches an effect to a
boundary, and the edit itself is the crossing — nothing has to remember to
check the wire. Where a rule says what text may look like everywhere it
applies, a tripwire says what happens *at this boundary*.

```toml
# Touching the boundary at all trips the wire.
[[yupana.policy.tripwires]]
name = "auth-boundary"
paths = ["src/auth/**"]
effect = "deny"                  # warn | deny | throttle
message = "auth changes need the security workflow"   # optional

# Rule-conditioned: trips only when the named rule fires INSIDE the boundary.
# The same rule can advise repo-wide and deny here.
[[yupana.policy.tripwires]]
name = "no-tickets-in-auth"
paths = ["src/auth/**"]
rule = "no-ticket-in-comment"    # a [[yupana.policy.rules]] name
effect = "deny"

# Crossing records an expiring backoff subsequent edits surface. Never blocks.
[[yupana.policy.tripwires]]
name = "hot-file"
paths = ["src/core.rs"]
effect = "throttle"
backoff_secs = 300
```

Semantics, with the ambient `mode` a ceiling throughout:

- **`deny`** blocks under `enforce` and advises under `advise`.
- **`warn`** notifies and never blocks.
- **`throttle`** records a backoff via the same machinery the Post-Action
  Auditor uses; the next edits surface the advisory. It is recorded even when a
  sibling `deny` wire blocks the same edit — the attempt crossed the boundary,
  and the crossing is recorded either way.
- A **path-only** wire trips on any edit whose repo-relative path matches
  (a pure deletion included: the crossing is the edit's target, not its text).
  A **rule-conditioned** wire needs the introduced text and a grammar; without
  them it has no evidence and does not trip.
- One decision per edit: a deny-effect trip decides it, and every tripped wire
  rides in the same message and is recorded as its own constraint evaluation
  (point `PAG`, tree-sitter tier, `fresh` — local config is authoritative).

A misconfigured wire — a malformed glob, a `rule` no rules entry defines, a
`throttle` with no `backoff_secs`, or a wire with no paths and no rule — is a
**loud fail-open**, never a silently inert control: the wire set names each
broken entry once per session and the guard allows.

**Governed tripwires** (`quipu` feature). The same concept with quipu as the
canonical store: an `aegis:Policy` at `boundary:"action"` carrying
`aegis:appliesTo` globs and *no* Selector/Predicate (quipu
`shapes/policies/tripwire.ttl`). They ride the governed plane's one registry
refresh (and its durable cache — a projection failure serves last-known wires,
stale and saying so), and evaluate class-first like every projected policy: a
`hard` wire's `deny` blocks under `enforce`, a `soft` wire never blocks, a
`throttle` wire's declared `aegis:backoffFormula` is compiled into a recorded
backoff. A wire declaring `verificationPoint "PAA"` is skipped at the gate —
quipu's placement law puts soft throttle wires there, and the PAA-side
projection is that seam's sequencing step 2. Effects this seam cannot enforce
(`require-approval`, `record`, …) refuse the projection loudly rather than
decode into an inert wire.

## The action surface (`pre-bash`)

`yupana hook pre-bash` always records resolved actions. Its target-scope arm is
**record-only by default** and stays that way unless a deployment sets
`[yupana.policy] action_scope`, which is `off` out of the box.

```toml
[yupana.policy]
action_scope = "advise"          # off | observe | advise | enforce; `mode` is a ceiling

[yupana.policy.scopes.polecat-3]
allow_targets = ["host:build-*", "service:metrics"]
deny_targets  = ["service:etcd"]
```

Targets are matched as `class:target` against the `(verb, target, class)` a
command resolves to — `host`, `service`, `repo`, `container`. Precedence and the
empty rule match the path halves exactly: `deny_targets` beats `allow_targets`,
and an empty `allow_targets` permits any target rather than none.

**Declared only.** There is no observed rung here: nothing in the graph records
which hosts an item's prior work touched, so there is no record to infer from —
and `declared` is the one provenance the trust ladder permits to hard-deny.

**An abstention is never a violation.** The resolver answers `unknown` for every
command whose target is not unambiguous from syntax — a pipeline, a shell
function, a script that ssh's internally, or a bare hostname with no dot. Those
reach the check as *no check performed*. A guard that refused what it could not
identify would refuse most of the shell, which is why the recognised set is
deliberately small.

**Stage it first.** At [`observe`](#observe-collect-the-data-without-changing-the-work)
only the spool gets the violation. At `advise` the violation reaches the pane as
an advisory (once per session per cause) and the spool, and nothing is refused; at `enforce` the command is denied. The spool's
`action_scope` records say what would have been refused, which is what a
deployment should read before arming the boundary.

### Governed host-memory policy

The same hook projects memory-heavy command policies from Quipu. A policy owns
all of the tunable data: a live command regex in its `Selector`/`Predicate`, and
a `deterministic_threshold` `OperatingPoint` whose `threshold` is interpreted
against the declared calibration basis `MemAvailable GiB`. Yupana reads
`MemAvailable` and `MemTotal` from `/proc/meminfo`; it does not substitute
`MemFree` when the signal is absent.

A matching command below the floor reports the measured available, total, and
governed threshold values. Under `mode = "advise"` it emits a system message and
records a `memory_policy` metric without stopping the command. A hard policy can
deny only under `mode = "enforce"`; changing the floor or matcher is a graph
write and needs no Yupana rebuild. A missing projection, stale cache past its
TTL, unreadable memory signal, or threshold larger than the host's total memory
is loud fail-open.

This event is an agent-harness execution seam. Non-harness launchers must invoke
the same hook contract before execution (for example from a scheduler wrapper);
installing the binary alone does not interpose on arbitrary processes. Do not
claim cron coverage until the cron entry itself is wired through that seam.

### Governed quiet-time build hold

A media quiet-time hold (Plex playing) keeps the fleet launching and working;
it refuses only heavy local builds. The launcher no longer enforces that, so the
pre-Bash hook does. A `Policy` aimed at `aegis:HeavyBuildCommand` owns all of the
data: the live command regex in its `Selector`/`Predicate`, and a
`quiet_time_hold` `OperatingPoint` that names the signal. Its `evidenceSource`
is the Prometheus textfile the fleet writes, its `calibrationBasis` is the exact
gauge series to read, and `maxAgeSeconds` bounds how old that file may be. An
optional `retryAdvice` says when to retry.

The hold examines Bash command positions, including pipeline segments, command
substitutions and literal shell wrappers. The governed regex is anchored at the
resolved executable name; quoted message operands, comments and heredoc prose
are data. An actual build inside an expanding heredoc is still an execution.
Literal executable paths are normalized to their basename. Dynamic commands
remain syntax evidence, not a claim about their runtime expansion.

```turtle
aegis:policy_media_build_hold a aegis:Policy ;
    rdfs:label "media quiet-time build hold" ;
    aegis:targets "aegis:HeavyBuildCommand" ; aegis:boundary "action" ;
    aegis:effect "deny" ; aegis:constraintClass "hard" ;
    aegis:verificationPoint "PAG" ;
    aegis:selector [ aegis:evidenceSource "bash-command" ; aegis:tier "live" ] ;
    aegis:predicate [ aegis:matchType "must-match" ; aegis:tier "live" ;
        aegis:evidenceSource
          "(^|[;&|[:space:]])(cargo[[:space:]]+(build|test|clippy)|just[[:space:]]+(build|test|lint|check))" ] ;
    aegis:operatingPoint [ aegis:kind "quiet_time_hold" ;
        aegis:calibrationBasis "aegis_quiet_time_hold_active{effect=\"no-heavy-builds\"}" ;
        aegis:evidenceSource "/var/lib/node_exporter/textfile/gaming.prom" ;
        aegis:maxAgeSeconds "300" ;
        aegis:retryAdvice "retry after media stops plus lift_delay (`st fleet hold all --status` exits 0)" ] .
```

While the series reads `1`, a matching command is refused. The refusal names the
policy and the series, and gives the retry advice. Commands the regex does not
select (launches, `git`, `st`, editors) are never touched. **The signal fails
closed:** an unreadable or stale textfile, a missing series, or a value other
than `0`/`1` counts as UNKNOWN, and the build is refused. That includes a fleet
that still writes only the unlabelled `aegis_quiet_time_hold_active` gauge, so
mint the policy only after the per-effect gauge ships. **The policy fails open:**
a failed projection is silent and counted, the same as the memory arm. The deployment
mode supplies the default. Without a per-policy override, a hard policy denies
only under `mode = "enforce"`; under `advise` it emits a system message and a
`hold_policy` metric.
For quiet-time hold policies, optional `aegis:enforcementTier` selects enforcement
per policy: `block` lets a hard or escalation hold deny under global `advise`,
and `warn` keeps that hold advisory even under global `enforce`. If omitted,
the hold follows the global mode as before. Global `off` still disables the
guard; soft constraints and effects `allow`, `warn`, or `record` never block.
This override applies only to the hold policy carrying it, so memory-headroom
and edit policies keep their existing global-mode behavior. Set the hold's
tier to `warn` to roll back enforcement without changing other policies.

The hook projects policy only for commands that contain a known build word
(`cargo`, `just`, `make`, `go`, `npm`, `docker` and similar), so a policy that
selects anything else needs that list widened too.

### Governed status-poll policy

Operator directive, 2026-12-02 (aegis-0zz3): crew must not wait on GitHub PR,
check or run status in a background task, a watch, or a sleep loop. A
one-shot status read is fine. The landing goes to pinned auto-merge
(`gh pr merge N --auto --squash --match-head-commit SHA`) or to an ephemeral
job, and the agent takes its next item.

A Policy aimed at `aegis:StatusPollCommand` holds all the tunable data: a
live `bash-command` Selector and one or more exact regex Predicates, ALL of
which must match. The regex engine has no lookahead, so "a loop that reads
status and sleeps" is three predicates. Optional data:

| Property | Meaning |
|---|---|
| `aegis:backgroundOnly "true"` | Select the command only when the harness runs it as a background task (`tool_input.run_in_background`). |
| `aegis:exemptAgentPrefix` | Never apply to an agent whose `SHANTY_AGENT` starts with this prefix, for example `eph-`: ephemeral jobs are the sanctioned waiters. |
| `aegis:exemptVerifiedEphemeral "true"` | Exempt a live job whose recorded session is an ancestor of this hook. Defaults to false. |
| `aegis:retryAdvice` | The governed "do this instead" text. A default naming auto-merge and ephemeral jobs is rendered when absent. |
| `aegis:enforcementTier` | `warn` never blocks; `block` enforces even under `advise`. Absent means the ambient mode. |

Prefix and verified exemptions apply independently. To require proof, remove
the prefix when enabling verification. Only a selected command triggers the
local check. Policies that omit the verified exemption skip this check.

Any launcher can write a Yupana job identity record. Set
`YUPANA_JOB_RECORD_DIR` in the hook process environment to an absolute
directory path. There is no default or working-copy setting. If the variable
is unset, empty or relative, the hook reads no record.

Write `<agent name>.json` directly in that directory. The name may contain
ASCII letters, digits, hyphens and underscores. Both the directory and the
regular file must belong to the hook's effective user, with no group or
other write permission. Neither may be a symbolic link. The file size limit
is 1 MiB. Supply one JSON object with unique keys, for example

```json
{
  "identity_version": 1,
  "name": "worker",
  "state": "live",
  "session_process": { "pid": 42, "start": 700, "boot": "boot-uuid" }
}
```

All fields shown are required. Additional fields are ignored. The version
must be the integer `1`. The string `name` must match the agent name exactly.
The string `state` must be `launching`, `live` or `ending`. The
`session_process` object must identify an ancestor of the hook by integer
process ID (`pid`), integer start time (`start`) and boot UUID string
(`boot`). Linux uses clock ticks since boot and the kernel boot ID. macOS
uses microseconds since the Unix epoch and the boot session UUID.

If any check fails or cannot be performed, the job is unproven and the
poll rule stays in force. A workspace path alone proves nothing. Processes
sharing the same user account can forge records, so this check guards
against mistakes and simple name claims.

Predicates are matched against the command with heredoc BODIES removed, so a
message that mentions `gh run watch` is not a wait. An unterminated heredoc is
treated as a mis-parse and the whole text is matched. Only commands that
contain a `gh` word pay for the projection. Staging is data: born
`enforcementTier "warn"`, then promoted to `block` by a graph write after the
advisory soak, with no Yupana rebuild. A missing or failed projection fails
open silently and is counted. The effective poll mode is `[yupana.policy] poll_mode` when set,
otherwise the ambient `mode`. `poll_mode` accepts `"off"`, `"advise"`, or
`"enforce"`; malformed values fail configuration loading. An unset override
preserves existing decisions and status output.

The poll override may exceed the ambient ceiling, including ambient `off`,
and applies only to the pre-Bash status-poll family. For example:

```toml
[yupana.policy]
mode = "advise"
poll_mode = "enforce"
```

Other policy families retain ambient `advise`. Poll `warn` tiers still advise,
exempt agent prefixes still apply, and foreground one-shot reads stay silent.
An effective poll mode of `off` silences this arm. Human-readable status names
an explicit override; JSON status includes `policy.poll_mode` only when set.

### Quipu-backed disk-impact advisory

The pre-Bash hook also learns the disk cost of commands that commonly create
large artifacts (`cargo`, container builds, package managers, copy/archive
tools, and explicit allocation tools). It snapshots filesystem free space with
`df` before a command and closes that sample when the next matching command
arrives in the same harness session. This is intentionally a filesystem delta,
not a directory walk: hardlinks, deleted-open files, caches outside the working
tree, root, and tmpfs must remain visible as different budgets.

New history uses one stable graph subject per finite command class (such as
`cargo:build` or `npm:install`) and opaque `root|tmpfs|mount:<hash>` filesystem
identity. Repository/cwd names and arbitrary operands never enter that key;
unknown operands map to fixed `other` classes. Raw argv, paths, devices and
mount points are not written. Deltas are signed: positive consumes space and
negative frees it.

The subject holds a cumulative run count, exact maximum, last-seen time and a
fixed 66-bucket histogram. Approximate p90/p95 values are conservative bucket
upper bounds; no raw per-run sample list is retained. A guarded atomic update
replaces the coherent summary. Conflicts have bounded retries; authentication
refusals do not retry, and ambiguous writes require readback before success.

The summary write runs **off the hook path**. The hook hands the closed sample
to a detached `yupana hook disk-record` child in its own process group and
returns at once. The child writes with a 15 s client bound and spools a
`disk_delta_write` event with the outcome (`recorded`, `not_recorded` and why,
or `unreadable_job`). Before this, the write ran inline under a 3 s bound inside
a hook the harness kills at 5 s. Quipu's `/update` p99 was 4.8 s, so writes were
regularly cancelled mid-flight (aegis-u4f). The child keeps the `yupana-hook`
caller label and the hook's provenance environment.

For advice, the guard takes the greater of the exact class maximum and the
legacy signature's latest-100-sample nearest-rank p90. A first class summary
does not prove historical seeding completed, so it cannot remove the retained
legacy floor. Both readers remain active until an authoritative migration
completion contract exists; an error in either leaves the prediction UNKNOWN.
The message states the basis of the bound it used. If the prediction exceeds 80% of current
headroom it emits a `governed, not blocking` message; there is no enforcement
branch. A historical maximum can overestimate later runs, so this is explicitly
conservative advice. Historical raw-node migration is a separate operation and
is never performed by the hook.

No history is **UNKNOWN**, never safe: the matching command is allowed without
pane output, while a `disk_guard_unknown` spool event records why no verdict was
available. Failed history writes or queries also retain their reasons in the
spool. Credential failures add a `quipu_auth_failure` event and disable later
writes for the session; public reads remain available. A governed headroom warning
still speaks. Unrelated commands do not pay for a Quipu round trip and remain
silent. The graph vocabulary is governed by
`CommandDiskImpactObservationShape`; deployments must accept that shape before
expecting samples to accrue.

## What the guard checks

1. **Path scope** (FR-25) — is the edited file inside this tenant's writable
   capability scope?
2. **Blast radius** (FR-12/FR-25) — do the symbols the edit touches transitively
   affect more symbols or files than the scope permits?
3. **Buffer verification** (FR-23, opt-in: `[yupana.policy] verify = true`) —
   does the proposed buffer introduce references that resolve to nothing?
   The same verifier `yupana verify` exposes, run at the blocking seam: a
   hallucinated identifier, a wrong-arity call, or an unresolved `mod` import
   denies under `enforce` and advises under `advise`. Rust-only today (the
   verifier is a tree-sitter-rust pass), scoped to what the edit *introduces*
   (pre-existing breakage is not this edit's business), and inside the same
   `deadline_ms` — a blown budget or unparseable buffer degrades to allow,
   never to a block.

All are computed at the **tree-sitter tier** against the *requesting tenant's*
graph, and every verdict carries that tier tag (FR-3). A tree-sitter blast radius
is an approximation; the ceilings should be set with that in mind.

Alongside the checks, the guard runs a **denied-edit recurrence advisory**
(stage 1 of the semantic-grounded ordering): the verdict spool retains denied
edits as a similarity corpus, and an edit near a prior denial surfaces that
verdict as context — before a refusal's own text, so the refusal arrives
explained, or as a plain notice on an allow. Similarity **never denies**; the
advisory seals its cosine score, threshold, embedding-model id and corpus
watermark so it can be reproduced or falsified.

## Observing the guard — `yupana status`

A guard you cannot observe is a guard you cannot trust: enforcement that has
quietly stopped looks exactly like enforcement that found nothing wrong. So the
policy layer is visible in `yupana status`, resolved for the queried `--tenant`:

```text
  policy      : mode=enforce  scope=configured (allow=1 deny=0 sym≤— files≤3)
  rule set    : none — never loaded (local config only)
```

Two states are reported **loudly** rather than left to silence:

- **`enforce` with no scope for the tenant** — armed in appearance, inert in
  effect — prints a `⚠` caveat (`enforcing_without_scope: true` in `--json`).
  This is the disarm-that-reads-as-healthy shape behind more than one past bug.
- **No signed rule set loaded.** The resident, signed rule cache does not exist
  yet; `status` reports its absence (`signed_rule_set.state: "never-loaded"`)
  rather than omitting it, so the surface is present and its absence is never
  silent. When the cache lands it populates the live rule-set version and age
  into this same field.

`--json` emits the full `policy` object (mode, `scope_configured`, ceilings) and
the `signed_rule_set` state for `st doctor` and other tooling to gate on.

## Native Codex edits

Register `yupana hook pre-edit` on `PreToolUse` with matcher `apply_patch`.
Native Codex sends a patch in `tool_input.command`, potentially covering several
files. Yupana evaluates each file, preserves the session and tool-call IDs, and
returns the strongest outcome across the patch. Native patch advisories use
`hookSpecificOutput.additionalContext` so Codex delivers them to the model.
Moves check both source and
destination scopes. No files are written by the guard.

The parser reconstructs exact-context patches for verification while passing only
added lines to introduced-text rules. Unchanged context is not newly introduced
text. Missing or ambiguous anchors, fuzzy matches and unsupported patch syntax
produce an explicit UNKNOWN metric with `response: denied` and refuse the entire
request through `permissionDecision: deny` (exit 0). No earlier target in a
multi-file patch is admitted when a later target cannot be reconstructed.
Denials are emitted on every invocation; session advisory deduplication cannot
hide them. Resubmit supported syntax with unique, ordered context for every hunk.
The parser's uncertainty does not establish that the native edit tool would
reject the patch itself.

This reconstruction boundary is separate from the availability contract above:
an unavailable binary, config error or timeout still follows its existing
fail-open behavior. It does not certify coverage for edits performed through
arbitrary shell commands.

`guard` records in the metrics spool measure edit evaluations. Signed
`landing-*` certifications measure push/merge evaluations: the two populations
must not be combined when assessing a landing-policy soak.

## CI-map coverage

The pre-push CI advisory reads governed `CiJob` → `LocalCommand` mappings and
intersects their path globs with the outgoing change. A complete map with no
matching scope is quiet; an absent map is UNKNOWN. Under the existing noise
policy, the latter is counted as `ci_shift_unknown` in the metrics spool.

Failed or truncated projections are refused before selecting commands. Invalid
coverage markers, malformed globs, and blank job, label, command or scope bindings
also refuse the projection. Direct callers of the selector receive UNKNOWN for
an invalid or empty scope list, even when another check would match. Partial
knowledge must not certify that a push is unaffected or run a partial check set.

These checks validate legacy map integrity, not command trust or repository
isolation. **Legacy graph commands cannot execute.** The hook reports UNKNOWN
for selected legacy checks, and both legacy executor entrypoints are retired.
The detached entrypoint refuses without IO; the background compatibility
entrypoint starts no command and publishes no result. A previously saved result
does not establish a current check outcome.

### Repository-owned static advice

`ci_authority::plan` is a pure, non-executing ADVISE planner. The graph selects
only a canonical `forge-host/owner/repository` and a stable check ID. It cannot
provide argv, shell text, budgets or other executable content. Unknown fields,
partial projections, cross-repository references, duplicate IDs and unknown
checks refuse the whole plan, including nonmatching references.

The repository owns a reviewed JSON manifest:

```json
{
  "schema": 1,
  "repository": "github.com/example/project",
  "source_sha": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
  "checks": [{
    "id": "syntax",
    "argv": ["scripts/check-static"],
    "scopes": ["src/**"],
    "static_only": true,
    "network": false,
    "timeout_seconds": 30,
    "output_bytes": 65536
  }]
}
```

Its graph selection input is:

```json
{"truncated": false, "checks": [
  {"repository": "github.com/example/project", "check_id": "syntax"}
]}
```

The caller must independently verify the checkout's canonical repository,
source revision and reviewed manifest digest. **A digest supplied by the graph
or mutable manifest is not review authority.** The planner checks those
independent inputs for consistency; it does not authenticate a review, discover
the origin, load a manifest from disk, or authorize execution. The hook has no
activation adapter for this planner yet.

Advice carries repository, full source revision, manifest digest, check ID,
manifest-owned argv and proposed budgets. Inputs are capped at 64 KiB each,
64 check definitions/references and 1,000 changed paths. Only declared static,
network-disabled checks with at most 30 seconds and 64 KiB output each are
eligible; selected time budgets must total at most 60 seconds. These are plan
constraints, **not a claim of process sandboxing or enforced child limits**.
There is no child executor. Missing mappings remain UNKNOWN; a complete valid
nonmatching map is quiet.

Activation, authenticated review loading, dirty-tree/symlink checks, process
isolation, bounded child execution and fresh result receipts need a separate
reviewed adapter before any command can run. No map is enrolled by this source
change, and no enforcement mode changes. Local advice supplements complete
hosted CI and independent review; it does not establish reduced CI failures.

## Private graph writes

With the `quipu` feature and a configured projection, set
`[yupana.policy] private_graph_mode = "advise"` to stage this family.
It inherits `mode` when unset. A successful empty catalogue stays silent.
The example declaration below
uses placeholder data. Repeat `privateNamePattern` for alternative Rust regexes
and `protectedDestination` for HTTP(S) origins. Omit `enforcementTier` to follow
the mode. As with status polling, `warn` caps enforcement at advice and `block`
can enforce under advice. Off always wins. Only a blocking constraint with
effect `deny` can refuse a call.

The bundle registers `pre-mcp` on Claude Code and Codex for Quipu and
knowledge tools across server aliases. OpenCode needs a separate adapter.
The generic `quipu_tool` gateway uses the endpoint path and nested `input`.
A missing or invalid endpoint reports **NOT EVALUATED**. The guard assumes
matching write tools and ingest scripts use a protected service when no
explicit server is visible. Read and retract tools pass.

Bash coverage comes from the deployment's existing `yupana hook pre-bash`
call. Keep that call and its environment, including any host-granted
`YUPANA_LANDING_OVERRIDE`. If there is no Bash guard, register one
`PreToolUse` command matching `Bash` that runs `yupana hook pre-bash`,
passes the event JSON on stdin and forwards stdout to the harness.
The bundle leaves this registration to the host to avoid double evaluation.

Bash evaluation pairs each curl or wget destination with its own data,
including clustered curl options, forms, heredocs and posted files.
It checks `ingest-episode.py`, `graph-extract` and remote `quipu` or `qp`
writes with `--server`. Local `--db` commands pass. For Python heredocs,
`python3 -c` and `node -e`, the guard uses a text test for a protected
origin, write path and private name in the same program. It can associate
unrelated literals or miss computed values. Removal-only update text passes.

For the ingest script, the guard separates posted data from option values:

- Posted data is each file operand, the value of `--turtle` or `--file`, `-`,
  a heredoc and a `< file` redirect.
- `--recover` and `--reconcile` name a journal directory. The guard reads
  its `body.json`, which holds the exact bytes that are sent. The other files in
  the directory are not posted, so the guard does not read them. A `body.json`
  that is missing, a symlink, too large or not readable reports
  **NOT EVALUATED**.
- The values of `--task`, `--client`, `--assert-distinct`, `--distinct-reason`,
  `--distinct-reasons`, `--directive-traceability-due-at`, `--graph`,
  `--reason-file` and `--retracted-result` are not posted files, so a file they
  name is not read. A private name in the value itself is a finding.
- An unknown option can be a switch before a posted file, or it can take a
  value. If the next word is a regular file, the guard reads it as posted data.
  If it is not a file, the guard checks its text only, and reports
  **NOT EVALUATED** unless it could read other posted data in the command.
- `--help`, `--version` and `--survey-conventions` post nothing and pass.

A variable in any of these words is an unresolved payload. A private name found
in one part is reported ahead of another part that cannot be read.

Unresolved destinations and curl configuration files report **NOT EVALUATED**.
A variable in a header or payload for a known unrelated host stays quiet.
A variable payload or missing body on an explicit posting method at a
protected write path counts as unreadable.
The guard reads up to eight regular files per invocation, each
up to 1 MiB plus one overflow byte, relative to the hook working directory.
A protected write with unreadable data reports **NOT EVALUATED** and follows
the policy's response. This prevents a missing or oversized file from silently
bypassing enforcement. Unreadable tool arguments report **NOT EVALUATED** and
fail open. An unavailable projection, or an older cache without this family,
fails open silently and is counted as `private_graph_unknown`.

SPARQL Update parsing exempts pure removals. Mixed updates check insert templates
and destinations. Invalid updates are scanned as ordinary writes. Passing this
guard grants no deletion rights. Dynamic shell expansion, directory changes,
encoded or piped data, file replacement after inspection, unlisted clients,
server aliases outside the configured origins and runtime variable bindings
can escape inspection. Use server authorization for a security boundary.

Run `just private-graph-cases` for offline acceptance checks against isolated
hook processes. Each expected denial also runs with the policy removed.

```turtle
{{#include private-graph.ttl}}
```
