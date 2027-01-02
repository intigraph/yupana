//! The protected controller supplies the resolved repository and original author.
//! A successful response is a rendering for that controller, never a bearer permit.
use super::{valid_owner, Author, Policies, Publication, ATTRIBUTION, CONSENT, MARK};
use serde::{Deserialize, Serialize};
use std::io::{self, Read, Write};
use std::num::NonZeroU64;

const LIMIT: u64 = 1024 * 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    repository_id: NonZeroU64,
    repository: String,
    operation: String,
    target: String,
    agent: String,
    body: String,
}

#[derive(Serialize)]
struct Response {
    body: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Defaults {
    boundary: String,
    constraint_class: String,
    effect: String,
    verification_point: String,
    requires_tool: [String; 2],
    rules: [Rule; 2],
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Rule {
    id: String,
    targets: String,
    claim: String,
}

impl Policies {
    fn installed() -> Option<Self> {
        let pair: Defaults =
            serde_json::from_str(include_str!("../../policies/github-publication.json")).ok()?;
        let [attribution, consent] = pair.rules;
        if pair.boundary != "action"
            || pair.constraint_class != "hard"
            || pair.effect != "deny"
            || pair.verification_point != "PAG"
            || pair.requires_tool != ["shantytown", "yupana"]
            || attribution.targets != ATTRIBUTION
            || consent.targets != CONSENT
            || attribution.id == consent.id
            || [&attribution, &consent]
                .iter()
                .any(|r| r.id.is_empty() || r.claim.is_empty())
        {
            return None;
        }
        Some(Self {
            attribution: attribution.id,
            consent: consent.id,
            owners: local_owners().unwrap_or_default(),
        })
    }
}

// Never use layered discovery, tenant settings, a checkout, or a CLI override.
fn local_owners() -> Option<std::collections::BTreeSet<String>> {
    let path = crate::config::user_config_path()?;
    if !path.is_absolute() {
        return None;
    }
    let home = path.ancestors().nth(3)?;
    let user = home.symlink_metadata().ok()?;
    for entry in path.ancestors().take(4) {
        let meta = entry.symlink_metadata().ok()?;
        if (entry == path && !meta.is_file()) || (entry != path && !meta.is_dir()) {
            return None;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            if meta.uid() != user.uid() || meta.mode() & 0o022 != 0 {
                return None;
            }
        }
    }
    let config: toml::Value = std::fs::read_to_string(path).ok()?.parse().ok()?;
    config
        .get("yupana")?
        .get("github_publication")?
        .get("owners")?
        .as_array()?
        .iter()
        .map(|v| {
            v.as_str()
                .filter(|s| valid_owner(s))
                .map(str::to_ascii_lowercase)
        })
        .collect()
}

fn render(bytes: &[u8]) -> Option<Response> {
    // Serde structs also accept positional arrays. Only accept an object here.
    if bytes.iter().find(|b| !b.is_ascii_whitespace()) != Some(&b'{') {
        return None;
    }
    let Request {
        repository_id: _id,
        repository,
        operation,
        target,
        agent,
        body,
    } = serde_json::from_slice(bytes).ok()?;
    for field in [operation, target] {
        if field.is_empty()
            || field.eq_ignore_ascii_case("unknown")
            || field.chars().any(|c| c.is_control() || c.is_whitespace())
        {
            return None;
        }
    }
    let destination = repository.split_once('/')?;
    let rules = Policies::installed()?;
    let mut body = body.trim_end_matches(['\r', '\n']).to_owned();
    if !body.contains(MARK) {
        body.push_str(&format!("\n\n{MARK}`{agent}`"));
    }
    let publication = Publication {
        destination: Some(destination),
        author: &agent,
        body: &body,
    };
    rules
        .check(&publication, Some(Author::ControllerVerified(&agent)))
        .ok()?;
    Some(Response { body })
}

pub(crate) fn run() -> anyhow::Result<()> {
    let mut bytes = Vec::new();
    io::stdin().lock().take(LIMIT + 1).read_to_end(&mut bytes)?;
    // A panic message can quote the text it stumbled over. Say nothing and refuse.
    std::panic::set_hook(Box::new(|_| {}));
    let response = (bytes.len() as u64 <= LIMIT)
        .then(|| std::panic::catch_unwind(|| render(&bytes)).ok().flatten())
        .flatten()
        .ok_or_else(|| {
            anyhow::anyhow!("GitHub publication refused. Refer this send to the operator.")
        })?;
    let mut stdout = io::stdout().lock();
    serde_json::to_writer(&mut stdout, &response)?;
    stdout.flush()?;
    Ok(())
}
