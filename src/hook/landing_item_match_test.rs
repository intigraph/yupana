use super::*;

#[test]
fn a_job_label_names_its_item_for_every_known_kind() {
    for kind in JOB_KINDS {
        assert_eq!(
            job_item(&format!("eph-{kind}-demo-a1.6_b.7")),
            Some("demo-a1.6_b.7"),
            "{kind}"
        );
    }
}

#[test]
fn an_unknown_label_form_names_no_item() {
    for label in [
        "",
        "worker",
        "eph",
        "eph-",
        "eph-task",
        "eph-task-",
        "eph-task--x",
        "eph-other-demo-1",
        "eph--demo-1",
        "EPH-task-demo-1",
        "task-demo-1",
        " eph-task-demo-1",
        "eph-task-demo 1",
        "eph-task-demo-1\n",
        "eph-task-owner/name#4",
    ] {
        assert_eq!(job_item(label), None, "{label:?}");
    }
}

#[test]
fn the_match_has_three_values_and_carries_a_known_job_item() {
    let job = Some("eph-task-demo-1");
    for (task, plate, verdict, item) in [
        (job, Some("demo-1"), "satisfied", Some("demo-1")),
        (job, Some("demo-2"), "unsatisfied", Some("demo-1")),
        // A prefix is a different item, not a near miss.
        (job, Some("demo-1.1"), "unsatisfied", Some("demo-1")),
        (job, None, "not-applicable", Some("demo-1")),
        (job, Some(""), "not-applicable", Some("demo-1")),
        (None, Some("demo-1"), "not-applicable", None),
        (Some("worker"), Some("demo-1"), "not-applicable", None),
        (Some("eph-task"), Some("demo-1"), "not-applicable", None),
        (None, None, "not-applicable", None),
    ] {
        let mut expected = vec![("item_match", Value::from(verdict))];
        expected.extend(item.map(|item| ("job_item", Value::from(item))));
        assert_eq!(fields(task, plate), expected, "{task:?} {plate:?}");
    }
}
