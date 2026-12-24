//! `observe`: record what a scope check would refuse, and tell nobody.
//!
//! Nothing in this module returns text, writes to stdout or stderr, or changes
//! an outcome. That is why it does not share the advise path: a message that is
//! never built cannot reach the agent.
//!
//! No constraint evaluation is attached to the decision either. The verdict
//! spool keeps an unsatisfied one as a denied edit, and the recurrence advisory
//! would later quote it to the agent.
//!
//! An edit that no scope could judge leaves NO record. It is not a permitted
//! edit, and a reader must not count it as one.

use std::path::Path;

use super::scope_arm::ScopePlane;
use super::HookInput;
use crate::config::YupanaConfig;
use crate::policy::{Mode, Scope, ScopeProvenance, Violation};

/// One edit that a scope check would have refused.
#[derive(Debug)]
struct Hit {
    provenance: ScopeProvenance,
    parent: Option<String>,
    rule: String,
}

/// Observe a tenant that HAS a declared scope. Returns whether the declared
/// path rules were hit and recorded, in which case the edit is decided.
///
/// An ambient `enforce` keeps its declared boundary: starting to observe must
/// not remove a refusal. A declared scope with no path rules says nothing about
/// paths, so the work item's own ground is observed instead.
pub(super) fn declared(
    config: &YupanaConfig,
    input: &HookInput,
    scope: &Scope,
    tenant: &str,
    rel: &str,
    plane: Option<&ScopePlane>,
) -> bool {
    if config.policy.effective_work_item_scope() != Mode::Observe {
        return false;
    }
    let item = crate::plate::current(input.session_id.as_deref());
    if !has_path_rules(scope) {
        ladder(config, Some(tenant), rel, item.as_deref(), plane);
        return false;
    }
    if config.policy.mode == Mode::Enforce {
        return false;
    }
    let hit = declared_hit(scope, tenant, rel);
    if let Some(hit) = &hit {
        record(hit, item.as_deref(), rel);
    }
    hit.is_some()
}

/// Observe the ladder: a declared path scope when the ambient mode itself is
/// `observe`, else the work item's observed ground, else its parent's.
pub(super) fn ladder(
    config: &YupanaConfig,
    tenant: Option<&str>,
    rel: &str,
    item: Option<&str>,
    plane: Option<&ScopePlane>,
) {
    let ambient = config.policy.mode == Mode::Observe;
    let scope = tenant.and_then(|t| Some((t, config.policy.scopes.get(t)?)));
    if let Some((tenant, scope)) = scope.filter(|(_, s)| ambient && has_path_rules(s)) {
        if let Some(hit) = declared_hit(scope, tenant, rel) {
            record(&hit, item, rel);
        }
        return;
    }
    if config.policy.effective_work_item_scope() != Mode::Observe {
        return;
    }
    let Some(item) = item else { return };
    // Under an ambient `observe` the governed check does not run, so it leaves
    // no plane. Read the local copy; never query, because a query can be loud.
    let local = if plane.is_none() && ambient {
        cached_plane(config)
    } else {
        None
    };
    let Some(plane) = plane.or(local.as_ref()) else {
        return;
    };
    if let Some(hit) = ground_hit(item, tenant.unwrap_or("unidentified"), rel, plane) {
        record(&hit, Some(item), rel);
    }
}

fn has_path_rules(scope: &Scope) -> bool {
    !(scope.allow_paths.is_empty() && scope.deny_paths.is_empty())
}

/// A scope whose globs do not compile cannot judge a path, so it hits nothing.
fn declared_hit(scope: &Scope, tenant: &str, rel: &str) -> Option<Hit> {
    if !scope.glob_errors().is_empty() {
        return None;
    }
    let violation = scope.check_path(rel, tenant)?;
    Some(hit(ScopeProvenance::Declared, None, violation))
}

/// The same order as `scope_arm`: the item's own ground when it has one, and
/// its parent's only when it has none.
fn ground_hit(item: &str, tenant: &str, rel: &str, plane: &ScopePlane) -> Option<Hit> {
    if let Some(scope) = plane.scopes.scope_for(item) {
        let violation = scope.check_path(rel, tenant)?;
        return Some(hit(ScopeProvenance::Observed, None, violation));
    }
    let parent = plane.parents.as_ref()?.parent_of(item)?;
    let violation = plane.scopes.scope_for(parent)?.check_path(rel, tenant)?;
    Some(hit(ScopeProvenance::Derived, Some(parent), violation))
}

fn hit(provenance: ScopeProvenance, parent: Option<&str>, violation: Violation) -> Hit {
    Hit {
        provenance,
        parent: parent.map(str::to_string),
        rule: violation.rule,
    }
}

fn record(hit: &Hit, item: Option<&str>, rel: &str) {
    crate::metrics::emit("scope", &fields(hit, item, rel));
}

fn fields(hit: &Hit, item: Option<&str>, rel: &str) -> Vec<(&'static str, serde_json::Value)> {
    vec![
        ("provenance", hit.provenance.as_str().into()),
        // Null claims the field, so `emit` cannot fill it from a plate that
        // belongs to another session. Null fields are not written.
        ("item", item.into()),
        ("parent", hit.parent.clone().into()),
        ("rule", hit.rule.clone().into()),
        ("path_class", path_class(rel).into()),
        ("result", Mode::Observe.as_str().into()),
    ]
}

/// What KIND of path was edited. The path itself stays behind
/// `metrics.record_paths`, as it does on every other record.
fn path_class(rel: &str) -> &'static str {
    let path = Path::new(rel);
    // `relative` returns the absolute path for a file outside the root.
    if path.is_absolute() || rel.starts_with("..") {
        return "outside";
    }
    let in_dir = |names: &[&str]| {
        path.parent().is_some_and(|dir| {
            dir.components()
                .any(|part| names.iter().any(|name| part.as_os_str() == *name))
        })
    };
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("");
    if in_dir(&["test", "tests"]) || stem.starts_with("test_") || stem.ends_with("_test") {
        return "test";
    }
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
    match ext {
        "md" | "rst" | "txt" => "docs",
        "toml" | "yaml" | "yml" | "json" | "ini" | "cfg" => "config",
        "rs" | "py" | "sh" | "js" | "jsx" | "ts" | "tsx" | "go" | "c" | "h" | "cpp" | "java"
        | "rb" => "source",
        _ if in_dir(&["docs"]) => "docs",
        _ => "other",
    }
}

#[cfg(feature = "quipu")]
fn cached_plane(config: &YupanaConfig) -> Option<ScopePlane> {
    if !config.quipu.enabled {
        return None;
    }
    let now = crate::projection_cache::now_secs();
    let cached = crate::projection_cache::load_servable(
        &crate::projection_cache::cache_path()?,
        &config.quipu.endpoint,
        config.quipu.projection_cache_ttl_secs,
        now,
    )
    .ok()?;
    let cache_age = Some(cached.age_secs(now));
    Some(ScopePlane {
        scopes: cached.work_item_scopes?,
        parents: cached.work_item_parents,
        cache_age,
    })
}

#[cfg(not(feature = "quipu"))]
fn cached_plane(_config: &YupanaConfig) -> Option<ScopePlane> {
    None
}

#[cfg(test)]
#[path = "scope_observe_test.rs"]
mod tests;
