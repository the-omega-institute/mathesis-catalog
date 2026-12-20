//! Resume existing publication IDs through real source review and receiver admission.
//! Existing-ID intake never creates a publication. The explicit driver can
//! replenish through the original sender after production readiness and capacity
//! gates. The ordinary observer stays GET-only.
use super::*;
use crate::doi::Fetch;
use std::collections::BTreeSet;
mod bindings;

const INPUT_SCHEMA: &str = include_str!("../../contracts/lean4human-review-input-v1.schema.json");
const KIND: &str = "mathesis.lean4human-source-review.v1";

trait Intake: Receiver {
    fn context(&mut self, id: &str) -> Result<Reply>;
    fn submit_review(&mut self, id: &str, bytes: &[u8]) -> Result<Reply>;
    fn fetch(&mut self, url: &str) -> Result<Vec<u8>>;
}
impl Intake for Publisher {
    fn context(&mut self, id: &str) -> Result<Reply> {
        self.request(
            "GET",
            &format!("/api/v1/admin/problems/{id}/review"),
            None,
            None,
        )
    }
    fn submit_review(&mut self, id: &str, bytes: &[u8]) -> Result<Reply> {
        self.request(
            "POST",
            &format!("/api/v1/admin/problems/{id}/review"),
            None,
            Some(bytes),
        )
    }
    fn fetch(&mut self, url: &str) -> Result<Vec<u8>> {
        Http::new()?.fetch(url, MAX_RESPONSE)
    }
}
fn artifact(journal: &mut dyn Journal, path: &Value) -> Result<Vec<u8>> {
    let path = s(path);
    ensure(
        matches(
            r"^lean4human-sync/(packages|receipts)/[a-f0-9]{64}\.json$",
            path,
        ),
        "invalid review artifact path",
    )?;
    let bytes = journal.artifact(path)?;
    ensure(
        path.ends_with(&format!("{}.json", sha(&bytes))),
        "review artifact digest differs",
    )?;
    Ok(bytes)
}
fn receipt(
    state: &mut Value,
    key: &str,
    field: &str,
    bytes: Vec<u8>,
    journal: &mut dyn Journal,
) -> Result<()> {
    let path = format!("lean4human-sync/receipts/{}.json", sha(&bytes));
    state["records"][key]["sourceReview"][field] = json!(path);
    journal.save(state, BTreeMap::from([(path, bytes)]))
}
fn reply_receipt(
    state: &mut Value,
    key: &str,
    field: &str,
    reply: &Reply,
    journal: &mut dyn Journal,
) -> Result<()> {
    let path = format!("lean4human-sync/receipts/{}.json", sha(&reply.bytes));
    let record = &mut state["records"][key];
    record["sourceReview"][field] = json!(path);
    let mut files = BTreeMap::from([(path, reply.bytes.clone())]);
    if let Some(observation) = &reply.disclosure {
        disclosures::capture(record, observation, &mut files);
    }
    journal.save(state, files)
}
fn candidate(record: &Value, key: &str, journal: &mut dyn Journal) -> Result<(Candidate, Value)> {
    ensure(
        sha(s(&record["identity"]).as_bytes()) == key && record["idempotencyKey"] == uuid(key),
        "original review identity differs",
    )?;
    let package_bytes = artifact(
        journal,
        &json!(format!(
            "lean4human-sync/packages/{}.json",
            s(&record["packageSha256"])
        )),
    )?;
    let package: Value = serde_json::from_slice(&package_bytes)?;
    crate::preprint_source::validate_prepared(&package)?;
    let request = journal.artifact(&saved_request_path(record, key))?;
    let content: Value = serde_json::from_slice(&request)?;
    ensure(
        sha(&request) == record["requestSha256"]
            && package["identity"] == record["identity"]
            && sha(s(&package["source_utf8"]).as_bytes()) == package["source"]["sha256"]
            && package["target"]["sha256"] == record["targetSha256"]
            && package["target"]["environment"] == record["environment"]
            && sha(s(&content["leanStatement"]).as_bytes()) == record["targetSha256"]
            && content["leanStatement"] == package["target"]["lean"],
        "original review source/request/target binding differs",
    )?;
    Ok((
        Candidate {
            identity: s(&record["identity"]).into(),
            fingerprint: s(&record["entryFingerprint"]).into(),
            package_sha256: s(&record["packageSha256"]).into(),
            target_sha256: s(&record["targetSha256"]).into(),
            environment: record["environment"].clone(),
            priority: 0,
            request,
            publication_hold: None,
            package: package_bytes,
            catalog_revision: None,
        },
        package,
    ))
}
fn raw_coordinate(context: &Value, field: &str, problem: &str) -> Result<String> {
    let prefix = format!(
        "https://github.com/lean4human/{problem}/blob/{}/",
        s(&context["sourceRevision"])
    );
    full_sha(s(&context["sourceRevision"]))?;
    let path = s(&context[field])
        .strip_prefix(&prefix)
        .ok_or_else(|| Error::Invalid("review frozen URL differs".into()))?;
    safe_path(path)?;
    ensure(
        path == "README.md"
            || (field == "targetUrl"
                && path.starts_with("lean/targets/")
                && path.ends_with("/Target.lean")),
        "unexpected review source path",
    )?;
    Ok(format!(
        "https://raw.githubusercontent.com/lean4human/{problem}/{}/{path}",
        s(&context["sourceRevision"])
    ))
}
fn input_packet(
    c: &Candidate,
    package: &Value,
    context: &Value,
    publication: &Value,
    receiver: &mut dyn Intake,
) -> Result<Value> {
    let problem = s(&publication["problemId"]);
    ensure(
        context["targetDigest"] == c.target_sha256
            && context["repositoryUrl"] == format!("https://github.com/lean4human/{problem}")
            && context["revision"].as_u64().is_some()
            && !s(&context["reviewerOperation"]).is_empty(),
        "review context differs from original publication",
    )?;
    let manuscript = receiver.fetch(&raw_coordinate(context, "manuscriptUrl", problem)?)?;
    let target = receiver.fetch(&raw_coordinate(context, "targetUrl", problem)?)?;
    ensure(
        sha(&target) == c.target_sha256 && target == s(&package["target"]["lean"]).as_bytes(),
        "receiver frozen Target differs",
    )?;
    // The source packet is an immutable copy; separately read its pinned public
    // source so a stale/misbound export cannot silently stand in for that source.
    let mut source_url = s(&package["source"]["url"]).to_owned();
    if let Some(path) = source_url.strip_prefix("https://github.com/") {
        let (repository, file) = path
            .split_once("/blob/")
            .ok_or_else(|| Error::Invalid("source URL must pin a Git blob".into()))?;
        let (revision, path) = file
            .split_once('/')
            .ok_or_else(|| Error::Invalid("source file path required".into()))?;
        full_sha(revision)?;
        safe_path(path)?;
        ensure(
            revision == s(&package["source"]["revision"]),
            "source URL revision differs",
        )?;
        source_url = format!("https://raw.githubusercontent.com/{repository}/{revision}/{path}");
    }
    ensure(
        source_url.starts_with("https://raw.githubusercontent.com/")
            || source_url.starts_with(&format!("{APP}/")),
        "unexpected public source origin",
    )?;
    let source = receiver.fetch(&source_url)?;
    ensure(
        source == s(&package["source_utf8"]).as_bytes(),
        "published original manuscript differs from package",
    )?;
    Ok(
        json!({"schema":KIND,"context":context,"publication_id":publication["id"],"problem_id":problem,
        "source":package["source"],"source_utf8":String::from_utf8(source).map_err(|_|Error::Invalid("source UTF-8 required".into()))?,
        "frozen_manuscript":String::from_utf8(manuscript).map_err(|_|Error::Invalid("manuscript UTF-8 required".into()))?,
        "target_utf8":String::from_utf8(target).map_err(|_|Error::Invalid("target UTF-8 required".into()))?,
        "original_request":serde_json::from_slice::<Value>(&c.request)?,"environment":c.environment,
        "receiver_input_schema":serde_json::from_str::<Value>(INPUT_SCHEMA)?}),
    )
}

// Reuse the reviewed bank at the ORIGINAL Catalog revision. No model call and
// no new claim of independent review: preserve the actual exported argument.
fn curated(
    root: &Path,
    record: &Value,
    package: &Value,
    request: &Value,
    receiver: &mut dyn Intake,
) -> Result<Value> {
    let revision = s(&record["catalogRevision"]);
    full_sha(revision)?;
    let work = s(&package["work"]);
    ensure(
        matches(r"^[A-Za-z0-9_-]{1,200}$", work),
        "invalid original curated work",
    )?;
    let path = format!("prepared-batch/{work}.json");
    let bytes=match cmd(&["git","show",&format!("{revision}:{path}")],Some(root)) {
        Ok(text)=>text.into_bytes(),
        Err(_)=>receiver.fetch(&format!("https://raw.githubusercontent.com/the-omega-institute/mathesis-catalog/{revision}/{path}"))?,
    };
    let bank: Value = serde_json::from_slice(&bytes)?;
    ensure(
        bank["schema"] == "mathesis.direct-prepared-batch.v1",
        "unknown curated bank schema",
    )?;
    ensure(
        bank["work"] == package["work"]
            && bank["version"] == package["version"]
            && bank["archive_sha256"] == package["archive_sha256"]
            && bank["authors"] == package["source"]["authors"]
            && bank["repository"]["revision"] == package["repository"]["revision"],
        "curation bank original edition differs",
    )?;
    let entries: Vec<_> = arr(&bank["entries"])
        .iter()
        .filter(|e| e["id"] == package["target"]["id"])
        .collect();
    ensure(entries.len() == 1, "original curated target not unique")?;
    let e = entries[0];
    ensure(
        e["lean"] == package["target"]["lean"]
            && e["target_sha256"] == package["target"]["sha256"]
            && e["environment"] == package["target"]["environment"]
            && e["kind"] == package["target"]["kind"]
            && e["source"]["sha256"] == package["source"]["sha256"]
            && e["source"]["path"] == package["source"]["path"]
            && e["source"]["locator"] == package["source"]["locator"]
            && e["reading"] == package["target"]["reading"]
            && e["reading"]["en"]["statement"] == request["statement"]
            && e["reading"]["zh"]["statement"] == request["translations"]["zh"]["statement"]
            && e["audit"]["verdict"] == "matches"
            && !s(&e["audit"]["argument"]).trim().is_empty()
            && e["lean_check"]["state"] == "passed"
            && e["lean_check"]["target_sha256"] == package["target"]["sha256"],
        "original curated source, audit, reading or checked Target differs",
    )?;
    for field in [
        "whole_proposal_sha256",
        "whole_audit_sha256",
        "proposal_sha256",
        "audit_sha256",
    ] {
        ensure(
            matches(r"^[a-f0-9]{64}$", s(&e["provenance"][field])),
            "missing actual curator audit provenance",
        )?;
    }
    for field in [
        "definitions",
        "domains",
        "quantifiers",
        "assumptions",
        "conclusions",
        "boundaries",
        "nonvacuity",
        "prerequisites",
    ] {
        ensure(
            !s(&e["template"]["fields"][field]).trim().is_empty(),
            "curated source correspondence field missing",
        )?;
    }
    Ok(json!({"catalog_revision":revision,"bank_path":path,"bank_sha256":sha(&bytes),"entry":e}))
}

/// The receiver checks the review with the Mathesis preparation contract, which
/// requires at least this many bytes in every reading field.
const MIN_READING_BYTES: usize = 20;

/// A curated credit may name only the surnames. State the frozen source authors
/// with it; no other text is added and a sufficient credit is kept verbatim.
fn complete_credit(credit: &str, locale: &str, authors: &Value) -> Result<String> {
    if credit.trim().len() >= MIN_READING_BYTES {
        return Ok(credit.to_owned());
    }
    let credit = credit.trim();
    let names: Vec<&str> = authors
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .collect();
    ensure(
        !credit.is_empty() && !names.is_empty(),
        "curated credit and original source authors missing",
    )?;
    Ok(if locale == "zh" {
        format!("{credit} 原始来源作者：{}。", names.join("、"))
    } else {
        format!("{credit} Original source authors: {}.", names.join(", "))
    })
}

fn adapt_curated(packet: &Value, text: Option<&Value>) -> Result<Value> {
    let e = &packet["curation"]["entry"];
    ensure(
        e["audit"]["verdict"] == "matches" && !s(&e["audit"]["argument"]).trim().is_empty(),
        "actual upstream audit required",
    )?;
    let fields = &e["template"]["fields"];
    let source = &packet["source"];
    let provenance=format!("Reused the existing Mathesis independent curation audit verbatim; no fresh model review. Catalog {} {}, original source {} at {}, Target {}. Upstream audit {}. Source and Target bytes and bilingual statements match the receiver frozen version. Existing audit argument: {}",
        s(&packet["curation"]["catalog_revision"]),s(&packet["curation"]["bank_path"]),s(&source["revision"]),s(&source["locator"]),s(&packet["context"]["targetDigest"]),s(&e["provenance"]["audit_sha256"]),s(&e["audit"]["argument"]));
    let scope=format!("Original curated target {} / {} only. Source classification and authors retained. No formal proof or new authorship is asserted.",s(&e["id"]),s(&e["kind"]));
    let statement = &packet["original_request"]["statement"];
    // The reading notes are display text at the receiver. Where the saved
    // publication request of this original carries the reviewed plain-language
    // replacement of the curated value or credit, the review states that
    // published wording; every other original keeps the curated reading.
    let published = &packet["original_request"]["targetRegistration"];
    let value = text.map(|text| &text["value"]).filter(|value| {
        ["en", "zh"]
            .into_iter()
            .all(|locale| value[locale].is_string() && value[locale] == published["value"][locale])
    });
    let credit = text
        .map(|text| &text["credit"])
        .filter(|credit| credit["en"].is_string() && credit["en"] == published["priorCredit"]);
    let replaced = value.is_some() || credit.is_some();
    let mut reading = json!({});
    for locale in ["en", "zh"] {
        let curated = &e["reading"][locale];
        match value.and_then(|value| super::editorial::paragraphs(s(&value[locale]))) {
            Some((motivation, contribution)) => {
                reading[locale]["motivation"] = json!(motivation);
                reading[locale]["contribution"] = json!(contribution);
            }
            None => {
                ensure(value.is_none(), "published value is not two paragraphs")?;
                for field in ["motivation", "contribution"] {
                    reading[locale][field] = curated[field].clone();
                }
            }
        }
        reading[locale]["credit"] = json!(complete_credit(
            s(credit.map_or(&curated["credit"], |credit| &credit[locale])),
            locale,
            &source["authors"]
        )?);
    }
    let adapted_reading = super::editorial::review_reading(packet, &reading, text)?;
    let review_replaced = adapted_reading != reading;
    reading = adapted_reading;
    let provenance = if review_replaced {
        format!("{provenance} An explicit source/Target/old-reading-pinned mapping rewords only the review motivation, contribution and credit as plain language. The frozen publication request, mathematical statements, Target and clause audit are unchanged.")
    } else if replaced {
        format!("{provenance} The reading notes state the published plain-language wording of the curated motivation, contribution and credit; statements, Target and audit are unchanged.")
    } else {
        provenance
    };
    let mut output = json!({"disposition":"supported","reason":provenance,
        "proposal":{"reading":reading,"clauses":[{"id":"curated-target","excerpt":statement,"lean_fragment":packet["target_utf8"]}],
          "review_scope":{"correspondence":{"source_statement":statement,"definitions":fields["definitions"],"hypotheses":fields["assumptions"],"conclusion":fields["conclusions"],"correspondence":e["audit"]["argument"],"scope":scope},
            "domains":fields["domains"],"boundary_cases":fields["boundaries"],"nonvacuity":fields["nonvacuity"],"dependencies":fields["prerequisites"]}},
        "audit":{"disposition":"supported","source_completeness_argument":provenance,"clauses":[{"clause":"curated-target","verdict":"matches",
          "quantifiers":fields["quantifiers"],"definitions":fields["definitions"],"hypotheses":fields["assumptions"],"conclusion":fields["conclusions"],
          "boundary_cases":fields["boundaries"],"nonvacuity":fields["nonvacuity"],"dependencies":fields["prerequisites"],"scope_and_credit":format!("{} {}",scope,s(&e["reading"]["en"]["credit"]))}]}});
    // State each reviewed field and retain the actual correspondence reasoning,
    // including when the mathematical conclusion itself is naturally brief.
    for field in [
        "quantifiers",
        "definitions",
        "hypotheses",
        "conclusion",
        "boundary_cases",
        "nonvacuity",
        "dependencies",
    ] {
        output["audit"]["clauses"][0][field] = json!(format!(
            "{}\n\nRetained upstream correspondence argument: {}",
            s(&output["audit"]["clauses"][0][field]),
            s(&e["audit"]["argument"])
        ));
    }
    Ok(output)
}
// Execute the small, closed receiver schema locally; semantic support still
// comes from the retained upstream audit and the receiver's protected checks.
fn schema(value: &Value, rule: &Value) -> Result<()> {
    if let Some(constant) = rule.get("const") {
        ensure(value == constant, "review schema constant differs")?;
    }
    match s(&rule["type"]) {
        "object" => {
            let values = object(value)?;
            for key in arr(&rule["required"]) {
                ensure(values.contains_key(s(key)), "review required field missing")?;
            }
            for (key, value) in values {
                let child = &rule["properties"][key];
                ensure(
                    !child.is_null() || rule["additionalProperties"] != false,
                    "extra review field",
                )?;
                if !child.is_null() {
                    schema(value, child)?;
                }
            }
        }
        "array" => {
            let values = value
                .as_array()
                .ok_or_else(|| Error::Invalid("review array required".into()))?;
            ensure(
                values.len() >= rule["minItems"].as_u64().unwrap_or(0) as usize
                    && values.len() <= rule["maxItems"].as_u64().unwrap_or(128) as usize,
                "review clause count invalid",
            )?;
            for value in values {
                schema(value, &rule["items"])?;
            }
        }
        "string" => {
            let text = value
                .as_str()
                .ok_or_else(|| Error::Invalid("review string required".into()))?;
            ensure(
                text.trim().len() >= rule["minLength"].as_u64().unwrap_or(0) as usize,
                "empty review evidence",
            )?;
            if let Some(pattern) = rule["pattern"].as_str() {
                ensure(matches(pattern, text), "review field pattern differs")?;
            }
        }
        "integer" => ensure(
            value
                .as_u64()
                .is_some_and(|v| v >= rule["minimum"].as_u64().unwrap_or(0)),
            "review revision invalid",
        )?,
        _ => {}
    }
    Ok(())
}
fn review_request(output: &Value, packet: &Value) -> Result<Value> {
    ensure(
        output["disposition"] == "supported" && !s(&output["reason"]).trim().is_empty(),
        "source review requires revision",
    )?;
    let context = &packet["context"];
    let request = json!({"revision":context["revision"],"sourceRevision":context["sourceRevision"],"targetDigest":context["targetDigest"],"proposal":output["proposal"],"audit":output["audit"]});
    schema(&request, &serde_json::from_str(INPUT_SCHEMA)?)?;
    let mut ids = BTreeSet::new();
    let mut audited = BTreeSet::new();
    let target = s(&packet["target_utf8"]);
    let target_prop = target
        .find("def wishpool_target_prop")
        .map(|i| target[i..].trim())
        .ok_or_else(|| Error::Invalid("missing original target proposition".into()))?;
    let mut covers = false;
    for clause in arr(&request["proposal"]["clauses"]) {
        ensure(
            ids.insert(s(&clause["id"]))
                && s(&packet["frozen_manuscript"]).contains(s(&clause["excerpt"]))
                && target.contains(s(&clause["lean_fragment"])),
            "review clause not copied from frozen inputs",
        )?;
        covers |= s(&clause["lean_fragment"]).contains(target_prop);
    }
    for clause in arr(&request["audit"]["clauses"]) {
        ensure(
            audited.insert(s(&clause["clause"])),
            "duplicate audit clause",
        )?;
        for field in [
            "quantifiers",
            "definitions",
            "hypotheses",
            "conclusion",
            "boundary_cases",
            "nonvacuity",
            "dependencies",
            "scope_and_credit",
        ] {
            ensure(s(&clause[field]).trim().len()>=30,"receiver requires clause-level mathematical reasoning (at least 30 bytes per audit field)")?;
        }
    }
    ensure(
        s(&request["audit"]["source_completeness_argument"]).len() >= 100,
        "receiver requires a complete source correspondence argument",
    )?;
    ensure(ids == audited && covers, "review audit coverage incomplete")?;
    Ok(request)
}

fn save_review_response(
    state: &mut Value,
    key: &str,
    clock: i64,
    reply: &Reply,
    journal: &mut dyn Journal,
) -> Result<Option<Value>> {
    let detail: Value = serde_json::from_slice(&reply.bytes).unwrap_or(Value::Null);
    let temporary = matches!(reply.status, 408 | 429 | 500..=599);
    let review = &mut state["records"][key]["sourceReview"];
    // A repeated 503 on the same original is that original's own condition.
    let first_unavailable = reply.status == 503 && review["submissionHttpStatus"] != 503;
    review["submissionHttpStatus"] = json!(reply.status);
    review["submissionRetryAt"] = json!(reply.retry_at);
    review["lastError"] = detail["error"].clone();
    review["lastDiagnostic"] = detail["diagnostic"].clone();
    if temporary {
        review["stage"] = json!("review_submission_wait");
        review["nextAttemptAt"] = json!(reply
            .retry_at
            .unwrap_or(clock + if reply.status == 429 { HOUR } else { 300 })
            .max(clock + 30));
    }
    receiver_backoff(state, reply, clock);
    if first_unavailable {
        receiver_unavailable(state, clock);
    }
    reply_receipt(state, key, "submissionResponsePath", reply, journal)?;
    if temporary {
        return Ok(Some(
            json!({"id":state["records"][key]["remote"]["id"],"stage":"review_submission_wait","http_status":reply.status,"retry_at":state["records"][key]["sourceReview"]["nextAttemptAt"]}),
        ));
    }
    if reply.status == 200 {
        return disclosures::defer(state, key, clock, reply, journal);
    }
    Ok(None)
}

fn accept_ready(
    state: &mut Value,
    key: &str,
    clock: i64,
    reply: &Reply,
    candidate: &Candidate,
    journal: &mut dyn Journal,
    receiver: &mut dyn Intake,
) -> Result<Value> {
    let publication: Value = serde_json::from_slice(&reply.bytes)?;
    let evidence = match receiver.ready(&publication, candidate) {
        Ok(evidence) => evidence,
        Err(error) => {
            let temporary = matches!(&error, Error::Retryable(_))
                || matches!(&error, Error::Http { method, status: 404 | 408 | 429 | 500..=599, .. } if method == "GET");
            let review = &mut state["records"][key]["sourceReview"];
            review["publicReadbackError"] = json!(error.to_string());
            if temporary {
                review["stage"] = json!("awaiting_public_readback");
                review["nextAttemptAt"] = json!(clock + 120);
            }
            journal.save(state, BTreeMap::new())?;
            if temporary {
                return Ok(json!({"id":publication["id"],"stage":"awaiting_public_readback"}));
            }
            return Err(error);
        }
    };
    let record = &mut state["records"][key];
    record["status"] = json!("ready");
    record["sourceReview"]["stage"] = json!("ready");
    record["sourceReview"]["publicReadbackError"] = Value::Null;
    record["receiptPath"] = json!(format!(
        "lean4human-sync/receipts/{}.json",
        sha(&reply.bytes)
    ));
    record["publicationReceiptPath"] = record["receiptPath"].clone();
    let bytes = packed(&evidence);
    let path = format!("lean4human-sync/receipts/{}.json", sha(&bytes));
    record["readyEvidencePath"] = json!(path);
    let files = BTreeMap::from([
        (s(&record["receiptPath"]).to_owned(), reply.bytes.clone()),
        (path, bytes),
    ]);
    journal.save(state, files)?;
    Ok(json!({"id":publication["id"],"stage":"ready"}))
}

fn advance_one(
    state: &mut Value,
    key: &str,
    subject: &str,
    clock: i64,
    root: &Path,
    journal: &mut dyn Journal,
    receiver: &mut dyn Intake,
) -> Result<Value> {
    let original = state["records"][key].clone();
    let id = s(&original["remote"]["id"]).to_owned();
    ensure(
        matches(r"^[a-f0-9]{24}$", &id),
        "advance requires confirmed original publication ID",
    )?;
    let (candidate, package) = candidate(&original, key, journal)?;
    if disclosures::wait(state, key, clock, journal, receiver)? {
        return Ok(json!({"id":id,"stage":"agent_disclosure_readback_wait"}));
    }
    let mut reply = receiver.publication(&id)?;
    if reply.status != 200 {
        let retryable = matches!(reply.status, 408 | 429 | 500..=599);
        let shared = reply.status == 429 || reply.retry_at.is_some_and(|at| at > clock);
        let next = reply
            .retry_at
            .unwrap_or(
                clock
                    + if reply.status == 429 || !retryable {
                        HOUR
                    } else {
                        300
                    },
            )
            .max(clock + 30);
        let detail: Value = serde_json::from_slice(&reply.bytes).unwrap_or(Value::Null);
        let review = &mut state["records"][key]["sourceReview"];
        review["publicationReadHttpStatus"] = json!(reply.status);
        review["publicationReadError"] = if detail["error"].is_null() {
            json!(format!("http_{}", reply.status))
        } else {
            detail["error"].clone()
        };
        review["stage"] = json!(if retryable {
            "awaiting_publication_read"
        } else {
            "publication_read_rejected"
        });
        review["nextAttemptAt"] = json!(next);
        if retryable && shared {
            state["receiverNextAttemptAt"] = json!(next);
        }
        receipt(
            state,
            key,
            "publicationReadResponsePath",
            reply.bytes,
            journal,
        )?;
        ensure(
            retryable,
            format!(
                "original publication read rejected (HTTP {}); inspect saved response",
                reply.status
            ),
        )?;
        return Ok(
            json!({"id":id,"stage":if shared {"provider_backoff"} else {"awaiting_publication_read"},"http_status":reply.status,"retry_at":next}),
        );
    }
    state["records"][key]["sourceReview"]["publicationReadHttpStatus"] = json!(200);
    state["records"][key]["sourceReview"]["publicationReadError"] = Value::Null;
    receipt(
        state,
        key,
        "publicationReadResponsePath",
        reply.bytes.clone(),
        journal,
    )?;
    ensure(
        observe(&mut state["records"][key], &reply, &candidate, subject)?,
        "original publication differs",
    )?;
    if state["records"][key]["remote"]["stage"] == "failed" {
        state["records"][key]["sourceReview"]["stage"] = json!("recovering_original");
        state["records"][key]["sourceReview"]["nextAttemptAt"] = json!(clock + HOUR);
        journal.save(state, BTreeMap::new())?;
        reply = receiver.publish(
            s(&original["idempotencyKey"]),
            &candidate.request,
            Some(&id),
        )?;
        let observed = observe(&mut state["records"][key], &reply, &candidate, subject);
        state["records"][key]["sourceReview"]["recoveryHttpStatus"] = json!(reply.status);
        receiver_backoff(state, &reply, clock);
        installation_backoff(state, key, &original, clock);
        reply_receipt(state, key, "recoveryResponsePath", &reply, journal)?;
        let observed = observed?;
        if !observed || state["records"][key]["remote"]["stage"] == "failed" {
            state["records"][key]["sourceReview"]["nextAttemptAt"] =
                json!(reply.retry_at.unwrap_or(clock + HOUR).max(clock + 60));
            journal.save(state, BTreeMap::new())?;
            return Ok(
                json!({"id":id,"stage":"recovery_wait","error":state["records"][key]["remote"]["provisioning"]}),
            );
        }
        if let Some(wait) = disclosures::defer(state, key, clock, &reply, journal)? {
            return Ok(wait);
        }
    }
    let publication: Value = serde_json::from_slice(&reply.bytes)?;
    if state["records"][key]["remote"]["stage"] == "ready" {
        return accept_ready(state, key, clock, &reply, &candidate, journal, receiver);
    }
    ensure(
        state["records"][key]["remote"]["stage"] == "provisioning",
        "publication is not eligible for review",
    )?;
    let context_reply = receiver.context(&id)?;
    if context_reply.status != 200 {
        // A publication still provisioning its repository answers 409
        // `problem_not_published`; that original waits and the pass continues.
        let status = context_reply.status;
        ensure(
            matches!(status, 408 | 409 | 429 | 500..=599),
            format!("review context unavailable (HTTP {status}); inspect saved response"),
        )?;
        let next = context_reply
            .retry_at
            .unwrap_or(clock + if status == 429 { HOUR } else { 300 })
            .max(clock + 30);
        let review = &mut state["records"][key]["sourceReview"];
        review["contextHttpStatus"] = json!(status);
        review["stage"] = json!("review_context_wait");
        review["nextAttemptAt"] = json!(next);
        receiver_backoff(state, &context_reply, clock);
        reply_receipt(state, key, "contextResponsePath", &context_reply, journal)?;
        return Ok(
            json!({"id":id,"stage":"review_context_wait","http_status":status,"retry_at":next}),
        );
    }
    let context: Value = serde_json::from_slice(&context_reply.bytes)?;
    ensure(
        context["targetDigest"] == candidate.target_sha256
            && context["repositoryUrl"]
                == format!(
                    "https://github.com/lean4human/{}",
                    s(&publication["problemId"])
                ),
        "current review target/repository changed",
    )?;
    if context["state"] == "correction_pending" {
        state["records"][key]["sourceReview"]["nextAttemptAt"] = json!(clock + 300);
        journal.save(state, BTreeMap::new())?;
        return Ok(json!({"id":id,"stage":"correction_pending"}));
    }
    if context["state"] == "submitted" || context["state"] == "ready" {
        let path = state["records"][key]["sourceReview"]["requestPath"].clone();
        // Only this reviewer's exact saved request can resume its maintenance PR.
        if !path.is_null() && context["state"] == "submitted" {
            let mut bytes = artifact(journal, &path)?;
            let saved: Value = serde_json::from_slice(&bytes)?;
            ensure(
                saved["sourceRevision"] == context["sourceRevision"]
                    && saved["targetDigest"] == context["targetDigest"],
                "accepted review source changed",
            )?;
            let input_path = state["records"][key]["sourceReview"]["inputPath"].clone();
            if input_path.is_string() {
                let packet: Value = serde_json::from_slice(&artifact(journal, &input_path)?)?;
                let text = super::editorial::review_text(root, &candidate.identity)?;
                let adapted = review_request(&adapt_curated(&packet, text.as_ref())?, &packet)?;
                if adapted != saved {
                    // A same-owner repair may have been accepted while an older
                    // response was pending. The receiver must confirm the exact
                    // candidate as its already accepted request before adoption.
                    let candidate_bytes = packed(&adapted);
                    let response = receiver.submit_review(&id, &candidate_bytes)?;
                    if let Some(wait) = save_review_response(state, key, clock, &response, journal)?
                    {
                        return Ok(wait);
                    }
                    ensure(response.status==200,"accepted review differs from the retained curated request; inspect original receiver review")?;
                    state["records"][key]["sourceReview"]["supersededRequestPaths"] = json!([path]);
                    receipt(state, key, "requestPath", candidate_bytes.clone(), journal)?;
                    bytes = candidate_bytes;
                }
            }
            let r = receiver.submit_review(&id, &bytes)?;
            if let Some(wait) = save_review_response(state, key, clock, &r, journal)? {
                return Ok(wait);
            }
            ensure(r.status == 200, "original accepted review replay failed")?;
        }
        let r = receiver.publish(
            s(&original["idempotencyKey"]),
            &candidate.request,
            Some(&id),
        )?;
        let observed = observe(&mut state["records"][key], &r, &candidate, subject);
        receiver_backoff(state, &r, clock);
        installation_backoff(state, key, &original, clock);
        let accepted = matches!(&observed, Ok(true));
        let failed = accepted && state["records"][key]["remote"]["stage"] == "failed";
        state["records"][key]["sourceReview"]["admissionHttpStatus"] = json!(r.status);
        if accepted {
            state["records"][key]["sourceReview"]["stage"] = json!(if failed {
                "recovery_wait"
            } else {
                "awaiting_receiver_admission"
            });
            state["records"][key]["sourceReview"]["nextAttemptAt"] = json!(if failed {
                r.retry_at.unwrap_or(clock + HOUR).max(clock + 60)
            } else {
                clock + ADMISSION_RECHECK
            });
        }
        reply_receipt(state, key, "admissionResponsePath", &r, journal)?;
        ensure(observed?, "original admission recovery differs")?;
        if failed {
            return Ok(
                json!({"id":id,"stage":"recovery_wait","error":state["records"][key]["remote"]["provisioning"]}),
            );
        }
        if let Some(wait) = disclosures::defer(state, key, clock, &r, journal)? {
            return Ok(wait);
        }
        if state["records"][key]["remote"]["stage"] == "ready" {
            return accept_ready(state, key, clock, &r, &candidate, journal, receiver);
        }
        return Ok(json!({"id":id,"stage":"awaiting_receiver_admission"}));
    }
    ensure(
        context["state"] == "awaiting_review",
        "unknown review stage",
    )?;
    if state["records"][key]["sourceReview"]["inputPath"].is_null() {
        let mut packet = input_packet(&candidate, &package, &context, &publication, receiver)?;
        packet["curation"] = curated(
            root,
            &original,
            &package,
            &packet["original_request"],
            receiver,
        )?;
        receipt(state, key, "inputPath", packed(&packet), journal)?;
    }
    let packet: Value = serde_json::from_slice(&artifact(
        journal,
        &state["records"][key]["sourceReview"]["inputPath"],
    )?)?;
    ensure(
        [
            "sourceRevision",
            "targetDigest",
            "revision",
            "reviewerOperation",
        ]
        .into_iter()
        .all(|f| packet["context"][f] == context[f]),
        "frozen review context changed; reconcile original review before reauthoring",
    )?;
    let text = super::editorial::review_text(root, &candidate.identity)?;
    let output = adapt_curated(&packet, text.as_ref())?;
    let request = review_request(&output, &packet)?;
    if state["records"][key]["sourceReview"]["requestPath"].is_string() {
        let old_path = state["records"][key]["sourceReview"]["requestPath"].clone();
        let old = artifact(journal, &old_path)?;
        if serde_json::from_slice::<Value>(&old)? != request {
            let response_path =
                state["records"][key]["sourceReview"]["submissionResponsePath"].clone();
            let rejected = if response_path.is_string() {
                matches!(
                    state["records"][key]["sourceReview"]["submissionHttpStatus"].as_u64(),
                    Some(400 | 422)
                ) && validation_refusal(
                    &serde_json::from_slice::<Value>(&artifact(journal, &response_path)?)?["error"],
                )
            } else {
                false
            };
            if rejected {
                let review = &mut state["records"][key]["sourceReview"];
                if !review["rejectedRequestPaths"].is_array() {
                    review["rejectedRequestPaths"] = json!([]);
                }
                review["rejectedRequestPaths"]
                    .as_array_mut()
                    .unwrap()
                    .push(old_path);
                review["requestPath"] = Value::Null;
            } else {
                // Resolve uncertain/temporary outcomes with the OLD bytes.
                // A new request requires a definite validation rejection while
                // the original frozen source still awaits review.
                let response = receiver.submit_review(&id, &old)?;
                let status = response.status;
                if let Some(wait) = save_review_response(state, key, clock, &response, journal)? {
                    return Ok(wait);
                }
                state["records"][key]["sourceReview"]["nextAttemptAt"] = json!(clock + 30);
                journal.save(state, BTreeMap::new())?;
                return Ok(
                    json!({"id":id,"stage":"resolved_original_review_response","http_status":status}),
                );
            }
        }
    }
    if state["records"][key]["sourceReview"]["requestPath"].is_null() {
        receipt(state, key, "requestPath", packed(&request), journal)?;
    }
    let bytes = artifact(
        journal,
        &state["records"][key]["sourceReview"]["requestPath"],
    )?;
    ensure(
        serde_json::from_slice::<Value>(&bytes)? == request,
        "saved review request changed",
    )?;
    // Intent precedes the write. An uncertain POST is replayed with exactly the
    // same reviewer, source coordinates and bytes, never a new publication.
    state["records"][key]["sourceReview"]["stage"] = json!("submitting_review");
    state["records"][key]["sourceReview"]["nextAttemptAt"] = json!(clock + 120);
    journal.save(state, BTreeMap::new())?;
    let r = receiver.submit_review(&id, &bytes)?;
    let ok = r.status == 200;
    if let Some(wait) = save_review_response(state, key, clock, &r, journal)? {
        return Ok(wait);
    }
    let review = &mut state["records"][key]["sourceReview"];
    if matches!(r.status, 400 | 422) && validation_refusal(&review["lastError"]) {
        // A definite validation rejection concerns this original only. Keep its
        // saved request and response, revisit it hourly so a revised adapter
        // can replace the request, and let the pass continue with the others.
        review["stage"] = json!("review_rejected");
        review["nextAttemptAt"] = json!(clock + HOUR);
        let diagnostic = review["lastDiagnostic"].clone();
        journal.save(state, BTreeMap::new())?;
        return Ok(
            json!({"id":id,"stage":"review_rejected","http_status":r.status,"diagnostic":diagnostic,"retry_at":clock + HOUR}),
        );
    }
    ensure(
        ok,
        "receiver rejected source review; inspect saved original response",
    )?;
    state["records"][key]["sourceReview"]["stage"] = json!("awaiting_receiver_admission");
    state["records"][key]["sourceReview"]["nextAttemptAt"] = json!(clock + ADMISSION_RECHECK);
    journal.save(state, BTreeMap::new())?;
    Ok(json!({"id":id,"stage":"review_submitted"}))
}

#[cfg(test)]
fn step(
    subject: &str,
    limit: usize,
    root: &Path,
    clock: i64,
    journal: &mut dyn Journal,
    receiver: &mut dyn Intake,
) -> Result<Value> {
    step_with_capacity(subject, limit, root, clock, journal, receiver, 2)
}
fn due_originals(
    state: &Value,
    clock: i64,
    limit: usize,
    max_pending: usize,
) -> Result<Vec<String>> {
    let mut queue = Vec::new();
    let active_count = object(&state["records"])?
        .values()
        .filter(|r| {
            r["sourceReview"]["requestPath"].is_string()
                && r["sourceReview"]["stage"] != "requires_source_revision"
                && r["status"] != "ready"
        })
        .count();
    let mut slots = max_pending.saturating_sub(active_count);
    for (key, r) in object(&state["records"])? {
        if !r["remote"]["id"].is_string()
            || r["status"] == "ready"
            || r["remote"]["stage"] == "deleted"
            || r["sourceReview"]["stage"] == "requires_source_revision"
            || r["sourceReview"]["nextAttemptAt"].as_i64().unwrap_or(0) > clock
        {
            continue;
        }
        let active = r["sourceReview"]["requestPath"].is_string();
        queue.push((
            r["sourceReview"]["lastAttemptAt"].as_i64().unwrap_or(0),
            !active,
            key.clone(),
        ));
    }
    // Rechecking submitted reviews must not consume every per-pass slot while
    // unused admission capacity and untouched originals are still available.
    queue.sort();
    let mut selected = Vec::new();
    for (_, fresh, key) in queue {
        if selected.len() == limit {
            break;
        }
        if fresh {
            if slots == 0 {
                continue;
            }
            slots -= 1;
        }
        selected.push(key);
    }
    Ok(selected)
}
fn load_original_state(subject: &str, journal: &mut dyn Journal) -> Result<Value> {
    let state = journal
        .load()?
        .ok_or_else(|| Error::Invalid("original publication ledger required".into()))?;
    ensure(
        state["schema"] == SCHEMA
            && state["subject"] == subject
            && state["destination"] == DESTINATION
            && state["records"].is_object(),
        "original intake subject/destination differs",
    )?;
    Ok(state)
}
fn receiver_backoff(state: &mut Value, reply: &Reply, clock: i64) {
    let deadline = reply
        .retry_at
        .filter(|at| *at > clock)
        .or_else(|| (reply.status == 429).then_some(clock + HOUR));
    if let Some(deadline) = deadline {
        let previous = state["receiverNextAttemptAt"].as_i64().unwrap_or(0);
        state["receiverNextAttemptAt"] = json!(deadline.max(previous));
    }
}
/// Seconds the whole intake waits after the receiver reports that its own
/// GitHub access is unavailable. Shorter than the 15-minute schedule, so the
/// next scheduled run tries again.
/// Receiver error codes that refuse the content of one review request. The
/// reading of a review is display text: since Lean4Human `691938b8` a formula
/// in its motivation, contribution or credit is `formula_in_plain_text`.
fn validation_refusal(error: &Value) -> bool {
    matches!(
        error.as_str(),
        Some("invalid_source_review" | "formula_in_plain_text")
    )
}
pub(super) const RECEIVER_UNAVAILABLE: i64 = 600;
fn receiver_unavailable(state: &mut Value, clock: i64) {
    let previous = state["receiverNextAttemptAt"].as_i64().unwrap_or(0);
    state["receiverNextAttemptAt"] = json!((clock + RECEIVER_UNAVAILABLE).max(previous));
}
fn installation_unavailable(record: &Value) -> bool {
    record["remote"]["stage"] == "failed"
        && record["remote"]["provisioning"]["errorCode"] == "installation_unavailable"
}
/// The receiver fails a publication with `installation_unavailable` when its
/// GitHub App installation cannot be used. Every further admission call in that
/// state fails another waiting publication, so the first such failure of an
/// original makes the whole intake wait. An original that already carried this
/// failure before the call keeps only its own wait.
fn installation_backoff(state: &mut Value, key: &str, before: &Value, clock: i64) {
    if installation_unavailable(&state["records"][key]) && !installation_unavailable(before) {
        receiver_unavailable(state, clock);
    }
}
fn intake_wait(state: &Value, clock: i64) -> Option<Value> {
    // The ordinary sender also backs off on live Mathesis source reads. That
    // source deadline must not block recovery using frozen original requests.
    (state["receiverNextAttemptAt"].as_i64().unwrap_or(0) > clock).then(|| {
        json!({"mode":"advance_existing","new_publications":0,"events":[],"waiting_until":state["receiverNextAttemptAt"],"records":summary(state)})
    })
}
fn step_with_capacity(
    subject: &str,
    limit: usize,
    root: &Path,
    clock: i64,
    journal: &mut dyn Journal,
    receiver: &mut dyn Intake,
    max_pending: usize,
) -> Result<Value> {
    step_until(
        subject,
        limit,
        root,
        clock,
        journal,
        receiver,
        max_pending,
        &|| false,
    )
}

// One pass over due originals. `stop` is consulted between originals, never
// inside one, so a spent execution budget ends the pass at a saved checkpoint.
#[allow(clippy::too_many_arguments)]
fn step_until(
    subject: &str,
    limit: usize,
    root: &Path,
    clock: i64,
    journal: &mut dyn Journal,
    receiver: &mut dyn Intake,
    max_pending: usize,
    stop: &dyn Fn() -> bool,
) -> Result<Value> {
    ensure(
        (1..=MAX_PASS_ORIGINALS).contains(&limit),
        "intake limit must be 1..25",
    )?;
    ensure(
        (1..=MAX_PENDING_ORIGINALS).contains(&max_pending),
        "pending intake capacity must be 1..2000",
    )?;
    let mut state = load_original_state(subject, journal)?;
    if let Some(wait) = intake_wait(&state, clock) {
        return Ok(wait);
    }
    let queue = due_originals(&state, clock, limit, max_pending)?;
    let mut events = Vec::new();
    for key in queue {
        if !events.is_empty() && stop() {
            break;
        }
        state["records"][&key]["sourceReview"]["lastAttemptAt"] = json!(clock);
        state["records"][&key]["sourceReview"]["nextAttemptAt"] = json!(clock + 120);
        journal.save(&state, BTreeMap::new())?;
        let began = std::time::Instant::now();
        match advance_one(&mut state, &key, subject, clock, root, journal, receiver) {
            Ok(mut event) => {
                // Wall time of this original's receiver and ledger work, for pacing.
                event["elapsed_ms"] = json!(began.elapsed().as_millis() as u64);
                let shared_backoff = intake_wait(&state, clock).is_some();
                events.push(event);
                if shared_backoff {
                    break;
                }
            }
            Err(error) => {
                // Never rewrite/replay a failed checkpoint in the stale snapshot.
                // A subsequent invocation reloads the original durable intent.
                return Err(error);
            }
        }
    }
    let mut report = intake_wait(&state, clock).unwrap_or_else(
        || json!({"mode":"advance_existing","new_publications":0,"records":summary(&state)}),
    );
    report["events"] = json!(events);
    Ok(report)
}
/// One request of a worker to the coordinating thread, which alone holds the
/// ledger and the whole index.
enum Ask {
    Artifact(String),
    /// The worker's own record, the shared receiver deadline it may have
    /// raised, and new immutable receipts.
    Save {
        key: String,
        record: Value,
        receiver_next_attempt_at: Value,
        files: BTreeMap<String, Vec<u8>>,
    },
}
type Call = (Ask, std::sync::mpsc::Sender<Result<Vec<u8>>>);

/// A worker's journal. Every read and checkpoint is carried out, in arrival
/// order, by the coordinating thread; the worker waits for its result.
struct Port {
    key: String,
    calls: std::sync::mpsc::Sender<Call>,
}
impl Port {
    fn ask(&self, ask: Ask) -> Result<Vec<u8>> {
        let stopped = || Error::Conflict("intake coordinator stopped".into());
        let (reply, answer) = std::sync::mpsc::channel();
        self.calls.send((ask, reply)).map_err(|_| stopped())?;
        answer.recv().map_err(|_| stopped())?
    }
}
impl Journal for Port {
    fn load(&mut self) -> Result<Option<Value>> {
        Err(Error::Invalid(
            "a worker journal does not reload the index".into(),
        ))
    }
    fn artifact(&mut self, path: &str) -> Result<Vec<u8>> {
        self.ask(Ask::Artifact(path.to_owned()))
    }
    fn save(&mut self, state: &Value, files: BTreeMap<String, Vec<u8>>) -> Result<()> {
        self.ask(Ask::Save {
            key: self.key.clone(),
            record: state["records"][&self.key].clone(),
            receiver_next_attempt_at: state["receiverNextAttemptAt"].clone(),
            files,
        })
        .map(|_| ())
    }
}

/// One original's visit: its receiver calls and its checkpoints.
type Visit<'a> =
    dyn Fn(&mut Value, &str, &mut dyn Journal, &mut dyn Intake) -> Result<Value> + Sync + 'a;

/// A pass whose due originals are visited by several workers at once. Receiver
/// calls of different originals run concurrently, one receiver client per
/// worker. The ledger is written only here, on the calling thread: each
/// worker's checkpoint merges its own record into the one index and is saved
/// before the worker continues, so every durable-intent-before-write step of a
/// visit keeps its order. After a failed checkpoint no further checkpoint is
/// written from this snapshot. A shared receiver deadline or any error stops
/// the workers after their current original.
#[allow(clippy::too_many_arguments)]
fn step_workers(
    subject: &str,
    limit: usize,
    clock: i64,
    journal: &mut dyn Journal,
    receivers: &mut [Box<dyn Intake + Send>],
    max_pending: usize,
    stop: &(dyn Fn() -> bool + Sync),
    visit: &Visit,
) -> Result<Value> {
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    ensure(
        (1..=MAX_PASS_ORIGINALS).contains(&limit),
        "intake limit must be 1..25",
    )?;
    ensure(
        (1..=MAX_PENDING_ORIGINALS).contains(&max_pending),
        "pending intake capacity must be 1..2000",
    )?;
    ensure(
        (1..=MAX_WORKERS).contains(&receivers.len()),
        "intake workers must be 1..8",
    )?;
    let mut state = load_original_state(subject, journal)?;
    if let Some(wait) = intake_wait(&state, clock) {
        return Ok(wait);
    }
    let queue = std::sync::Mutex::new(std::collections::VecDeque::from(due_originals(
        &state,
        clock,
        limit,
        max_pending,
    )?));
    let snapshot = state.clone();
    let halt = AtomicBool::new(false);
    let started = AtomicUsize::new(0);
    let outcomes = std::sync::Mutex::new(Vec::<Result<Value>>::new());
    let (calls, inbox) = std::sync::mpsc::channel::<Call>();
    std::thread::scope(|scope| {
        for receiver in receivers.iter_mut() {
            let calls = calls.clone();
            let (queue, snapshot, halt, started, outcomes) =
                (&queue, &snapshot, &halt, &started, &outcomes);
            scope.spawn(move || loop {
                if halt.load(Ordering::SeqCst) {
                    break;
                }
                let Some(key) = queue.lock().unwrap().pop_front() else {
                    break;
                };
                // The first original of a pass is always visited.
                if started.fetch_add(1, Ordering::SeqCst) > 0 && stop() {
                    break;
                }
                let mut own = snapshot.clone();
                let mut port = Port {
                    key: key.clone(),
                    calls: calls.clone(),
                };
                let began = std::time::Instant::now();
                own["records"][&key]["sourceReview"]["lastAttemptAt"] = json!(clock);
                own["records"][&key]["sourceReview"]["nextAttemptAt"] = json!(clock + 120);
                let outcome = port
                    .save(&own, BTreeMap::new())
                    .and_then(|()| visit(&mut own, &key, &mut port, &mut **receiver));
                let stopping = match &outcome {
                    Ok(_) => intake_wait(&own, clock).is_some(),
                    Err(_) => true,
                };
                if stopping {
                    halt.store(true, Ordering::SeqCst);
                }
                outcomes.lock().unwrap().push(outcome.map(|mut event| {
                    event["elapsed_ms"] = json!(began.elapsed().as_millis() as u64);
                    event
                }));
                if stopping {
                    break;
                }
            });
        }
        drop(calls);
        // Never rewrite or replay a failed checkpoint in the stale snapshot.
        let mut broken = false;
        while let Ok(first) = inbox.recv() {
            // Checkpoints that arrived while the previous one was being
            // written are merged and saved by one ledger write. Each worker
            // still continues only after its own checkpoint is durable.
            let mut waiting = vec![first];
            waiting.extend(inbox.try_iter());
            let mut saving = Vec::new();
            let mut receipts = BTreeMap::new();
            for (ask, reply) in waiting {
                match ask {
                    // A worker that has already stopped no longer waits.
                    Ask::Artifact(path) => {
                        let _ = reply.send(journal.artifact(&path));
                    }
                    Ask::Save { .. } if broken => {
                        let _ = reply.send(Err(Error::Conflict(
                            "an earlier intake checkpoint failed; reload the original index".into(),
                        )));
                    }
                    Ask::Save {
                        key,
                        record,
                        receiver_next_attempt_at,
                        files,
                    } => {
                        state["records"][&key] = record;
                        if receiver_next_attempt_at.as_i64().unwrap_or(0)
                            > state["receiverNextAttemptAt"].as_i64().unwrap_or(0)
                        {
                            state["receiverNextAttemptAt"] = receiver_next_attempt_at;
                        }
                        receipts.extend(files);
                        saving.push(reply);
                    }
                }
            }
            if saving.is_empty() {
                continue;
            }
            let mut saved = journal.save(&state, receipts);
            broken = saved.is_err();
            for reply in saving {
                // The first worker of a failed write receives its error; the
                // others are told that the shared write failed.
                let answer = match std::mem::replace(&mut saved, Ok(())) {
                    Ok(()) if broken => Err(Error::Conflict(
                        "an intake checkpoint written with this one failed; reload the original index".into(),
                    )),
                    Ok(()) => Ok(Vec::new()),
                    Err(error) => Err(error),
                };
                let _ = reply.send(answer);
            }
        }
    });
    let mut events = Vec::new();
    for outcome in outcomes.into_inner().unwrap() {
        events.push(outcome?);
    }
    let mut report = intake_wait(&state, clock).unwrap_or_else(
        || json!({"mode":"advance_existing","new_publications":0,"records":summary(&state)}),
    );
    report["events"] = json!(events);
    report["workers"] = json!(receivers.len());
    Ok(report)
}
/// Workers one pass may use.
const MAX_WORKERS: usize = 8;
/// Originals advanced in one pass, and originals allowed to await admission.
const MAX_PASS_ORIGINALS: usize = 25;
const MAX_PENDING_ORIGINALS: usize = 2000;
/// The receiver's draft check and merge checks each take several minutes, so
/// an accepted review is revisited at this interval instead of every pass.
const ADMISSION_RECHECK: i64 = 300;
/// Seconds one new publication is allowed to need when sizing a batch.
const NEW_DELIVERY_SECONDS: u64 = 90;

/// New deliveries for this pass: the configured count, reduced to what the
/// remaining execution budget can hold when `parallel` publications are sent
/// at once. A zero budget is one complete pass.
fn new_deliveries(
    per_pass: usize,
    budget_seconds: u64,
    elapsed: u64,
    parallel: usize,
) -> Option<usize> {
    if budget_seconds == 0 {
        return Some(per_pass);
    }
    let fit = (budget_seconds.saturating_sub(elapsed) * parallel.max(1) as u64
        / NEW_DELIVERY_SECONDS) as usize;
    (fit > 0).then(|| per_pass.min(fit))
}

fn replenishment_allowed(state: &Value, max_pending: usize) -> Result<bool> {
    let records = object(&state["records"])?;
    let ready = records.values().filter(|r| r["status"] == "ready").count();
    let pending = records
        .values()
        .filter(|r| operation_started(r) && !["ready", "attention"].contains(&s(&r["status"])))
        .count();
    Ok(ready >= 2 && pending < max_pending)
}

pub fn advance(
    root: &Path,
    limit: usize,
    budget_seconds: u64,
    max_pending: usize,
    allow_new: bool,
    new_per_pass: usize,
    workers: usize,
) -> Result<Value> {
    ensure(
        (1..=MAX_WORKERS).contains(&workers),
        "intake workers must be 1..8",
    )?;
    ensure(
        budget_seconds <= 1500,
        "intake execution budget must be <=1500 seconds",
    )?;
    ensure(
        (1..=25).contains(&new_per_pass),
        "new deliveries per pass must be 1..25",
    )?;
    let subject = configured_subject()?;
    // Check a saved provider deadline before identity verification makes any
    // receiver request. Public result reading remains a separate GET-only path.
    let saved_wait = {
        let mut github = Github::environment()?;
        let mut journal = SyncJournal::intake(Ledger::new(&mut github, "production-state")?);
        intake_wait(
            &load_original_state(&subject, &mut journal)?,
            chrono::Utc::now().timestamp(),
        )
    };
    if let Some(wait) = saved_wait {
        return Ok(wait);
    }
    let mut receiver = Publisher::environment(&subject)?;
    // One receiver client per worker; a single worker keeps the serial pass.
    let mut pool: Vec<Box<dyn Intake + Send>> = Vec::new();
    if workers > 1 {
        for _ in 0..workers {
            pool.push(Box::new(Publisher::environment(&subject)?));
        }
    }
    let began = std::time::Instant::now();
    loop {
        let mut github = Github::environment()?;
        let mut journal = SyncJournal::intake(Ledger::new(&mut github, "production-state")?);
        // A zero budget means exactly one complete pass.
        let spent = || budget_seconds > 0 && began.elapsed().as_secs() >= budget_seconds;
        let clock = chrono::Utc::now().timestamp();
        let reconnected = bindings::reconnect(root, &subject, clock, &mut journal, &mut receiver)?;
        let mut result = if pool.is_empty() {
            step_until(
                &subject,
                limit,
                root,
                clock,
                &mut journal,
                &mut receiver,
                max_pending,
                &spent,
            )?
        } else {
            step_workers(
                &subject,
                limit,
                clock,
                &mut journal,
                &mut pool,
                max_pending,
                &spent,
                &|state, key, journal, receiver| {
                    advance_one(state, key, &subject, clock, root, journal, receiver)
                },
            )?
        };
        if !reconnected.is_empty() {
            let mut events = reconnected;
            events.extend(result["events"].as_array().cloned().unwrap_or_default());
            result["events"] = json!(events);
        }
        if result["waiting_until"]
            .as_i64()
            .is_some_and(|at| at > chrono::Utc::now().timestamp())
        {
            return Ok(result);
        }
        if allow_new {
            let state = journal
                .load()?
                .ok_or_else(|| Error::Invalid("original intake ledger missing".into()))?;
            let eligible = replenishment_allowed(&state, max_pending)?;
            drop(journal);
            drop(github);
            let parallel = workers.min(super::MAX_PARALLEL_PUBLICATIONS);
            let batch = new_deliveries(
                new_per_pass,
                budget_seconds,
                began.elapsed().as_secs(),
                parallel,
            );
            let delivery = if !eligible {
                json!({"mode":"waiting_for_original_acceptance_or_capacity","remote_mutations":0})
            } else if let Some(batch) = batch {
                super::reconcile(root, batch, max_pending, workers)?
            } else {
                json!({"mode":"execution_budget_spent","remote_mutations":0})
            };
            result["mode"] = json!("advance_curated_pipeline");
            result["delivery"] = delivery;
            result
                .as_object_mut()
                .unwrap()
                .shift_remove("new_publications");
        }
        println!("{}", serde_json::to_string(&result)?);
        if began.elapsed().as_secs() >= budget_seconds {
            return Ok(result);
        }
        // Start the next pass promptly after work; wait when nothing was due.
        let idle = result["events"].as_array().is_none_or(Vec::is_empty)
            && result["delivery"]["remote_mutations"].as_u64().unwrap_or(0) == 0;
        std::thread::sleep(Duration::from_secs(
            (if idle { 30 } else { 2 })
                .min(budget_seconds.saturating_sub(began.elapsed().as_secs())),
        ));
    }
}

#[cfg(test)]
mod tests;
