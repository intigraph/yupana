//! Is the item on the plate the item this job was started for?
//!
//! Two independent publishers answer "which work is this": the plate, rewritten
//! as the session moves on, and the launcher, which exports one task label when
//! a job starts. This compares them so that disagreement can be COUNTED. It is
//! never a condition of the landing: nothing here reaches the decision, or the
//! checks that `certification_status` is computed from.
//!
//! `unsatisfied` is not always a fault. A job started for a bundle of items
//! keeps the bundle in its label while the plate names one member, and the hook
//! does not query the tracker to find out. `job_item` is recorded so that a
//! reader can resolve the membership.

use super::landing_provenance;
use super::{Landing, LandingRequest};
use serde_json::Value;

/// The job kinds the launcher starts. A label with any other kind is not a form
/// this build knows, so it names no item.
const JOB_KINDS: [&str; 5] = ["review", "merge", "triage", "task", "apply"];

/// The item in a job label, `eph-<kind>-<item>`.
///
/// `None` for every other form, including a plain role name (a session that is
/// not a job) and `eph-<kind>` (a job started without an item).
fn job_item(task: &str) -> Option<&str> {
    let (kind, item) = task.strip_prefix("eph-")?.split_once('-')?;
    let well_formed = item.starts_with(|c: char| c.is_ascii_alphanumeric())
        && item
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'));
    (JOB_KINDS.contains(&kind) && well_formed).then_some(item)
}

/// `item_match`, and `job_item` when the label names one.
fn fields(task: Option<&str>, plate_item: Option<&str>) -> Vec<(&'static str, Value)> {
    let job = task.and_then(job_item);
    let verdict = match (job, plate_item.filter(|item| !item.is_empty())) {
        (Some(job), Some(plate)) if job == plate => "satisfied",
        (Some(_), Some(_)) => "unsatisfied",
        _ => "not-applicable",
    };
    let mut fields = vec![("item_match", verdict.into())];
    if let Some(job) = job {
        fields.push(("job_item", job.into()));
    }
    fields
}

fn observed(plate: Option<&crate::plate::Observation>) -> Vec<(&'static str, Value)> {
    let task = std::env::var("SHANTY_TASK").ok();
    fields(task.as_deref(), plate.and_then(|p| p.item.as_deref()))
}

/// The landing record's provenance: the plate's publisher facts and the match.
pub(super) fn scope_provenance(scope: Value, plate: Option<&crate::plate::Observation>) -> Value {
    let mut scope = landing_provenance::scope_provenance(scope, plate);
    for (key, value) in observed(plate) {
        scope[key] = value;
    }
    scope
}

/// Count a landing that no policy governs, typically a topic-branch push.
///
/// Metrics spool only, never the signed one, and fail-silent like every other
/// metric: [`crate::metrics::emit`] swallows its own errors.
pub(super) fn count_not_applicable(
    request: &LandingRequest,
    landing: &Landing,
    plate: Option<&crate::plate::Observation>,
) {
    let (git_ref, ref_resolution) =
        crate::hook::landing_attribution::recording_ref(landing, &request.git_ref);
    let mut fields: Vec<(&str, Value)> = vec![
        ("repo", request.repo.clone().into()),
        ("ref", git_ref.into()),
        ("ref_resolution", ref_resolution.into()),
        ("verb", request.verb.into()),
        // Claimed even when unknown: `emit` would otherwise fill it from a plate
        // read that is not scoped to this session.
        ("item", request.bead.clone().into()),
    ];
    fields.extend(observed(plate));
    if let Some(plate) = plate {
        fields.extend(plate.record_fields());
    }
    crate::metrics::emit("landing_not_applicable", &fields);
}

#[cfg(test)]
#[path = "landing_item_match_test.rs"]
mod tests;
