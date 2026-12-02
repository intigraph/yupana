//! Read the text catalogue without joining optional fields across the store.
//!
//! Membership still uses the full `TextRule` subclass path. Exact subject reads
//! then reconstruct the same required/optional row product as `TEXT_POLICY_QUERY`;
//! the existing decoder keeps every distinct optional value and rejects conflicts.

use std::collections::{HashMap, HashSet};

use serde_json::{json, Value};

use super::{decode_text_rules, query};
use crate::errors::{Error, Result};
use crate::project_decode::{binding_value, rows_of};
use crate::textrules::TextRule;

/// The subclass closure, read from the class side (aegis-04g). The former
/// single query `?s a/rdfs:subClassOf* aegis:TextRule` was evaluated from
/// every typed subject in the store, so it grew with unrelated data: measured
/// 3.4 s, 8.9 s and then a 10 s timeout on the live store, while this closure
/// and the exact-class membership read each take about 15 ms.
const CLASSES: &str = "\
PREFIX rdfs: <http://www.w3.org/2000/01/rdf-schema#>
SELECT ?c WHERE { ?c rdfs:subClassOf* <http://aegis.gastown.local/ontology/TextRule> }";

const TEXT_RULE: &str = "http://aegis.gastown.local/ontology/TextRule";

const FIELDS: &[(&str, &str, bool)] = &[
    ("regex", "aegis:regex", true),
    ("tier", "aegis:enforcementTier", true),
    ("label", "rdfs:label", false),
    ("class", "aegis:identifierClass", false),
    ("exempt", "aegis:exemptPathRegex", false),
    ("exemptRepo", "aegis:exemptRepo", false),
    ("exemptLineMarker", "aegis:exemptLineMarker", false),
    ("rationale", "rdfs:comment", false),
];

fn error(message: impl std::fmt::Display) -> Error {
    Error::Projection(format!("text catalogue: {message}"))
}

fn read(endpoint: &str, sparql: &str) -> Result<Value> {
    // Keep an outage typed: re-wrapping it as Projection would make "quipu is
    // down" indistinguishable from "quipu sent a broken catalogue".
    let body = query(endpoint, sparql).map_err(|e| match e {
        Error::Unavailable(_) => e,
        other => error(other),
    })?;
    let value: Value = serde_json::from_str(&body).map_err(error)?;
    if value.get("truncated").and_then(Value::as_bool) == Some(true) {
        return Err(error("truncated result; refusing a partial catalogue"));
    }
    rows_of(&value)?;
    Ok(value)
}

fn property_name(iri: &str) -> String {
    iri.replace("http://aegis.gastown.local/ontology/", "aegis:")
        .replace("http://www.w3.org/2000/01/rdf-schema#", "rdfs:")
}

fn safe_iri(value: &Value) -> Result<String> {
    let iri = value.get("value").and_then(Value::as_str).unwrap_or("");
    if value.get("type").and_then(Value::as_str) != Some("uri")
        || !iri.contains(':')
        || iri
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || "<>\\\"{}|^`".contains(c))
    {
        return Err(error("subject is not a safe absolute IRI"));
    }
    Ok(iri.to_owned())
}

/// Shared path selectors add exemptions to a rule's local path exceptions.
/// Resolve only explicit links, once per selector per refresh. A missing or
/// malformed selector is a failed projection, never a silently narrower scope.
fn shared_exemptions(
    endpoint: &str,
    properties: &mut Vec<Value>,
    cache: &mut HashMap<String, Vec<Value>>,
) -> Result<()> {
    let mut inherited = Vec::new();
    for row in properties.iter() {
        let Some(property) = binding_value(row, "property") else {
            continue;
        };
        if property_name(&property) != "aegis:exemptionSelector" {
            continue;
        }
        let iri = safe_iri(&row["value"])?;
        if !cache.contains_key(&iri) {
            let selector = read(
                endpoint,
                &format!("SELECT ?property ?value WHERE {{ <{iri}> ?property ?value }}"),
            )?;
            let paths: Vec<_> = rows_of(&selector)?
                .iter()
                .filter(|row| {
                    binding_value(row, "property")
                        .is_some_and(|p| property_name(&p) == "aegis:exemptPathRegex")
                })
                .cloned()
                .collect();
            if paths.is_empty() {
                return Err(error(format!("exemption selector {iri} has no path regex")));
            }
            for path in &paths {
                let value = &path["value"];
                let regex = value.get("value").and_then(Value::as_str).unwrap_or("");
                if value.get("type").and_then(Value::as_str) != Some("literal")
                    || regex.is_empty()
                    || regex::Regex::new(regex).is_err()
                {
                    return Err(error(format!(
                        "exemption selector {iri} has invalid path regex"
                    )));
                }
            }
            cache.insert(iri.clone(), paths);
        }
        inherited.extend(cache[&iri].iter().cloned());
    }
    properties.extend(inherited);
    Ok(())
}

/// Preserve the OPTIONAL cross product, including multi-valued exemptions and
/// rationales. No first-value selection or LIMIT can silently shrink a rule.
fn expand(subject: &Value, properties: &[Value]) -> Result<Vec<Value>> {
    let mut fields = std::collections::HashMap::<String, Vec<Value>>::new();
    for row in properties {
        let property =
            binding_value(row, "property").ok_or_else(|| error("missing property binding"))?;
        binding_value(row, "value").ok_or_else(|| error("missing value binding"))?;
        fields
            .entry(property_name(&property))
            .or_default()
            .push(row["value"].clone());
    }
    let mut rows = vec![json!({"s":subject})];
    for &(field, property, required) in FIELDS {
        match fields.get(property) {
            Some(values) => {
                rows = rows
                    .into_iter()
                    .flat_map(|row| {
                        values.iter().map(move |value| {
                            let mut row = row.clone();
                            row[field] = value.clone();
                            row
                        })
                    })
                    .collect();
            }
            // The original query's mandatory triples exclude this subject.
            None if required => return Ok(Vec::new()),
            None => {}
        }
    }
    Ok(rows)
}

/// Fetch and decode the governed text-rule catalogue over HTTP.
pub fn fetch(endpoint: &str) -> Result<Vec<TextRule>> {
    let members = members(endpoint, "")?;
    fetch_members(endpoint, &members)
}

/// Members of `aegis:TextRule` or any subclass, plus `extra` patterns on ?s.
/// The class IRIs are validated before they are written into the query, and
/// `aegis:TextRule` itself is always included, as the zero-length path was.
fn members(endpoint: &str, extra: &str) -> Result<Value> {
    let closure = read(endpoint, CLASSES)?;
    let mut classes = std::collections::BTreeSet::from([TEXT_RULE.to_owned()]);
    for row in rows_of(&closure)? {
        let class = row.get("c").ok_or_else(|| error("missing class"))?;
        classes.insert(safe_iri(class)?);
    }
    let values: Vec<_> = classes.iter().map(|iri| format!("<{iri}>")).collect();
    read(
        endpoint,
        &format!(
            "SELECT DISTINCT ?s WHERE {{ VALUES ?c {{ {} }} ?s a ?c .{extra} }}",
            values.join(" ")
        ),
    )
}

/// A commit boundary needs only its class, not every edit policy in the store.
/// Keep exact subject decoding/validation identical to the normal projection.
pub fn fetch_commit_rules(endpoint: &str) -> Result<Vec<TextRule>> {
    let members = members(
        endpoint,
        " ?s <http://aegis.gastown.local/ontology/identifierClass> ?class . \
         FILTER(STRSTARTS(STR(?class), \"commit-scheduler/v1:\"))",
    )?;
    fetch_members(endpoint, &members)
}

fn fetch_members(endpoint: &str, members: &Value) -> Result<Vec<TextRule>> {
    let mut seen = HashSet::new();
    let mut selectors = HashMap::new();
    let mut bindings = Vec::new();
    for member in rows_of(members)? {
        let subject = member.get("s").ok_or_else(|| error("missing subject"))?;
        let iri = safe_iri(subject)?;
        // IRIREF cannot contain these delimiters. Never interpolate graph data
        // as executable SPARQL, and never silently omit an unsupported identity.
        if !seen.insert(iri.clone()) {
            continue;
        }
        let properties = read(
            endpoint,
            &format!("SELECT ?property ?value WHERE {{ <{iri}> ?property ?value }}"),
        )?;
        let mut properties = rows_of(&properties)?.clone();
        shared_exemptions(endpoint, &mut properties, &mut selectors)?;
        bindings.extend(expand(subject, &properties)?);
    }
    decode_text_rules(&json!({"results":{"bindings":bindings}}).to_string())
}

#[cfg(test)]
#[path = "text_fetch_test.rs"]
mod tests;
