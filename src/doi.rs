use crate::{common::*, github::Http};
use serde_json::{json, Value};
use std::{collections::BTreeSet, fs, path::Path};
use unicode_casefold::UnicodeCaseFold;
use unicode_normalization::UnicodeNormalization;
pub trait Fetch {
    fn fetch(&self, url: &str, cap: usize) -> Result<Vec<u8>>;
}
impl Fetch for Http {
    fn fetch(&self, url: &str, cap: usize) -> Result<Vec<u8>> {
        self.get(url, cap)
    }
}
pub(crate) fn normalized(t: &str) -> String {
    t.nfkc()
        .case_fold()
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}
// A typographic apostrophe and its ASCII registry spelling express the same
// title. Keep this narrow normalization out of author and affiliation matching.
fn title_key(title: &str) -> String {
    normalized(&title.replace('’', "'"))
}
fn escape_title(title: &str) -> String {
    title.replace('\\', "\\\\").replace('"', "\\\"")
}
fn title_search(title: &str) -> String {
    let escaped = escape_title(title);
    let query = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("query", &format!("titles.title:\"{escaped}\""))
        .append_pair("page[size]", "10")
        .finish();
    format!("https://api.datacite.org/dois?{query}")
}
pub(crate) fn person(t: &str) -> String {
    let parts: Vec<_> = t.splitn(2, ',').collect();
    normalized(&if parts.len() == 2 {
        format!("{} {}", parts[1], parts[0])
    } else {
        t.into()
    })
}
fn authors(v: &Value) -> Vec<(String, String)> {
    arr(v)
        .iter()
        .map(|a| (person(s(&a["name"])), normalized(s(&a["affiliation"]))))
        .collect()
}
fn licence(t: &str) -> String {
    t.to_lowercase()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect()
}
fn verify_version(
    metadata: &Value,
    work: &Value,
    expected: &Value,
    doi: &str,
    concept: &str,
) -> Result<()> {
    let version = metadata["version"]
        .as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| metadata["version"].to_string());
    if version == work["current_version"].to_string() {
        return Ok(());
    }
    // A source label is an exact registry spelling, not another edition number.
    // Bind it to the source's unique current history row and frozen artifacts;
    // changing only the projection's top-level label cannot verify a deposit.
    ensure(
        work["current_version"].as_u64().is_some_and(|n| n > 0)
            && work["version_label"]
                .as_str()
                .is_some_and(|label| !label.trim().is_empty() && metadata["version"] == label),
        "paper version differs",
    )?;
    let editions: Vec<_> = arr(&work["versions"])
        .iter()
        .filter(|row| {
            same_version(&row["revision"], &work["current_version"])
                || same_version(&row["version"], &work["current_version"])
        })
        .collect();
    ensure(editions.len() == 1, "declared version edition is ambiguous")?;
    let edition = editions[0];
    ensure(
        edition["version_label"] == work["version_label"]
            && ["revision", "version"].iter().all(|field| {
                edition[*field].is_null()
                    || same_version(&edition[*field], &work["current_version"])
            }),
        "declared version label differs from source edition",
    )?;
    for source in [work, edition] {
        for kind in ["pdf", "source"] {
            ensure(
                expected[kind]["bytes"].as_u64().is_some_and(|n| n > 0)
                    && source[kind]["bytes"] == expected[kind]["bytes"]
                    && source[kind]["sha256"] == expected[kind]["sha256"],
                format!("declared version {kind} binding differs"),
            )?;
        }
    }
    for declaration in [work, &edition["archive"]] {
        ensure(
            (declaration["doi"].is_null() || declaration["doi"] == doi)
                && (declaration["concept_doi"].is_null() || declaration["concept_doi"] == concept),
            "declared version archive identity differs",
        )?;
    }
    Ok(())
}
pub fn discover(repo: &Path, fetch: &dyn Fetch) -> Result<Value> {
    discover_with_mapping(repo, None, fetch)
}

pub fn discover_with_mapping(
    repo: &Path,
    repository: Option<&str>,
    fetch: &dyn Fetch,
) -> Result<Value> {
    discover_in(repo, Lookup::Standard(repository), fetch)
}

pub fn discover_for_allocation(repo: &Path, fetch: &dyn Fetch) -> Result<Value> {
    discover_in(repo, Lookup::Allocation, fetch)
}

enum Lookup<'a> {
    Standard(Option<&'a str>),
    Allocation,
}

fn discover_in(repo: &Path, lookup: Lookup<'_>, fetch: &dyn Fetch) -> Result<Value> {
    let p = read(&repo.join("paper.json"))?;
    let w = &p["work"];
    let mut report = json!({"schema":"mathesis.paper-doi-discovery.v1","work":w["work"],"title":w["title"],"version":w["current_version"],"catalog_doi":w["doi"],"status":"unconfirmed","candidates":[],"publication":"not_performed"});
    if let Err(e) = resolve(repo, &p, lookup, &mut report, fetch) {
        report["limitation"] = json!(e.to_string());
    }
    Ok(report)
}

fn concept_hint<'a>(work: &'a Value, repository: Option<&'a str>) -> Option<&'a str> {
    if !work["doi"].is_null() {
        return None;
    }
    let declared = s(&work["concept_doi"])
        .strip_prefix("10.5281/zenodo.")
        .filter(|id| matches(r"^[1-9][0-9]{0,19}$", id));
    let mapped = repository
        .filter(|name| {
            matches(
                r"^10\.5281-zenodo\.[1-9][0-9]{0,19}(?:-[a-z0-9][a-z0-9-]*)?$",
                name,
            )
        })
        .and_then(|name| name.strip_prefix("10.5281-zenodo."))
        .and_then(|tail| tail.split('-').next());
    match (declared, mapped) {
        (Some(declared), Some(mapped)) if declared != mapped => None,
        (declared, mapped) => declared.or(mapped),
    }
}

fn concept_candidates(concept: &str, fetch: &dyn Fetch) -> Result<BTreeSet<String>> {
    const LIMIT: usize = 10;
    let query = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("q", &format!("conceptrecid:{concept}"))
        .append_pair("all_versions", "true")
        .append_pair("size", &LIMIT.to_string())
        .finish();
    let response: Value = serde_json::from_slice(&fetch.fetch(
        &format!("https://zenodo.org/api/records?{query}"),
        2 * 1024 * 1024,
    )?)?;
    let hits = response["hits"]["hits"]
        .as_array()
        .ok_or_else(|| Error::Invalid("Zenodo concept inventory missing".into()))?;
    ensure(
        hits.len() <= LIMIT && response["hits"]["total"] == hits.len(),
        "Zenodo concept inventory is incomplete or exceeds its bound",
    )?;
    let candidates = hits
        .iter()
        .map(|hit| {
            let id = hit["id"]
                .as_u64()
                .filter(|id| *id > 0)
                .ok_or_else(|| Error::Invalid("invalid Zenodo concept candidate".into()))?;
            ensure(
                hit["conceptrecid"] == concept,
                "Zenodo concept candidate differs",
            )?;
            Ok(format!("10.5281/zenodo.{id}"))
        })
        .collect::<Result<BTreeSet<_>>>()?;
    ensure(
        candidates.len() == hits.len(),
        "Zenodo concept inventory repeats a record",
    )?;
    Ok(candidates)
}

// A title hit supplies only the two identifiers for a fresh record read.
// Never pick one result from an ambiguous or truncated inventory.
fn zenodo_title_hint(
    title: &str,
    report: &mut Value,
    fetch: &dyn Fetch,
) -> Result<(String, String)> {
    let query = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("q", &format!("title:\"{}\"", escape_title(title)))
        .append_pair("all_versions", "true")
        .append_pair("size", "10")
        .finish();
    let url = format!("https://zenodo.org/api/records?{query}");
    report["zenodo_title_search_url"] = json!(url);
    let result: Value = serde_json::from_slice(&fetch.fetch(&url, 2 * 1024 * 1024)?)?;
    let [hit] = arr(&result["hits"]["hits"]) else {
        return Err(Error::Invalid(
            "Zenodo title search requires a unique result".into(),
        ));
    };
    let id = hit["id"].as_u64().unwrap_or_default();
    let concept = s(&hit["conceptrecid"]);
    let doi = format!("10.5281/zenodo.{id}");
    ensure(
        result["hits"]["total"] == 1
            && id > 0
            && matches(r"^[1-9][0-9]{0,19}$", concept)
            && hit["submitted"] == true
            && hit["state"] == "done"
            && hit["doi"] == doi
            && hit["conceptdoi"] == format!("10.5281/zenodo.{concept}")
            && title_key(s(&hit["metadata"]["title"])) == title_key(title),
        "Zenodo title search did not identify a unique published record",
    )?;
    Ok((doi, concept.to_owned()))
}

fn resolve(
    repo: &Path,
    p: &Value,
    lookup: Lookup<'_>,
    report: &mut Value,
    fetch: &dyn Fetch,
) -> Result<()> {
    let w = &p["work"];
    let mut expected = json!({});
    for kind in ["pdf", "source"] {
        let info = &p["files"][kind];
        let path = info["original_path"]
            .as_str()
            .or_else(|| info["path"].as_str())
            .unwrap_or(if kind == "pdf" {
                "paper.pdf"
            } else {
                "source.archive"
            });
        let bytes = fs::read(confined(repo, path)?)?;
        ensure(
            info["sha256"] == sha(&bytes),
            format!("frozen {kind} hash differs"),
        )?;
        expected[kind] = json!({"bytes":bytes.len(),"sha256":info["sha256"]});
    }
    let mut candidates: Vec<String> = Vec::new();
    if let Some(d) = w["doi"].as_str() {
        candidates.push(d.into());
    }
    let hint = concept_hint(
        w,
        match lookup {
            Lookup::Standard(repository) => repository,
            Lookup::Allocation => None,
        },
    );
    let hinted = match hint.map(|concept| concept_candidates(concept, fetch)) {
        Some(Ok(found)) => found,
        Some(Err(error)) => {
            report["concept_search_limitation"] = json!(error.to_string());
            BTreeSet::new()
        }
        None => BTreeSet::new(),
    };
    candidates.extend(hinted.iter().cloned());
    let title = s(&w["title"]);
    let search = title_search(title);
    report["search_url"] = json!(search);
    let mut searches = vec![search];
    let ascii_title = title.replace('’', "'");
    if ascii_title != title {
        let fallback = title_search(&ascii_title);
        report["search_fallback_url"] = json!(fallback);
        searches.push(fallback);
    }
    let mut empty_index = true;
    for search in searches {
        match fetch
            .fetch(&search, 2 * 1024 * 1024)
            .and_then(|d| Ok(serde_json::from_slice::<Value>(&d)?))
        {
            Ok(hits) => {
                empty_index &= hits["data"].as_array().is_some_and(Vec::is_empty);
                for hit in arr(&hits["data"]) {
                    let a = &hit["attributes"];
                    if arr(&a["titles"])
                        .iter()
                        .any(|r| title_key(s(&r["title"])) == title_key(title))
                        && !arr(&a["relatedIdentifiers"])
                            .iter()
                            .any(|r| r["relationType"] == "HasVersion")
                    {
                        candidates.push(s(&a["doi"]).into())
                    }
                }
            }
            Err(e) => {
                empty_index = false;
                report["search_limitation"] = json!(e.to_string());
            }
        }
    }
    let mut title_concept = None;
    if matches!(lookup, Lookup::Allocation)
        && w["publication"] == "public"
        && w["doi"].is_null()
        && w["concept_doi"].is_null()
        && empty_index
        && !title.trim().is_empty()
    {
        let (doi, concept) = zenodo_title_hint(title, report, fetch)?;
        title_concept = Some(concept);
        candidates.push(doi);
    }
    let mut seen = BTreeSet::new();
    let mut rows = Vec::new();
    let mut verified = Vec::new();
    let pattern = regex::Regex::new(r"(?i)^10\.5281/zenodo\.([1-9][0-9]*)$").unwrap();
    for doi in candidates {
        if !seen.insert(doi.to_ascii_lowercase()) {
            continue;
        }
        let mut row = json!({"doi":doi,"status":"unconfirmed"});
        if let Some(c) = pattern.captures(&doi) {
            let id = c.get(1).unwrap().as_str();
            let result: Result<Value> = (|| {
                let record: Value = serde_json::from_slice(&fetch.fetch(
                    &format!("https://zenodo.org/api/records/{id}"),
                    2 * 1024 * 1024,
                )?)?;
                ensure(
                    record["id"].as_u64().map(|n| n.to_string()).as_deref() == Some(id),
                    "registry record identity differs",
                )?;
                let expected_concept = title_concept
                    .as_deref()
                    .or_else(|| hint.filter(|_| hinted.contains(&doi.to_ascii_lowercase())));
                if let Some(concept) = expected_concept {
                    ensure(
                        record["submitted"] == true
                            && record["state"] == "done"
                            && s(&record["doi"]).eq_ignore_ascii_case(&doi)
                            && record["conceptdoi"] == format!("10.5281/zenodo.{concept}")
                            && record["conceptrecid"] == concept,
                        "registry candidate differs from the published concept binding",
                    )?;
                }
                let verified = verify_record(&record, w, &expected, fetch)?;
                if let Some(concept) = expected_concept {
                    ensure(
                        verified["concept_doi"] == format!("10.5281/zenodo.{concept}"),
                        "verified record belongs to another concept",
                    )?;
                }
                Ok(verified)
            })();
            match result {
                Ok(v) => {
                    row = v;
                    verified.push(row.clone())
                }
                Err(e) => row["reason"] = json!(e.to_string()),
            }
        } else {
            row["reason"] = json!("Registry adapter currently verifies Zenodo artifacts only")
        }
        rows.push(row)
    }
    report["candidates"] = json!(rows);
    if verified.len() == 1 {
        for field in ["status", "files", "concept_doi"] {
            report[field] = verified[0][field].clone()
        }
        report["version_doi"] = verified[0]["doi"].clone();
    } else {
        report["limitation"] = json!(if verified.len() > 1 {
            "Multiple matching public deposits require operator reconciliation"
        } else {
            "No exact-version DOI confirmed; absence is not established"
        })
    }
    Ok(())
}
pub fn verify_record(
    record: &Value,
    w: &Value,
    expected: &Value,
    fetch: &dyn Fetch,
) -> Result<Value> {
    let m = &record["metadata"];
    let id = record["id"]
        .as_u64()
        .ok_or_else(|| Error::Invalid("invalid Zenodo ID".into()))?;
    let doi = format!("10.5281/zenodo.{id}");
    ensure(
        s(&m["doi"]).to_lowercase() == doi,
        "record DOI identity differs",
    )?;
    ensure(
        title_key(s(&m["title"])) == title_key(s(&w["title"])),
        "title differs",
    )?;
    ensure(
        authors(&w["authors"]) == authors(&m["creators"]),
        "authors or affiliations differ",
    )?;
    ensure(
        licence(s(&m["license"]["id"])) == licence(s(&w["license"])),
        "licence differs",
    )?;
    let parents: BTreeSet<_> = arr(&m["relations"]["version"])
        .iter()
        .map(|v| s(&v["parent"]["pid_value"]))
        .collect();
    ensure(parents.len() == 1, "concept relation ambiguous")?;
    let parent = *parents.first().unwrap();
    ensure(matches(r"^[1-9][0-9]*$", parent), "invalid concept ID")?;
    let concept = format!("10.5281/zenodo.{parent}");
    ensure(
        concept != doi,
        "concept record cannot identify paper version",
    )?;
    verify_version(m, w, expected, &doi, &concept)?;
    let mut found = json!({});
    for file in arr(&record["files"]) {
        let key = s(&file["key"]);
        if key.is_empty() || key.contains(['/', '\\']) {
            continue;
        }
        for kind in ["pdf", "source"] {
            if !found[kind].is_null() || file["size"] != expected[kind]["bytes"] {
                continue;
            }
            let url = format!(
                "https://zenodo.org/api/records/{id}/files/{}/content",
                urlpart(key)
            );
            let bytes =
                fetch.fetch(&url, expected[kind]["bytes"].as_u64().unwrap_or(0) as usize)?;
            if expected[kind]["bytes"].as_u64() == Some(bytes.len() as u64)
                && expected[kind]["sha256"] == sha(&bytes)
            {
                let mut row = expected[kind].clone();
                row["key"] = json!(key);
                row["url"] = json!(url);
                found[kind] = row;
            }
        }
    }
    ensure(
        found["pdf"].is_object() && found["source"].is_object(),
        "both frozen PDF and source hashes must match",
    )?;
    Ok(
        json!({"status":"verified","doi":doi,"concept_doi":concept,"files":found,"metadata_checked":["title","version","authors","affiliations","licence"]}),
    )
}
