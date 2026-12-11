//! Inline participation metadata surrounds the frozen business request. It does
//! not reauthor its source review, source bytes, target or idempotency key.
use super::*;

pub(super) const CONFIG: &str = "MATHESIS_LEAN4HUMAN_AGENT_DISCLOSURE";

pub(super) fn configuration(raw: &str) -> Result<Value> {
    ensure(
        raw.len() <= 32768,
        "agent disclosure configuration too large",
    )?;
    let value: Value = serde_json::from_str(raw)?;
    let object = object(&value)?;
    ensure(object.len() == 1, "agent disclosure accepts only agents")?;
    let agents = value["agents"]
        .as_array()
        .filter(|rows| (1..=32).contains(&rows.len()))
        .ok_or_else(|| Error::Invalid("agent disclosure requires 1..32 participants".into()))?;
    for agent in agents {
        ensure(object_len(agent) == 3, "invalid agent disclosure fields")?;
        for (name, limit) in [("tool", 32), ("model", 64), ("role", 80)] {
            let text = agent[name].as_str().unwrap_or_default();
            ensure(
                !text.trim().is_empty()
                    && text.chars().count() <= limit
                    && !text.chars().any(char::is_control),
                format!("agent disclosure requires a valid {name}"),
            )?;
        }
        ensure(
            !matches!(
                s(&agent["model"]).trim().to_lowercase().as_str(),
                "unknown"
                    | "unknow"
                    | "未知"
                    | "未知模型"
                    | "不详"
                    | "unknown model"
                    | "model unknown"
                    | "n/a"
                    | "na"
                    | "none"
                    | "null"
                    | "unspecified"
                    | "unavailable"
                    | "auto"
                    | "default"
                    | "tbd"
                    | "?"
                    | "-"
            ),
            "agent disclosure requires the confirmed actual model",
        )?;
    }
    Ok(value)
}

fn object_len(value: &Value) -> usize {
    value.as_object().map_or(0, |map| map.len())
}

pub(super) fn wire(body: Option<&[u8]>, roster: &Value) -> Result<(Vec<u8>, Value)> {
    let original: Value = match body {
        Some(bytes) => serde_json::from_slice(bytes)?,
        None => json!({}),
    };
    // Send a stable business member order so the receiver's removal of the
    // metadata yields the same compact JSON with or without preserve_order.
    let original = sorted(&original);
    let mut envelope = original.clone();
    let map = envelope
        .as_object_mut()
        .ok_or_else(|| Error::Invalid("agent submission requires a JSON object".into()))?;
    ensure(
        !map.contains_key("agentDisclosure"),
        "frozen business request already contains agent disclosure",
    )?;
    map.insert("agentDisclosure".into(), roster.clone());
    let bytes = serde_json::to_vec(&sorted(&envelope))?;
    ensure(
        bytes.len() <= MAX_REQUEST + 65536,
        "agent submission too large",
    )?;
    Ok((bytes, original))
}

pub(super) fn start(
    method: &str,
    path: &str,
    roster: &Value,
    business: &Value,
    wire: &[u8],
    response: &[u8],
    status: u16,
    id: Option<&str>,
) -> Value {
    let response_value: Value = serde_json::from_slice(response).unwrap_or(Value::Null);
    let object_id = (200..300)
        .contains(&status)
        .then(|| {
            [
                "/id",
                "/assignmentId",
                "/paperId",
                "/problemId",
                "/thread/id",
                "/comment/id",
                "/problem/id",
                "/submission/id",
            ]
            .into_iter()
            .find_map(|pointer| response_value.pointer(pointer).and_then(Value::as_str))
        })
        .flatten();
    json!({"schema":"mathesis.lean4human-agent-disclosure.v1","method":method,"path":path,
        "agentDisclosure":roster,"businessRequestSha256":sha(&serde_json::to_vec(business).expect("JSON")),
        "wireRequestSha256":sha(wire),"businessResponseSha256":sha(response),"businessHttpStatus":status,
        "businessObjectId":object_id,"id":id,"verified":false,"error":"agent_disclosure_readback_pending"})
}

pub(super) fn receipt_id(observation: &Value) -> Option<&str> {
    let id = s(&observation["id"]);
    matches(
        r"^[a-f0-9]{8}-[a-f0-9]{4}-4[a-f0-9]{3}-[89ab][a-f0-9]{3}-[a-f0-9]{12}$",
        id,
    )
    .then_some(id)
}

/// A business request the receiver did not accept and for which it issued no
/// receipt; its HTTP 500 `internal_error` carries none. Nothing exists to read
/// back. The observation stays as evidence, and the business request itself is
/// offered again and brings its own observation.
fn unreceipted(observation: &Value) -> bool {
    receipt_id(observation).is_none()
        && !observation["businessHttpStatus"]
            .as_u64()
            .is_some_and(|status| (200..300).contains(&status))
}

pub(super) fn readback(observation: &mut Value, status: u16, bytes: &[u8]) {
    observation["readback"] = json!({"httpStatus":status,"bodySha256":sha(bytes),"bodyBase64":URL_SAFE_NO_PAD.encode(bytes)});
    let value: Value = serde_json::from_slice(bytes).unwrap_or(Value::Null);
    let business_status = observation["businessHttpStatus"].as_u64().unwrap_or(0);
    let expected = if (200..300).contains(&business_status) {
        "accepted"
    } else {
        "failed"
    };
    let verified = status == 200
        && receipt_id(observation).is_some()
        && value["id"] == observation["id"]
        && value["agents"] == observation["agentDisclosure"]["agents"]
        && value["reference"] == observation["path"]
        && value["requestDigest"] == observation["businessRequestSha256"]
        && value["responseDigest"] == observation["businessResponseSha256"]
        && value["httpStatus"] == observation["businessHttpStatus"]
        && value["outcome"] == expected
        && (!observation["businessObjectId"].is_string()
            || value["objectId"] == observation["businessObjectId"]);
    observation["verified"] = json!(verified);
    observation["error"] = if verified {
        Value::Null
    } else {
        json!("agent_disclosure_receipt_unconfirmed")
    };
}

pub(super) fn confirmed(reply: &Reply) -> bool {
    // Historical saved responses and the nonmutating readers predate disclosure.
    reply
        .disclosure
        .as_ref()
        .is_none_or(|value| value["verified"] == true)
}

pub(super) fn defer(
    state: &mut Value,
    key: &str,
    clock: i64,
    reply: &Reply,
    journal: &mut dyn Journal,
) -> Result<Option<Value>> {
    if confirmed(reply) {
        return Ok(None);
    }
    let record = &mut state["records"][key];
    record["sourceReview"]["stage"] = json!("agent_disclosure_readback_wait");
    record["sourceReview"]["nextAttemptAt"] = json!(clock + 300);
    let event = json!({"id":record["remote"]["id"],"stage":"agent_disclosure_readback_wait"});
    journal.save(state, BTreeMap::new())?;
    Ok(Some(event))
}

pub(super) fn capture(
    record: &mut Value,
    observation: &Value,
    files: &mut BTreeMap<String, Vec<u8>>,
) {
    let bytes = packed(observation);
    let path = format!("lean4human-sync/receipts/{}.json", sha(&bytes));
    record["agentDisclosurePath"] = json!(path);
    record["agentDisclosureState"] = json!(if observation["verified"] == true {
        "verified"
    } else if unreceipted(observation) {
        "unreceipted"
    } else {
        "pending"
    });
    if !record["agentDisclosurePaths"].is_array() {
        record["agentDisclosurePaths"] = json!([]);
    }
    let history = record["agentDisclosurePaths"].as_array_mut().unwrap();
    if !history.contains(&json!(path)) {
        history.push(json!(path));
    }
    files.insert(path, bytes);
}

pub(super) fn wait(
    state: &mut Value,
    key: &str,
    clock: i64,
    journal: &mut dyn Journal,
    receiver: &mut dyn Receiver,
) -> Result<bool> {
    if state["records"][key]["agentDisclosureState"] == "verified" {
        return Ok(false);
    }
    let path = s(&state["records"][key]["agentDisclosurePath"]);
    if path.is_empty() {
        return Ok(false);
    }
    ensure(
        matches(r"^lean4human-sync/receipts/[a-f0-9]{64}\.json$", path),
        "invalid disclosure evidence path",
    )?;
    let bytes = journal.artifact(path)?;
    ensure(
        path.ends_with(&format!("{}.json", sha(&bytes))),
        "agent disclosure evidence digest differs",
    )?;
    let mut observation: Value = serde_json::from_slice(&bytes)?;
    if observation["verified"] == true {
        return Ok(false);
    }
    if unreceipted(&observation) {
        if state["records"][key]["agentDisclosureState"] != "unreceipted" {
            state["records"][key]["agentDisclosureState"] = json!("unreceipted");
            journal.save(state, BTreeMap::new())?;
        }
        return Ok(false);
    }
    match receiver.disclosure(&observation) {
        Ok(updated) => observation = updated,
        Err(error) => observation["error"] = json!(error.to_string()),
    }
    let waiting = observation["verified"] != true;
    let record = &mut state["records"][key];
    let mut files = BTreeMap::new();
    capture(record, &observation, &mut files);
    if waiting {
        record["sourceReview"]["stage"] = json!("agent_disclosure_readback_wait");
        record["sourceReview"]["nextAttemptAt"] = json!(clock + 300);
    }
    journal.save(state, files)?;
    Ok(waiting)
}

#[cfg(test)]
mod tests {
    use super::*;
    const ID: &str = "01234567-89ab-4cde-8fab-0123456789ab";
    fn roster() -> Value {
        json!({"agents":[{"tool":"Codex","model":"fixture-model","role":"Forward existing reviewed source material."}]})
    }
    fn observation() -> Value {
        let business = json!({"sourceRevision":"a".repeat(40),"targetDigest":"b".repeat(64)});
        start(
            "POST",
            "/api/v1/admin/problems/original/review",
            &roster(),
            &business,
            b"wire",
            br#"{"id":"original"}"#,
            200,
            Some(ID),
        )
    }
    fn receipt(observation: &Value) -> Value {
        json!({"id":observation["id"],"agents":observation["agentDisclosure"]["agents"],
            "reference":observation["path"],"httpStatus":observation["businessHttpStatus"],"outcome":"accepted",
            "objectId":observation["businessObjectId"],"requestDigest":observation["businessRequestSha256"],
            "responseDigest":observation["businessResponseSha256"]})
    }
    #[test]
    fn only_explicit_complete_runtime_rosters_and_object_business_payloads_can_be_sent() {
        assert!(configuration(&roster().to_string()).is_ok());
        for model in [
            "unknown",
            "unknow",
            "未知",
            "auto",
            "default",
            "",
            "unavailable",
        ] {
            let mut value = roster();
            value["agents"][0]["model"] = json!(model);
            assert!(configuration(&value.to_string()).is_err());
        }
        let mut incomplete = roster();
        incomplete["agents"][0]
            .as_object_mut()
            .unwrap()
            .remove("role");
        assert!(configuration(&incomplete.to_string()).is_err());
        assert!(configuration("{\"agents\":[]}").is_err());
        let original =
            r#"{ "z":"import Mathlib\n", "a":{"source":"原文", "target":"frozen"} }"#.as_bytes();
        let before = original.to_vec();
        let (bytes, business) = wire(Some(original), &roster()).unwrap();
        let mut received: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(
            received.as_object_mut().unwrap().remove("agentDisclosure"),
            Some(roster())
        );
        assert_eq!(received, serde_json::from_slice::<Value>(original).unwrap());
        assert_eq!(
            serde_json::to_vec(&received).unwrap(),
            serde_json::to_vec(&business).unwrap()
        );
        assert_eq!(original, &before[..]);
        let (bytes, business) = wire(None, &roster()).unwrap();
        assert_eq!(business, json!({}));
        assert_eq!(
            serde_json::from_slice::<Value>(&bytes)
                .unwrap()
                .as_object()
                .unwrap()
                .len(),
            1
        );
        assert!(wire(Some(b"[]"), &roster()).is_err());
        assert!(wire(Some(b"{\"agentDisclosure\":{}}"), &roster()).is_err());
    }
    #[test]
    fn receipt_binds_participants_operation_bytes_status_outcome_and_object() {
        let original = observation();
        let valid = receipt(&original);
        let mut checked = original.clone();
        readback(&mut checked, 200, &packed(&valid));
        assert_eq!(checked["verified"], true);
        for key in [
            "id",
            "agents",
            "reference",
            "httpStatus",
            "outcome",
            "objectId",
            "requestDigest",
            "responseDigest",
        ] {
            let mut wrong = valid.clone();
            wrong[key] = json!("different");
            let mut checked = original.clone();
            readback(&mut checked, 200, &packed(&wrong));
            assert_eq!(checked["verified"], false, "must bind {key}");
        }
        let mut checked = original.clone();
        readback(&mut checked, 404, b"not found");
        assert_eq!(checked["verified"], false);
        let failed = start(
            "POST",
            "/original",
            &roster(),
            &json!({}),
            b"wire",
            b"error",
            503,
            Some(ID),
        );
        let mut result = receipt(&failed);
        result["outcome"] = json!("failed");
        let mut checked = failed.clone();
        readback(&mut checked, 200, &packed(&result));
        assert_eq!(
            checked["verified"], true,
            "a verified failed operation is not a business success"
        );
        assert_eq!(checked["businessHttpStatus"], 503);
    }
    #[derive(Default)]
    struct Memory {
        state: Value,
        files: BTreeMap<String, Vec<u8>>,
        reads: usize,
    }
    impl Journal for Memory {
        fn load(&mut self) -> Result<Option<Value>> {
            Ok(Some(self.state.clone()))
        }
        fn artifact(&mut self, path: &str) -> Result<Vec<u8>> {
            self.reads += 1;
            Ok(self.files[path].clone())
        }
        fn save(&mut self, state: &Value, files: BTreeMap<String, Vec<u8>>) -> Result<()> {
            self.state = state.clone();
            self.files.extend(files);
            Ok(())
        }
    }
    struct ReadOnly {
        status: u16,
        reads: usize,
    }
    impl Receiver for ReadOnly {
        fn source(&mut self, _: &str) -> Result<Option<Value>> {
            panic!("no source read")
        }
        fn publish(&mut self, _: &str, _: &[u8], _: Option<&str>) -> Result<Reply> {
            panic!("must not replay the business POST")
        }
        fn ready(&mut self, _: &Value, _: &Candidate) -> Result<Value> {
            panic!("no public acceptance before disclosure readback")
        }
        fn disclosure(&mut self, observation: &Value) -> Result<Value> {
            self.reads += 1;
            let mut updated = observation.clone();
            readback(&mut updated, self.status, &packed(&receipt(observation)));
            Ok(updated)
        }
    }
    #[test]
    fn a_refused_request_without_a_receipt_does_not_wait_for_a_readback() {
        // The receiver answered HTTP 500 internal_error and issued no receipt.
        let mut failed = observation();
        failed["id"] = Value::Null;
        failed["businessHttpStatus"] = json!(500);
        let mut journal = Memory::default();
        let mut reader = ReadOnly {
            status: 200,
            reads: 0,
        };
        // A record saved before this rule holds that observation as pending.
        let mut state = json!({"records":{"key":{"remote":{"id":"original"}}}});
        capture(&mut state["records"]["key"], &failed, &mut journal.files);
        assert_eq!(
            state["records"]["key"]["agentDisclosureState"],
            "unreceipted"
        );
        state["records"]["key"]["agentDisclosureState"] = json!("pending");
        let evidence = journal.files.clone();
        assert!(!wait(&mut state, "key", 100, &mut journal, &mut reader).unwrap());
        assert_eq!(
            state["records"]["key"]["agentDisclosureState"],
            "unreceipted"
        );
        assert!(state["records"]["key"]["sourceReview"]["stage"].is_null());
        assert!(!wait(&mut state, "key", 101, &mut journal, &mut reader).unwrap());
        assert_eq!(reader.reads, 0);
        assert_eq!(journal.files, evidence);
        // An accepted request without a receipt still waits: its disclosure is owed.
        let mut accepted = failed.clone();
        accepted["businessHttpStatus"] = json!(200);
        let mut state = json!({"records":{"key":{"remote":{"id":"original"}}}});
        capture(&mut state["records"]["key"], &accepted, &mut journal.files);
        assert_eq!(state["records"]["key"]["agentDisclosureState"], "pending");
        assert!(wait(&mut state, "key", 100, &mut journal, &mut reader).unwrap());
    }

    #[test]
    fn pending_disclosure_retries_only_its_get_and_retains_immutable_attempts() {
        let mut state = json!({"records":{"key":{"remote":{"id":"original"}}}});
        let mut journal = Memory::default();
        capture(
            &mut state["records"]["key"],
            &observation(),
            &mut journal.files,
        );
        let originals = journal.files.clone();
        let mut reader = ReadOnly {
            status: 503,
            reads: 0,
        };
        assert!(wait(&mut state, "key", 100, &mut journal, &mut reader).unwrap());
        assert_eq!(
            state["records"]["key"]["sourceReview"]["nextAttemptAt"],
            400
        );
        assert_eq!(state["records"]["key"]["agentDisclosureState"], "pending");
        reader.status = 200;
        assert!(!wait(&mut state, "key", 400, &mut journal, &mut reader).unwrap());
        assert_eq!(state["records"]["key"]["agentDisclosureState"], "verified");
        assert!(!wait(&mut state, "key", 401, &mut journal, &mut reader).unwrap());
        assert_eq!(reader.reads, 2);
        assert_eq!(
            journal.reads, 2,
            "a confirmed checkpoint does not spend another private Git read"
        );
        for (path, bytes) in originals {
            assert_eq!(journal.files[&path], bytes);
        }
    }
}
