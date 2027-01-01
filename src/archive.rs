//! Mathesis-owned accepted records and explicitly authorized collected editions.
//! All other collected publications remain owned by their upstream.
use crate::{
    common::*,
    doi::{self, Fetch},
    github::{Github, Http, Ledger, APP},
};
use serde_json::{json, Value};
use std::{collections::BTreeMap, fs, path::Path};

mod client;
pub mod preprints;
mod summary;
pub use client::Zenodo;
pub use summary::summary;
#[cfg(test)]
mod tests;

pub const KIND: &str = "mathesis.accepted-archive.v1";
pub const TOKEN_ENV: &str = "MATHESIS_ZENODO_ACCESS_TOKEN";
const CAP: usize = 8 * 1024 * 1024;
const FILE_CAP: usize = 64 * 1024 * 1024;
const CONSENT: &str = "public-archive-2026-11-12";
const RESOLUTION_CONSENT: &str = "lean4human-zenodo-v1";
const OUTREACH_CONSENT: &str = "trureturing-outreach-zenodo-v1";

/// The transport retains bounded response identities, never credentials or
/// arbitrary server error strings. Only fixed-origin requests are possible.
pub struct Receipt {
    pub body: Value,
    pub status: u16,
    pub sha256: String,
    pub bytes: usize,
}
impl Receipt {
    fn identity(&self) -> Value {
        json!({"status":self.status,"sha256":self.sha256,"bytes":self.bytes})
    }
}
pub trait Registry {
    fn configured(&self) -> bool;
    fn json(&mut self, method: &str, path: &str, body: Option<&Value>) -> Result<Receipt>;
    fn upload(&mut self, bucket: &str, name: &str, bytes: &[u8]) -> Result<Receipt>;
    fn file(&mut self, url: &str, cap: usize) -> Result<Vec<u8>>;
}
pub trait Checkpoints {
    fn jobs(&mut self) -> Result<Vec<Value>>;
    fn get(&mut self, key: &str) -> Result<Option<Value>>;
    fn create(&mut self, job: &Value) -> Result<()>;
    fn save(&mut self, job: &Value) -> Result<()>;
}
impl Checkpoints for Ledger<'_> {
    fn jobs(&mut self) -> Result<Vec<Value>> {
        Ledger::jobs(self)
    }
    fn get(&mut self, key: &str) -> Result<Option<Value>> {
        Ledger::get(self, key)
    }
    fn create(&mut self, job: &Value) -> Result<()> {
        Ledger::create(self, job)
    }
    fn save(&mut self, job: &Value) -> Result<()> {
        Ledger::save(self, job)
    }
}

struct Publication {
    work: Value,
    detail: Value,
    metadata: Value,
    identity: Value,
    files: BTreeMap<String, Vec<u8>>,
    key: String,
}
impl Publication {
    fn kind(&self) -> &str {
        if self.work["archive_kind"] == preprints::KIND {
            preprints::KIND
        } else {
            KIND
        }
    }
    fn consent(&self) -> Value {
        if self.kind() == preprints::KIND {
            self.detail["consent"].clone()
        } else {
            authority(s(&self.work["work"]), &self.detail)
        }
    }
}
fn record_id(id: &str) -> Result<()> {
    ensure(
        matches(r"^WP-[0-9]{4}-[0-9]{4,}$", id),
        "invalid accepted record",
    )
}
pub(crate) fn resolution_id(id: &str) -> bool {
    matches(r"^lean4human-[a-f0-9]{64}$", id)
}
fn collection_slug(id: &str) -> bool {
    matches(r"^[a-z0-9-]{1,160}$", id)
}
fn marker(id: &str) -> &'static str {
    if resolution_id(id) {
        RESOLUTION_CONSENT
    } else if collection_slug(id) {
        OUTREACH_CONSENT
    } else {
        CONSENT
    }
}
fn authority(id: &str, d: &Value) -> Value {
    let time = if resolution_id(id) {
        &d["resolution_archive"]["authorized_at"]
    } else if collection_slug(id) {
        &d["outreach_archive"]["authorized_at"]
    } else {
        &d["archive"]["consent_time"]
    };
    json!({"marker":marker(id),"time":time})
}
fn index_entry(row: &Value) -> Value {
    let kind = if collection_slug(s(&row["work"])) {
        "collected"
    } else {
        "record"
    };
    json!({"kind":kind,"id":row["work"],"version":row["version"],"doi":row["verified"]["doi"]})
}
fn nonempty(value: &Value, limit: usize) -> bool {
    value
        .as_str()
        .is_some_and(|text| !text.trim().is_empty() && text.len() <= limit && !text.contains('\0'))
}
fn descriptor(value: &Value) -> Result<()> {
    let url = s(&value["url"]);
    ensure(
        matches(r"^[a-f0-9]{64}$", s(&value["sha256"]))
            && value["bytes"]
                .as_u64()
                .is_some_and(|n| n > 0 && n <= FILE_CAP as u64)
            && url.starts_with("/api/v1/")
            && !url.contains(['\\', '#', '%'])
            && !url.contains(".."),
        "invalid accepted archive file descriptor",
    )
}
fn accepted(detail: &Value, id: &str) -> Result<Value> {
    record_id(id)?;
    let summary = &detail["summary"];
    let archive = &detail["archive"];
    // This is the public paper projection. A private, withdrawn, review-only or
    // unaccepted paper has no consented publication/archive projection.
    ensure(
        summary["record"] == id
            && summary["public"] == true
            && summary["archive_consent"] == true
            && summary["kind"] != "conjecture"
            && archive["marker"] == CONSENT
            && archive["licence"] == "CC-BY-4.0"
            && detail["publication"]["version"]
                .as_u64()
                .is_some_and(|n| n > 0)
            && nonempty(&summary["title"], 4000)
            && nonempty(&summary["abstract_text"], 100_000),
        "record is not a current consented public accepted paper",
    )?;
    for time in [&summary["accepted_at"], &archive["consent_time"]] {
        chrono::DateTime::parse_from_rfc3339(s(time))
            .map_err(|_| Error::Invalid("archive publication/consent time missing".into()))?;
    }
    validate_authors(&summary["authors"])?;
    for kind in ["pdf", "source"] {
        descriptor(&archive[kind])?;
    }
    Ok(
        json!({"work":id,"record":id,"publication":"public","current_version":detail["publication"]["version"],
        "title":summary["title"],"abstract_text":summary["abstract_text"],"authors":summary["authors"],
        "license":"CC-BY-4.0","published_on":summary["accepted_at"],
        "doi":archive["doi"],"declared_doi":summary["doi"],"concept_doi":archive["concept_doi"],"pdf":archive["pdf"],"source":archive["source"]}),
    )
}
fn validate_authors(value: &Value) -> Result<()> {
    let authors = value
        .as_array()
        .filter(|a| !a.is_empty() && a.len() <= 128)
        .ok_or_else(|| Error::Invalid("accepted author metadata missing".into()))?;
    ensure(
        authors.iter().all(|a| {
            nonempty(&a["name"], 1000)
                && (a["affiliation"].is_null()
                    || a["affiliation"].as_str().is_some_and(|s| s.len() <= 4000))
                && (a["orcid"].is_null()
                    || matches(
                        r"^[0-9]{4}-[0-9]{4}-[0-9]{4}-[0-9]{3}[0-9X]$",
                        s(&a["orcid"]),
                    ))
        }),
        "invalid accepted authors, affiliations or ORCID",
    )
}
fn collected(d: &Value, id: &str) -> Result<Value> {
    let resolution = resolution_id(id);
    let permission = &d[if resolution {
        "resolution_archive"
    } else {
        "outreach_archive"
    }];
    let version = permission["version"]
        .as_u64()
        .filter(|v| (1..=u32::MAX as u64).contains(v))
        .ok_or_else(|| Error::Invalid("missing authorized collection version".into()))?;
    ensure(
        collection_slug(id)
            && d["id"] == id
            && d["revision"] == version.to_string()
            && (!resolution
                || (version == 1 && d["previous_version"].is_null() && d["kind"] == "note"))
            && matches!(s(&d["kind"]), "note" | "paper" | "methodology")
            && d["license"] == "CC-BY-4.0"
            && permission["marker"] == marker(id)
            && permission["authorized_at"] == d["published_on"]
            && nonempty(&d["title"], 4000)
            && nonempty(&d["abstract"], 100_000)
            && (d["archive"].is_null() || nonempty(&d["archive"]["doi"], 512))
            && d["doi"].is_null(),
        "not a current authorized collected edition",
    )?;
    chrono::DateTime::parse_from_rfc3339(s(&d["published_on"]))
        .map_err(|_| Error::Invalid("resolution publication time missing".into()))?;
    validate_authors(&d["authors"])?;
    for kind in ["pdf", "source"] {
        descriptor(&d[kind])?;
        ensure(
            d[kind]["sha256"] == permission[format!("{kind}_sha256")]
                && d[kind]["url"]
                    == format!("/api/v1/collected-papers/{id}/files/{kind}?version={version}"),
            "resolution file differs from authorized edition",
        )?;
    }
    let mut work = json!({"work":id,"record":id,"publication":"public","current_version":version,
        "title":d["title"],"abstract_text":d["abstract"],"authors":d["authors"],
        "license":d["license"],"published_on":d["published_on"],"doi":d["archive"]["doi"],
        "concept_doi":d["archive"]["concept_doi"],"pdf":d["pdf"],"source":d["source"]});
    if !resolution {
        let history = arr(&d["versions"]);
        let (last, earlier) = history
            .split_last()
            .ok_or_else(|| Error::Invalid("missing collection history".into()))?;
        ensure(
            ["revision", "pdf", "source", "archive"]
                .iter()
                .all(|field| last[*field] == d[*field])
                && permission.get("previous_version").is_some()
                && d.get("previous_version").is_some()
                && !earlier.iter().any(|v| {
                    ["pdf", "source"]
                        .iter()
                        .all(|k| v[*k]["sha256"] == d[*k]["sha256"])
                }),
            "collection history differs or repeats an archived edition",
        )?;
        if let Some(parent) = earlier.last() {
            let prev = permission["previous_version"]
                .as_u64()
                .filter(|n| *n > 0 && *n < version)
                .ok_or_else(|| Error::Invalid("missing authorized predecessor".into()))?;
            let citation = &parent["archive"];
            ensure(
                parent["revision"] == prev.to_string()
                    && d["previous_version"] == parent["revision"]
                    && numeric_doi(s(&citation["doi"]))?
                        != numeric_doi(s(&citation["concept_doi"]))?
                    && (work["doi"].is_null()
                        || (work["concept_doi"] == citation["concept_doi"]
                            && work["doi"] != citation["doi"])),
                "invalid collected predecessor citation",
            )?;
            work["predecessor"] = json!({"version":prev,"archive":citation,
                "pdf_sha256":parent["pdf"]["sha256"],"source_sha256":parent["source"]["sha256"]});
        } else {
            ensure(
                permission["previous_version"].is_null() && d["previous_version"].is_null(),
                "first edition cannot have a predecessor",
            )?;
        }
    }
    Ok(work)
}
fn read_authority(id: &str, fetch: &dyn Fetch) -> Result<(Value, Value)> {
    let path = if collection_slug(id) {
        "collected-papers"
    } else {
        record_id(id)?;
        "papers"
    };
    let detail: Value = serde_json::from_slice(
        &fetch.fetch(&format!("{APP}/api/v1/{path}/{}", urlpart(id)), CAP)?,
    )?;
    let work = if collection_slug(id) {
        collected(&detail, id)?
    } else {
        accepted(&detail, id)?
    };
    Ok((detail, work))
}
fn html(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}
fn load(id: &str, fetch: &dyn Fetch) -> Result<Publication> {
    let (detail, work) = read_authority(id, fetch)?;
    let identity = json!({"work":id,"version":work["current_version"],
        "pdf":{"sha256":work["pdf"]["sha256"],"bytes":work["pdf"]["bytes"]},
        "source":{"sha256":work["source"]["sha256"],"bytes":work["source"]["bytes"]}});
    let key = format!("archive-{}", compact_digest(&identity));
    let creators: Vec<Value> = arr(&work["authors"])
        .iter()
        .map(|author| {
            let mut creator = json!({"name":author["name"]});
            for field in ["affiliation", "orcid"] {
                if author[field].as_str().is_some_and(|s| !s.is_empty()) {
                    creator[field] = author[field].clone();
                }
            }
            creator
        })
        .collect();
    let metadata = json!({"metadata":{"title":work["title"],"upload_type":"publication","publication_type":"preprint",
        "creators":creators,"description":format!("<p>{}</p>",html(s(&work["abstract_text"]))),
        "publication_date":s(&work["published_on"]).split('T').next().unwrap_or(""),"version":work["current_version"].to_string(),
        "access_right":"open","license":"cc-by-4.0",
        "keywords":[key,format!("mathesis-work-{}",sha(id.as_bytes()))],
        "related_identifiers":[{"identifier":format!("{APP}/papers/{id}"),"relation":"isSupplementTo","scheme":"url"}]}});
    let mut files = BTreeMap::new();
    for (kind, name) in [("pdf", "paper.pdf"), ("source", "source.archive")] {
        let bytes = fetch.fetch(&format!("{APP}{}", s(&work[kind]["url"])), FILE_CAP)?;
        ensure(
            work[kind]["sha256"] == sha(&bytes) && work[kind]["bytes"] == bytes.len(),
            "live accepted archive bytes differ",
        )?;
        files.insert(name.into(), bytes);
    }
    files.insert("mathesis-archive.json".into(),packed(&json!({"schema":KIND,"identity":identity,"metadata_sha256":sha(&packed(&metadata)),
        "record_url":format!("{APP}/papers/{id}"),"consent_marker":marker(id),"consent_time":authority(id,&detail)["time"]})));
    Ok(Publication {
        work,
        detail,
        metadata,
        identity,
        files,
        key,
    })
}
fn current(publication: &Publication, fetch: &dyn Fetch) -> Result<()> {
    if publication.kind() == preprints::KIND {
        return preprints::current(publication, fetch);
    }
    let id = s(&publication.work["work"]);
    let (detail, work) = read_authority(id, fetch)?;
    ensure(
        work == publication.work && authority(id, &detail) == publication.consent(),
        "accepted source, version, authors or archive consent changed before publication",
    )
}
fn id(value: &Value) -> Result<u64> {
    value["id"]
        .as_u64()
        .filter(|id| *id > 0)
        .ok_or_else(|| Error::Invalid("invalid Zenodo deposition identity".into()))
}
fn deposit_path(id: u64) -> String {
    format!("/api/deposit/depositions/{id}")
}
fn numeric_doi(doi: &str) -> Result<u64> {
    doi.strip_prefix("10.5281/zenodo.")
        .filter(|s| matches(r"^[1-9][0-9]*$", s))
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| {
            Error::Invalid("existing DOI needs its registry adapter; it is preserved".into())
        })
}
fn metadata_matches(deposit: &Value, publication: &Publication) -> bool {
    let actual = &deposit["metadata"];
    let expected = &publication.metadata["metadata"];
    let base = [
        "title",
        "creators",
        "description",
        "version",
        "access_right",
    ]
    .iter()
    .all(|field| actual[*field] == expected[*field])
        && (actual["license"] == expected["license"]
            || actual["license"]["id"] == expected["license"])
        && arr(&actual["keywords"]).contains(&json!(publication.key));
    base && (publication.kind() != preprints::KIND
        || [
            "publication_date",
            "upload_type",
            "publication_type",
            "related_identifiers",
        ]
        .iter()
        .all(|field| actual[*field] == expected[*field])
            && arr(&expected["keywords"])
                .iter()
                .all(|k| arr(&actual["keywords"]).contains(k)))
}
fn receipt(job: &mut Value, step: &str, result: &Receipt) {
    job["steps"][step]["receipt"] = result.identity();
}
fn intent(
    job: &mut Value,
    step: &str,
    request: &Value,
    store: &mut dyn Checkpoints,
) -> Result<bool> {
    let digest = sha(&packed(request));
    if !job["steps"][step].is_null() {
        ensure(
            job["steps"][step]["request_sha256"] == digest,
            "archive mutation request changed",
        )?;
        if job["steps"][step]["status"] != "rejected" {
            return Ok(false);
        }
    }
    let mut attempts = arr(&job["steps"][step]["earlier_attempts"]).to_vec();
    if !job["steps"][step].is_null() {
        let mut previous = job["steps"][step].clone();
        previous.as_object_mut().unwrap().remove("earlier_attempts");
        attempts.push(previous);
    }
    ensure(
        attempts.len() <= 32,
        "archive rejection retry history requires operator recovery",
    )?;
    job["steps"][step] =
        json!({"status":"intent","request_sha256":digest,"at":now(),"earlier_attempts":attempts});
    if job["kind"] == preprints::KIND {
        job["steps"][step]["request"] = request.clone();
    }
    store.save(job)?;
    Ok(true)
}
fn mutation_result(
    job: &mut Value,
    step: &str,
    result: Result<Receipt>,
    store: &mut dyn Checkpoints,
) -> Result<Option<Receipt>> {
    match result {
        Ok(response) => {
            receipt(job, step, &response);
            job["steps"][step]["status"] = json!("confirmed");
            store.save(job)?;
            Ok(Some(response))
        }
        Err(error) => {
            // A definite validation/auth/rate rejection can be retried with the
            // same request. All transport/5xx/ambiguous outcomes are read-only
            // recovery. Raw bodies and request headers never enter the ledger.
            let definite = matches!(
                &error,
                Error::Http {
                    status: 400 | 401 | 403 | 404 | 413 | 422 | 429,
                    ..
                }
            );
            job["steps"][step]["status"] = json!(if definite { "rejected" } else { "uncertain" });
            job["phase"] = json!(if definite {
                "retry_required"
            } else {
                "uncertain"
            });
            job["last_error"] = json!({"kind":if definite {"request_rejected"} else {"outcome_uncertain"},"step":step});
            if let Error::Http {
                status, diagnostic, ..
            } = &error
            {
                let mut record = json!({"status":status});
                // Only our transport's fixed digest/size grammar is retained;
                // arbitrary server text can contain credentials or private data.
                let pattern = regex::Regex::new(
                    r"^; response_sha256=([a-f0-9]{64}), response_bytes=([0-9]{1,12})$",
                )
                .unwrap();
                if let Some(parts) = pattern.captures(diagnostic) {
                    record["sha256"] = json!(&parts[1]);
                    record["bytes"] = json!(parts[2].parse::<u64>().unwrap());
                }
                job["steps"][step]["receipt"] = record;
            }
            store.save(job)?;
            Ok(None)
        }
    }
}
fn verify_public(deposit_id: u64, publication: &Publication, fetch: &dyn Fetch) -> Result<Value> {
    let record: Value = serde_json::from_slice(
        &fetch.fetch(&format!("https://zenodo.org/api/records/{deposit_id}"), CAP)?,
    )?;
    ensure(
        record["id"] == deposit_id,
        "registry returned a different requested record ID",
    )?;
    if publication.kind() == preprints::KIND {
        let verified =
            preprints::verify_record(&record, &publication.work, &publication.identity, fetch)?;
        preprints::verify_manifest(
            deposit_id,
            &publication.work,
            &publication.identity,
            &publication.metadata,
            &publication.consent(),
            fetch,
        )?;
        return Ok(verified);
    }
    let expected =
        json!({"pdf":publication.identity["pdf"],"source":publication.identity["source"]});
    ensure(
        record["id"] == deposit_id,
        "registry returned a different requested record ID",
    )?;
    verify_registry_record(&record, &publication.work, &expected, fetch)
}
fn verify_registry_record(
    record: &Value,
    work: &Value,
    expected: &Value,
    fetch: &dyn Fetch,
) -> Result<Value> {
    let mut selected = BTreeMap::new();
    for kind in ["pdf", "source"] {
        let files: Vec<_> = arr(&record["files"])
            .iter()
            .filter(|file| {
                let key = s(&file["key"]).to_ascii_lowercase();
                file["size"] == expected[kind]["bytes"]
                    && if kind == "pdf" {
                        key.ends_with(".pdf")
                    } else {
                        s(&file["key"]) == "source.archive" || key.ends_with(".zip")
                    }
            })
            .collect();
        ensure(
            files.len() == 1,
            "published archive PDF/source class is missing or ambiguous",
        )?;
        let key = s(&files[0]["key"]);
        ensure(
            !key.is_empty()
                && key.len() <= 200
                && !key.contains(['/', '\\'])
                && !key.chars().any(char::is_control),
            "invalid published archive file identity",
        )?;
        selected.insert(kind, key.to_owned());
    }
    let mut verified = doi::verify_record(record, work, expected, fetch)?;
    ensure(
        record["doi"] == verified["doi"]
            && record["conceptdoi"] == verified["concept_doi"]
            && record["submitted"] == true
            && record["state"] == "done",
        "archive lacks the Core published-record citation/state fields",
    )?;
    // Core selects one file by class and size, then checks its exact bytes.
    // PDF-only intake still needs a distinct canonical source file; matching
    // hashes never allow one paper.pdf to stand in for both roles.
    let record_id = record["id"].as_u64().unwrap();
    for (kind, key) in selected {
        let url = format!(
            "https://zenodo.org/api/records/{record_id}/files/{}/content",
            urlpart(&key)
        );
        let bytes = fetch.fetch(&url, expected[kind]["bytes"].as_u64().unwrap() as usize)?;
        ensure(
            bytes.len() as u64 == expected[kind]["bytes"].as_u64().unwrap()
                && sha(&bytes) == s(&expected[kind]["sha256"]),
            "Core-selected archive file differs from reviewed bytes",
        )?;
        verified["files"][kind] =
            json!({"key":key,"url":url,"sha256":sha(&bytes),"bytes":bytes.len()});
    }
    if arr(&record["files"])
        .iter()
        .any(|file| file["key"] == "mathesis-archive.json")
    {
        let manifest: Value = serde_json::from_slice(&fetch.fetch(
            &format!(
                "https://zenodo.org/api/records/{record_id}/files/mathesis-archive.json/content"
            ),
            CAP,
        )?)?;
        ensure(
            manifest["schema"] == KIND
                && manifest["identity"]["work"] == work["work"]
                && manifest["identity"]["version"] == work["current_version"]
                && ["pdf", "source"]
                    .iter()
                    .all(|kind| manifest["identity"][*kind] == expected[*kind]),
            "archive producer manifest belongs to another work or source version",
        )?;
    }
    Ok(verified)
}
fn verify_manifest(
    deposit_id: u64,
    identity: &Value,
    metadata: &Value,
    consent: &Value,
    work: &Value,
    fetch: &dyn Fetch,
) -> Result<()> {
    if work["archive_kind"] == preprints::KIND {
        return preprints::verify_manifest(deposit_id, work, identity, metadata, consent, fetch);
    }
    let record: Value = serde_json::from_slice(
        &fetch.fetch(&format!("https://zenodo.org/api/records/{deposit_id}"), CAP)?,
    )?;
    let mut keys = arr(&record["files"])
        .iter()
        .map(|file| s(&file["key"]))
        .collect::<Vec<_>>();
    keys.sort_unstable();
    ensure(
        keys == ["mathesis-archive.json", "paper.pdf", "source.archive"],
        "producer-created archive file inventory differs",
    )?;
    let expected = packed(
        &json!({"schema":KIND,"identity":identity,"metadata_sha256":sha(&packed(metadata)),
        "record_url":format!("{APP}/papers/{}",s(&identity["work"])),"consent_marker":marker(s(&identity["work"])),"consent_time":consent["time"]}),
    );
    let bytes = fetch.fetch(
        &format!("https://zenodo.org/api/records/{deposit_id}/files/mathesis-archive.json/content"),
        CAP,
    )?;
    ensure(
        bytes == expected,
        "producer-created archive manifest differs from its original source and consent",
    )
}
fn finish(
    job: &mut Value,
    publication: &Publication,
    fetch: &dyn Fetch,
    store: &mut dyn Checkpoints,
) -> Result<Value> {
    current(publication, fetch)?;
    let deposit_id = job["deposit_id"]
        .as_u64()
        .ok_or_else(|| Error::Invalid("archive checkpoint missing deposit ID".into()))?;
    let verified = verify_public(deposit_id, publication, fetch)?;
    verify_manifest(
        deposit_id,
        &job["identity"],
        &job["metadata"],
        &job["consent"],
        &job["work"],
        fetch,
    )?;
    current(publication, fetch)?;
    if job["parent"].is_object() {
        ensure(
            verified["concept_doi"] == job["parent"]["concept_doi"],
            "new version changed the original concept",
        )?;
    }
    if job["phase"] == "verified" {
        ensure(
            job["verified"] == verified,
            "published archive verification receipt changed",
        )?;
        return Ok(verified);
    }
    job["phase"] = json!("verified");
    job["verified"] = verified.clone();
    job["verified_at"] = json!(now());
    store.save(job)?;
    Ok(verified)
}

/// Read back original intents before considering any mutation. A lost create or
/// publish response never authorizes a replacement concept or repeated publish.
fn advance(
    job: &mut Value,
    p: &Publication,
    registry: &mut dyn Registry,
    fetch: &dyn Fetch,
    store: &mut dyn Checkpoints,
) -> Result<Option<Value>> {
    current(p, fetch)?;
    if job["phase"] == "verified" {
        return finish(job, p, fetch, store).map(Some);
    }
    if job["deposit_id"].is_null() {
        if job["parent"].is_object() {
            let parent_id = job["parent"]["deposit_id"]
                .as_u64()
                .ok_or_else(|| Error::Invalid("invalid parent deposition".into()))?;
            let original = registry.json("GET", &deposit_path(parent_id), None)?;
            ensure(
                id(&original.body)? == parent_id
                    && original.body["submitted"] == true
                    && arr(&original.body["metadata"]["keywords"]).contains(&job["parent"]["key"])
                    && original.body["conceptrecid"].to_string().trim_matches('"')
                        == s(&job["parent"]["concept_doi"]).trim_start_matches("10.5281/zenodo."),
                "original published concept no longer matches its Mathesis-owned receipt",
            )?;
            let latest = s(&original.body["links"]["latest_draft"]);
            let request = json!({"parent":parent_id,"concept_doi":job["parent"]["concept_doi"]});
            let mut draft = if !latest.is_empty() {
                let draft = registry.json("GET", &client::deposit_link(latest)?, None)?;
                let original_intent = job["steps"]["new_version"]["request_sha256"]
                    == sha(&packed(&request))
                    && matches!(
                        s(&job["steps"]["new_version"]["status"]),
                        "intent" | "uncertain" | "confirmed" | "recovered"
                    );
                // An inherited parent marker cannot distinguish our lost
                // newversion response from a concurrent manually made draft.
                if !original_intent || !metadata_matches(&draft.body, p) {
                    job["phase"] = json!("uncertain");
                    job["last_error"] =
                        json!({"kind":"unbound_new_version_draft","step":"new_version"});
                    store.save(job)?;
                    return Ok(None);
                }
                Some(draft)
            } else {
                None
            };
            if draft.is_none() {
                let step = "new_version";
                if !intent(job, step, &request, store)? {
                    job["phase"] = json!("uncertain");
                    store.save(job)?;
                    return Ok(None);
                }
                current(p, fetch)?;
                let result = registry.json(
                    "POST",
                    &format!("{}/actions/newversion", deposit_path(parent_id)),
                    None,
                );
                let mut acknowledged_link = None;
                if let Ok(response) = &result {
                    let link = client::deposit_link(s(&response.body["links"]["latest_draft"]));
                    let Ok(link) = link else {
                        receipt(job, step, response);
                        job["steps"][step]["status"] = json!("uncertain");
                        job["phase"] = json!("uncertain");
                        store.save(job)?;
                        return Ok(None);
                    };
                    let known_id =
                        link.rsplit('/')
                            .next()
                            .unwrap()
                            .parse::<u64>()
                            .map_err(|_| {
                                Error::Invalid("invalid acknowledged new-version ID".into())
                            })?;
                    job["deposit_id"] = json!(known_id);
                    job["draft_identity"] = json!({"id":known_id,"concept_doi":job["parent"]["concept_doi"],"request_sha256":sha(&packed(&request))});
                    acknowledged_link = Some(link);
                }
                if mutation_result(job, step, result, store)?.is_some() {
                    let link = acknowledged_link.unwrap();
                    let response = registry.json("GET", &link, None)?;
                    ensure(
                        response.body["id"] == job["deposit_id"],
                        "acknowledged new-version GET returned another draft ID",
                    )?;
                    draft = Some(response);
                }
            }
            let Some(draft) = draft else { return Ok(None) };
            ensure(
                draft.body["submitted"] == false
                    && draft.body["conceptrecid"].to_string().trim_matches('"')
                        == s(&job["parent"]["concept_doi"]).trim_start_matches("10.5281/zenodo."),
                "existing draft differs from original concept",
            )?;
            ensure(
                metadata_matches(&draft.body, p)
                    || arr(&draft.body["metadata"]["keywords"]).contains(&job["parent"]["key"]),
                "existing version draft has different ownership",
            )?;
            let draft_id = id(&draft.body)?;
            ensure(
                job["deposit_id"].is_null() || job["deposit_id"] == draft_id,
                "original acknowledged draft ID cannot be replaced",
            )?;
            job["deposit_id"] = json!(draft_id);
            if job["draft_identity"].is_null() {
                job["draft_identity"] = json!({"id":job["deposit_id"],"concept_doi":job["parent"]["concept_doi"],"request_sha256":sha(&packed(&request))});
            }
            job["steps"]["new_version"]["status"] = json!("recovered");
            store.save(job)?;
        } else {
            let query = url::form_urlencoded::Serializer::new(String::new())
                .append_pair("q", &format!("\"{}\"", p.key))
                .append_pair("size", "100")
                .append_pair("all_versions", "true")
                .finish();
            let found = registry.json("GET", &format!("/api/deposit/depositions?{query}"), None)?;
            let rows = found
                .body
                .as_array()
                .filter(|rows| rows.len() < 100)
                .ok_or_else(|| Error::Invalid("deposition recovery search is incomplete".into()))?;
            ensure(
                !rows.iter().any(|row| {
                    arr(&row["metadata"]["keywords"]).contains(&json!(p.key))
                        && !metadata_matches(row, p)
                }),
                "original deposition source metadata changed; recover it without creating another",
            )?;
            let exact: Vec<_> = rows.iter().filter(|row| metadata_matches(row, p)).collect();
            ensure(
                exact.len() <= 1,
                "multiple original depositions require reconciliation",
            )?;
            if let Some(original) = exact.first() {
                if p.kind() == preprints::KIND {
                    ensure(
                        job["steps"]["create"]["request_sha256"] == sha(&packed(&p.metadata)),
                        "matching deposition has no original producer create intent",
                    )?;
                }
                job["deposit_id"] = json!(id(original)?);
                job["steps"]["create"]["status"] = json!("recovered");
                store.save(job)?;
            } else {
                if !intent(job, "create", &p.metadata, store)? {
                    job["phase"] = json!("uncertain");
                    store.save(job)?;
                    return Ok(None);
                }
                current(p, fetch)?;
                let result = registry.json("POST", "/api/deposit/depositions", Some(&p.metadata));
                let Some(response) = mutation_result(job, "create", result, store)? else {
                    return Ok(None);
                };
                ensure(
                    metadata_matches(&response.body, p),
                    "created deposition metadata differs",
                )?;
                job["deposit_id"] = json!(id(&response.body)?);
                store.save(job)?;
            }
        }
    }
    let deposit_id = job["deposit_id"].as_u64().unwrap();
    let path = deposit_path(deposit_id);
    let mut deposit = registry.json("GET", &path, None)?.body;
    ensure(
        id(&deposit)? == deposit_id,
        "deposition readback identity differs",
    )?;
    if job["parent"].is_object() {
        ensure(
            job["draft_identity"]["id"] == deposit_id
                && job["draft_identity"]["concept_doi"] == job["parent"]["concept_doi"]
                && deposit["conceptrecid"].to_string().trim_matches('"')
                    == s(&job["parent"]["concept_doi"]).trim_start_matches("10.5281/zenodo."),
            "original new-version draft identity or concept changed",
        )?;
    }
    if deposit["submitted"] == true {
        return finish(job, p, fetch, store).map(Some);
    }
    ensure(
        deposit["submitted"] == false,
        "deposition publication state unavailable",
    )?;
    if !job["steps"]["publish"].is_null() && job["steps"]["publish"]["status"] != "rejected" {
        // An admitted or uncertain publish may be asynchronous. Never change
        // metadata/files while recovering that exact original publication.
        if verify_public(deposit_id, p, fetch).is_ok() {
            return finish(job, p, fetch, store).map(Some);
        }
        job["phase"] = json!("uncertain");
        store.save(job)?;
        return Ok(None);
    }
    if !metadata_matches(&deposit, p) {
        ensure(
            job["parent"].is_object()
                && arr(&deposit["metadata"]["keywords"]).contains(&job["parent"]["key"]),
            "archive draft metadata changed outside original operation",
        )?;
        let request = json!({"metadata":p.metadata["metadata"]});
        let _ = intent(job, "metadata", &request, store)?;
        current(p, fetch)?;
        let result = registry.json("PUT", &path, Some(&request));
        let Some(response) = mutation_result(job, "metadata", result, store)? else {
            return Ok(None);
        };
        deposit = response.body;
        ensure(
            metadata_matches(&deposit, p),
            "new-version metadata readback differs",
        )?;
    }
    let bucket = s(&deposit["links"]["bucket"]).to_owned();
    client::bucket_link(&bucket)?;
    ensure(
        arr(&deposit["files"])
            .iter()
            .all(|file| p.files.contains_key(s(&file["filename"]))),
        "draft has unrelated archive files",
    )?;
    // A gateway timeout reading an existing file can otherwise delay a note
    // by a whole publisher cycle. Share one extra GET across this draft.
    let resolution = resolution_id(s(&p.work["work"]));
    let mut can_reread = resolution;
    let mut read_file = |registry: &mut dyn Registry, url: &str| match registry.file(url, FILE_CAP)
    {
        Err(Error::Http { status: 504, .. }) if can_reread => {
            can_reread = false;
            eprintln!("Zenodo draft file GET returned 504 for {deposit_id}, rereading once");
            registry.file(url, FILE_CAP)
        }
        result => result,
    };
    for (name, bytes) in &p.files {
        let step = format!("upload-{name}");
        let existing: Vec<_> = arr(&deposit["files"])
            .iter()
            .filter(|f| f["filename"] == *name)
            .collect();
        ensure(existing.len() <= 1, "duplicate draft archive file")?;
        let same = if let Some(file) = existing.first() {
            let data = read_file(registry, &format!("{bucket}/{}", urlpart(name)))?;
            let matches = data == *bytes && file["filesize"] == bytes.len();
            if resolution && job["steps"][&step]["status"] == "uncertain" {
                ensure(matches, "uncertain draft upload differs from frozen file")?;
                job["steps"][&step]["status"] = json!("recovered");
                store.save(job)?;
            }
            matches
        } else {
            false
        };
        if !same {
            let request = json!({"deposit_id":deposit_id,"name":name,"sha256":sha(bytes),"bytes":bytes.len()});
            let _ = intent(job, &step, &request, store)?;
            current(p, fetch)?;
            let result = registry.upload(&bucket, name, bytes);
            let url = format!("{bucket}/{}", urlpart(name));
            if mutation_result(job, &step, result, store)?.is_none() {
                // A gateway timeout can arrive after Zenodo stored the file.
                // Keep the original failure receipt. Never retry a write here.
                if !resolution
                    || job["steps"][&step]["status"] != "uncertain"
                    || !read_file(registry, &url).is_ok_and(|stored| stored == *bytes)
                {
                    return Ok(None);
                }
                job["steps"][&step]["status"] = json!("recovered");
                store.save(job)?;
                continue;
            }
            ensure(
                read_file(registry, &url)? == *bytes,
                "uploaded archive bytes differ",
            )?;
        }
    }
    // Check every byte and metadata again after upload. A public DOI is issued
    // only for the exact current consented publication, never a stale snapshot.
    current(p, fetch)?;
    deposit = registry.json("GET", &path, None)?.body;
    ensure(
        metadata_matches(&deposit, p) && arr(&deposit["files"]).len() == p.files.len(),
        "final archive readback differs",
    )?;
    for (name, bytes) in &p.files {
        ensure(
            read_file(registry, &format!("{bucket}/{}", urlpart(name)))? == *bytes,
            "final frozen archive file differs",
        )?;
    }
    let request = json!({"deposit_id":deposit_id,"identity":p.identity,"metadata_sha256":sha(&packed(&p.metadata))});
    if !intent(job, "publish", &request, store)? {
        job["phase"] = json!("uncertain");
        store.save(job)?;
        return Ok(None);
    }
    current(p, fetch)?;
    let result = registry.json("POST", &format!("{path}/actions/publish"), None);
    if mutation_result(job, "publish", result, store)?.is_none() {
        return Ok(None);
    }
    finish(job, p, fetch, store).map(Some)
}

/// Reconcile one author-owned public record. An absent token or dry run performs
/// no registry mutation and writes no production-state intent.
fn remember_existing(p: &Publication, verified: &Value, store: &mut dyn Checkpoints) -> Result<()> {
    if let Some(original) = store.get(&p.key)? {
        ensure(
            original["kind"] == p.kind()
                && original["identity"] == p.identity
                && (original["verified"].is_null()
                    || original["verified"]["doi"] == verified["doi"]),
            "existing DOI conflicts with its original archive checkpoint",
        )?;
        return Ok(());
    }
    // Exact public reuse is not a credential/ownership receipt. Retain that
    // distinction so a later version cannot silently start another concept.
    store.create(&json!({"kind":p.kind(),"key":p.key,"identity":p.identity,"work":p.work,"metadata":p.metadata,
        "consent":p.consent(),"phase":"verified","ownership":"reference_only",
        "verified":verified,"deposit_id":numeric_doi(s(&verified["doi"]))?,"steps":{},"created_at":now()}))
}
pub fn reconcile_record(
    id: &str,
    apply: bool,
    registry: &mut dyn Registry,
    fetch: &dyn Fetch,
    store: &mut dyn Checkpoints,
) -> Result<Value> {
    reconcile_publication(load(id, fetch)?, apply, registry, fetch, store)
}
fn reconcile_publication(
    p: Publication,
    apply: bool,
    registry: &mut dyn Registry,
    fetch: &dyn Fetch,
    store: &mut dyn Checkpoints,
) -> Result<Value> {
    let id = s(&p.work["work"]);
    let mut report = json!({"work":id,"version":p.work["current_version"],"identity":p.identity,"status":"planned","key":p.key,"publication":"not_performed"});
    report["consent"] = p.consent();
    if let Some(existing) = p.work["doi"].as_str() {
        let Ok(existing_id) = numeric_doi(existing) else {
            report["status"] = json!("retained_external_doi");
            report["doi"] = json!(existing);
            report["publication"] = json!("retained");
            report["limitation"] = json!(
                "Existing DOI preserved; its registry adapter is not supported by this producer"
            );
            return Ok(report);
        };
        let verified = verify_public(existing_id, &p, fetch)?;
        ensure(
            verified["doi"] == existing
                && (p.work["concept_doi"].is_null()
                    || p.work["concept_doi"] == verified["concept_doi"]),
            "existing archive DOI identity differs",
        )?;
        if apply && registry.configured() {
            remember_existing(&p, &verified, store)?;
        }
        report["status"] = json!("verified");
        report["verified"] = verified;
        report["publication"] = json!("retained");
        return Ok(report);
    }
    let declared_zenodo = p.work["declared_doi"]
        .as_str()
        .and_then(|doi| numeric_doi(doi).ok().map(|id| (doi, id)));
    if let Some((_, id)) = declared_zenodo {
        if let Ok(verified) = verify_public(id, &p, fetch) {
            if apply && registry.configured() {
                remember_existing(&p, &verified, store)?;
            }
            report["status"] = json!("verified");
            report["verified"] = verified;
            report["publication"] = json!("retained");
            return Ok(report);
        }
    }
    if !apply {
        return Ok(report);
    }
    if !registry.configured() {
        report["status"] = json!("configuration_required");
        return Ok(report);
    }
    let jobs = store.jobs()?;
    ensure(
        !jobs.iter().any(|job| {
            job["kind"] == p.kind()
                && job["identity"]["work"] == id
                && job["identity"]["version"] == p.work["current_version"]
                && job["identity"] != p.identity
        }),
        "accepted version changed frozen artifacts; reconcile its original archive operation",
    )?;
    let outreach = p.kind() == KIND && marker(id) == OUTREACH_CONSENT;
    if (p.kind() == preprints::KIND || outreach) && store.get(&p.key)?.is_none() {
        ensure(
            !jobs.iter().any(|j| {
                j["kind"] == p.kind()
                    && j["identity"]["work"] == id
                    && j["identity"]["version"].as_u64().unwrap_or(0)
                        > p.work["current_version"].as_u64().unwrap()
            }),
            "an archive of a later edition already exists; recover its original lineage",
        )?;
    }
    let mut job = if let Some(job) = store.get(&p.key)? {
        job
    } else {
        let prior: Vec<_> = jobs
            .iter()
            .filter(|job| {
                job["kind"] == p.kind()
                    && job["identity"]["work"] == id
                    && job["identity"]["version"].as_u64().unwrap_or(u64::MAX)
                        < p.work["current_version"].as_u64().unwrap()
            })
            .collect();
        ensure(
            prior.iter().all(|job| job["phase"] == "verified"),
            "an original earlier archive operation still awaits recovery",
        )?;
        let previous = prior
            .into_iter()
            .max_by_key(|job| job["identity"]["version"].as_u64());
        if outreach {
            let parent = &p.work["predecessor"];
            ensure(match previous {
                None => parent.is_null(),
                Some(job) => job["ownership"] == "producer"
                    && job["identity"]["version"] == parent["version"]
                    && job["identity"]["pdf"]["sha256"] == parent["pdf_sha256"]
                    && job["identity"]["source"]["sha256"] == parent["source_sha256"]
                    && job["verified"]["doi"] == parent["archive"]["doi"]
                    && job["verified"]["concept_doi"] == parent["archive"]["concept_doi"]
                    && job["deposit_id"] == numeric_doi(s(&parent["archive"]["doi"]))?,
            }, "missing exact Mathesis-owned predecessor receipt; reconcile the original concept before publication")?;
        }
        ensure(previous.is_none_or(|job|job["ownership"]!="reference_only"),"existing DOI was reused without a Mathesis-owned mutation receipt; adopt its original concept lineage before creating another version")?;
        ensure(declared_zenodo.is_none_or(|(doi,_)|previous.is_some_and(|job|job["verified"]["doi"]==doi)),
            "declared Zenodo DOI is not this exact source and lacks its original Mathesis-owned receipt; reconcile it without creating another concept")?;
        let parent=previous.map(|j|json!({"deposit_id":j["deposit_id"],"concept_doi":j["verified"]["concept_doi"],"key":j["key"]})).unwrap_or(Value::Null);
        ensure(p.work["concept_doi"].is_null() || parent["concept_doi"]==p.work["concept_doi"],"an existing concept lacks its Mathesis-owned publication receipt; do not create another")?;
        let job = json!({"kind":p.kind(),"key":p.key,"identity":p.identity,"work":p.work,"metadata":p.metadata,"ownership":"producer",
            "consent":p.consent(),"parent":parent,"phase":"ready","steps":{},"created_at":now()});
        store.create(&job)?;
        job
    };
    ensure(
        job["kind"] == p.kind()
            && job["identity"] == p.identity
            && job["metadata"] == p.metadata
            && job["work"] == p.work
            && job["consent"] == p.consent(),
        "original archive checkpoint differs from current publication",
    )?;
    if let Some(verified) = advance(&mut job, &p, registry, fetch, store)? {
        report["status"] = json!("verified");
        report["verified"] = verified;
        report["publication"] = json!("performed");
    } else {
        report["status"] = job["phase"].clone();
        report["steps"] = job["steps"].clone();
    }
    Ok(report)
}

/// Both listings are discovery only. Recheck each live detail before registry writes.
pub fn reconcile(
    apply: bool,
    registry: &mut dyn Registry,
    fetch: &dyn Fetch,
    store: &mut dyn Checkpoints,
) -> Result<Value> {
    let recovered = if apply {
        recover_originals(fetch, store)?
    } else {
        Vec::new()
    };
    let mut records = BTreeMap::new();
    for path in ["papers", "collected-papers"] {
        let mut before = None::<String>;
        for page in 0..100 {
            let suffix = before
                .as_deref()
                .map(|b| format!("&before={}", urlpart(b)))
                .unwrap_or_default();
            let listing: Value = serde_json::from_slice(
                &fetch.fetch(&format!("{APP}/api/v1/{path}?limit=100{suffix}"), CAP)?,
            )?;
            let rows = listing["items"]
                .as_array()
                .filter(|r| r.len() <= 100)
                .ok_or_else(|| Error::Invalid("invalid public accepted-paper listing".into()))?;
            for row in rows {
                if path == "collected-papers" {
                    let id = s(&row["id"]);
                    if (resolution_id(id)
                        && row["resolution_archive"]["marker"] == RESOLUTION_CONSENT)
                        || (collection_slug(id)
                            && !resolution_id(id)
                            && row["outreach_archive"]["marker"] == OUTREACH_CONSENT
                            && row["archive"].is_null())
                    {
                        ensure(
                            records.insert(id.to_owned(), row.clone()).is_none(),
                            "duplicate collected archive candidate",
                        )?;
                    }
                } else if row["archive_consent"] == true && row["kind"] != "conjecture" {
                    let id = s(&row["record"]);
                    record_id(id)?;
                    ensure(
                        records.insert(id.to_owned(), row.clone()).is_none(),
                        "duplicate public accepted record",
                    )?;
                }
            }
            if listing["next_before"].is_null() {
                break;
            }
            let next = listing["next_before"]
                .as_str()
                .filter(|s| !s.is_empty() && s.len() <= 1024)
                .ok_or_else(|| Error::Invalid("invalid accepted listing cursor".into()))?;
            ensure(
                before.as_deref() != Some(next) && page < 99,
                "accepted listing bound exceeded",
            )?;
            before = Some(next.into());
        }
    }
    let mut reports = Vec::new();
    for record in records.keys() {
        match reconcile_record(record,apply,registry,fetch,store) {
            Ok(report)=>reports.push(report),
            Err(error)=>reports.push(json!({"work":record,"status":"needs_attention","reason":error.to_string(),"error_class":match error {Error::Conflict(_)=>"concurrent_checkpoint",Error::Http{..}=>"upstream_read_or_registry_failure",_=>"source_or_archive_binding_failed"}})),
        }
    }
    let entries: Vec<_> = reports
        .iter()
        .filter(|r| r["status"] == "verified")
        .map(index_entry)
        .collect();
    Ok(
        json!({"schema":"mathesis.accepted-archive-report.v1","generated_at":now(),"apply":apply,"configured":registry.configured(),
        "entries":reports,"recovered_originals":recovered,"archive_index":{"schema":"mathesis.archive-index.v1","generated_at":now(),"entries":entries}}),
    )
}

/// A source becoming private or superseded forbids new registry effects. It does
/// not prevent settling an already admitted original publish by public readback.
fn recover_originals(fetch: &dyn Fetch, store: &mut dyn Checkpoints) -> Result<Vec<Value>> {
    let mut reports = Vec::new();
    for original in store.jobs()? {
        if !matches!(s(&original["kind"]), KIND | preprints::KIND)
            || original["phase"] == "verified"
            || original["deposit_id"].as_u64().is_none()
            || original["steps"]["publish"].is_null()
        {
            continue;
        }
        let key = s(&original["key"]);
        let Some(mut job) = store.get(key)? else {
            continue;
        };
        let result = (|| -> Result<Value> {
            let deposit_id = job["deposit_id"].as_u64().unwrap();
            let identity = &job["identity"];
            ensure(
                if job["kind"] == preprints::KIND {
                    preprints::valid_original(&job)
                } else {
                    key == format!("archive-{}", compact_digest(identity))
                        && identity["work"] == job["work"]["work"]
                        && identity["version"] == job["work"]["current_version"]
                        && ["pdf", "source"].iter().all(|kind| {
                            identity[*kind]["sha256"] == job["work"][*kind]["sha256"]
                                && identity[*kind]["bytes"] == job["work"][*kind]["bytes"]
                        })
                        && job["consent"]["marker"] == marker(s(&identity["work"]))
                },
                "original archive checkpoint identity differs",
            )?;
            let request = json!({"deposit_id":deposit_id,"identity":identity,"metadata_sha256":sha(&packed(&job["metadata"]))});
            ensure(
                job["steps"]["publish"]["request_sha256"] == sha(&packed(&request)),
                "original archive publish intent differs",
            )?;
            let record: Value = serde_json::from_slice(
                &fetch.fetch(&format!("https://zenodo.org/api/records/{deposit_id}"), CAP)?,
            )?;
            ensure(
                record["id"] == deposit_id,
                "original published record ID differs",
            )?;
            let expected = json!({"pdf":identity["pdf"],"source":identity["source"]});
            let verified = if job["kind"] == preprints::KIND {
                preprints::verify_record(&record, &job["work"], identity, fetch)?
            } else {
                verify_registry_record(&record, &job["work"], &expected, fetch)?
            };
            verify_manifest(
                deposit_id,
                identity,
                &job["metadata"],
                &job["consent"],
                &job["work"],
                fetch,
            )?;
            if job["parent"].is_object() {
                ensure(
                    job["parent"]["concept_doi"] == verified["concept_doi"],
                    "original published concept differs",
                )?;
            }
            Ok(verified)
        })();
        match result {
            Ok(verified) => {
                job["phase_before_readback"] = job["phase"].clone();
                job["phase"] = json!("verified");
                job["verified"] = verified;
                job["verified_at"] = json!(now());
                job["read_only_recovery"] = json!(true);
                store.save(&job)?;
                reports.push(json!({"key":key,"status":"verified"}));
            }
            Err(_) => {
                reports.push(json!({"key":key,"status":"awaiting_original_publication_readback"}))
            }
        }
    }
    Ok(reports)
}

struct ReadOnly;
impl Checkpoints for ReadOnly {
    fn jobs(&mut self) -> Result<Vec<Value>> {
        Ok(Vec::new())
    }
    fn get(&mut self, _: &str) -> Result<Option<Value>> {
        Ok(None)
    }
    fn create(&mut self, _: &Value) -> Result<()> {
        Err(Error::Invalid(
            "archive planning cannot write production state".into(),
        ))
    }
    fn save(&mut self, _: &Value) -> Result<()> {
        Err(Error::Invalid(
            "archive planning cannot write production state".into(),
        ))
    }
}
/// Native workflow entry point. The token is step-local to the Catalog process;
/// Core and paper repositories never receive a Zenodo publication credential.
pub fn run(output: &Path, apply: bool) -> Result<Value> {
    let mut registry = Zenodo::environment()?;
    if apply && !registry.configured() {
        eprintln!("::warning::Zenodo registration unavailable. Configure MATHESIS_ZENODO_ACCESS_TOKEN in the Catalog publisher. Existing DOI readback remains available.");
    }
    let http = Http::new()?;
    let core_configured = std::env::var("PUBLISHER_CORE_TOKEN").is_ok_and(|v| !v.is_empty())
        || std::env::var("PUBLISHER_CORE_APP_ID").is_ok_and(|v| !v.is_empty());
    let report = if apply && (registry.configured() || core_configured) {
        let mut api = Github::environment()?;
        let mut ledger = Ledger::new(&mut api, "production-state")?;
        reconcile(true, &mut registry, &http, &mut ledger)?
    } else {
        reconcile(apply, &mut registry, &http, &mut ReadOnly)?
    };
    write(output, &report)?;
    write(&output.with_extension("summary.json"), &summary(&report)?)?;
    Ok(report)
}

/// Preserve all existing public entries and add only exact verified author
/// records. This is the existing Core verification interface, not a new write API.
pub fn merge_index(index: &Value, report: &Value) -> Result<Value> {
    ensure(
        index["schema"] == "mathesis.archive-index.v1"
            && report["schema"] == "mathesis.accepted-archive-report.v1",
        "invalid archive index/report schema",
    )?;
    let mut rows = BTreeMap::new();
    for row in arr(&index["entries"])
        .iter()
        .chain(arr(&report["archive_index"]["entries"]))
    {
        let key = (
            s(&row["kind"]).to_owned(),
            s(&row["id"]).to_owned(),
            row["version"].as_u64(),
        );
        ensure(
            matches!(key.0.as_str(), "record" | "collected") && key.2.is_some_and(|n| n > 0),
            "invalid archive index identity",
        )?;
        if let Some(prior) = rows.insert(key, row.clone()) {
            ensure(
                prior == *row,
                "existing exact-version DOI cannot be replaced",
            )?;
        }
    }
    Ok(
        json!({"schema":"mathesis.archive-index.v1","generated_at":report["generated_at"],"entries":rows.into_values().collect::<Vec<_>>()}),
    )
}
/// Revalidate a producer's DOI against the ordinary frozen projection. The
/// receipt is a candidate identity, never a substitute for the existing verifier.
pub fn naming_evidence(
    projection: &Path,
    report: &Value,
    fetch: &dyn Fetch,
) -> Result<Option<Value>> {
    ensure(
        report["schema"] == "mathesis.accepted-archive-report.v1",
        "invalid accepted archive report schema",
    )?;
    let paper = read(&projection.join("paper.json"))?;
    let work = &paper["work"];
    let rows: Vec<_> = arr(&report["entries"])
        .iter()
        .filter(|r| {
            r["status"] == "verified"
                && r["work"] == work["work"]
                && r["version"] == work["current_version"]
        })
        .collect();
    ensure(rows.len() <= 1, "ambiguous archive publication receipt")?;
    let Some(row) = rows.first() else {
        return Ok(None);
    };
    let id = s(&work["work"]);
    let (detail, live) = read_authority(id, fetch)?;
    ensure(
        [
            "work",
            "current_version",
            "publication",
            "license",
            "title",
            "authors",
            "abstract_text",
            "published_on",
            "pdf",
            "source",
        ]
        .iter()
        .all(|field| live[*field] == work[*field])
            && row["consent"] == authority(id, &detail),
        "accepted archive receipt is no longer the current public consented source",
    )?;
    let mut expected = json!({});
    for (kind, name) in [("pdf", "paper.pdf"), ("source", "source.archive")] {
        let bytes = fs::read(projection.join(name))?;
        ensure(
            paper["files"][kind]["sha256"] == sha(&bytes)
                && work[kind]["sha256"] == sha(&bytes)
                && work[kind]["bytes"] == bytes.len()
                && row["identity"][kind]["sha256"] == sha(&bytes)
                && row["identity"][kind]["bytes"] == bytes.len(),
            "archive receipt differs from frozen projection",
        )?;
        expected[kind] = json!({"sha256":sha(&bytes),"bytes":bytes.len()});
    }
    let deposit_id = numeric_doi(s(&row["verified"]["doi"]))?;
    let record: Value = serde_json::from_slice(
        &fetch.fetch(&format!("https://zenodo.org/api/records/{deposit_id}"), CAP)?,
    )?;
    ensure(
        record["id"] == deposit_id,
        "archive naming record ID differs from its candidate DOI",
    )?;
    let verified = verify_registry_record(&record, work, &expected, fetch)?;
    let (latest, current) = read_authority(id, fetch)?;
    ensure(
        [
            "work",
            "current_version",
            "publication",
            "license",
            "title",
            "authors",
            "abstract_text",
            "published_on",
            "pdf",
            "source",
        ]
        .iter()
        .all(|field| current[*field] == work[*field])
            && row["consent"] == authority(id, &latest)
            && (current["doi"].is_null() || current["doi"] == verified["doi"])
            && (current["concept_doi"].is_null()
                || current["concept_doi"] == verified["concept_doi"]),
        "accepted authority changed source, consent or archive DOI during receipt verification",
    )?;
    Ok(Some(
        json!({"schema":"mathesis.paper-doi-discovery.v1","work":work["work"],"title":work["title"],"version":work["current_version"],"catalog_doi":work["doi"],"status":"verified","files":verified["files"],"version_doi":verified["doi"],"concept_doi":verified["concept_doi"],"publication":row["publication"]}),
    ))
}

/// Rejoin every produced entry with the final frozen projection and live public
/// authority before index publication. A stale entry is deferred independently.
pub fn current_report(output: &Path, report: &Value, fetch: &dyn Fetch) -> Result<Value> {
    Ok(checked_report(output, report, fetch, std::thread::sleep)?.0)
}

// Apply receipts publish their error text. Keep original work identities and
// typed causes, but never echo arbitrary provider text, paths or credentials.
fn guard_failure(row: &Value, error: &Error) -> Value {
    let reason = error.to_string();
    let mut failure = json!({
        "reason_sha256":sha(reason.as_bytes()),"reason_bytes":reason.len(),
        "version":row["version"].as_u64()
    });
    let work = s(&row["work"]);
    if work.len() <= 160 && (record_id(work).is_ok() || collection_slug(work)) {
        failure["work"] = json!(work);
    } else {
        failure["work_sha256"] = json!(sha(work.as_bytes()));
    }
    let kind = match error {
        Error::Http {
            status,
            method,
            path,
            ..
        } => {
            failure["http_status"] = json!(status);
            failure["request_path_sha256"] = json!(sha(path.as_bytes()));
            if ["GET", "HEAD"].contains(&method.as_str()) {
                failure["method"] = json!(method);
            }
            "http"
        }
        Error::Json(error) => {
            failure["line"] = json!(error.line());
            failure["column"] = json!(error.column());
            "json"
        }
        Error::Io(error) => {
            failure["io_kind"] = json!(format!("{:?}", error.kind()));
            "io"
        }
        Error::Invalid(_) => "validation",
        Error::Retryable(_) => "retryable_read",
        _ => "other",
    };
    failure["kind"] = json!(kind);
    if [
        "archived accepted record is absent from the current publication snapshot",
        "archive receipt has no current publication evidence",
        "accepted archive receipt is no longer the current public consented source",
        "archive receipt differs from frozen projection",
        "accepted authority changed source, consent or archive DOI during receipt verification",
        "not a current authorized collected edition",
        "record is not a current consented public accepted paper",
        "title differs",
        "authors or affiliations differ",
        "licence differs",
        "both frozen PDF and source hashes must match",
        "Core-selected archive file differs from reviewed bytes",
        "archive producer manifest belongs to another work or source version",
    ]
    .contains(&reason.as_str())
    {
        failure["reason"] = json!(reason);
    }
    failure
}

fn record_lookup_outage(row: &Value, error: &Error) -> bool {
    matches!(error, Error::Http { service, method, path, status: 500, .. }
        if service == "public" && method == "GET"
            && numeric_doi(s(&row["verified"]["doi"]))
                .is_ok_and(|id| path == &format!("/api/records/{id}")))
}

fn checked_report(
    output: &Path,
    report: &Value,
    fetch: &dyn Fetch,
    wait: impl FnOnce(std::time::Duration),
) -> Result<(Value, Value)> {
    ensure(
        report["schema"] == "mathesis.accepted-archive-report.v1",
        "invalid accepted archive report schema",
    )?;
    let works = read(&output.join("catalog/works.json"))?;
    let mut current = report.clone();
    let mut entries = Vec::new();
    let mut failures = Vec::new();
    let mut failed = 0usize;
    let mut cooldown = Some(wait);
    for row in arr(&report["entries"]) {
        if row["status"] != "verified" {
            entries.push(row.clone());
            continue;
        }
        let matched: Vec<_> = arr(&works["works"])
            .iter()
            .filter(|work| {
                work["work"] == row["work"]
                    && work["current_version"] == row["version"]
                    && work["publication"] == "public"
            })
            .collect();
        let check = || -> Result<()> {
            ensure(
                matched.len() == 1,
                "archived accepted record is absent from the current publication snapshot",
            )?;
            let projection = confined(&output.join("papers"), s(&matched[0]["repository_name"]))?;
            ensure(
                naming_evidence(&projection, report, fetch)?.is_some(),
                "archive receipt has no current publication evidence",
            )
        };
        // The HTTP reader already spent its short GET retries. Allow one
        // delayed recheck per report, starting again from live consent.
        let mut result = check();
        if result
            .as_ref()
            .is_err_and(|err| record_lookup_outage(row, err))
        {
            if let Some(wait) = cooldown.take() {
                wait(std::time::Duration::from_secs(20));
                result = check();
            }
        }
        let mut verified = row.clone();
        if let Err(error) = result {
            failed += 1;
            if failures.len() < 4 {
                failures.push(guard_failure(row, &error));
            }
            verified["status"] = json!("source_not_current");
            verified["reason"] = json!(error.to_string());
        }
        entries.push(verified);
    }
    let index: Vec<_> = entries
        .iter()
        .filter(|row| row["status"] == "verified")
        .map(index_entry)
        .collect();
    current["entries"] = json!(entries);
    current["archive_index"] = json!({"schema":"mathesis.archive-index.v1","generated_at":report["generated_at"],"entries":index});
    Ok((
        current,
        json!({"failed":failed,"omitted":failed.saturating_sub(failures.len()),"entries":failures}),
    ))
}

/// Recheck produced current rows at public write boundaries, even when a sealed
/// stage is applied much later. Historical index rows are left intact.
pub fn guard_report(
    output: &Path,
    report: &Value,
    work: Option<&str>,
    fetch: &dyn Fetch,
) -> Result<()> {
    let mut selected = report.clone();
    selected["entries"] = arr(&report["entries"])
        .iter()
        .filter(|row| row["status"] == "verified" && work.is_none_or(|work| row["work"] == work))
        .cloned()
        .collect();
    let (checked, failures) = checked_report(output, &selected, fetch, std::thread::sleep)?;
    ensure(
        arr(&checked["entries"])
            .iter()
            .all(|row| row["status"] == "verified"),
        format!("accepted archive verification failed after staging; prepare a fresh publication stage; archive_guard={failures}"),
    )
}
