//! Hosting-layer overclaim reporting, split from `project` for size.

use super::ProjectedPolicy;

/// Report every policy claiming a hosting layer stronger than the one that will
/// evaluate it (SARC I6, `H-SARC-I6`).
///
/// A LOUD FAIL-OPEN: the mismatch is recorded and the policy is projected
/// anyway. Refusing to project it would disable a rule that does still work —
/// trading a documentation defect for an enforcement gap, which is the worse of
/// the two by a wide margin. The rule then evaluates at the layer that is real,
/// and the trace records that layer, so the audit checker verifies the claim
/// against the record instead of taking the claim.
pub(super) fn report_overclaims(policies: &[ProjectedPolicy]) {
    let claims: Vec<(String, Option<crate::hosting::HostingLayer>)> = policies
        .iter()
        .map(|p| (p.rule.name.clone(), p.hosted_at_layer))
        .collect();
    let notices = crate::hosting::audit_projection(&claims, crate::hosting::YUPANA_HOSTS_AT);
    if notices.is_empty() {
        return;
    }
    crate::metrics::emit(
        "hosting_overclaim",
        &[
            (
                "actual_layer",
                crate::hosting::YUPANA_HOSTS_AT.as_str().into(),
            ),
            ("count", (notices.len() as u64).into()),
            ("notices", notices.into()),
        ],
    );
}
