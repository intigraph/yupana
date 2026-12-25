//! The stable identity of one signed landing record.

/// The spool key for one governed landing.
///
/// The acting agent is PART OF THE KEY, not decoration. `ts` is whole seconds
/// and the hash covers only the command text, so without the agent two landings
/// of the SAME command inside one second collide.
/// [`crate::action_certification::append`] refuses a colliding id whose signed
/// payload differs, so the second verdict would be missing from the spool.
///
/// The OUTCOME is part of the hash for the same reason. One agent can retry
/// inside a second with a different outcome: refuse, arm an override, retry.
/// Keeping the refusal and dropping the allow manufactures a false positive in
/// the evidence that decides whether the policy may block.
///
/// A byte-identical retry by the same agent still dedupes: the id matches AND the
/// signed payload hash matches, which `append` treats as an idempotent re-send.
/// That property is load-bearing and is asserted in the tests.
pub(super) fn landing_record_id(ts: u64, agent: &str, outcome: &str, evidence: &str) -> String {
    format!(
        "landing-{ts}-{agent}-{}",
        &format!("{:x}", md5_ish(&format!("{outcome}\0{evidence}")))[..8]
    )
}

/// The part of a verdict a same-second retry can change.
pub(super) fn landing_outcome(result: &str, override_granted: bool) -> String {
    if override_granted {
        format!("{result}+override")
    } else {
        result.to_string()
    }
}

/// A tiny non-cryptographic digest, used ONLY to give a record a stable id per
/// distinct command. Not a hash anyone should rely on — the record's integrity
/// comes from its ed25519 signature, not from this.
pub(super) fn md5_ish(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x1000_0000_01b3)
    })
}
