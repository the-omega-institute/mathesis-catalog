//! Resolve an existing durable sending intent from an explicitly identified
//! management GET. This never creates a publication or invents a lost POST reply.
use super::*;

pub(super) fn reconnect(
    root: &Path,
    subject: &str,
    clock: i64,
    journal: &mut dyn Journal,
    receiver: &mut dyn Intake,
) -> Result<Vec<Value>> {
    let path = root.join("lean4human-original-bindings.json");
    if !path.try_exists()? {
        return Ok(vec![]);
    }
    let document: Value = serde_json::from_slice(&read_cap(&path, 256 * 1024)?)?;
    ensure(
        document["schema"] == "mathesis.lean4human-original-bindings.v1",
        "invalid original binding schema",
    )?;
    let entries = document["entries"]
        .as_array()
        .filter(|rows| rows.len() <= 100)
        .ok_or_else(|| Error::Invalid("original bindings exceed the bounded inventory".into()))?;
    let mut identities = BTreeSet::new();
    let mut ids = BTreeSet::new();
    for entry in entries {
        let identity = checked_text(&entry["identity"], 2048)?;
        hash(&entry["request_sha256"])?;
        hash(&entry["package_sha256"])?;
        ensure(
            identities.insert(identity)
                && ids.insert(checked_text(&entry["publication_id"], 24)?)
                && matches(r"^[a-f0-9]{24}$", s(&entry["publication_id"]))
                && matches(r"^[0-9]{1,24}$", s(&entry["repository_id"]))
                && s(&entry["problem_id"]).starts_with("L4H-"),
            "invalid or duplicate original binding",
        )?;
    }
    let mut state = load_original_state(subject, journal)?;
    if intake_wait(&state, clock).is_some() {
        return Ok(vec![]);
    }
    let mut events = Vec::new();
    for entry in entries {
        let key = sha(s(&entry["identity"]).as_bytes());
        ensure(
            !object(&state["records"])?.iter().any(|(other, record)| {
                other != &key && record["remote"]["id"] == entry["publication_id"]
            }),
            "original binding publication is already assigned to another intent",
        )?;
        let original = &state["records"][&key];
        ensure(
            !original.is_null()
                && original["requestSha256"] == entry["request_sha256"]
                && original["packageSha256"] == entry["package_sha256"],
            "original binding differs from the durable request/package",
        )?;
        if original["remote"]["id"].is_string() {
            ensure(
                original["remote"]["id"] == entry["publication_id"]
                    && original["remote"]["problemId"] == entry["problem_id"]
                    && original["remote"]["repositoryId"] == entry["repository_id"],
                "original binding conflicts with a confirmed publication",
            )?;
            continue;
        }
        ensure(
            ["sending", "retry"].contains(&s(&original["status"]))
                && original["attempts"].as_u64().unwrap_or(0) > 0
                && original["remote"].is_null(),
            "original binding requires a previously attempted unresolved intent",
        )?;
        if original["nextAttemptAt"].as_i64().unwrap_or(0) > clock {
            continue;
        }
        let (candidate, _) = candidate(original, &key, journal)?;
        let reply = receiver.publication(s(&entry["publication_id"]))?;
        let path = format!("lean4human-sync/receipts/{}.json", sha(&reply.bytes));
        state["records"][&key]["originalResolution"] = json!({"evidence_kind":"receiver_management_read",
            "publicationId":entry["publication_id"],"httpStatus":reply.status,"responsePath":path,"observedAt":clock,"verified":false});
        journal.save(
            &state,
            BTreeMap::from([(path.clone(), reply.bytes.clone())]),
        )?;
        ensure(
            reply.status == 200,
            "original binding management read failed; inspect retained response",
        )?;
        let receipt: Value = serde_json::from_slice(&reply.bytes)?;
        ensure(
            receipt["id"] == entry["publication_id"]
                && receipt["problemId"] == entry["problem_id"]
                && receipt["repository"]["id"] == entry["repository_id"],
            "original binding receiver coordinates differ",
        )?;
        let mut bound = state["records"][&key].clone();
        bound
            .as_object_mut()
            .expect("ledger record")
            .remove("remote");
        ensure(
            observe(&mut bound, &reply, &candidate, subject)?,
            "original binding has no exact owned publication",
        )?;
        bound["publicationReceiptPath"] = json!(path);
        bound["receiptPath"] = json!(path);
        bound["httpStatus"] = json!(200);
        bound["lastError"] = Value::Null;
        bound["originalResolution"]["verified"] = json!(true);
        state["records"][&key] = bound;
        journal.save(&state, BTreeMap::new())?;
        events.push(json!({"identity":entry["identity"],"id":entry["publication_id"],"stage":"original_publication_reconnected","receiver_mutations":0}));
    }
    Ok(events)
}
