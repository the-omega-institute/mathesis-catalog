//! A note can produce a verified citation or a human handoff. This module
//! receives only public GET transport, never a Registry or the write ledger.
use super::*;
use crate::resolution_notes::evidence;

fn citation(work: &Value, fetch: &dyn Fetch) -> Result<Value> {
    citation_at(work, fetch, "refs/heads/main")
}

pub(crate) fn citation_at(work: &Value, fetch: &dyn Fetch, revision: &str) -> Result<Value> {
    if !work["doi"].is_null() {
        return Ok(work["doi"].clone());
    }
    // Manual uploads can complete before Mathesis has a citation. This
    // controlled hint never substitutes for either registry or file checks.
    let url = format!("https://raw.githubusercontent.com/the-omega-institute/mathesis-catalog/{revision}/controls/lean4human-archives.json");
    let entries: Value = serde_json::from_slice(&fetch.fetch(&url, 1024 * 1024)?)?;
    let Some(entry) = object(&entries)?.get(s(&work["work"])) else {
        return Ok(Value::Null);
    };
    numeric_doi(s(&entry["doi"]))?;
    ensure(
        entry["version"] == 1
            && entry["company_approval"] == work["authorship"]["company_approval"],
        "manual receipt is for a different approval or version",
    )?;
    Ok(entry["doi"].clone())
}

pub(super) fn verify(work: &Value, expected: &Value, fetch: &dyn Fetch) -> Result<Value> {
    let mut cited = work.clone();
    cited["doi"] = citation(work, fetch)?;
    evidence::published(&cited, expected, fetch)
}

pub(super) fn readback(id: &str, fetch: &dyn Fetch) -> Result<Value> {
    let (detail, work) = read_authority(id, fetch)?;
    let mut identity = json!({"work":id,"version":1});
    for kind in ["pdf", "source"] {
        let file = &work[kind];
        let bytes = fetch.fetch(&format!("{APP}{}", s(&file["url"])), FILE_CAP)?;
        ensure(
            file["sha256"] == sha(&bytes) && file["bytes"] == bytes.len(),
            "live note file differs",
        )?;
        identity[kind] = json!({"sha256":file["sha256"],"bytes":file["bytes"]});
    }
    let mut report = json!({"work":id,"version":1,"identity":identity,"consent":authority(id,&detail),"publication":"not_performed"});
    let expected = json!({"pdf":identity["pdf"],"source":identity["source"]});
    let approved = work.get("authorship").is_some();
    let doi = if approved {
        report["company_approval"] = work["authorship"]["company_approval"].clone();
        citation(&work, fetch)?
    } else {
        work["doi"].clone()
    };
    if doi.is_null() {
        report["status"] = json!("manual_upload_required");
        report["handoff"] = crate::resolution_notes::handoff(&work, true);
    } else {
        let verified = if approved {
            let mut cited = work.clone();
            cited["doi"] = doi.clone();
            evidence::published(&cited, &expected, fetch)?
        } else {
            let id = numeric_doi(s(&doi))?;
            let record: Value = serde_json::from_slice(
                &fetch.fetch(&format!("https://zenodo.org/api/records/{id}"), CAP)?,
            )?;
            verify_registry_record(&record, &work, &expected, fetch)?
        };
        ensure(
            verified["doi"] == doi
                && (work["concept_doi"].is_null()
                    || work["concept_doi"] == verified["concept_doi"]),
            "note citation differs from its edition",
        )?;
        report["status"] = json!("verified");
        report["publication"] = json!("retained");
        report["verified"] = verified;
    }
    let (latest, current) = read_authority(id, fetch)?;
    ensure(
        current == work && authority(id, &latest) == report["consent"],
        "note authorship, version, files or permission changed during readback",
    )?;
    Ok(report)
}
