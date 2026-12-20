# Addendum: Golden-Path Conformance Guard

> **Status: BUILT (first cut), behind the `golden-path` Cargo feature** —
> `src/goldenpath/` implements the grammar and the check; the surfaces are
> `yupana_path_check` over MCP and `POST /path/check` on the daemon (both
> feature-gated; the feature joined the CI matrix in the same change). Where
> the implementation made a choice the design left open, the section says so
> inline under **As built** — most notably: projected paths are supplied
> per call like `StatePolicy` (a stale resident copy would enforce
> yesterday's blessing), and deviation is decidable only against a complete
> plan, so FR-41's per-action flow reports progress and hazards rather than
> hard deviations. This addendum extends
> [yupana-spec.md](yupana-spec.md) and the game-state addendum
> ([neuralamplifier-harness.md](neuralamplifier-harness.md)) with the
> enforcement half of the golden-paths design. The ontology and blessing
> ladder live in camayoc (`docs/design/golden-paths.md`); the storage,
> pruning, and promotion mechanisms live in quipu
> (`docs/design/golden-paths-blessing.md`). FR numbering continues from the
> game-state addendum (last: FR-39).
>
> Per the lesson recorded at the top of the game-state addendum: when any part
> of this ships, this banner must be corrected in the same change — a reader
> who believes a capability is absent does not look for it, and one who
> believes it is present builds on a hole.

## Why yupana

A golden path is a blessed trajectory: a pruned, human-promoted record of how
verified-successful work actually went, stored and governed in quipu. Its
enforcement half is a *guard*: given an agent working a work item that
declared `followsPath`, evaluate each proposed action — and whole proposed
plans — against the path, and answer within a deadline. That is yupana's
existing shape three times over:

- the **pre-edit hook** (FR-30) already guards proposed actions inside a
  deadline + fail-open contract;
- the **game-state harness** (FR-35..39) already generalized the guard from
  code edits to arbitrary ingested fact graphs and declared-effect orders;
- the **quipu policy-projection path** (`src/hook/rule_planes.rs`) already
  delivers governed rules into the hot path, with projection freshness served
  on every verdict.

The conformance guard is those three seams composed, pointed at trajectory
steps instead of edits or board moves.

## New requirements

### FR-40 — Blessed-path projection

Project golden paths at blessing level L3 (advisory) and above from quipu
into the guard's rule registry, over the existing policy-projection path.
Each projected path carries:

- its **level** (L3 advisory / L4 blessed) — the level decides the effect
  ceiling below;
- its **conformance grammar version** — the step-matching contract is defined
  once, shared with quipu's backtest, and versioned; a guard verdict and a
  backtest must never silently disagree about what "conforming" means;
- its **exemplar citations** — a warn or deny must be able to say "because
  this concrete work succeeded this way," exactly as exemplar-carrying
  policies do today.

Projection freshness is served on every conformance verdict, as it is on rule
verdicts today. **As designed**, paths are a new rule plane beside the
existing policy planes, not a reuse of one: their applicability is keyed by
the tenant's declared `followsPath`, not by selector match.

**As built:** the projection is carried per call, exactly as the board
guard's `StatePolicy` list is — the request supplies the projected paths
(`ProjectedPath`: grammar version, level, pattern, dead ends, exemplars,
`projected_at`), because a stale resident copy would enforce yesterday's
blessing while looking current. `projected_at` is echoed on every verdict and
omitted rather than faked when the projection carries none. A
`constraint-backing` level does not even parse (`src/goldenpath/grammar.rs`) —
an unsigned L5 cannot enforce as if it were signed.

### FR-41 — Step-conformance verdicts

Given a tenant whose work item declared `followsPath <path>`, evaluate each
proposed action against the path's step grammar and return a verdict naming:

- the matched path step, or the deviation (which step was expected, what was
  proposed instead);
- any `deadEnd` hazard the proposed action matches — "exemplars tried this;
  it did not help" is served as advisory context even when nothing blocks;
- the path's level and this verdict's effect.

Effects by level, inside the existing deadline + fail-open contract of FR-30:

| Path level | Effect |
|---|---|
| L3 advisory | `warn` only — conformance and deviations are recorded, nothing blocks |
| L4 blessed | `warn` by default; `deny` is opt-in per tenant, exactly like the FR-30 guard's deny arm |
| L5 constraint-backing | out of scope for this addendum — gated on verdict signing (the game-state addendum's Phase-4 caveat); until verdicts are signed, a path-derived verdict is trusted-advisory and must not be presented as an authorization decision |

Deviation is not failure: an L3/L4 deviation verdict is *input to the
record* (quipu stores it; the promotion gates consume it as traffic), not a
judgment that the agent is wrong. Paths are demoted when conformers start
failing; that evidence only exists if deviation and conformance are both
recorded faithfully.

**As built:** under gp-grammar/1 gaps are allowed, so an OPEN trajectory
never hard-deviates — a future step could always match the next pattern
element. The check therefore takes a mode: `progress` (this FR's per-action
flow) reports pattern progress, dead-end hazards, and unevaluated steps, and
never denies; `deny` is reachable only in `plan` mode (FR-42), where the
submitted sequence is the whole intent and deviation is decidable — and only
for a blessed path with the caller's explicit `deny: true`.

### FR-42 — Plan pre-check (what-if over a step sequence)

Before executing, an agent submits a *planned* step sequence and receives the
whole plan's conformance report in one call: matched steps, deviations,
dead-end hazards, and the first point at which the plan leaves the path.
This generalizes `yupana_whatif` (FR-38) from one proposed order to an
ordered sequence, evaluated against the projected path rather than the board
rules. Same surface family: `yupana_path_check` over MCP, `POST /path/check`
over HTTP.

## Requirement status

Audited against `main` at `fdfd6544bb631ca6233dd0ddda9d4a54457ed291`. The
requirement text above is the design and is kept as written; this section
says, clause by clause, what the code does today. "Built" cites source and
tests; "proposed" means the clause has no implementation yet.

### FR-40 status

| Clause | Status | Evidence |
|---|---|---|
| Paths carry their level (L3 advisory / L4 blessed) | built | `PathLevel` in `src/goldenpath/grammar.rs`; `the_projected_path_serialization_round_trips` in `src/goldenpath/grammar_test.rs` |
| L5 constraint-backing cannot be projected as enforcing | built | `constraint_backing_does_not_parse_as_a_level` in `src/goldenpath/grammar_test.rs` |
| Paths carry their conformance grammar version, and the guard refuses a version it does not implement | built | `GRAMMAR_VERSION` in `src/goldenpath/grammar.rs`; the version check in `check()` in `src/goldenpath/check.rs`; `a_grammar_version_mismatch_is_unevaluated_not_approved` (`src/goldenpath/check_test.rs`); `a_grammar_this_build_does_not_implement_is_409` (`src/daemon/path_http_test.rs`) |
| Paths carry exemplar citations, and verdicts cite them | built | `ProjectedPath.exemplars` and `PathCheckReport.exemplars` |
| Projection freshness is served on every verdict | built, with a caveat: omitted rather than faked when the projection carries no `projected_at` | `a_conforming_plan_reports_no_effect_and_its_freshness` and `freshness_is_omitted_rather_than_faked` (`src/goldenpath/check_test.rs`); `a_conforming_plan_answers_200_with_the_verdict_and_its_freshness` (`src/daemon/path_http_test.rs`) |
| Project L3+ paths **from quipu** over the existing policy-projection path (`src/hook/rule_planes.rs`) | proposed | No golden-path code reads from quipu or `rule_planes.rs`. The caller supplies `paths` on each request (`CheckBody` in `src/daemon/path_http.rs`; `PathCheckRequest` in `src/mcp/goldenpath_tools.rs`). Choosing which paths are L3 or higher is the caller's job. |
| Paths form a resident rule plane keyed by the tenant's declared `followsPath` | proposed | There is no resident plane and no tenant binding. `follows_path` is a request field, and `check()` finds it in the supplied set. |

### FR-41 status

| Clause | Status | Evidence |
|---|---|---|
| Evaluate each proposed action against the path's step grammar | built as `mode: "progress"`, which takes the whole work-so-far sequence rather than one action | `CheckMode::Progress` in `src/goldenpath/check.rs`; `progress_mode_never_deviates_and_never_denies` (`src/goldenpath/check_test.rs`) |
| Name the matched path step | partial: the verdict gives a count (`matched` of `pattern_len`), not the step that matched | `PathCheckReport` in `src/goldenpath/check.rs` |
| Name the deviation (step expected, action proposed instead) | partial, and plan mode only: `first_deviation` gives `pattern_index` (the expected element) and `after_step` (the last step that matched). It does not name the proposed step that broke conformance. Progress mode never reports a deviation (see **As built**). | `Deviation` in `src/goldenpath/grammar.rs`; `a_deviating_plan_names_the_first_deviation_point` (`src/goldenpath/check_test.rs`); `order_is_not_negotiable_and_the_anchor_is_named` (`src/goldenpath/grammar_test.rs`) |
| Serve `deadEnd` hazards as advisory context even when nothing blocks | built | `hazards()` in `src/goldenpath/grammar.rs`; `hazards_warn_even_in_progress_mode` (`src/goldenpath/check_test.rs`); `hazards_name_the_step_and_carry_the_note` (`src/goldenpath/grammar_test.rs`); `a_hazardous_deviating_plan_warns_and_names_both` (`src/daemon/path_http_test.rs`) |
| Verdict carries the path's level and its effect | built | `PathCheckReport.level` and `.effect` |
| L3 advisory: `warn` only | built | `advisory_paths_never_deny_even_when_asked` (`src/goldenpath/check_test.rs`) |
| L4 blessed: `deny` is opt-in **per tenant** | built per **call**, not per tenant: `deny: true` on the request, and only in plan mode | `blessed_paths_deny_only_on_opt_in` (`src/goldenpath/check_test.rs`); the `deny` field in `src/daemon/path_http.rs` and `src/mcp/goldenpath_tools.rs` |
| Runs inside FR-30's deadline + fail-open contract | proposed | The check is a synchronous pure function called from `POST /path/check` and `yupana_path_check`. It is not wired into `yupana hook` and has no deadline of its own. |
| Deviation and conformance are recorded in quipu as promotion traffic | proposed | Nothing in Yupana writes verdicts to quipu. Recording them is left to the caller. |
| Empty registry → refusal (409 / MCP error), never zero findings | built | `an_empty_path_registry_is_refused_not_reported_clean` and `an_undeclared_path_is_refused_naming_what_was_held` (`src/goldenpath/check_test.rs`); `checking_with_no_projected_paths_is_409_not_200` (`src/daemon/path_http_test.rs`); the MCP error arm in `src/mcp/goldenpath_handlers.rs` (no MCP-level test exercises it) |

## Honesty rules (carried over, not optional)

- **An empty path registry is refused, not reported clean.** `followsPath`
  declared but no projected path loaded → refusal (409 / MCP error), never
  zero findings. Zero findings over a registry that was never loaded is a
  green light over a dead backend — the exact failure the game-state guard
  already refuses for an empty board.
- **Every verdict names its projection freshness.** A conformance verdict
  enforcing yesterday's blessing says so.
- **Unevaluable is reported as itself.** A step the grammar version cannot
  evaluate appears in an `unevaluated` list, exactly as `selectorLang
  "sparql"` refusals do today — never silently skipped. **As built:** a step
  with no v1 signature (no `action_kind`) is listed by index in the
  verdict's `unevaluated_steps` (`src/goldenpath/check.rs`); a whole path
  under a grammar version this build does not implement is a refusal, not a
  verdict with a list (`a_grammar_version_mismatch_is_unevaluated_not_approved`
  in `src/goldenpath/check_test.rs`).
- **No level inflation.** A verdict carries the path's level; an advisory
  path's verdict is never presented with blessed-path weight.

## Honesty / dependencies

- This was written as **net-new engineering** on existing seams. The step
  grammar (`src/goldenpath/grammar.rs`) and the sequence evaluator
  (`src/goldenpath/check.rs`) now exist behind the `golden-path` feature. A
  resident path rule plane does not: projected paths are supplied per call
  (see FR-40 **As built** and the requirement status above).
- FR-41 and FR-42 depend on FR-40; FR-40 depends on quipu's blessing pipeline
  producing projectable paths at all (quipu's
  `golden-paths-blessing.md`, itself design-only).
- The conformance grammar is a shared contract with quipu's backtest and must
  ship versioned from the first cut, or backtest-justified promotions and
  live verdicts will drift apart invisibly.
