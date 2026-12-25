//! One controlled first edition at a time. Origins come from trusted public forks.
use super::*;

const PROOF: &str = "lean/proofs/proposition/Solution.lean";
pub(crate) const MARKER: &str = "lean4human-staging-zenodo-v1";

// Existing problem identifiers can have longer phrases than newly minted ones.
pub(super) fn valid_problem(id: &str) -> bool {
    if id.len() > 100
        || !matches(
            r"^L4H-[0-9]{8}-(?:[01][0-9]|2[0-3])[0-5][0-9][0-5][0-9]-(?:[0-9A-F]{2}){2,8}-[A-Za-z0-9]+(?:-[A-Za-z0-9]+)*$",
            id,
        )
    {
        return false;
    }
    !id.starts_with("L4H-0000")
        && chrono::NaiveDate::parse_from_str(&id[4..12], "%Y%m%d").is_ok()
        && id
            .splitn(5, '-')
            .nth(4)
            .is_some_and(|phrase| phrase.bytes().any(|b| b.is_ascii_alphabetic()))
}

pub(super) fn repository(id: &str) -> String {
    format!("lean4human-staging/{id}")
}
pub(super) fn problem_url(id: &str) -> String {
    format!("https://just-for-staging.lean4human.org/api/v1/problems/{id}")
}
pub(super) fn work(id: &str) -> String {
    format!("lean4human-{}", sha(repository(id).as_bytes()))
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Permit {
    problem: String,
    github_id: u64,
    login: String,
    commit: String,
    manifest_sha256: String,
    staging: Release,
}
#[derive(serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
struct Release {
    repository_id: String,
    paper_commit: String,
    tex_sha256: String,
}

impl Permit {
    pub(super) fn load(main: &str, read: &impl Fn(&str) -> Result<Value>) -> Result<Self> {
        let bytes = evidence::controlled("lean4human-staging.json", main, read)?;
        let [permit]: [Self; 1] = serde_json::from_slice(&bytes).map_err(|_| {
            Error::Invalid("one exact staging edition must be enabled on Catalog main".into())
        })?;
        // Typed decoding rejects duplicate fields, but Serde also decodes
        // structs from positional arrays. Both objects must use named keys.
        let [entry]: [Value; 1] = serde_json::from_slice(&bytes)?;
        let root = &permit.staging.repository_id;
        ensure(
            entry["staging"].is_object()
                && valid_problem(&permit.problem)
                && permit.github_id > 0
                && root
                    .parse::<u64>()
                    .is_ok_and(|n| n > 0 && n.to_string() == *root)
                && matches("^[0-9a-f]{64}$", &permit.manifest_sha256)
                && matches("^[0-9a-f]{64}$", &permit.staging.tex_sha256),
            "invalid staging permit identity or digest",
        )?;
        login(&permit.login)?;
        full_sha(&permit.commit)?;
        full_sha(&permit.staging.paper_commit)?;
        Ok(permit)
    }

    pub(super) fn check(&self, input: &Submission, origin: Origin) -> Result<()> {
        ensure(
            self.problem == input.id
                && self.github_id == input.person
                && self.login == input.login
                && self.commit == input.commit
                && matches!(origin, Origin::Staging(root) if self.staging.repository_id == root.to_string()),
            "staging permit differs from writer, fork or submission",
        )
    }
}

// The site attests the immutable release, including supplemental manuscripts.
// Never substitute the first merge or the writer's commit for the paper merge.
pub(super) fn authorize(
    permit: &Permit,
    receipt: &Value,
    detail: &Value,
    paper: &Value,
    manifest: &str,
) -> Result<Value> {
    let problem = &permit.problem;
    let i = &detail["inscription"];
    let repo = repository(problem);
    let release = &permit.staging;
    let proof = s(&receipt["proof_sha"]);
    ensure(
        permit.manifest_sha256 == manifest
            && detail["repository"]["id"] == release.repository_id
            && detail["target"]["proofPath"] == PROOF
            && i["commitUrl"] == format!("https://github.com/{repo}/commit/{proof}")
            && matches("^[1-9][0-9]*$", s(&i["pullRequestNumber"]))
            && matches("^[1-9][0-9]*$", s(&i["runId"]))
            && i["runAttempt"]
                .as_u64()
                .is_some_and(|n| n > 0 && n <= u32::MAX as u64),
        "staging registration or first proof differs",
    )?;
    let commit = &release.paper_commit;
    let base = format!("/api/v1/problems/{problem}/solution-paper/{commit}");
    ensure(
        paper["repository"] == repo
            && paper["commit"] == *commit
            && paper["targetDigest"] == detail["target"]["digest"]
            && paper["tag"] == format!("solution-paper-{commit}")
            && paper["pdfUrl"] == format!("{base}/paper.pdf")
            && paper["sourceUrl"] == format!("{base}/source.zip")
            && paper["pdfSha256"] == receipt["pdf_sha256"]
            && paper["sourceSha256"] == receipt["source_sha256"]
            && paper["texSha256"] == release.tex_sha256,
        "staging release differs from the submitted edition",
    )?;
    Ok(json!(release))
}

fn authorized_track(
    joint: bool,
    marker_present: bool,
    exact_marker: bool,
    personal_doi: bool,
) -> bool {
    if joint {
        marker_present && exact_marker
    } else {
        !marker_present && personal_doi
    }
}

// Read the fixed Mathesis version, then reproduce the indexed Catalog receipt
// from current authorities. No registry writer, ledger, or arbitrary work ID.
pub(super) fn readback(fetch: &dyn Fetch, read: &impl Fn(&str) -> Result<Value>) -> Result<Value> {
    use crate::github::APP;
    let main = evidence::main_revision(read)?;
    let permit = Permit::load(&main, read)?;
    let key = work(&permit.problem);
    let notes = evidence::branch_revision(BRANCH, read)?;
    let raw = format!("https://raw.githubusercontent.com/{REPO}/{notes}");
    let index: Value =
        serde_json::from_slice(&fetch.fetch(&format!("{raw}/index.json"), 1000 * 1024)?)?;
    ensure(
        matches("^[0-9a-f]{64}$", s(&index[&key])),
        "missing or invalid staging index entry",
    )?;
    let bytes = fetch.fetch(&format!("{raw}/{key}/paper.json"), 128 * 1024)?;
    ensure(index[&key] == sha(&bytes), "staging receipt digest differs")?;
    let r: Value = serde_json::from_slice(&bytes)?;
    let c = &r["writing_credit"];
    let input = Submission {
        id: permit.problem.clone(),
        login: s(&c["login"]).into(),
        person: c["github_id"].as_u64().unwrap_or_default(),
        issue: c["issue"].as_u64().unwrap_or_default(),
        commit: s(&c["commit"]).into(),
    };
    ensure(
        input.issue > 0
            && r["problem"] == permit.problem
            && input.login == permit.login
            && input.person == permit.github_id
            && input.commit == permit.commit
            && r["staging"] == json!(permit.staging),
        "invalid indexed staging identity",
    )?;
    let url = format!("{APP}/api/v1/collected-papers/{key}?version=1");
    let detail = || -> Result<Value> {
        Ok(serde_json::from_slice(
            &fetch.fetch(&url, 2 * 1024 * 1024)?,
        )?)
    };
    let d = detail()?;
    let Prepared::Edition(e) = prepare(
        &input,
        Intake::Readback {
            detail: &d,
            main: &main,
            permit: &permit,
        },
        fetch,
        read,
    )?
    else {
        return Err(Error::Invalid(
            "staging requires a collected first edition".into(),
        ));
    };
    ensure(
        e.work == key && e.receipt == bytes,
        "live authorities differ from Catalog receipt",
    )?;
    // prepare verified both digests and the extracted TeX. Compare one
    // Catalog file at a time against those exact bytes, before any handoff.
    for (name, artifact) in [("paper.pdf", &e.pdf), ("source.zip", &e.source)] {
        ensure(
            fetch.fetch(&format!("{raw}/{key}/{name}"), artifact.len())? == *artifact,
            "Catalog staging artifact differs",
        )?;
    }
    let mut report = match_edition(&r, &d, &e, fetch, &main)?;
    ensure(
        detail()? == d
            && evidence::branch_revision(BRANCH, read)? == notes
            && evidence::main_revision(read)? == main,
        "staging authority changed during readback",
    )?;
    report["notes_commit"] = json!(notes);
    report["controls_commit"] = json!(main);
    Ok(report)
}

fn match_edition(
    r: &Value,
    d: &Value,
    e: &Edition,
    fetch: &dyn Fetch,
    main: &str,
) -> Result<Value> {
    use crate::github::APP;
    let key = e.work.as_str();
    let problem = s(&r["problem"]);
    let proof = s(&r["proof_sha"]);
    ensure(
        d["id"] == key
            && d["kind"] == "note"
            && d["revision"] == "1"
            && d["previous_version"].is_null()
            && d.get("doi").is_none()
            && d.get("outreach_archive").is_none()
            && d["lean"]["revision"] == proof
            && d["lean"]["url"]
                == format!(
                    "https://github.com/{}/blob/{proof}/{PROOF}",
                    repository(problem)
                )
            && d["problems"]
                == json!([{"name":problem,"source":{"kind":"url","locator":problem_url(problem)}}])
            && chrono::DateTime::parse_from_rfc3339(s(&d["published_on"])).is_ok()
            && [
                "title",
                "abstract",
                "authors",
                "license",
                "staging",
                "authorship",
                "writing_credit",
            ]
            .iter()
            .all(|k| d[*k] == r[*k]),
        "Mathesis staging identity or authorship differs",
    )?;
    let mut work = json!({"work":key,"current_version":1,"doi":d["archive"]["doi"]});
    for k in ["title", "authors", "license", "authorship"] {
        work[k] = r[k].clone();
    }
    for (kind, artifact) in [("pdf", &e.pdf), ("source", &e.source)] {
        let path = format!("/api/v1/collected-papers/{key}/files/{kind}?version=1");
        ensure(
            d[kind]["url"] == path
                && d[kind]["bytes"] == artifact.len()
                && d[kind]["sha256"] == r[format!("{kind}_sha256")]
                && fetch.fetch(&format!("{APP}{path}"), artifact.len())? == *artifact,
            "Mathesis staging artifact differs",
        )?;
        work[kind] = d[kind].clone();
    }
    let joint = r["authorize_zenodo"] == true;
    let marker = json!({"marker":MARKER,"authorized_at":d["published_on"],
        "version":1,"pdf_sha256":r["pdf_sha256"],"source_sha256":r["source_sha256"]});
    ensure(
        authorized_track(
            joint,
            d.get("resolution_archive").is_some(),
            d["resolution_archive"] == marker,
            work["doi"] == r["authorship"]["archive_doi"],
        ) && (d.get("archive").is_none() || work["doi"].is_string()),
        "staging permission or personal citation differs",
    )?;
    let mut report = json!({"work":key,"version":1,"problem":problem,"staging":r["staging"],
        "proof_sha":proof,"merge_sha":r["merge_sha"],"target_sha256":r["target_sha256"],"publication":"not_performed"});
    if joint {
        work["doi"] = archive::resolution::citation_at(&work, fetch, main)?;
        report["company_approval"] = r["authorship"]["company_approval"].clone();
    }
    if work["doi"].is_null() {
        ensure(joint, "a personal submission must already have a DOI")?;
        report["status"] = json!("manual_upload_required");
        report["handoff"] = handoff(&work, true);
    } else {
        let expected = json!({"pdf":work["pdf"],"source":work["source"]});
        let verified = evidence::published(&work, &expected, fetch)?;
        ensure(
            verified["doi"] == work["doi"]
                && d["archive"]
                    .get("concept_doi")
                    .is_none_or(|value| *value == verified["concept_doi"]),
            "staging version or concept DOI differs",
        )?;
        report["verified"] = verified;
        report["status"] = json!("verified");
        report["publication"] = json!("retained");
    }
    Ok(report)
}
