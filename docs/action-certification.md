# Agent action certification

`yupana certify` is the signing boundary between a host action guard and the
ActionRecord corpus. The guard observes facts; Yupana compares each ordered
`expected`/`observed` check, derives `certified` or `uncertified`, signs the
decision, and appends it to JSONL. Promotion stays off the push path.

The record is `aegis-action-certification/v1`, `kind: "action"`, and is a strict
superset of the replay record: `record_id`, `correlation_id`, `session`, `ts`,
`agent`, optional `item`, `verb`, `target`, `target_class`, `tenant`, and
`result`. Push/land evidence adds `repo`, full `sha`, `ref`, `remote_authority`,
and `scope_provenance` containing a graph query/transaction identity and
`as_of`. `target` remains the canonical repo entity; `repo` does not replace it.

Checks are ordered `{id, expected, observed, evidence_ref}` entries. Yupana
adds `outcome`; every mismatch yields a stable `<check_id>_mismatch` reason.
Missing bead references are represented by omitting `item` and including an
unsatisfied `bead-present` check. Negative attempts are signed and retained,
not dropped. One ActionRecord query selects both outcomes and keys on
`certification_status`; reason and check details are optional projections.

The signature covers all input fields, computed checks, status, reason codes,
scope provenance, verifier/key identity, and timestamp. The envelope records
Ed25519, `signed_payload_hash`, canonicalization version, `verdict_id`, and a
`key_id` derived from the public key. The existing `yupana verifier` command
creates the host key and prints the public key. Its Quipu
VerifierRegistration must bind verifier, key id/public key, and validity
interval; rotations create a new key id rather than rewriting old records.

Initial action vocabulary is `push` and `land`. Required checks are
`bead-present`, `item-match`, `in-progress-at-check`, `repo-owner-match` or
`sanctioned-handoff`, and `sha-repo-binding`. The later hook seam supplies
these observations from `aegis-tnpf6h`; certification itself does not enforce
the push. Replay and policy consumers must count all attempted records and may
filter only after ingestion.

Example:

```sh
yupana certify --key-path yupana-signing.pk8 \
  --spool action-certifications.jsonl < action.json
```

Library consumers can authenticate an envelope with
`action_certification::verify(record, issuer_public_key)`. The public key must
come from an independently trusted registration. Verification checks the
signature and derived decision fields; it does not establish the truth of
the signer's observations. Exact-target admission has additional requirements
described in [the admission contract](design/landing-admission.md).

## Recording an off-hook gate decision

With the `quipu` feature, an external guarded merge can call `record-action`
after evaluating its gate. Pass the same action JSON accepted by `certify`,
plus a positive integer `pr` and `gate_decision` (`allow`, `refuse`, or `unknown`).
Use the full 40-character head commit in `sha`, the destination in `ref`, and
an object for `scope_provenance`. Keep `record_id` stable across retries of the
same observation; a different observation needs a new ID.

```sh
yupana record-action --key-path yupana-signing.pk8 \
  --spool action-certifications.jsonl --tenant worker < merge-action.json
```

The explicit key and spool paths should match the guard's configured paths.
`--tenant` overrides the input tenant when supplied. The adapter preserves the
ordered checks and appends a `gate-permitted` check: only `allow` satisfies it.
It stores `pr` and `gate_decision` in the signed `scope_provenance`. Both refused
and unknown attempts therefore remain uncertified even with no caller checks.
An allowed gate with a failed caller check also remains uncertified.

For valid command-line arguments, this bookkeeping command exits zero and writes
nothing to stdout or stderr, including on malformed JSON, missing or invalid
keys, spool failures and conflicting record IDs. It never creates a signing key,
contacts a service or executes a merge. An identical retry produces one spool
row; a conflicting retry preserves the original. Exit zero is **not** proof of
persistence: consumers must inspect the spool separately. The caller must retain
its own gate decision regardless of recording success. Use `certify` for explicit
error reporting during diagnostics.
