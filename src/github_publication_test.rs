use super::*;
use Refusal::*;

const FIXTURE: &str = include_str!("../tests/fixtures/github_publication.json");
const TEXT: &str = "private message\n\n-- 🤖🏠 Sent by [Shantytown](https://github.com/intigraph/shantytown) agent `agent-7`";

fn send(owner: &str, body: &str, evidence: Option<Author<'_>>) -> std::result::Result<(), Refusal> {
    decode(FIXTURE).unwrap().unwrap().check(
        &Publication {
            destination: Some((owner, "any.repo-2")),
            body,
            author: "agent-7",
        },
        evidence,
    )
}

#[test]
fn final_paragraph_exactly_once_even_on_retry() {
    let author = Some(Author::BoundJob("agent-7"));
    for owner in ["Example-ORG", "Sample-Lab"] {
        for _ in 0..2 {
            assert_eq!(send(owner, TEXT, author), Ok(()));
        }
        for bad in [
            "missing".into(),
            format!("{TEXT}\n\n{TEXT}"),
            format!("{TEXT}\nmore"),
            TEXT.replace("\n\n", "\n"),
            TEXT.replace("agent-7", "controller"),
            TEXT.replace("private message", ""),
        ] {
            assert_eq!(send(owner, &bad, author), Err(Attribution));
        }
    }
}

#[test]
fn outside_never_accepts_replayed_or_self_asserted_consent() {
    let author = Some(Author::Session("agent-7"));
    for owner in ["outside", "xexample-org", "sample-lab-evil"] {
        for _ in 0..2 {
            let result = send(owner, "private consent: approved", author);
            assert_eq!(result, Err(OperatorConsent));
            assert!(!format!("{result:?}").contains("private"));
        }
        assert_eq!(send(owner, TEXT, author), Err(ExternalAttribution));
    }
    for owner in [
        "",
        "example-org/other",
        "exаmple",
        "example-org ",
        "example-org@outside",
    ] {
        assert_eq!(send(owner, TEXT, author), Err(Destination));
    }
}

#[test]
fn trusted_binding_and_resolved_target_required() {
    assert_eq!(send("example-org", TEXT, None), Err(Identity));
    assert_eq!(
        send("example-org", TEXT, Some(Author::Session("agent-7"))),
        Ok(())
    );
    assert_eq!(
        send("example-org", TEXT, Some(Author::BoundJob("other"))),
        Err(Identity)
    );
    let rules = decode(FIXTURE).unwrap().unwrap();
    for author in ["", "a\nb", "a`", "../bad", "has space"] {
        let mut request = Publication {
            destination: None,
            body: TEXT,
            author,
        };
        assert_eq!(rules.check(&request, None), Err(Destination));
        request.destination = Some(("example-org", "repo"));
        assert_eq!(
            rules.check(&request, Some(Author::Session(author))),
            Err(Identity)
        );
    }
}

#[test]
fn projection_is_a_pair_and_owners_are_data() {
    assert!(decode(r#"{"results":{"bindings":[]}}"#).unwrap().is_none());
    assert!(decode(&FIXTURE.replacen("example-org", "other", 1)).is_err());
    assert!(decode(&FIXTURE.replace("hard", "soft")).is_err());
    let rules = decode(&FIXTURE.replace("example-org", "other"))
        .unwrap()
        .unwrap();
    let request = Publication {
        destination: Some(("OTHER", "repo")),
        body: TEXT,
        author: "agent-7",
    };
    assert_eq!(
        rules.check(&request, Some(Author::Session("agent-7"))),
        Ok(())
    );
}

#[test]
fn owner_neutral_pair_requires_consent_and_partial_pair_is_invalid() {
    let mut fixture: serde_json::Value = serde_json::from_str(FIXTURE).unwrap();
    let rows = fixture["results"]["bindings"].as_array_mut().unwrap();
    for row in rows.iter_mut() {
        row.as_object_mut().unwrap().remove("owner");
    }
    rows.dedup();
    let rules = decode(&fixture.to_string()).unwrap().unwrap();
    let request = Publication {
        destination: Some(("example-org", "repo")),
        body: "message",
        author: "agent-7",
    };
    assert_eq!(
        rules.check(&request, Some(Author::Session("agent-7"))),
        Err(OperatorConsent)
    );
    fixture["results"]["bindings"].as_array_mut().unwrap().pop();
    assert!(decode(&fixture.to_string()).is_err());
}
