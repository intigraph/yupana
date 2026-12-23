# Releasing yupana

Releases are cut by `release-plz` from conventional commits on `main`. The
`Release` workflow builds and attaches the platform archives to the GitHub
release. The crates.io lane remains separately gated as described below.

`release-plz` creates a **draft**, which is excluded from `/releases/latest`.
After the native builds finish, the publisher checks all three archives and
checksum sidecars, uploads them with `SHA256SUMS`, and verifies each remote
asset's uploaded state and size. Only then does it publish the draft and mark
a stable release latest. A failed build, upload, or verification leaves the
draft unpublished, with the previous complete release still latest.

Publication jobs are serialized per tag so one upload cannot race that tag's draft
publication. An already published, complete release is a no-op on rerun; the
publisher retains those original assets even if the rebuilt archives differ.
For a legacy incomplete public
release, restore draft state before rerunning the workflow. Tagged prereleases
are created with the prerelease flag; existing drafts preserve their flag.
Prereleases are never marked latest.

## Binary archives

The shared `release-binaries.yml` workflow builds natively on three runners:

| Archive platform suffix | Rust target | Runner |
|---|---|---|
| `x86_64-linux-gnu` | `x86_64-unknown-linux-gnu` | `ubuntu-22.04` |
| `aarch64-apple-darwin` | `aarch64-apple-darwin` | `macos-15` |
| `x86_64-apple-darwin` | `x86_64-apple-darwin` | `macos-15-intel` |

Each `yupana-v<VERSION>-<PLATFORM>.tar.gz` contains the executable `yupana`
and a relative `hank -> yupana` symlink. The Linux suffix retains its historical
spelling for existing installers. Each archive has a `.sha256` sidecar, and
`SHA256SUMS` covers all three archives. The build preserves the release feature
set: `mcp,langs-extra,quipu,golden-path`.

Pull requests build and unpack all three archives using that same workflow,
then execute both command names and check the exemplar/verifier/verdicts CLI
surfaces on the native runner. They upload CI artifacts without publishing a
release. Release runs check out the resolved version tag before building; a
single publishing job verifies the complete set and checksums before upload.
The crates.io lane waits for successful archive publication as well as its
existing first-publish gate.

Older releases may contain only the Linux archive. The standalone
`scripts/install-release.sh` remains Linux-only; on macOS use the archive
instructions in the README or a platform-aware package manager.

## The signed apt repository

After the release assets are published, the **Notify signed apt repository**
job sends a `release-published` repository dispatch to `scbrown/apt`, whose
publisher then repackages the release. The job needs the repository secret
`APT_DISPATCH_TOKEN`: a fine-grained token restricted to `scbrown/apt` with
Contents write access. A person must set it.

When the secret is missing, the job prints a warning, skips the dispatch and
succeeds. The apt publisher also polls for new releases on a schedule, so the
release still reaches the index, only later. GitHub can delay scheduled runs by
hours; to publish sooner, start the publisher by hand from its Actions page.

When the secret is set, the job fails if the request cannot be sent or if GitHub
answers anything other than 204, so a broken credential stays visible.

After setting the token or correcting the credential or network problem, rerun
that job alone. It rebuilds nothing:

```sh
gh run rerun <release-run-id> --job <notify-apt job id>
```

Confirm delivery in the [publisher
runs](https://github.com/scbrown/apt/actions/workflows/publish.yml). A
`repository_dispatch` run should appear shortly after the release. Run
`python3 tests/apt_dispatch.py` to exercise the step offline.

## The crates.io lane

The lane was introduced before the first registry publication under the current
crate name. Its first successful publish therefore claims that name. Check the
registry before planning a release; this historical rationale is not a receipt
for the current publication state.

That is why the publish is gated:

```text
repository variable   CRATES_PUBLISH_ENABLED
unset / not "true" -> the lane runs in DRY-RUN mode and publishes nothing
"true"             -> the lane publishes
```

Setting it is a deliberate act, and the first publish is Stiwi's under his own
token. A crates.io version cannot be unpublished (only yanked) and a name cannot
be released, so this is not a decision the release automation should make on
anyone's behalf.

The gate is a **variable rather than a comment** because a constraint that lives
only in prose does not survive the merge that lands it. It is deliberately not a
skipped job either: a skipped job is invisible, whereas the dry-run branch says
in the log that it published nothing.

## Why the publish lives in `release.yml`, not `crates.yml`

`crates.yml` triggers on `release: [published]`. `release-plz` creates the
release with `GITHUB_TOKEN`, and GitHub does not trigger workflows from events
raised by `GITHUB_TOKEN` — the same mechanism that stops its tag pushes
triggering the `binary` job, which that workflow already documents at length.

So on a real release `crates.yml` **does not run at all**. On quipu that exact
shape left crates.io six versions behind while the publish workflow showed a
green run (aegis-pb4rzi); here it left the crate unpublished. `crates.yml`
remains as the manual lane only.

## Do not read a green publish run as a publish

The dry-run branch skips both authentication and `cargo publish`, so it goes
green without exercising either. A publish job whose success is compatible with
the registry not moving is a check that cannot fail. Both ends are now handled:
the dry-run branch says in the log that it published nothing, and the real
branch ends by polling crates.io and **failing** if the registry does not serve
the version it was asked to publish.

**Verify a publish by the registry, not by the workflow.** crates.io requires a
`User-Agent`; without one it answers `403`, which reads as "blocked" or "absent"
rather than "you forgot a header".

```bash
curl -s -H 'User-Agent: your-name (contact)' \
  https://crates.io/api/v1/crates/yupana | jq -r '.crate.max_version'
```

## The guards

`scripts/ci/crates-publish-guard.sh` refuses, and every refusal holds **with
Trusted Publishing fully working**. Do not reason that the lane is safe because
TP is unconfigured: a procedure whose safety depends on another system being
broken is not safe, it is untested, and it expires silently when that system is
fixed.

| refusal | why |
|---|---|
| version ≠ the version the caller declared | `cargo publish` ships whatever `Cargo.toml` holds, regardless of which tag invoked it |
| a prerelease **version** | checked on the version, not a release object's `prerelease` flag — the release lane runs from a push, where there is no release object |
| a ref named `rehearsal-*`, `*-rehearsal`, `test-*` | a throwaway rehearsal tag must not reach the registry |

`expected-version` is required with no default: the release lane reads the **git
tag**, the manual lane takes an **operator input**. Deriving it from `Cargo.toml`
would compare a number to itself.

Run `scripts/ci/crates-publish-guard.sh --selftest` to see all of them, plus a
**control** arm asserting that a valid publish is permitted — without which the
suite could not tell a correctly strict guard from a uniformly broken one. CI
runs it in `Pre-commit checks`.

## Rehearsing

`just release-tests` exercises the actual publisher with an isolated `gh`
transport and `/releases/latest` model. Its positive control demonstrates the
old early-publication failure; the draft tests check latest at every mutation,
including partial uploads, transient errors and falsely successful uploads.
It neither contacts GitHub nor creates a tag. CI runs the same tests through
the pre-commit publication hook, and `just test` includes them.

For an authorized live binary rehearsal, use an approved version tag whose
release is still draft or absent, and the `Release` workflow's manual input.
The tag must match the manifest version. Observe the draft and latest release
throughout the run, then confirm all seven uploaded assets precede the final
publication. An already published complete tag exercises the idempotent rerun.
Do not use this to bypass a publication hold.

Do not rehearse by pushing a throwaway tag named for a release. The guard
refuses `rehearsal-*` and `test-*` refs by name, which is the intended
behaviour: on quipu the documented rehearsal fired a real publish attempt (run
`33959092337`) and failed only because TP was unconfigured.

To exercise the lane, dispatch `crates.yml` with an explicit `version` and
`dry_run: true` — the default.
