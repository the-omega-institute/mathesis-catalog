//! Public evidence only. These paths never accept a submitter-supplied URL.
use super::*;

pub(super) fn controlled(
    path: &str,
    revision: &str,
    read: &impl Fn(&str) -> Result<Value>,
) -> Result<Vec<u8>> {
    let file = read(&format!("contents/controls/{path}?ref={revision}"))?;
    ensure(
        file["type"] == "file"
            && file["encoding"] == "base64"
            && file["path"] == format!("controls/{path}")
            && file["size"].as_u64().is_some_and(|n| n <= 128 * 1024),
        "missing or invalid Catalog control file",
    )?;
    let bytes = unb64(s(&file["content"]))?;
    ensure(
        bytes.len() == file["size"] && file["sha"] == blob_sha(&bytes),
        "control blob identity differs",
    )?;
    Ok(bytes)
}

fn independent(signer: u64, author: u64, writer: u64, registered: bool, verified: bool) -> bool {
    registered && verified && signer > 0 && author == signer && writer > 0 && writer != signer
}

pub(super) fn main_revision(read: &impl Fn(&str) -> Result<Value>) -> Result<String> {
    branch_revision("main", read)
}

pub(super) fn branch_revision(
    branch: &str,
    read: &impl Fn(&str) -> Result<Value>,
) -> Result<String> {
    let head = read(&format!("git/ref/heads/{branch}"))?;
    ensure(
        head["ref"] == format!("refs/heads/{branch}") && head["object"]["type"] == "commit",
        "expected the exact Catalog branch and commit",
    )?;
    let revision = s(&head["object"]["sha"]);
    full_sha(revision)?;
    Ok(revision.into())
}

pub(super) fn company(
    r: &Value,
    manifest: &str,
    main: &str,
    read: impl Fn(&str) -> Result<Value>,
) -> Result<String> {
    let representatives: Vec<u64> =
        serde_json::from_slice(&controlled("lean4human-representatives.json", main, &read)?)?;
    ensure(
        !representatives.is_empty(),
        "no authorized company representative registered",
    )?;
    let writer = &r["writing_credit"];
    let path = format!("lean4human-approvals/{}.json", s(&writer["commit"]));
    let log = read(&format!(
        "commits?sha={main}&path=controls/{path}&per_page=1"
    ))?;
    let commit = &log[0];
    let revision = s(&commit["sha"]);
    full_sha(revision)?;
    let signer = commit["committer"]["id"].as_u64().unwrap_or(0);
    // A verified Git signature authenticates the committer, not a free-form
    // author line or a GitHub web-flow merge on somebody else's behalf.
    ensure(
        commit["committer"]["type"] == "User"
            && independent(
                signer,
                commit["author"]["id"].as_u64().unwrap_or(0),
                writer["github_id"].as_u64().unwrap_or(0),
                representatives.contains(&signer),
                commit["commit"]["verification"]["verified"] == true,
            ),
        "independent signed company approval required",
    )?;
    let current = controlled(&path, main, &read)?;
    ensure(
        current == controlled(&path, revision, &read)?,
        "approval changed or withdrawn",
    )?;
    let approval: Value = serde_json::from_slice(&current)?;
    let team = arr(&r["authorship"]["contributions"])
        .last()
        .ok_or_else(|| Error::Invalid("missing team contribution".into()))?;
    let participants = arr(&approval["participants"]);
    ensure(
        !participants.is_empty()
            && participants.len() <= 100
            && participants.contains(&approval["contact"])
            && participants
                .iter()
                .all(|p| text(p, 160) && s(team).contains(s(p)))
            && approval
                == json!({"company":COMPANY,"approved":true,"version":1,
            "problem":r["problem"],"commit":writer["commit"],"github_id":writer["github_id"],"login":writer["login"],
            "manifest_sha256":manifest,"authors":r["authors"],"participants":participants,"contact":approval["contact"]}),
        "company authorization differs from the submitted edition or team",
    )?;
    Ok(revision.into())
}

// Zenodo exposes ordered names and affiliations. DataCite independently
// distinguishes a person from an organization, which Legacy cannot express.
pub(crate) fn published(work: &Value, expected: &Value, fetch: &dyn Fetch) -> Result<Value> {
    let joint = work["authorship"]["track"] == "joint";
    let doi = if joint {
        s(&work["doi"])
    } else {
        s(&work["authorship"]["archive_doi"])
    };
    let id = archive::numeric_doi(doi)?;
    let record: Value = serde_json::from_slice(&fetch.fetch(
        &format!("https://zenodo.org/api/records/{id}"),
        2 * 1024 * 1024,
    )?)?;
    let m = &record["metadata"];
    ensure(
        record["id"] == id
            && record["doi"] == doi
            && m["access_right"] == "open"
            && (joint
                || arr(&m["contributors"])
                    .iter()
                    .any(|v| v["name"] == "Lean4Human" && v["type"] == "Other")),
        "expected the exact public version and platform credit",
    )?;
    let datacite: Value = serde_json::from_slice(&fetch.fetch(
        &format!("https://api.datacite.org/dois/{doi}"),
        2 * 1024 * 1024,
    )?)?;
    let attributes = &datacite["data"]["attributes"];
    let creators = arr(&attributes["creators"]);
    let authors = arr(&work["authors"]);
    ensure(
        attributes["doi"] == doi
            && attributes["state"] == "findable"
            && creators.len() == authors.len()
            && authors.iter().enumerate().all(|(i, a)| {
                let org = joint && i + 1 == authors.len();
                creators[i]["nameType"] == if org { "Organizational" } else { "Personal" }
                    && doi::person(s(&creators[i]["name"])) == doi::person(s(&a["name"]))
                    && m["creators"][i]["orcid"] == a["orcid"]
            }),
        "published creator identity, ORCID or organization type differs",
    )?;
    archive::verify_registry_record(&record, work, expected, fetch)
}
