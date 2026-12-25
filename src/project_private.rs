//! Project private graph write policies alongside the other command policies.
use crate::constraint::ConstraintClass;
use crate::errors::{Error, Result};
use crate::policy::Mode;
use crate::project_queries::ONTOLOGY_NAMESPACE;
use crate::textrules::TextTier;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// Each pattern applies to every protected HTTP origin on this policy.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PrivatePolicy {
    /// Policy IRI.
    pub id: String,
    /// Alternative regular expressions over names in a write.
    pub patterns: BTreeSet<String>,
    /// Normalized HTTP origins protected by this rule.
    pub origins: BTreeSet<String>,
    /// Operator guidance shown instead of the matching payload.
    pub advice: String,
    /// Optional override for an armed family.
    pub tier: Option<TextTier>,
    /// Only blocking constraint classes can deny writes.
    pub class: ConstraintClass,
    /// Governed response, either deny or warn.
    pub effect: String,
}

impl PrivatePolicy {
    /// Whether this rule can deny a selected write in the given mode.
    #[must_use]
    pub fn blocks(&self, mode: Mode) -> bool {
        let effective = match (mode, self.tier) {
            (Mode::Off | Mode::Observe, _) => Mode::Off,
            (_, Some(TextTier::Warn)) => Mode::Advise,
            (_, Some(TextTier::Block)) => Mode::Enforce,
            _ => mode,
        };
        self.class.blocks(effective) && self.effect == "deny"
    }
}

pub(crate) fn fetch(endpoint: &str) -> Result<Vec<PrivatePolicy>> {
    // Optional bindings make incomplete declarations visible to validation.
    let query = format!(
        r#"PREFIX aegis: <{ONTOLOGY_NAMESPACE}>
SELECT ?policy ?pattern ?origin ?advice ?tier ?class ?effect ?point WHERE {{
  ?policy a aegis:Policy ; aegis:targets "aegis:PrivateGraphWrite" ; aegis:boundary "action" .
  OPTIONAL {{ ?policy aegis:privateNamePattern ?pattern }}
  OPTIONAL {{ ?policy aegis:protectedDestination ?origin }}
  OPTIONAL {{ ?policy aegis:retryAdvice ?advice }}
  OPTIONAL {{ ?policy aegis:enforcementTier ?tier }}
  OPTIONAL {{ ?policy aegis:constraintClass ?class }}
  OPTIONAL {{ ?policy aegis:effect ?effect }}
  OPTIONAL {{ ?policy aegis:verificationPoint ?point }}
}}"#
    );
    decode(&crate::project::query(endpoint, &query)?)
}

/// Decode W3C results without including private data in diagnostics.
pub fn decode(body: &str) -> Result<Vec<PrivatePolicy>> {
    let bad = || Error::Projection("invalid or conflicting private graph policy".into());
    let value = serde_json::from_str(body).map_err(|_| bad())?;
    let mut rules = std::collections::BTreeMap::new();
    for row in crate::project_decode::rows_of(&value)? {
        let get = |k| crate::project_decode::binding_value(row, k);
        let required = |k| get(k).filter(|s| !s.trim().is_empty()).ok_or_else(bad);
        let pattern = required("pattern")?;
        if regex::Regex::new(&pattern).map_err(|_| bad())?.is_match("") {
            return Err(bad());
        }
        let url = url::Url::parse(&required("origin")?).map_err(|_| bad())?;
        if !matches!(url.scheme(), "http" | "https")
            || url.path() != "/"
            || url.query().is_some()
            || url.fragment().is_some()
            || !url.username().is_empty()
            || url.password().is_some()
            || required("point")? != "PAG"
        {
            return Err(bad());
        }
        let effect = required("effect")?;
        if !matches!(effect.as_str(), "deny" | "warn") {
            return Err(bad());
        }
        let policy = PrivatePolicy {
            id: required("policy")?,
            patterns: BTreeSet::new(),
            origins: BTreeSet::new(),
            advice: required("advice")?,
            effect,
            class: ConstraintClass::parse(&required("class")?).ok_or_else(bad)?,
            tier: match get("tier").as_deref() {
                None => None,
                Some("warn") => Some(TextTier::Warn),
                Some("block") => Some(TextTier::Block),
                _ => return Err(bad()),
            },
        };
        let entry = rules
            .entry(policy.id.clone())
            .or_insert_with(|| policy.clone());
        if entry.advice != policy.advice
            || entry.tier != policy.tier
            || entry.class != policy.class
            || entry.effect != policy.effect
        {
            return Err(bad());
        }
        entry.patterns.insert(pattern);
        entry.origins.insert(url.origin().ascii_serialization());
    }
    for policy in rules.values() {
        regex::RegexSet::new(&policy.patterns).map_err(|_| bad())?;
    }
    Ok(rules.into_values().collect())
}

#[test]
fn private_graph_projection() {
    use serde_json::json;
    let row = json!({"policy":{"value":"urn:example:rule"},"pattern":{"value":"urn:example:private:"},"origin":{"value":"http://quipu.example"},"advice":{"value":"Use a local store"},"class":{"value":"hard"},"effect":{"value":"deny"},"point":{"value":"PAG"}});
    let parse = |other| decode(&json!({"results":{"bindings":[row,other]}}).to_string());
    let mut other = row.clone();
    other["origin"]["value"] = json!("https://quipu.example");
    let rules = parse(other).unwrap();
    assert_eq!(rules[0].origins.len(), 2);
    assert!(!rules[0].blocks(Mode::Advise));
    assert!(rules[0].blocks(Mode::Enforce));
    for (key, value) in [
        ("pattern", "["),
        ("origin", "file:///"),
        ("tier", "block"),
        ("point", "PAA"),
        ("advice", ""),
    ] {
        let mut invalid = row.clone();
        invalid[key]["value"] = json!(value);
        assert!(parse(invalid).is_err());
    }
}
