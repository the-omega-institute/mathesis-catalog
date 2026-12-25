//! One controlled first edition. No submitter-selectable origins.
use super::*;
pub(super) const PROBLEM: &str =
    "L4H-20261225-132545-3D3F-MinimumWeightedDegreeProfileIsSubadditive";
pub(super) const REPOSITORY_ID: u64 = 1511405431;
// SHA-256 of the exact repository slug without a newline. Also reserved in
// the batch reader, even when an incoming record omits the staging field.
pub(crate) const WORK: &str =
    "lean4human-448bbb5351456686b6ae65f1a7f9e12ee70bc0554e34630aaace7623806c8bb8";
pub(super) fn repository() -> String {
    format!("lean4human-staging/{PROBLEM}")
}

const TARGET: &str = "144ff25d2286e13d6e96ef58d553db5511f3171b251d626a888f1c2d49f06739";
const PROOF: &str = "lean/proofs/proposition/Solution.lean";
pub(super) fn problem_url() -> String {
    format!("https://just-for-staging.lean4human.org/api/v1/problems/{PROBLEM}")
}

// The site attests the immutable release, including supplemental manuscripts.
// Never substitute the first merge or the writer's commit for the paper merge.
pub(super) fn authorize(
    receipt: &Value,
    detail: &Value,
    paper: &Value,
    manifest: &str,
    main: &str,
    read: &impl Fn(&str) -> Result<Value>,
) -> Result<Value> {
    let i = &detail["inscription"];
    let repo = repository();
    let proof = s(&receipt["proof_sha"]);
    let repository_id = REPOSITORY_ID.to_string();
    ensure(
        detail["repository"]["id"] == repository_id
            && detail["target"]["digest"] == TARGET
            && detail["target"]["proofPath"] == PROOF
            && i["commitUrl"] == format!("https://github.com/{repo}/commit/{proof}")
            && matches("^[1-9][0-9]*$", s(&i["pullRequestNumber"]))
            && matches("^[1-9][0-9]*$", s(&i["runId"]))
            && i["runAttempt"]
                .as_u64()
                .is_some_and(|n| n > 0 && n <= u32::MAX as u64),
        "staging registration or first proof differs",
    )?;
    let commit = s(&paper["commit"]);
    full_sha(commit)?;
    let base = format!("/api/v1/problems/{PROBLEM}/solution-paper/{commit}");
    ensure(
        paper["repository"] == repo
            && paper["targetDigest"] == TARGET
            && paper["tag"] == format!("solution-paper-{commit}")
            && paper["pdfUrl"] == format!("{base}/paper.pdf")
            && paper["sourceUrl"] == format!("{base}/source.zip")
            && paper["pdfSha256"] == receipt["pdf_sha256"]
            && paper["sourceSha256"] == receipt["source_sha256"]
            && matches("^[0-9a-f]{64}$", s(&paper["texSha256"])),
        "staging release differs from the submitted edition",
    )?;
    let staging = json!({"repository_id":repository_id,"paper_commit":commit,"tex_sha256":paper["texSha256"]});
    let writer = &receipt["writing_credit"];
    let bytes = evidence::controlled("lean4human-staging.json", main, read)?;
    let entries: Value = serde_json::from_slice(&bytes)?;
    ensure(
        entries
            == json!([{"problem":PROBLEM,"github_id":writer["github_id"],"login":writer["login"],
        "commit":writer["commit"],"manifest_sha256":manifest,"staging":staging}]),
        "one exact staging edition must be enabled on Catalog main",
    )?;
    Ok(staging)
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
    let notes = evidence::branch_revision(BRANCH, read)?;
    let raw = format!("https://raw.githubusercontent.com/{REPO}/{notes}");
    let index: Value =
        serde_json::from_slice(&fetch.fetch(&format!("{raw}/index.json"), 1000 * 1024)?)?;
    ensure(
        matches("^[0-9a-f]{64}$", s(&index[WORK])),
        "missing or invalid staging index entry",
    )?;
    let bytes = fetch.fetch(&format!("{raw}/{WORK}/paper.json"), 128 * 1024)?;
    ensure(index[WORK] == sha(&bytes), "staging receipt digest differs")?;
    let r: Value = serde_json::from_slice(&bytes)?;
    let c = &r["writing_credit"];
    let input = Submission {
        id: PROBLEM.into(),
        login: s(&c["login"]).into(),
        person: c["github_id"].as_u64().unwrap_or_default(),
        issue: c["issue"].as_u64().unwrap_or_default(),
        commit: s(&c["commit"]).into(),
    };
    login(&input.login)?;
    full_sha(&input.commit)?;
    ensure(
        input.issue > 0 && input.person > 0 && r["problem"] == PROBLEM && r["staging"].is_object(),
        "invalid indexed staging identity",
    )?;
    let url = format!("{APP}/api/v1/collected-papers/{WORK}?version=1");
    let detail = || -> Result<Value> {
        Ok(serde_json::from_slice(
            &fetch.fetch(&url, 2 * 1024 * 1024)?,
        )?)
    };
    let d = detail()?;
    let Prepared::Edition(e) = prepare(&input, Intake::Readback(&d), fetch, read)? else {
        return Err(Error::Invalid(
            "staging requires a collected first edition".into(),
        ));
    };
    ensure(
        e.work == WORK && e.receipt == bytes,
        "live authorities differ from Catalog receipt",
    )?;
    let main = e
        .staging_main
        .as_deref()
        .ok_or_else(|| Error::Invalid("missing staging controls revision".into()))?;
    // prepare verified both digests and the extracted TeX. Compare one
    // Catalog file at a time against those exact bytes, before any handoff.
    for (name, artifact) in [("paper.pdf", &e.pdf), ("source.zip", &e.source)] {
        ensure(
            fetch.fetch(&format!("{raw}/{WORK}/{name}"), artifact.len())? == *artifact,
            "Catalog staging artifact differs",
        )?;
    }
    let mut report = match_edition(&r, &d, &e, fetch, main)?;
    ensure(
        detail()? == d && evidence::main_revision(read)? == main,
        "staging authorization changed during readback",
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
    let proof = s(&r["proof_sha"]);
    ensure(
        d["id"] == WORK
            && d["kind"] == "note"
            && d["revision"] == "1"
            && d["previous_version"].is_null()
            && d.get("doi").is_none()
            && d.get("outreach_archive").is_none()
            && d["lean"]["revision"] == proof
            && d["lean"]["url"]
                == format!("https://github.com/{}/blob/{proof}/{PROOF}", repository())
            && d["problems"]
                == json!([{"name":PROBLEM,"source":{"kind":"url","locator":problem_url()}}])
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
    let mut work = json!({"work":WORK,"current_version":1,"doi":d["archive"]["doi"]});
    for k in ["title", "authors", "license", "authorship"] {
        work[k] = r[k].clone();
    }
    for (kind, artifact) in [("pdf", &e.pdf), ("source", &e.source)] {
        let path = format!("/api/v1/collected-papers/{WORK}/files/{kind}?version=1");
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
    let marker = json!({"marker":"lean4human-staging-zenodo-v1","authorized_at":d["published_on"],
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
    let mut report = json!({"work":WORK,"version":1,"problem":PROBLEM,"staging":r["staging"],
        "proof_sha":proof,"merge_sha":r["merge_sha"],"target_sha256":TARGET,"publication":"not_performed"});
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
