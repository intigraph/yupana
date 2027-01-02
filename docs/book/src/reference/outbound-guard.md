# Outbound approval guard

The outbound adapter refuses a selected human-facing send unless a protected
producer supplies fresh, signed direct-user approval and a domain content-gate
verdict of **send** for the exact attempted message. It does not send anything.
Unknown actions refuse; a generic successful certification is insufficient.

This is separate from the existing fail-open edit and command hooks. Run the
outer adapter as a harness **PreToolUse** hook, with a timeout of at least ten
seconds:

```sh
python3 /managed/scripts/guard-outbound.py \
  --yupana /managed/bin/yupana \
  --policy /protected/outbound-policy.json \
  --receipts /protected/outbound-receipts
```

The wrapper invokes `yupana hooks guard-outbound`. The plural `hooks` command
does not use the singular hook command's parse-error fail-open path. Missing,
old, failing, malformed or silent backends produce a denial. Input acquisition
and backend execution each have a three-second deadline. Input is bounded at
one MiB; backend output is bounded at eight KiB. Only fixed decision codes reach
the harness; message text, recipients, parser errors and backend stderr do not.
The wrapper has Python's standard-library dependency and requires a POSIX host.

## Protected producer and configuration

The policy pins a revision digest, separate approval and gate issuer public
keys, a maximum age of one to 3,600 seconds, exact non-send tool names and
explicit send adapters. Adapter JSON pointers select message text, recipient
and thread from the actual tool input. Replies/forwards can require a thread;
new-message adapters bind an absent thread explicitly. Match tool names exactly.
Validate each mapping against its actual connector contract before activation.

Do not put a mutable tool schema or issuer key in tool input. The policy,
receipt store, hook configuration and wrapper must be controlled outside the
agent's write authority. A broadly available host signing key, an environment
variable or another agent repeating “the user approved” does not establish human
approval. A shared Unix identity is not that isolation boundary. Existing
generic certification commands are not an approval issuer.

The protected producer must show the user the complete operation, including
all recipients, thread, subject, formatting and attachments, and attest a direct
user-chat approval of those exact inputs. A generic instruction to send unseen
drafts is insufficient. The content-gate producer independently checks the same
operation. Do not mint production keys or infer an issuer from a received proof.

Both receipts use the existing signed action-certification envelope. The
approval has `verb: approve-outbound`, `result: approved`, and a satisfied
`human-approval` check whose expected and observed values are `direct-user-chat`.
The gate has `verb: content-gate`, `result: send`, and a satisfied `content-gate`
check whose expected and observed values are `send`. Evidence references are
SHA-256 digests, not private content. Both have
`target_class: outbound-human-message`, `sha` equal to the exact text SHA-256,
and `target` equal to the recipient/thread fingerprint. Signed scope provenance
binds `policy_revision` and `action_sha256`. Future or expired evidence refuses.

`action_sha256` covers the entire actual tool name and input, with recursively
sorted object keys and unchanged array order and string values. The text hash
uses UTF-8 bytes without trimming or Unicode/newline normalization. Adapters accept only top-level text, recipient and thread fields plus an
explicit subset of literal `subject`, `cc` and `bcc` fields. Undeclared fields,
attachments, external drafts, file references and nested schemas refuse before
receipt verification. CC and subject changes invalidate approval even when body
text is unchanged. Hashing a reference cannot freeze its backing bytes; these
references are unsupported rather than treated as approved content. The store entry is `<action_sha256>.json` with
`approval` and `content_gate` records; moving old evidence under a new lookup
name cannot repair its signature binding. Signature verification requires a
build with the existing `quipu` feature; other builds refuse sends.

## Browser and coverage limits

A raw coordinate click or keypress does not contain the composed message.
Never populate its supposed current text/hash from the approval receipt: that
would compare the proof to itself. Such browser actions remain refused until
a protected browser adapter can independently establish current composed text,
destination and exact operation. Screenshot/read-only or draft tools may be
explicitly classified as non-send only after their actual contracts are reviewed.
An unknown action must be classified by the operator before retrying; a blind
permission dialog is not a substitute for exact-text approval.

The generic shipped hook bundle is unchanged. Enabling this blocking hook
requires a reviewed tool matcher/catalogue, protected issuer custody and normal
managed installation. A matcher omitting a connector or script-based escape
does not guard that path. CLI fixtures do not prove installed harness coverage,
DOM freshness, one-shot delivery, browser race freedom or live enforcement.
This guard does not replace the domain content gate or a send adapter's own
duplicate-delivery protections. Receipt lifetime alone is not single-use proof.

## Qualification

`just outbound-tests` exercises backend failure, bad output, deadlines, privacy
and zero fake dispatches. Rust tests cover exact signed input bindings, changed
text/destination, blocked gate, relayed approval, keys, expiry and revision.
The `outbound_guard` integration tests run actual CLI/wrapper processes with
fresh synthetic keys: unapproved browser click, changed-text send and missing
gate refuse before the fake dispatch; exact receipts and draft creation allow.
No real account, message, private policy or credential is used.

Before claiming production acceptance, observe a refused real-harness fixture
with zero dispatches, an approved fixture pass, configuration/issuer custody,
all covered execution paths and a rollback to a documented safe manual path.
Source tests and a valid signature alone are not installed acceptance.

## Shantytown GitHub publication

A protected Shantytown controller invokes `yupana github-publication` directly
for each agent-authored PR or issue description, comment, review or reply,
including edits and queued retries. Leave human text alone. The command makes
no network requests. Other commands and existing approval guards still apply.

The binary embeds the same owner-neutral default pair as the repository
pendant. Set exact owner names in the controller user's
`$HOME/.config/bobbin/config.toml` under a trusted absolute home directory.

```toml
[yupana.github_publication]
owners = ["example-org", "example-lab"]
```

Use a regular file without symlinks. On Unix the file and directories through
the home directory must belong to the home owner and disallow group and other
writes. Checkout settings and CLI overrides cannot grant authority. Matching
ignores ASCII case and covers every repository for each owner. Outside that
set, including absent or invalid settings, refer each send to the operator.
There is no one-use consent consumer, so these attempts always fail.

Pass one JSON object of at most 1 MiB on stdin and close the stream.

```json
{"repository_id":123,"repository":"example-org/project","operation":"comment","target":"issue:42","agent":"job-7","body":"Thanks."}
```

The controller must verify the positive repository ID, canonical GitHub
destination, operation and target, bind the original agent from its session
or job record, and protect HOME and the executable. Never forward untrusted
requests directly. The command cannot authenticate its caller. Send only the
returned JSON object's `body` on exit zero for that exact request. Any error,
or missing or malformed output, blocks the send.

The six fields above are the entire protocol. For queued sends the controller
must independently match the original author to the bound job before calling
Yupana. Refuse missing or conflicting evidence. The delivery process, account,
message and caller-supplied flags cannot identify the author. Send each inline
comment separately. Keep bodies out of logs, shell commands and arguments.
The final paragraph for a verified author named `job-7` is exactly

```text
-- 🤖🏠 Sent by [Shantytown](https://github.com/intigraph/shantytown) agent `job-7`
```

The command never repairs the agent's text. It returns the text unchanged, apart
from line breaks at the very end, and adds the footer if it is not there yet.
Running it again on its own output gives the same bytes.

### What the footer check refuses

The command parses the final body as GitHub Flavored Markdown and refuses it
unless the last top-level block is a paragraph that is exactly the footer of
the verified agent. When in doubt it refuses, with the same fixed message.

| Refused | Examples |
|---|---|
| The footer would not be a visible paragraph | An open comment, code fence or `<pre>`. A footer in a list, quote, table, footnote or link definition |
| Raw HTML that may still be open | `<details>`, `<div>` or `<table>` without its end tag, end tags in the wrong order, `<div/>` |
| HTML elements outside a fixed list | `<template>`, `<svg>`, `<script>`, `<bdo>`, `<ruby>`, `<rp>`, `<tfoot>`, and placeholders such as `<name>` outside code |
| HTML attributes outside a fixed list | `hidden`, `dir`, `style`, `class`, `id`. Permitted: `align`, `alt`, `colspan`, `height`, `href`, `media`, `open`, `rowspan`, `src`, `srcset`, `start`, `title`, `width` |
| HTML that is displayed in another place | `align` other than `center` on a table, caption or image. A `<summary>`, `<caption>` or `<thead>` that is not first. Text in a table outside its cells |
| Footnotes | GitHub shows them after the last paragraph |
| A second attribution | "Sent by" and then a reference to the project, anywhere in the body. The robot and house emoji side by side, also as `:robot:` and `:house:` or `:derelict_house:` |
| Invisible direction characters | Every character with the Unicode property `Bidi_Control`, also as an entity such as `&rlm;`, and also in code |
| Characters that parsers take differently | NUL, and a carriage return without a line feed |
| Text too small to read | More than two nested elements that make text smaller, such as `<sub><sub><sub>`. See below |
| Nesting deeper than 50 levels | Quotes in quotes, lists in lists |

A second attribution counts in code, comments and tooltips too. It is matched on
its letters: spaces, invisible characters, character references, line breaks,
case, accents, emphasis, punctuation and lookalike letters make no difference.
Text that a reader cannot see is no distance between two words.

- **Reference.** This is the project name in any form, such as `Shantytown`,
  `intigraph/shantytown` or a bare URL. It is also a link or image that leads to
  the project, whatever its text says. The reference counts when it starts
  within 40 letters after "Sent by". A link to the project without these words
  before it passes.
- **Text that may be out of view.** The body of `<details>`, the alternative text
  of an image, struck-out text, a formula and the source of a diagram are judged
  both with and without that text, in every combination.
- **Small text.** These elements count, in HTML and in Markdown together: `sub`,
  `sup`, `small`, `code`, `tt`, `samp`, `kbd`, `pre` and `h4` to `h6`. They are
  the ones that GitHub's published style sheet (`@primer/css` 22.3.5) or a
  browser shows smaller, and `h4`. Two levels pass, because `<sub><sup>` is in
  use and still readable: at 75% each, 16 pixels become 9. A third level leaves
  less than 7, so it is refused whatever the text says. A code span in
  `<sub><sup>` is a third level.
- **Blank characters.** These count as spacing: all characters with the Unicode
  property `Default_Ignorable_Code_Point` (`DerivedCoreProperties.txt`, Unicode
  16.0), such as the Hangul fillers; the blank characters U+2800, U+13441,
  U+13442 and U+1D159 outside that property; and combining marks, which are drawn
  on the letter before them.
- **Formulas.** Any text between two dollar signs may be a formula. A paragraph
  with a command such as `\phantom`, or with a dollar sign and then a `%`, is
  refused when its words could form the claim in any order, or with any of its
  words left out.
- **Tables.** The cells are checked in any order, because a reader can follow a
  column as well as a row.
- **Right-to-left letters.** Hebrew, Arabic and similar letters can change the
  order in which the words around them are displayed. The result depends on the
  width of the page, so the command does not compute it. If a body has such
  letters, it is refused when its words could form the claim in any order. Other
  right-to-left text passes.

Ordinary text with these words is refused too, so rephrase it. Write tags and
placeholders as code: GitHub drops an unknown tag such as `<name>` from the
displayed text anyway.

Closed code blocks, closed `<details>`, tables, lists, task lists, images and
comments pass. That includes a marker comment such as `<!-- name:abc -->` in its
own paragraph directly before the footer.

### What is not promised

- **Other wordings.** "Posted by another agent", or "Sent by another agent"
  without a reference to the project, is not recognized as a second attribution
  unless it has the emoji pair. The same holds for a reference that starts more
  than 40 letters after "Sent by", or that uses a short link or another name.
- **Pictures.** Text in an image is not read, nor is text that only appears when
  a formula or diagram is drawn, such as a letter written as its number
  (`\unicode`) or the result of a macro.
- **Diagrams.** The source of a diagram is judged as a whole. A comment inside it
  counts as visible, and the order of its parts is the order in the source.
- **Small or thin characters.** Superscript letters such as `ᵃ` and marks such as
  the modifier apostrophe `ʼ` are letters for Unicode. They count as visible,
  also inside two levels of small text. So does each emoji name, such as `:zap:`.
- **The reader's settings.** The size of small text comes from the style sheet
  above. An app, an email or a browser with other settings can show it smaller.
- **Scrolled text.** Text beyond the right edge of a wide code block or table
  counts as visible.
- **GitHub's own rendering.** It was not tried. The parser is
  [comrak](https://github.com/kivikakk/comrak), a Rust port of GitHub's published
  `cmark-gfm`. The version and settings that GitHub runs are not public.

Known differences between the parsers and GitHub, and what the command does
about them:

- Older `cmark-gfm` versions stop reading code spans after an unmatched run of
  backticks. A paragraph with a stray backtick and a `<` inside a code span is refused.
- Older versions do not accept `--` inside an inline comment. Such a comment is
  refused if it contains a `<`.
- The parsers limit nesting differently. The command stops far below either limit.
- GitHub cleans the HTML after parsing and then adds emoji, mentions, alerts,
  math and diagrams. The command does not run these steps. It knows the robot
  and house emoji names, and treats every other emoji name as an unknown letter.
  It does not know what a math command does, only that it may hide or move text.

### Early hook checks

The paired controller uses the embedded rules independently of hook mode.
With the `quipu` feature, managed Shantytown agent hooks can also set
`shantytown_github = true` under `[yupana.policy]` in the user configuration.
This option defaults to false. Checkout settings cannot change it.
With Quipu enabled and both rules projected, enforce mode denies recognized
direct `gh pr` and `gh issue` sends in pre-bash and selected GitHub writes
through `mcp__github__` and `mcp__codex_apps__github_` in pre-mcp.
Neither hook receives verified author evidence. A projected pair without
owners grants no automatic permissions.

Advise mode only warns. Off and observe are silent. A send these checks
allow prints nothing. When the projection or the rule pair is missing there
is no verdict, so the checks are inactive and silent, and each miss is counted
as `github_policy_unknown` in the metrics spool. Session start reports an
unreachable projection once, but not a missing endpoint or rule pair.

Pre-bash recognizes these forms of `gh`, with options before or after the verb:

- `gh pr` and `gh issue` with `create`, `new` or `comment`, and `gh pr review`,
  whatever their options are.
- `gh pr` and `gh issue` with `edit`, `close` or `reopen`, when they carry a
  body, a body file or a comment. The value may be a separate word or joined to
  the option, as in `-bText`, `-Ffile` or `--body=Text`.

It does not recognize these, which can also publish text:

- `gh api`, also when it writes a comment, review or description.
- `gh release create` and `gh release edit`, with `--notes` or `--notes-file`.
- `gh pr merge` with a commit subject or body, and `gh pr revert`.
- A changed title without a body, and `gh pr edit` or `gh issue edit` without
  options, which asks for the text in a terminal.
- Other commands such as `gh gist`, `gh project` and `gh label`.
- A group or verb from a shell variable, a `gh` alias or extension, a script
  file, another program, a browser and queued delivery.

Keep the protected controller check at the final send boundary on every attempt.
