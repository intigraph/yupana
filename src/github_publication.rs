//! Final GitHub send checks for protected Shantytown dispatchers.
//! Resolve the actual destination and bind the author outside agent input.
//! Never deserialize authority from the operation being checked.
#[cfg(feature = "quipu")]
use crate::errors::{Error, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

const ATTRIBUTION: &str = "aegis:ShantytownGitHubAttribution";
const CONSENT: &str = "aegis:ShantytownGitHubConsent";
const MARK: &str = "-- 🤖🏠 Sent by [Shantytown](https://github.com/intigraph/shantytown) agent ";

/// Both governed rules share one exact owner set.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Policies {
    attribution: String,
    consent: String,
    owners: BTreeSet<String>,
}

#[cfg(feature = "quipu")]
pub(crate) fn fetch(endpoint: &str) -> Result<Option<Policies>> {
    let query = format!(
        r#"PREFIX aegis: <{}>
SELECT ?policy ?target ?owner ?class ?effect ?point WHERE {{
  VALUES ?target {{ "{ATTRIBUTION}" "{CONSENT}" }}
  ?policy a aegis:Policy ; aegis:targets ?target ; aegis:boundary "action" .
  OPTIONAL {{ ?policy aegis:protectedDestination ?owner }}
  OPTIONAL {{ ?policy aegis:constraintClass ?class }}
  OPTIONAL {{ ?policy aegis:effect ?effect }}
  OPTIONAL {{ ?policy aegis:verificationPoint ?point }}
}}"#,
        crate::project_queries::ONTOLOGY_NAMESPACE
    );
    decode(&crate::project::query(endpoint, &query)?)
}

/// Decode a complete pair, rejecting inconsistent scopes and partial declarations.
#[cfg(feature = "quipu")]
pub fn decode(body: &str) -> Result<Option<Policies>> {
    let bad = || Error::Projection("invalid GitHub publication policies".into());
    let value = serde_json::from_str(body).map_err(|_| bad())?;
    let mut pair = [(String::new(), BTreeSet::new()), Default::default()];
    for row in crate::project_decode::rows_of(&value)? {
        let get = |k| {
            crate::project_decode::binding_value(row, k)
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(bad)
        };
        let (id, owners) = match get("target")?.as_str() {
            ATTRIBUTION => &mut pair[0],
            CONSENT => &mut pair[1],
            _ => return Err(bad()),
        };
        let policy = get("policy")?;
        let owner = row.get("owner").map(|_| get("owner")).transpose()?;
        if (!id.is_empty() && *id != policy)
            || owner.as_ref().is_some_and(|s| !valid_owner(s))
            || get("class")? != "hard"
            || get("point")? != "PAG"
            || get("effect")? != "deny"
        {
            return Err(bad());
        }
        *id = policy;
        if let Some(owner) = owner {
            owners.insert(owner.to_ascii_lowercase());
        }
    }
    let [(attribution, owners), (consent, other)] = pair;
    if attribution.is_empty() && consent.is_empty() {
        return Ok(None);
    }
    if attribution.is_empty() || consent.is_empty() || owners != other || attribution == consent {
        return Err(bad());
    }
    Ok(Some(Policies {
        attribution,
        consent,
        owners,
    }))
}

fn valid_owner(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 39
        && !s.starts_with('-')
        && !s.ends_with('-')
        && !s.contains("--")
        && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

/// Evidence supplied by the trusted dispatcher, never a GitHub account or tool argument.
#[derive(Clone, Copy)]
pub enum Author<'a> {
    /// Verified live crew session.
    Session(&'a str),
    /// Original author from the bound job, including queued retries.
    BoundJob(&'a str),
    /// The protected controller already verified the session or bound job.
    ControllerVerified(&'a str),
}

/// One immutable final agent-authored description, comment, review or reply.
/// Use None for unresolved, conflicting or indirect destinations.
pub struct Publication<'a> {
    /// Canonical github.com owner and repository.
    pub destination: Option<(&'a str, &'a str)>,
    /// Final text after all rendering and editing.
    pub body: &'a str,
    /// Author recorded on this publication.
    pub author: &'a str,
}

/// Fixed diagnostics only. Neither requests nor author evidence implement Debug.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// Cannot establish the actual owner and repository.
    Destination,
    /// Missing or inconsistent protected author binding.
    Identity,
    /// Missing, repeated, misplaced or incorrect attribution.
    Attribution,
    /// No trusted atomic single-use authorization consumer exists.
    OperatorConsent,
    /// Attribution is forbidden outside the projected owners.
    ExternalAttribution,
}

impl Policies {
    /// Check every send attempt independently. Success satisfies only these two rules.
    pub fn check(
        &self,
        request: &Publication<'_>,
        evidence: Option<Author<'_>>,
    ) -> std::result::Result<(), Refusal> {
        let (owner, repo) = request.destination.ok_or(Refusal::Destination)?;
        if !valid_owner(owner)
            || repo.is_empty()
            || repo.len() > 100
            || matches!(repo, "." | "..")
            || !repo
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
        {
            return Err(Refusal::Destination);
        }
        let body = request.body;
        if !self.owners.contains(&owner.to_ascii_lowercase()) {
            // No credentials, receipt lifetime or caller assertion proves atomic consumption.
            return Err(if body.contains(MARK) {
                Refusal::ExternalAttribution
            } else {
                Refusal::OperatorConsent
            });
        }
        let Some(Author::Session(name) | Author::BoundJob(name) | Author::ControllerVerified(name)) =
            evidence
        else {
            return Err(Refusal::Identity);
        };
        if name != request.author
            || name.len() > 128
            || !name
                .as_bytes()
                .first()
                .is_some_and(u8::is_ascii_alphanumeric)
            || !name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
        {
            return Err(Refusal::Identity);
        }
        let footer = format!("{MARK}`{name}`");
        let prefix = body.strip_suffix(&footer).ok_or(Refusal::Attribution)?;
        if prefix.contains(MARK)
            || prefix.trim().is_empty()
            || !(prefix.ends_with("\n\n") || prefix.ends_with("\r\n\r\n"))
        {
            return Err(Refusal::Attribution);
        }
        Ok(())
    }
}

mod dispatcher;
pub(crate) use dispatcher::run;

#[cfg(all(test, feature = "quipu"))]
#[path = "github_publication_test.rs"]
mod tests;
