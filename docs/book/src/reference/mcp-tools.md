# MCP Tools

Yupana exposes its capabilities as MCP tools, over stdio and streamable-HTTP.
Tools use the `yupana_*` naming convention, alongside Bobbin's `bobbin_*` and
Quipu's `quipu_*` on the same agent.

A parallel REST HTTP API (a per-tool endpoint for the broker and other
non-MCP consumers) is served by the [resident daemon](daemon.md) (`yupana
daemon`, FR-27/FR-31). With `[yupana.serve] use_daemon = true`, the graph tools
here become thin clients of the same resident engine.

Build with the `mcp` feature and run `yupana serve` (stdio) or `yupana serve --http`
(streamable-HTTP on `[yupana.serve] mcp_http_port`, default 3040).

```bash
cargo build --features mcp
yupana serve            # stdio, for a local agent
yupana serve --http     # streamable-HTTP at http://127.0.0.1:3040/mcp
```

## Read-only stdio startup

With `yupana serve --read-only --quiet`, clients normally send `initialize`
first. Some clients, including AGY 1.6.4, send a discovery probe first.

```json
{"jsonrpc":"2.0","id":1,"method":"server/discover","params":{}}
```

Yupana recognizes one such request on the first line only. The line must fit
within 4096 bytes including the terminating newline. Use exactly the fields
shown above, with an integer or string ID and an empty object for `params`.
Yupana replies with the same ID and keeps the stream open.

```json
{"jsonrpc":"2.0","id":1,"error":{"code":-32601,"message":"Method not found"}}
```

On `-32601`, send `initialize`, wait for its response, then send
`notifications/initialized` before listing or calling tools. The probe grants
no access. The 4096-byte limit applies only to probe detection. Larger
`initialize` requests still reach the normal handshake. Writable stdio and
HTTP skip probe detection.

To replay both startup sequences offline against the local binary, run this
from the repository root.

```bash
cargo test --features mcp --test mcp_stdio
```

The tests compare the initialization responses and check that both paths
expose the same seven read-only tools. They also cover buffered input,
malformed and repeated probes, and tool requests before initialization.

## Read-only stdio sessions and tenant labels

Launch `yupana serve --read-only --quiet` in the project directory. For
`yupana_symbols`, that directory determines which files the session can read.
Changing `--tenant` changes the label in `yupana_status`. It neither selects
another directory nor authenticates the caller.

A `-32601` reply to `server/discover` means the optional method is unavailable.
It says nothing about tenant access. The two-root fixture repeats each session
with and without the AGY 1.6.4 probe. After initialization, both sequences
return the same local symbol and reject paths into the sibling directory.

### What the status fields establish

- With no label, `tenant` is `(single-tenant)`. A supplied label is echoed
  even when unknown. The same behavior holds with explicit
  `[yupana.tenancy]` limits, which do not register tenant names.
- Without a usable resident layer, `tenant_layer` is null. A matching daemon
  can report its active overlays even for an unknown session label.
  The MCP symbols request to that daemon carries only `file`. The label
  does not select a tenant overlay or deny local reads.
- A daemon reporting another root receives no symbol query. Yupana uses the
  launch directory's transient graph instead. In both sibling directories,
  relative and absolute paths into the other directory fail with `-32602`.
  A filename found only in the other directory yields no symbols and the
  same error code. A subsequent same-name lookup returns the local definition.

These checks cover `yupana_symbols` on separate roots. They provide no
per-label isolation guarantee inside a shared root. The [daemon](daemon.md)
has a separate contract for explicitly tenant-scoped requests. For example,
`/callers?symbol=leaf&tenant=a` returns HTTP 412 without a tenant layer.

Replay the synthetic sessions with
`cargo test --features mcp --test mcp_stdio_roots`. The daemon fixture
uses an ephemeral loopback listener and distinct disk and resident symbols.

## Live tools

| Tool | Purpose |
|------|---------|
| `yupana_status` | Base ref, tenant, available tiers, Quipu settings |
| `yupana_symbols` | Symbol tree for a file |
| `yupana_references` | Definition site(s) of a symbol, by name or by position |
| `yupana_analyze` | Files/symbols summary for a subtree |
| `yupana_callers` | Direct callers of a symbol (who calls it) |
| `yupana_callees` | Direct callees of a symbol (what it calls) |
| `yupana_communities` | Densely-connected symbol clusters (deterministic Louvain, FR-9) |
| `yupana_impact` | Blast radius — transitive callers, N hops; reconciles against a `cochange` set (FR-11) |
| `yupana_dataflow` | Local data dependence; `interprocedural: true` opts into Rust CPG |
| `yupana_verify` | Verdict on a **proposed** edit buffer, before you write it (FR-23/FR-24) |
| `yupana_promote` | Promote a subtree's facts to Quipu — SHACL-validate, then write (needs the `quipu` feature) |
| `yupana_ingest` | Load generic (non-code) facts into the hot board graph (FR-35; needs the `game-state` feature) |
| `yupana_guard` | Check proposed orders against game-state policies (FR-37; needs the `game-state` feature) |
| `yupana_whatif` | Speculative, uncommitted impact of an order set over the board (FR-38; needs the `game-state` feature) |
| `yupana_path_check` | Conformance of a plan or work-in-progress against a blessed golden path under gp-grammar/1 (FR-41/FR-42; needs the `golden-path` feature) |

`yupana_symbols` enumerates the same code graph as callers and impact: the
expected root-matching resident daemon when available, otherwise the transient
multi-language graph. Relative and absolute paths within the analysis root are
accepted, including cached files deleted from the working tree. When the graph holds no symbols for a file, the tool returns an error;
that absence cannot distinguish an unindexed, unsupported or symbol-less file.
It never reports that such a file is empty. Each symbol retains its tier and
start line. End lines are served when known from the transient graph and omitted
when the resident protocol does not carry them; the tool does not re-parse a
newer file to invent extents for an older snapshot.

The last three are the **game-state harness**. They are registered on every
build, as `yupana_promote` is, and refuse with a message naming the feature when
it is absent — a tool that accepted a board and silently did nothing would be
worse than one that is missing, because the caller would believe it had guarded.
See [The Game-State Harness](../concepts/game-state.md).

## `yupana_references`

Give it `symbol` **or** a position (`at_file` + `at_line`, plus optional
`at_col`), not both concerns at once.

Names over-connect: a real tree has twelve `build`s, and asking by name gets all
twelve. When you are reading code you know *where* you are, so point at it:

```json
{ "at_file": "src/beta.rs", "at_line": 7 }
```

The position resolves to the innermost symbol enclosing that line, and the reply
holds **that symbol alone** — it does not re-expand to every symbol sharing its
name, which would restore the ambiguity the position was given to remove.

`at_col` is one-based and requests LSP precision. An LSP result carries complete
start/end line+column spans and `tier: "lsp"`. With no language server or
resolvable build, the request degrades to the **name-based** tree-sitter result,
which may intentionally contain multiple same-named definitions and carries
`tier: "treesitter"`. It never ignores the column while claiming precision.
Passing a partial position is an error.

Position requests always take the transient build, never the resident daemon:
`/references` does not carry the node spans a position needs.

## `yupana_verify`

Pass the full proposed contents of a file; get back `ok` plus any violations.
Only violations the edit *introduces* are reported — the file's current contents
are the baseline, so pre-existing breakage is not blamed on the edit.

**Always read `unchecked` alongside `ok`.** At the tree-sitter tier there is no
type information, so `type-violation` is never decided, and method calls,
path-qualified calls, imports, locals, and closures are deliberately left alone
rather than guessed at. `ok: true` means "nothing this tier can see is wrong",
not "this compiles".

Every response carries a `tier` tag; structure-reading requests will accept a
`tenant` parameter as multi-tenancy lands (Phase 3).

### CPG dataflow opt-in

`yupana_dataflow` accepts `interprocedural: true` in a build with `mcp,cpg`.
The `function`, `var`, `forward`, `hops`, and `path` selectors keep their roles;
the result becomes the CPG report described in [CLI reference](cli.md#rust-cpg-dataflow-cpg-feature),
including source-qualified witness paths, control edges, diagnostics, and search
truncation. Both the report and its facts carry `tier: "cpg"`. Omit the flag for
the existing intra-procedural response. Without `cpg`, requesting the flag returns
an error rather than silently substituting a tree-sitter answer.
