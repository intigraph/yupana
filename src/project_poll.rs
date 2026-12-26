//! Governed status-poll policies projected from Quipu (aegis-0zz3).
//!
//! Operator directive, 2026-12-02: crew must not wait on GitHub PR, check or
//! run status in a background task, a watch or a sleep loop. A one-shot read
//! is fine; the landing goes to pinned auto-merge or an ephemeral job. The
//! refusal lives at the pre-action seam, and every tunable is DATA: a Policy
//! aimed at `aegis:StatusPollCommand` composes a live Bash-command selector
//! and ONE OR MORE exact regex predicates that must ALL match (the regex
//! engine has no lookahead, so "a loop that reads status and sleeps" is three
//! predicates, not one unreadable pattern). Optional data narrows it:
//!
//! - `aegis:backgroundOnly "true"` selects the command only when the harness
//!   runs it as a background task;
//! - `aegis:exemptAgentPrefix` exempts agents whose `SHANTY_AGENT` starts
//!   with the prefix (ephemeral jobs are the sanctioned waiters);
//! - `aegis:exemptVerifiedEphemeral "true"` accepts a live session ancestor;
//! - `aegis:retryAdvice` is the governed "do this instead" text.
//!
//! A separate target from the memory and hold planes, so an older binary's
//! queries never select one of these and cannot fail to decode it.

use serde::{Deserialize, Serialize};

use crate::constraint::{ConstraintClass, VerificationPoint};
use crate::errors::{Error, Result};
use crate::policy::Mode;
use crate::textrules::TextTier;

/// The graph catalogue query for status-poll policies. One row per
/// (predicate, exemption) pair; rows are folded per policy.
pub const POLL_POLICY_QUERY: &str = "\
PREFIX aegis: <http://aegis.gastown.local/ontology/>
PREFIX rdfs: <http://www.w3.org/2000/01/rdf-schema#>
SELECT ?policy ?label ?pattern ?matchType ?effect ?constraintClass
       ?verificationPoint ?backgroundOnly ?exempt ?exemptVerifiedEphemeral ?retry ?rationale ?tier WHERE {
  ?policy a aegis:Policy ;
          aegis:targets \"aegis:StatusPollCommand\" ;
          aegis:boundary \"action\" ;
          aegis:selector ?selector ;
          aegis:predicate ?predicate ;
          aegis:effect ?effect ;
          aegis:constraintClass ?constraintClass ;
          aegis:verificationPoint ?verificationPoint .
  ?selector aegis:evidenceSource \"bash-command\" ;
            aegis:tier \"live\" .
  ?predicate aegis:evidenceSource ?pattern ;
             aegis:matchType ?matchType ;
             aegis:tier \"live\" .
  OPTIONAL { ?policy aegis:backgroundOnly ?backgroundOnly }
  OPTIONAL { ?policy aegis:exemptAgentPrefix ?exempt }
  OPTIONAL { ?policy aegis:exemptVerifiedEphemeral ?exemptVerifiedEphemeral }
  OPTIONAL { ?policy aegis:retryAdvice ?retry }
  OPTIONAL { ?policy rdfs:label ?label }
  OPTIONAL { ?policy rdfs:comment ?rationale }
  OPTIONAL { ?policy aegis:enforcementTier ?tier }
}";

/// One status-poll rule, fully decoded and validated.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PollPolicy {
    /// Stable policy IRI.
    pub id: String,
    /// Human-readable policy name.
    pub label: String,
    /// Exact regexes; ALL must match the command (sorted, deduplicated).
    pub command_regexes: Vec<String>,
    /// Select the command only when it runs as a harness background task.
    pub background_only: bool,
    /// `SHANTY_AGENT` prefixes this policy never applies to (sorted).
    pub exempt_agent_prefixes: Vec<String>,
    /// Exempt jobs whose live record matches an ancestor of the hook.
    #[serde(default)]
    pub exempt_verified_ephemeral: bool,
    /// Governed "do this instead" advice; a default is rendered when absent.
    pub retry: Option<String>,
    /// Governed response.
    pub effect: String,
    /// Optional per-policy enforcement. Absent means use the ambient mode;
    /// block enforces even under advise, warn never blocks. Off stays off.
    #[serde(default)]
    pub tier: Option<TextTier>,
    /// Constraint class, independent of response.
    pub class: ConstraintClass,
    /// The point where the graph says this policy runs.
    pub verification_point: VerificationPoint,
    /// Optional governed explanation.
    pub rationale: Option<String>,
}

impl crate::project::ProjectionRegistry {
    /// Governed status-poll policies.
    #[must_use]
    pub fn poll_policies(&self) -> &[PollPolicy] {
        &self.poll_policies
    }
}

impl PollPolicy {
    /// Whether every predicate selects `command`. A policy with no predicate
    /// selects nothing (decode refuses one, so this is belt and braces).
    #[must_use]
    pub fn matches(&self, command: &str) -> bool {
        !self.command_regexes.is_empty()
            && self
                .command_regexes
                .iter()
                .all(|p| regex::Regex::new(p).is_ok_and(|r| r.is_match(command)))
    }

    /// Whether this policy applies to a command run by `agent`, backgrounded
    /// or not.
    #[must_use]
    pub fn applies(&self, agent: Option<&str>, background: bool) -> bool {
        if self.background_only && !background {
            return false;
        }
        !agent.is_some_and(|a| {
            self.exempt_agent_prefixes
                .iter()
                .any(|prefix| a.starts_with(prefix.as_str()))
        })
    }

    /// Whether the policy may block under the deployment's ambient mode.
    #[must_use]
    pub fn blocks(&self, mode: Mode) -> bool {
        let mode = match (mode, self.tier) {
            (Mode::Off | Mode::Observe, _) => Mode::Off,
            (_, Some(TextTier::Block)) => Mode::Enforce,
            (_, Some(TextTier::Warn)) => Mode::Advise,
            (mode, None) => mode,
        };
        self.class.blocks(mode) && !matches!(self.effect.as_str(), "warn" | "record" | "allow")
    }
}

/// Fetch the governed status-poll catalogue.
pub fn fetch_poll_policies(endpoint: &str) -> Result<Vec<PollPolicy>> {
    decode_poll_policies(&crate::project::query(endpoint, POLL_POLICY_QUERY)?)
}

/// Decode Quipu's W3C SPARQL-results response, folding the per-predicate and
/// per-exemption rows of each policy into one.
pub fn decode_poll_policies(body: &str) -> Result<Vec<PollPolicy>> {
    let value: serde_json::Value = serde_json::from_str(body)
        .map_err(|e| Error::Projection(format!("poll-policy results are not JSON: {e}")))?;
    let rows = crate::project_decode::rows_of(&value)?;
    let mut out: Vec<PollPolicy> = Vec::new();
    for (i, row) in rows.iter().enumerate() {
        let (policy, exempt) = decode_row(i, row)?;
        let Some(existing) = out.iter_mut().find(|p| p.id == policy.id) else {
            let mut policy = policy;
            policy.exempt_agent_prefixes.extend(exempt);
            out.push(policy);
            continue;
        };
        let scalars = |p: &PollPolicy| {
            (
                p.label.clone(),
                p.background_only,
                p.exempt_verified_ephemeral,
                p.retry.clone(),
                p.effect.clone(),
                p.tier,
                p.class,
                p.verification_point,
                p.rationale.clone(),
            )
        };
        if scalars(existing) != scalars(&policy) {
            return Err(Error::Projection(format!(
                "poll policy `{}` has conflicting values across SPARQL rows",
                policy.id
            )));
        }
        existing.command_regexes.extend(policy.command_regexes);
        existing.exempt_agent_prefixes.extend(exempt);
    }
    for p in &mut out {
        p.command_regexes.sort();
        p.command_regexes.dedup();
        p.exempt_agent_prefixes.sort();
        p.exempt_agent_prefixes.dedup();
    }
    Ok(out)
}

fn decode_row(i: usize, row: &serde_json::Value) -> Result<(PollPolicy, Option<String>)> {
    let get = |key: &str| crate::project_decode::binding_value(row, key);
    let required = |key: &str| {
        get(key).ok_or_else(|| {
            Error::Projection(format!(
                "poll-policy row {i}: missing required binding `{key}`"
            ))
        })
    };
    let id = required("policy")?;
    let bad = |what: String| Error::Projection(format!("poll policy `{id}` {what}"));
    let pattern = required("pattern")?;
    regex::Regex::new(&pattern).map_err(|e| bad(format!("has invalid command regex: {e}")))?;
    if required("matchType")? != "must-match" {
        return Err(bad("must use matchType `must-match`".into()));
    }
    let flag = |key: &str| match get(key).as_deref() {
        None | Some("false") => Ok(false),
        Some("true") => Ok(true),
        Some(other) => Err(bad(format!("has non-boolean {key} `{other}`"))),
    };
    let exempt = match get("exempt") {
        Some(prefix) if prefix.trim().is_empty() => {
            return Err(bad(
                "has an empty exemptAgentPrefix (it would exempt everyone)".into(),
            ))
        }
        other => other,
    };
    let class_text = required("constraintClass")?;
    let class = ConstraintClass::parse(&class_text)
        .ok_or_else(|| bad(format!("has unknown constraintClass `{class_text}`")))?;
    let point_text = required("verificationPoint")?;
    let verification_point = VerificationPoint::parse(&point_text)
        .ok_or_else(|| bad(format!("has unknown verificationPoint `{point_text}`")))?;
    if verification_point != VerificationPoint::Pag {
        return Err(bad("is evaluated by pre-bash and must declare PAG".into()));
    }
    let tier = match get("tier").as_deref() {
        None => None,
        Some("block") => Some(TextTier::Block),
        Some("warn") => Some(TextTier::Warn),
        Some(other) => return Err(bad(format!("has unknown enforcementTier `{other}`"))),
    };
    Ok((
        PollPolicy {
            label: get("label")
                .unwrap_or_else(|| id.rsplit('/').next().unwrap_or(id.as_str()).to_string()),
            command_regexes: vec![pattern],
            background_only: flag("backgroundOnly")?,
            exempt_verified_ephemeral: flag("exemptVerifiedEphemeral")?,
            exempt_agent_prefixes: Vec::new(),
            retry: get("retry"),
            effect: required("effect")?,
            tier,
            class,
            verification_point,
            rationale: get("rationale"),
            id,
        },
        exempt,
    ))
}

#[cfg(test)]
#[path = "project_poll_test.rs"]
mod project_poll_test;
