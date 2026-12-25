//! The record `observe` writes, and which scope source it names. The silence
//! and the spool line are tested on the real hook in `tests/scope_observe.rs`.

use super::*;
use crate::policy::{WorkItemParents, WorkItemScopes};

fn plane(rows: &[(&str, &str)], parents: &[(&str, &str)]) -> ScopePlane {
    let owned = |pairs: &[(&str, &str)]| {
        pairs
            .iter()
            .map(|(a, b)| ((*a).to_string(), (*b).to_string()))
            .collect::<Vec<_>>()
    };
    ScopePlane {
        scopes: WorkItemScopes::from_rows(owned(rows)),
        parents: Some(WorkItemParents::from_rows(owned(parents))),
        cache_age: None,
    }
}

fn value<'a>(fields: &'a [(&str, serde_json::Value)], key: &str) -> &'a serde_json::Value {
    &fields.iter().find(|(k, _)| *k == key).unwrap().1
}

#[test]
fn an_items_own_ground_is_used_before_its_parents() {
    let own = plane(
        &[("task-1.2", "src/a.rs"), ("task-1", "src/b.rs")],
        &[("task-1.2", "task-1")],
    );
    let hit = ground_hit("task-1.2", "worker", "src/b.rs", &own).unwrap();
    assert_eq!(hit.provenance, ScopeProvenance::Observed);

    let none = plane(&[("task-1", "src/b.rs")], &[("task-1.2", "task-1")]);
    assert!(ground_hit("task-1.2", "worker", "src/b.rs", &none).is_none());
    let hit = ground_hit("task-1.2", "worker", "src/c.rs", &none).unwrap();
    assert_eq!(hit.provenance, ScopeProvenance::Derived);
    assert_eq!(hit.parent.as_deref(), Some("task-1"));
}

#[test]
fn an_edit_nobody_could_judge_is_not_a_hit() {
    let empty = plane(&[], &[]);
    assert!(ground_hit("task-1", "worker", "src/c.rs", &empty).is_none());
    let malformed = Scope {
        allow_paths: vec!["src/[".into()],
        ..Scope::default()
    };
    assert!(declared_hit(&malformed, "worker", "src/c.rs").is_none());
}

#[test]
fn the_record_names_rule_source_item_and_path_class_but_not_the_path() {
    let hit = Hit {
        provenance: ScopeProvenance::Observed,
        parent: None,
        rule: "allow_paths".into(),
    };
    let fields = fields(&hit, Some("task-1"), "src/private_name.rs");
    assert_eq!(value(&fields, "result"), "observe");
    assert_eq!(value(&fields, "provenance"), "observed");
    assert_eq!(value(&fields, "item"), "task-1");
    assert_eq!(value(&fields, "rule"), "allow_paths");
    assert_eq!(value(&fields, "path_class"), "source");
    assert!(!format!("{fields:?}").contains("private_name"));
}

#[test]
fn path_classes() {
    for (path, class) in [
        ("/tmp/notes.md", "outside"),
        ("../other/src/a.rs", "outside"),
        ("tests/cli.rs", "test"),
        ("src/policy_test.rs", "test"),
        ("docs/book/theme.css", "docs"),
        ("README.md", "docs"),
        (".bobbin/config.toml", "config"),
        ("src/policy.rs", "source"),
        ("justfile", "other"),
    ] {
        assert_eq!(path_class(path), class, "{path}");
    }
}
