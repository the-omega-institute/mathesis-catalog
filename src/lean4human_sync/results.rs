//! Read-only consumption of native public problem/proof history. The original
//! sender ledger supplies identity; current source discovery is never substituted.
use super::*;
use crate::doi::Fetch;
use std::collections::BTreeSet;

pub const FEED: &str = "lean4human-results-index.json";
pub const SCHEMA: &str = "mathesis.lean4human-results-index.v1";
const SNAPSHOT: &str = "mathesis.lean4human-result-observation.v1";
const MAX_PAGES: usize = 100;
const MAX_TOTAL: usize = 16 * 1024 * 1024;
/// The largest results index the projection writes; public readers of the
/// published file accept the same bound.
pub const MAX_INDEX: usize = 32 * 1024 * 1024;

fn native_sha(value: &str) -> Result<()> {
    ensure(
        matches(r"^(?:[a-f0-9]{40}|[a-f0-9]{64})$", value),
        "invalid receiver Git SHA",
    )
}

fn decimal(value: &Value) -> bool {
    value.as_str().is_some_and(|s| {
        !s.is_empty()
            && s.len() <= 20
            && !s.starts_with('0')
            && s.bytes().all(|c| c.is_ascii_digit())
    })
}
fn receipt_path(hash: &str) -> String {
    format!("lean4human-sync/receipts/{hash}.json")
}
fn publication_path(record: &Value) -> &Value {
    record
        .get("publicationReceiptPath")
        .unwrap_or(&record["receiptPath"])
}
fn artifact(journal: &mut dyn Journal, path: &Value) -> Result<Vec<u8>> {
    let path = s(path);
    ensure(
        matches(
            r"^lean4human-sync/(requests|packages|receipts)/[a-f0-9]{64}\.json$",
            path,
        ),
        "invalid original result artifact path",
    )?;
    let bytes = journal.artifact(path)?;
    let name = path.rsplit('/').next().unwrap().trim_end_matches(".json");
    if !path.contains("/requests/") {
        ensure(sha(&bytes) == name, "original result artifact bytes differ")?;
    }
    Ok(bytes)
}
struct Reads<'a> {
    fetch: &'a dyn Fetch,
    responses: Vec<Value>,
    total: usize,
    last_request: Option<(String, bool)>,
}
impl Reads<'_> {
    fn get(&mut self, url: &str) -> Result<Vec<u8>> {
        self.last_request = Some((url.into(), false));
        let bytes = self.fetch.fetch(url, MAX_RESPONSE)?;
        self.last_request.as_mut().unwrap().1 = true;
        self.total += bytes.len();
        ensure(
            self.total <= MAX_TOTAL,
            "result readback exceeds total bound",
        )?;
        self.responses.push(json!({"url":url,"sha256":sha(&bytes),"bytes":bytes.len(),"base64":crate::common::b64(&bytes)}));
        Ok(bytes)
    }
    fn json(&mut self, url: &str) -> Result<Value> {
        Ok(serde_json::from_slice(&self.get(url)?)?)
    }
}

/// Private attempt evidence must not copy arbitrary transport, provider or
/// source text into the journal. The last request is context, not an assertion
/// that the fetch itself failed: validation may fail after a successful GET.
fn incomplete_failure(error: &Error, reads: &Reads<'_>) -> Value {
    let mut failure = json!({"kind":"other"});
    match error {
        Error::Http { status, .. } => {
            failure["kind"] = json!("http");
            failure["http_status"] = json!(status);
        }
        Error::Invalid(reason) => {
            failure["kind"] = json!("validation");
            const REASONS: &[&str] = &[
                "HTTP response exceeds limit",
                "result readback exceeds total bound",
                "original source identity index differs",
                "invalid original result artifact path",
                "original result artifact bytes differ",
                "original publication request changed",
                "original publication/source/subject binding differs",
                "original publication receipt differs",
                "retained ready publication receipt differs",
                "publication receipt is not ready",
                "invalid saved receiver problem",
                "invalid receiver Git SHA",
                "public receiver target identity differs",
                "receiver changed original target/baseline binding",
                "original ready readback differs",
                "receiver environment or admitted target differs",
                "original receiver Target.lean changed",
                "invalid receiver proof citation",
                "invalid receiver run ID",
                "invalid receiver run attempt",
                "wrong receiver run citation",
                "wrong legacy receiver run citation",
                "wrong receiver PR citation",
                "unbound receiver PR URL",
                "invalid receiver author",
                "receiver status changed while paging",
                "invalid native proof page",
                "duplicate or unordered native proof history",
                "nonadvancing native proof cursor",
                "native proof history exceeds page bound; observation incomplete",
                "inconsistent receiver status/history",
                "receiver changed during readback",
            ];
            if REASONS.contains(&reason.as_str()) {
                failure["reason"] = json!(reason);
            }
        }
        Error::Json(error) => {
            failure["kind"] = json!("json");
            failure["line"] = json!(error.line());
            failure["column"] = json!(error.column());
        }
        Error::Retryable(_) => failure["kind"] = json!("retryable_read"),
        Error::Dependency(_) => failure["kind"] = json!("dependency"),
        Error::Conflict(_) => failure["kind"] = json!("conflict"),
        Error::Uncertain(_) => failure["kind"] = json!("uncertain"),
        Error::Command(_) => failure["kind"] = json!("command"),
        Error::Io(_) => failure["kind"] = json!("io"),
        Error::GitTreeBlobUnavailable { .. } => failure["kind"] = json!("git_tree_blob"),
    }
    if let Some((request, received)) = &reads.last_request {
        // These reads use only the two native public origins. Reject userinfo,
        // and drop query/fragment even if a future caller supplies them.
        if let Ok(mut url) = url::Url::parse(request) {
            if request.len() <= 2048
                && url.scheme() == "https"
                && [Some("lean4human.org"), Some("raw.githubusercontent.com")]
                    .contains(&url.host_str())
                && url.username().is_empty()
                && url.password().is_none()
                && url.port().is_none()
            {
                url.set_query(None);
                url.set_fragment(None);
                failure["last_attempted_url"] = json!(url.as_str());
                failure["fetch_succeeded"] = json!(received);
            }
        }
    }
    failure
}
fn original(
    record: &Value,
    key: &str,
    subject: &str,
    journal: &mut dyn Journal,
) -> Result<(Value, Value, Value, Value)> {
    ensure(
        sha(s(&record["identity"]).as_bytes()) == key && record["idempotencyKey"] == uuid(key),
        "original source identity index differs",
    )?;
    let bytes = artifact(
        journal,
        &json!(format!(
            "lean4human-sync/packages/{}.json",
            hash(&record["packageSha256"])?
        )),
    )?;
    let package: Value = serde_json::from_slice(&bytes)?;
    crate::preprint_source::validate_prepared(&package)?;
    let request_bytes = artifact(journal, &json!(saved_request_path(record, key)))?;
    ensure(
        sha(&request_bytes) == record["requestSha256"],
        "original publication request changed",
    )?;
    let request: Value = serde_json::from_slice(&request_bytes)?;
    let mut saved_path = publication_path(record).clone();
    let mut receipt: Value = serde_json::from_slice(&artifact(journal, &saved_path)?)?;
    ensure(
        package["schema"] == "mathesis.prepared-paper-target-package.v1"
            && package["identity"] == record["identity"]
            && package["target"]["sha256"] == record["targetSha256"]
            && package["target"]["environment"] == record["environment"]
            && sha(s(&package["target"]["lean"]).as_bytes()) == record["targetSha256"]
            && sha(s(&package["source_utf8"]).as_bytes()) == package["source"]["sha256"]
            && request["leanStatement"] == package["target"]["lean"]
            && request["targetRegistration"]["authors"] == package["source"]["authors"]
            && record["remote"]["stage"] == "ready",
        "original publication/source/subject binding differs",
    )?;
    let bound = |receipt: &Value| {
        receipt["publishedBy"] == subject
            && same_publication_target(&request, &receipt["content"])
            && same_publication_form(&request, &receipt["content"])
            && receipt["id"] == record["remote"]["id"]
            && receipt["problemId"] == record["remote"]["problemId"]
            && receipt["repository"]["id"] == record["remote"]["repositoryId"]
    };
    ensure(bound(&receipt), "original publication receipt differs")?;
    if receipt["stage"] == "provisioning"
        && record["readyEvidencePath"].is_string()
        && record["receiptPath"] != saved_path
    {
        // Older intake saved admission and the ready response before updating
        // this pointer. Reuse only the same bound response, then independently
        // validate its public target and proof reports below.
        let ready: Value = serde_json::from_slice(&artifact(journal, &record["receiptPath"])?)?;
        ensure(
            bound(&ready) && ready["stage"] == "ready",
            "retained ready publication receipt differs",
        )?;
        receipt = ready;
        saved_path = record["receiptPath"].clone();
    }
    ensure(
        receipt["stage"] == "ready",
        "publication receipt is not ready",
    )?;
    Ok((package, request, receipt, saved_path))
}
fn proof(proof: &Value, repository: &str) -> Result<()> {
    let sha = s(&proof["proofSha"]);
    native_sha(sha)?;
    ensure(
        ["proved", "disproved"].contains(&s(&proof["verdict"]))
            && proof["proofUrl"] == format!("{repository}/commit/{sha}"),
        "invalid receiver proof citation",
    )?;
    if !proof["runId"].is_null() {
        ensure(decimal(&proof["runId"]), "invalid receiver run ID")?;
    }
    if !proof["runAttempt"].is_null() {
        ensure(
            decimal(&proof["runId"]) && proof["runAttempt"].as_u64().is_some_and(|v| v > 0),
            "invalid receiver run attempt",
        )?;
    }
    if !proof["runUrl"].is_null() && !proof["runId"].is_null() && !proof["runAttempt"].is_null() {
        ensure(
            decimal(&proof["runId"])
                && proof["runAttempt"].as_u64().is_some_and(|v| v > 0)
                && proof["runUrl"]
                    == format!(
                        "{repository}/actions/runs/{}/attempts/{}",
                        s(&proof["runId"]),
                        proof["runAttempt"]
                    ),
            "wrong receiver run citation",
        )?;
    } else if !proof["runUrl"].is_null() {
        let suffix = s(&proof["runUrl"])
            .strip_prefix(&format!("{repository}/actions/runs/"))
            .unwrap_or_default();
        let parts: Vec<_> = suffix.split("/attempts/").collect();
        ensure(
            (1..=2).contains(&parts.len()) && parts.iter().all(|p| decimal(&json!(p))),
            "wrong legacy receiver run citation",
        )?;
    }
    if !proof["pullRequestNumber"].is_null() {
        ensure(
            decimal(&proof["pullRequestNumber"])
                && proof["pullRequestUrl"]
                    == format!("{repository}/pull/{}", s(&proof["pullRequestNumber"])),
            "wrong receiver PR citation",
        )?;
    } else {
        ensure(proof["pullRequestUrl"].is_null(), "unbound receiver PR URL")?;
    }
    if !proof["author"].is_null() {
        ensure(
            decimal(&proof["author"]["githubId"])
                && matches(
                    r"^[A-Za-z0-9][A-Za-z0-9-]{0,99}$",
                    s(&proof["author"]["login"]),
                ),
            "invalid receiver author",
        )?;
    }
    Ok(())
}
fn observe_result(
    record: &Value,
    package: &Value,
    request: &Value,
    receipt: &Value,
    previous: Option<&Value>,
    ready: Option<&Value>,
    reads: &mut Reads<'_>,
) -> Result<Value> {
    let id = s(&record["remote"]["problemId"]);
    ensure(
        matches(
            r"^L4H-[0-9]{8}-[0-9]{6}-(?:[0-9A-F]{2}){2,8}-[A-Za-z0-9]+(?:-[A-Za-z0-9]+)*$",
            id,
        ),
        "invalid saved receiver problem",
    )?;
    let repository = format!("https://github.com/lean4human/{id}");
    let api = format!("{DESTINATION}/api/v1/problems/{id}");
    let problem = reads.json(&api)?;
    let target = &problem["target"];
    let baseline = s(&target["baselineSha"]);
    native_sha(baseline)?;
    let target_id = s(&target["id"]);
    ensure(
        matches(r"^[A-Za-z0-9_-]{1,100}$", target_id)
            && problem["problemId"] == id
            && decimal(&problem["repository"]["id"])
            && problem["repository"]["id"] == receipt["repository"]["id"]
            && problem["repository"]["url"] == repository
            && target["digest"] == record["targetSha256"]
            && problem["leanStatement"] == request["leanStatement"]
            && target["sourcePath"] == format!("lean/targets/{target_id}/Target.lean")
            && target["proofPath"] == format!("lean/proofs/{target_id}/Solution.lean"),
        "public receiver target identity differs",
    )?;
    let binding = json!({"problem_id":id,"repository_id":problem["repository"]["id"],"repository_url":repository,
        "target_id":target_id,"target_sha256":target["digest"],"baseline_sha":baseline,
        "source_path":target["sourcePath"],"proof_path":target["proofPath"],"environment":record["environment"]});
    if let Some(previous) = previous {
        ensure(
            previous["receiver"] == binding,
            "receiver changed original target/baseline binding",
        )?;
    }
    if let Some(ready) = ready {
        ensure(
            ready["schema"] == "mathesis.lean4human-ready-readback.v1"
                && ready["identity"] == record["identity"]
                && ready["problemId"] == id
                && ready["repositoryId"] == problem["repository"]["id"]
                && ready["baselineSha"] == baseline
                && ready["target_sha256"] == target["digest"]
                && ready["environment"] == record["environment"]
                && ready["target_url"]
                    == format!("{repository}/blob/{baseline}/{}", s(&target["sourcePath"])),
            "original ready readback differs",
        )?;
    }
    let prefix = format!("https://raw.githubusercontent.com/lean4human/{id}/{baseline}");
    let registry = reads.json(&format!("{prefix}/lean/targets.json"))?;
    ensure(
        registry["environment"] == record["environment"]
            && registry["targets"][target_id]["target_digest"] == target["digest"]
            && registry["targets"][target_id]["state"] == "ready",
        "receiver environment or admitted target differs",
    )?;
    ensure(
        reads.get(&format!("{prefix}/{}", s(&target["sourcePath"])))?
            == s(&package["target"]["lean"]).as_bytes(),
        "original receiver Target.lean changed",
    )?;
    let mut proofs = BTreeMap::new();
    let mut after = String::new();
    let mut cursors = BTreeSet::new();
    let mut status = String::new();
    let mut complete = false;
    for _ in 0..MAX_PAGES {
        let url = if after.is_empty() {
            format!("{api}/proofs")
        } else {
            format!("{api}/proofs?after={after}")
        };
        let page = reads.json(&url)?;
        let reported = s(&page["status"]);
        ensure(
            ["unproved", "proved", "disproved"].contains(&reported)
                && (status.is_empty() || status == reported),
            "receiver status changed while paging",
        )?;
        status = reported.into();
        let rows = page["proofs"]
            .as_array()
            .filter(|p| p.len() <= 50)
            .ok_or_else(|| Error::Invalid("invalid native proof page".into()))?;
        for row in rows {
            proof(row, &repository)?;
            let sha = s(&row["proofSha"]);
            ensure(
                sha > after.as_str() && proofs.insert(sha.to_owned(), row.clone()).is_none(),
                "duplicate or unordered native proof history",
            )?;
            after = sha.into();
        }
        if page["nextCursor"].is_null() {
            complete = true;
            break;
        }
        let next = s(&page["nextCursor"]);
        native_sha(next)?;
        ensure(
            !rows.is_empty() && next == after && cursors.insert(next.to_owned()),
            "nonadvancing native proof cursor",
        )?;
    }
    ensure(
        complete,
        "native proof history exceeds page bound; observation incomplete",
    )?;
    ensure(
        (status == "unproved" && proofs.is_empty())
            || (status != "unproved" && proofs.values().any(|p| p["verdict"] == status)),
        "inconsistent receiver status/history",
    )?;
    // A concurrent proof/target update during paging never becomes a complete
    // observation. Keep its raw responses and retry the original binding.
    let final_problem = reads.json(&api)?;
    ensure(
        final_problem["target"] == problem["target"]
            && final_problem["repository"] == problem["repository"]
            && final_problem["status"] == status
            && problem["status"] == status,
        "receiver changed during readback",
    )?;
    Ok(
        json!({"receiver":binding,"reported_status":status,"proofs":proofs.into_values().collect::<Vec<_>>()}),
    )
}

fn read_with(
    subject: &str,
    limit: usize,
    clock: i64,
    journal: &mut dyn Journal,
    fetch: &dyn Fetch,
) -> Result<Value> {
    ensure((1..=100).contains(&limit), "result limit must be 1..100")?;
    ensure(
        !subject.is_empty() && subject.len() <= 512,
        "original machine subject required",
    )?;
    let Some(mut state) = journal.load()? else {
        return Ok(
            json!({"schema":SCHEMA,"destination":DESTINATION,"entries":[],"remote_mutations":0}),
        );
    };
    ensure(
        state["schema"] == super::SCHEMA
            && state["destination"] == DESTINATION
            && state["subject"] == subject,
        "original result destination/subject differs",
    )?;
    let mut records: Vec<_> = object(&state["records"])?
        .iter()
        .filter(|(_, r)| r["remote"]["stage"] == "ready")
        .map(|(k, r)| (r["result_observed_at"].as_i64().unwrap_or(0), k.clone()))
        .collect();
    records.sort();
    for (_, key) in records.into_iter().take(limit) {
        let record = state["records"][&key].clone();
        let mut reads = Reads {
            fetch,
            responses: vec![],
            total: 0,
            last_request: None,
        };
        let attempt = (|| -> Result<Value> {
            let (package, request, receipt, saved_path) =
                original(&record, &key, subject, journal)?;
            let previous = if record["result_path"].is_string() {
                Some(serde_json::from_slice::<Value>(&artifact(
                    journal,
                    &record["result_path"],
                )?)?)
            } else {
                None
            };
            let ready = if record["readyEvidencePath"].is_string() {
                Some(serde_json::from_slice::<Value>(&artifact(
                    journal,
                    &record["readyEvidencePath"],
                )?)?)
            } else {
                None
            };
            let observed = observe_result(
                &record,
                &package,
                &request,
                &receipt,
                previous.as_ref(),
                ready.as_ref(),
                &mut reads,
            )?;
            let origin = json!({"identity":record["identity"],"work":package["work"],"version":package["version"],"archive_sha256":package["archive_sha256"],
                "source":package["source"],"repository":package["repository"],"target":package["target"],"package_sha256":record["packageSha256"],
                "request_sha256":record["requestSha256"],"request_base64":crate::common::b64(&artifact(journal,&json!(saved_request_path(&record, &key)))?),"entry_fingerprint":record["entryFingerprint"],"catalog_revision":record["catalogRevision"],
                "subject":subject,"idempotency_key":record["idempotencyKey"],"publication_id":receipt["id"],
                "publication_receipt":{"sha256":s(&saved_path).rsplit('/').next().unwrap().trim_end_matches(".json"),
                    "base64":crate::common::b64(&artifact(journal,&saved_path)?)}});
            Ok(
                json!({"schema":SNAPSHOT,"origin":origin,"receiver":observed["receiver"],"reported_status":observed["reported_status"],"proofs":observed["proofs"],
                "evidence":reads.responses,"evidence_kind":"receiver_public_report","kernel_receipt":null,"mathesis_proof_admission":false,"mathesis_credit":false}),
            )
        })();
        let r = &mut state["records"][&key];
        r["result_observed_at"] = json!(clock);
        let mut files = BTreeMap::new();
        match attempt {
            Ok(observed) => {
                r["publicationReceiptPath"] = json!(receipt_path(hash(
                    &observed["origin"]["publication_receipt"]["sha256"]
                )?));
                let bytes = serde_json::to_vec(&sorted(&observed))?;
                let path = receipt_path(&sha(&bytes));
                files.insert(path.clone(), bytes);
                r["result_path"] = json!(path);
                r["result_read_state"] = json!("complete");
            }
            Err(error) => {
                // Incomplete, malformed, unavailable and mismatched observations
                // leave the last complete observation and its original source intact.
                let bytes = serde_json::to_vec(
                    &json!({"schema":"mathesis.lean4human-result-incomplete.v1","identity":record["identity"],"evidence":reads.responses,
                        "failure":incomplete_failure(&error, &reads)}),
                )?;
                let path = receipt_path(&sha(&bytes));
                files.insert(path.clone(), bytes);
                r["result_attempt_path"] = json!(path);
                r["result_read_state"] = json!("unavailable_or_mismatched");
            }
        }
        journal.save(&state, files)?;
    }
    projection(journal)
}

/// Public result projection, independent of models and preparation availability.
fn projection(journal: &mut dyn Journal) -> Result<Value> {
    let mut entries = Vec::new();
    if let Some(state) = journal.load()? {
        ensure(
            state["schema"] == super::SCHEMA
                && state["destination"] == DESTINATION
                && !s(&state["subject"]).is_empty(),
            "unexpected result ledger identity",
        )?;
        for record in object(&state["records"])?.values() {
            if !record["result_path"].is_string() {
                continue;
            }
            let bytes = artifact(journal, &record["result_path"])?;
            let observed: Value = serde_json::from_slice(&bytes)?;
            ensure(
                observed["schema"] == SNAPSHOT
                    && observed["origin"]["identity"] == record["identity"]
                    && observed["origin"]["package_sha256"] == record["packageSha256"],
                "saved result/source binding differs",
            )?;
            entries.push(json!({"observation_sha256":sha(&bytes),"observation":observed,"last_read_state":record["result_read_state"],"last_checked_at":record["result_observed_at"]}));
        }
    }
    let result =
        json!({"schema":SCHEMA,"destination":DESTINATION,"entries":entries,"remote_mutations":0});
    validate_projection(&result)?;
    Ok(result)
}
fn exact(value: &Value, names: &[&str]) -> Result<()> {
    let keys = object(value)?;
    ensure(
        keys.len() == names.len() && names.iter().all(|n| keys.contains_key(*n)),
        "unexpected result projection fields",
    )
}
fn decoded(value: &Value) -> Result<Vec<u8>> {
    let text = value
        .as_str()
        .filter(|s| s.len() <= MAX_TOTAL * 2)
        .ok_or_else(|| Error::Invalid("invalid result evidence encoding".into()))?;
    base64::engine::general_purpose::STANDARD
        .decode(text)
        .map_err(|_| Error::Invalid("invalid result evidence base64".into()))
}
/// Consumer-side deterministic validation, using only the projected original
/// request, publication response and exact public GET bytes. Core must also join
/// `origin` to its OWN exact source/release; this grants no proof/credit authority.
pub fn validate_projection(document: &Value) -> Result<()> {
    ensure(
        serde_json::to_vec(document)?.len() <= MAX_INDEX,
        "result index exceeds byte bound",
    )?;
    exact(
        document,
        &["schema", "destination", "entries", "remote_mutations"],
    )?;
    ensure(
        document["schema"] == SCHEMA
            && document["destination"] == DESTINATION
            && document["remote_mutations"] == 0,
        "unexpected result projection schema",
    )?;
    let rows = document["entries"]
        .as_array()
        .filter(|r| r.len() <= 10000)
        .ok_or_else(|| Error::Invalid("result index exceeds bound".into()))?;
    let mut seen = BTreeSet::new();
    for row in rows {
        exact(
            row,
            &[
                "observation_sha256",
                "observation",
                "last_read_state",
                "last_checked_at",
            ],
        )?;
        let observed = &row["observation"];
        exact(
            observed,
            &[
                "schema",
                "origin",
                "receiver",
                "reported_status",
                "proofs",
                "evidence",
                "evidence_kind",
                "kernel_receipt",
                "mathesis_proof_admission",
                "mathesis_credit",
            ],
        )?;
        ensure(
            observed["schema"] == SNAPSHOT
                && sha(&serde_json::to_vec(&sorted(observed))?) == row["observation_sha256"]
                && observed["evidence_kind"] == "receiver_public_report"
                && observed["kernel_receipt"].is_null()
                && observed["mathesis_proof_admission"] == false
                && observed["mathesis_credit"] == false
                && ["complete", "unavailable_or_mismatched"].contains(&s(&row["last_read_state"]))
                && row["last_checked_at"].as_i64().is_some(),
            "invalid result observation envelope",
        )?;
        let origin = &observed["origin"];
        crate::preprint_source::validate_prepared(origin)?;
        exact(
            origin,
            &[
                "identity",
                "work",
                "version",
                "archive_sha256",
                "source",
                "repository",
                "target",
                "package_sha256",
                "request_sha256",
                "request_base64",
                "entry_fingerprint",
                "catalog_revision",
                "subject",
                "idempotency_key",
                "publication_id",
                "publication_receipt",
            ],
        )?;
        ensure(
            seen.insert(s(&origin["identity"]).to_owned())
                && !s(&origin["identity"]).is_empty()
                && !s(&origin["subject"]).is_empty()
                && origin["version"].as_u64().is_some_and(|v| v > 0)
                && !s(&origin["work"]).is_empty(),
            "duplicate or missing original result source",
        )?;
        for field in [
            "archive_sha256",
            "package_sha256",
            "request_sha256",
            "entry_fingerprint",
        ] {
            hash(&origin[field])?;
        }
        if !origin["catalog_revision"].is_null() {
            full_sha(s(&origin["catalog_revision"]))?;
        }
        ensure(
            origin["idempotency_key"] == uuid(&sha(s(&origin["identity"]).as_bytes())),
            "result publisher key differs",
        )?;
        let request_bytes = decoded(&origin["request_base64"])?;
        ensure(
            request_bytes.len() <= MAX_REQUEST && sha(&request_bytes) == origin["request_sha256"],
            "result original request digest differs",
        )?;
        let request: Value = serde_json::from_slice(&request_bytes)?;
        let receipt = &origin["publication_receipt"];
        exact(receipt, &["sha256", "base64"])?;
        let receipt_bytes = decoded(&receipt["base64"])?;
        ensure(
            receipt_bytes.len() <= MAX_RESPONSE && sha(&receipt_bytes) == receipt["sha256"],
            "result original response digest differs",
        )?;
        let receipt: Value = serde_json::from_slice(&receipt_bytes)?;
        ensure(
            receipt["publishedBy"] == origin["subject"]
                && receipt["id"] == origin["publication_id"]
                && receipt["stage"] == "ready"
                && matches(r"^[a-f0-9]{24}$", s(&receipt["id"]))
                && same_publication_target(&request, &receipt["content"])
                && same_publication_form(&request, &receipt["content"])
                && request["leanStatement"] == origin["target"]["lean"]
                && sha(s(&origin["target"]["lean"]).as_bytes()) == origin["target"]["sha256"]
                && request["targetRegistration"]["authors"] == origin["source"]["authors"],
            "result original request/source/receiver differs",
        )?;
        struct Tape<'a> {
            rows: &'a [Value],
            next: std::cell::Cell<usize>,
        }
        impl Fetch for Tape<'_> {
            fn fetch(&self, url: &str, cap: usize) -> Result<Vec<u8>> {
                let n = self.next.get();
                let row = self
                    .rows
                    .get(n)
                    .ok_or_else(|| Error::Invalid("result evidence exhausted".into()))?;
                exact(row, &["url", "sha256", "bytes", "base64"])?;
                let bytes = decoded(&row["base64"])?;
                ensure(
                    row["url"] == url
                        && bytes.len() <= cap
                        && row["bytes"] == bytes.len()
                        && row["sha256"] == sha(&bytes),
                    "result exact response evidence differs",
                )?;
                self.next.set(n + 1);
                Ok(bytes)
            }
        }
        let rows = observed["evidence"]
            .as_array()
            .ok_or_else(|| Error::Invalid("result response evidence missing".into()))?;
        let tape = Tape {
            rows,
            next: std::cell::Cell::new(0),
        };
        let mut reads = Reads {
            fetch: &tape,
            responses: vec![],
            total: 0,
            last_request: None,
        };
        let record = json!({"remote":{"problemId":receipt["problemId"]},"targetSha256":origin["target"]["sha256"],"environment":origin["target"]["environment"]});
        let checked = observe_result(
            &record,
            &json!({"target":origin["target"]}),
            &request,
            &receipt,
            None,
            None,
            &mut reads,
        )?;
        ensure(
            tape.next.get() == rows.len()
                && ["receiver", "reported_status", "proofs"]
                    .iter()
                    .all(|k| checked[*k] == observed[*k]),
            "result projection differs from receiver responses",
        )?;
    }
    Ok(())
}
pub(crate) fn project(ledger: &mut Ledger<'_>) -> Result<Vec<u8>> {
    let bytes = packed(&projection(ledger)?);
    ensure(
        bytes.len() <= MAX_INDEX,
        "public result index exceeds byte bound",
    )?;
    Ok(bytes)
}
pub fn read_results(limit: usize) -> Result<Value> {
    let subject = std::env::var("MATHESIS_LEAN4HUMAN_SYNC_SUBJECT")
        .map_err(|_| Error::Dependency("original machine subject required".into()))?;
    let mut github = Github::environment()?;
    let mut ledger = SyncJournal::observation(Ledger::new(&mut github, "production-state")?);
    read_with(
        &subject,
        limit,
        chrono::Utc::now().timestamp(),
        &mut ledger,
        &Http::new()?,
    )
}
#[cfg(test)]
mod tests;
