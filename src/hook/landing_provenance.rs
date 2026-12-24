/// Attach the same observed publisher facts carried by action records.
pub(in crate::hook) fn scope_provenance(
    mut scope: serde_json::Value,
    plate: Option<&crate::plate::Observation>,
) -> serde_json::Value {
    if let Some(plate) = plate {
        for (key, value) in plate.record_fields() {
            scope[key] = value;
        }
    }
    scope
}

#[cfg(test)]
#[path = "landing_provenance_test.rs"]
mod tests;
