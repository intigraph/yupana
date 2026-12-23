//! Opt-in advice for harness hook authors. Only an advisory declaration
//! selects this evaluator. No severity or enforcement override is projected.
use crate::errors::{Error, Result};
use crate::project_decode::{binding_value, rows_of};
use serde::{Deserialize, Serialize};

const QUERY: &str = r#"
SELECT DISTINCT ?policy ?retry WHERE {
  ?policy a a:Policy ;
          a:targets "harness-hook" ;
          a:boundary "action" ;
          a:effect "advise" ;
          a:constraintClass "soft" ;
          a:verificationPoint "PAA" ;
          a:selector ?selector ;
          a:predicate ?predicate .
  ?selector a:evidenceSource "proposed-file-write" ; a:tier "live" .
  ?predicate a:evidenceSource "harness-hook-added-or-changed" ;
             a:matchType "must-exist" ; a:tier "live" .
  OPTIONAL { ?policy a:retryAdvice ?retry }
} ORDER BY ?policy ?retry"#;

/// A graph declaration enables advice even when it omits the optional copy.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HookAdvice {
    /// Declaring policy IRI.
    pub id: String,
    /// Optional replacement for the built-in advice.
    pub retry: Option<String>,
}

pub(crate) fn fetch(endpoint: &str) -> Result<Vec<HookAdvice>> {
    let query = format!(
        "PREFIX a: <{}>\n{QUERY}",
        crate::project_queries::ONTOLOGY_NAMESPACE
    );
    decode(&crate::project::query(endpoint, &query)?)
}

fn decode(body: &str) -> Result<Vec<HookAdvice>> {
    let value =
        serde_json::from_str(body).map_err(|e| Error::Projection(format!("hook advice: {e}")))?;
    rows_of(&value)?
        .iter()
        .map(|row| {
            Ok(HookAdvice {
                id: binding_value(row, "policy")
                    .ok_or_else(|| Error::Projection("missing hook policy".into()))?,
                retry: binding_value(row, "retry").filter(|s| !s.trim().is_empty()),
            })
        })
        .collect()
}

#[test]
fn hook_authoring_advice_is_optional() {
    let rows = decode(r#"{"results":{"bindings":[{"policy":{"value":"urn:one"}},{"policy":{"value":"urn:two"},"retry":{"value":"custom"}}]}}"#).unwrap();
    assert_eq!(rows[0].retry, None);
    assert_eq!(rows[1].retry.as_deref(), Some("custom"));
    assert!(decode(r#"{"results":{"bindings":[]}}"#).unwrap().is_empty());
}
