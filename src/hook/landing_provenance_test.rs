use super::*;

#[test]
fn certification_plate_provenance() {
    for (extra, source, revision) in [
        (
            r#", "source":"anchor", "revision":8"#,
            Some("anchor"),
            Some(8),
        ),
        ("", None, None),
        (r#", "source":"invalid", "revision":false"#, None, None),
    ] {
        let doc = format!(r#"{{"item":"task-1","at":100{extra}}}"#);
        let plate = crate::plate::parse_details(&doc, 100, 60, None).unwrap();
        assert_eq!(plate.item.as_deref(), Some("task-1"));
        let scope = scope_provenance(serde_json::json!({}), Some(&plate));
        assert_eq!(
            scope.get("plate_at"),
            (source.is_some() || revision.is_some())
                .then(|| serde_json::Value::from(100))
                .as_ref()
        );
        assert_eq!(
            scope.get("item_source"),
            source.map(serde_json::Value::from).as_ref()
        );
        assert_eq!(
            scope.get("item_revision"),
            revision.map(serde_json::Value::from).as_ref()
        );
    }
    assert_eq!(
        scope_provenance(serde_json::json!({}), None),
        serde_json::json!({})
    );
}
