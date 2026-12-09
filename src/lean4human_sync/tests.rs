use super::*;
use std::collections::VecDeque;

const SUBJECT: &str = "mathesis-machine-fixture";

#[test]
fn exact_preprint_mapping_reuses_the_existing_sender_and_holds_wrong_release_authors() {
    let (dir, mut rows) = fixtures(1);
    let f: Value = serde_json::from_str(include_str!(
        "../../tests/fixtures/preprint-preparation-input.json"
    ))
    .unwrap();
    let input: crate::preprint_source::PreparationInput =
        serde_json::from_value(f["input"].clone()).unwrap();
    let work = crate::preprint_source::work(&f["release"], &input).unwrap();
    let origin = format!("mathesis-papers/paper-{}", input.release.paper);
    let row = &mut rows[0];
    row["work"] = work["work"].clone();
    row["version"] = work["current_version"].clone();
    row["archive_sha256"] = work["source"]["sha256"].clone();
    row["identity"] = json!(format!("{origin}/direct-0"));
    row["repository"]["origin"] = json!(origin);
    row["repository"]["current"] = json!(origin);
    row["source"]["kind"] = json!("preprint");
    row["source"]["preprint"] = work["preprint"].clone();
    row["source"]["authors"] = f["release"]["authors"].clone();
    row["source"]["sha256"] = json!(input.manuscript.sha256);
    row["source"]["bytes"] = json!(input.manuscript.bytes);
    row["source"]["path"] = json!("preprints/v1/manuscript/source.md");
    row["source"]["url"] = json!(format!(
        "https://github.com/{origin}/blob/{}/preprints/v1/manuscript/source.md",
        "b".repeat(40)
    ));
    let save = |row: &mut Value| {
        let path = format!(
            "prepared-paper-targets/{}.json",
            sha(s(&row["identity"]).as_bytes())
        );
        let mut package = json!({"schema":"mathesis.prepared-paper-target-package.v1","source_utf8":f["manuscript"]});
        for field in [
            "identity",
            "work",
            "version",
            "archive_sha256",
            "repository",
            "source",
            "target",
        ] {
            package[field] = row[field].clone();
        }
        let bytes = serde_json::to_vec(&package).unwrap();
        std::fs::write(dir.path().join(&path), &bytes).unwrap();
        row["package"] = json!({"path":path,"sha256":sha(&bytes)});
    };
    save(row);
    let c = candidate(dir.path(), row).unwrap();
    let request: Value = serde_json::from_slice(&c.request).unwrap();
    assert_eq!(request["leanStatement"], row["target"]["lean"]);
    assert_eq!(
        request["targetRegistration"]["authors"],
        f["release"]["authors"]
    );
    row["source"]["authors"] = json!(["Substituted Author"]);
    save(row);
    assert!(candidate(dir.path(), row).is_err());
}

fn fixtures(n: usize) -> (tempfile::TempDir, Vec<Value>) {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("prepared-paper-targets")).unwrap();
    let mut rows = Vec::new();
    for i in 0..n {
        let source = format!("Original manuscript {i}: every natural number equals itself.");
        let lean = format!(
            "import Mathlib\n-- target {i}\ndef wishpool_target_prop : Prop := ∀ n : ℕ, n = n\n"
        );
        let mut row = json!({
            "identity":format!("mathesis-papers/fixture/direct-{i}"),"work":"fixture","version":1,
            "archive_sha256":"a".repeat(64),"repository":{"id":123,"origin":"mathesis-papers/fixture","current":"mathesis-papers/fixture","revision":"b".repeat(40),"tree":"c".repeat(40)},
            "status":"prepared","source":{"url":format!("https://github.com/mathesis-papers/fixture/blob/{}/main.tex","b".repeat(40)),
                "revision":"b".repeat(40),"path":"main.tex","sha256":sha(source.as_bytes()),"bytes":source.len(),
                "authors":["Original Author"],"locator":"Theorem 1","prior_credit":"Original Author, original paper"},
            "target":{"id":format!("direct-{i}"),"kind":"written-result","lean":lean,"sha256":sha(lean.as_bytes()),
                "environment":{"lean_toolchain":"leanprover/lean4:v4.35.0","mathlib_revision":"d".repeat(40)},
                "reading":{"en":{"title":format!("Reflexivity {i}"),"statement":"Every natural number equals itself.","motivation":"Testing exact transport.","contribution":"Preserve the statement."},
                    "zh":{"title":format!("自反性 {i}"),"statement":"每个自然数等于其自身。","motivation":"测试字节对应。","contribution":"保留原命题。"}}},
            "selection":{"priority":"start_here","dependencies":[]},"provenance":{"proposal_sha256":"e".repeat(64),"audit_sha256":"f".repeat(64)},
            "template":{"schema":"mathesis.formalization-target-template.v1","fields":{
                "definitions":"Natural numbers.","domains":"ℕ","quantifiers":"For all n.","assumptions":"n ∈ ℕ.","boundaries":"Includes zero.","nonvacuity":"Take n = 0.","prerequisites":"Equality."},
                "coverage":{},"lean_check":{"state":"passed","closed_prop_guard":true,"target_sha256":sha(lean.as_bytes())}}
        });
        let package = json!({"schema":"mathesis.prepared-paper-target-package.v1","identity":row["identity"],"work":row["work"],"version":row["version"],
            "archive_sha256":row["archive_sha256"],"repository":row["repository"],"source":row["source"],"target":row["target"],"source_utf8":source});
        let path = format!(
            "prepared-paper-targets/{}.json",
            sha(s(&row["identity"]).as_bytes())
        );
        let bytes = serde_json::to_vec(&package).unwrap();
        std::fs::write(dir.path().join(&path), &bytes).unwrap();
        row["package"] = json!({"path":path,"sha256":sha(&bytes)});
        rows.push(row);
    }
    index(dir.path(), &rows);
    (dir, rows)
}
fn index(root: &Path, rows: &[Value]) {
    write(&root.join("prepared-paper-targets-index.json"), &json!({"schema":"mathesis.prepared-paper-targets-index.v1","generated_at":"2026-12-09T12:07:45Z","targets":rows})).unwrap();
}

#[derive(Default)]
struct MemoryJournal {
    state: Option<Value>,
    files: BTreeMap<String, Vec<u8>>,
    saves: usize,
    fail_save: Option<usize>,
}
impl Journal for MemoryJournal {
    fn load(&mut self) -> Result<Option<Value>> {
        Ok(self.state.clone())
    }
    fn artifact(&mut self, path: &str) -> Result<Vec<u8>> {
        Ok(self.files[path].clone())
    }
    fn save(&mut self, state: &Value, files: BTreeMap<String, Vec<u8>>) -> Result<()> {
        self.saves += 1;
        if self.fail_save == Some(self.saves) {
            return Err(Error::Uncertain("fixture checkpoint lost".into()));
        }
        for (path, bytes) in files {
            if let Some(old) = self.files.insert(path, bytes.clone()) {
                assert_eq!(old, bytes, "immutable request/receipt changed");
            }
        }
        self.state = Some(state.clone());
        Ok(())
    }
}
struct MockReceiver {
    sources: BTreeMap<String, Value>,
    accepted: BTreeMap<String, Value>,
    calls: Vec<(String, Vec<u8>, Option<String>)>,
    replies: VecDeque<Option<u16>>,
    stage: &'static str,
    ready_ok: bool,
}
impl MockReceiver {
    fn new(rows: &[Value]) -> Self {
        Self {
            sources: rows
                .iter()
                .map(|v| (s(&v["identity"]).into(), v.clone()))
                .collect(),
            accepted: BTreeMap::new(),
            calls: vec![],
            replies: VecDeque::new(),
            stage: "provisioning",
            ready_ok: true,
        }
    }
}
impl Receiver for MockReceiver {
    fn source(&mut self, id: &str) -> Result<Option<Value>> {
        Ok(self.sources.get(id).cloned())
    }
    fn publish(&mut self, key: &str, bytes: &[u8], recover: Option<&str>) -> Result<Reply> {
        self.calls
            .push((key.into(), bytes.to_vec(), recover.map(str::to_owned)));
        let content: Value = serde_json::from_slice(bytes)?;
        let n = self.accepted.len() + 1;
        let receipt=self.accepted.entry(key.into()).or_insert_with(||json!({
            "id":format!("{n:024x}"),"problemId":format!("L4H-20261209-120000-{n:04X}-Reflexivity"),
            "publishedBy":SUBJECT,"content":content,"stage":self.stage,
            "repository":{"id":format!("{n}"),"url":format!("https://github.com/lean4human/L4H-20261209-120000-{n:04X}-Reflexivity")},
            "provisioning":{"step":"awaiting_target","errorCode":null,"httpStatus":null,"requestId":null}
        }));
        receipt["stage"] = json!(self.stage);
        match self.replies.pop_front().unwrap_or(Some(200)) {
            None => Err(Error::Uncertain(
                "fixture response lost after acceptance".into(),
            )),
            Some(status) => Ok(Reply {
                status,
                bytes: serde_json::to_vec(receipt)?,
                retry_at: Some(10000),
            }),
        }
    }
    fn ready(&mut self, receipt: &Value, c: &Candidate) -> Result<Value> {
        ensure(self.ready_ok, "fixture environment mismatch")?;
        Ok(
            json!({"problemId":receipt["problemId"],"target_sha256":c.target_sha256,"environment":c.environment}),
        )
    }
}
fn run(root: &Path, clock: i64, j: &mut MemoryJournal, r: &mut MockReceiver) -> Value {
    reconcile_with(root, SUBJECT, 1, 10, clock, j, r).unwrap()
}

#[test]
fn maps_original_bytes_authors_kind_and_statement_limits_without_models() {
    let (dir, rows) = fixtures(1);
    let inv = inventory(dir.path()).unwrap();
    assert_eq!(inv.report["locally_publishable"], 1);
    let c = &inv.candidates[s(&rows[0]["identity"])];
    let request: Value = serde_json::from_slice(&c.request).unwrap();
    assert_eq!(request["leanStatement"], rows[0]["target"]["lean"]);
    assert_eq!(
        request["targetRegistration"]["authors"],
        rows[0]["source"]["authors"]
    );
    assert_eq!(request["targetRegistration"]["kind"], "written-result");
    assert!(s(&request["source"]).contains(s(&rows[0]["source"]["sha256"])));
    assert!(!request.as_object().unwrap().contains_key("audit"));
    assert_eq!(uuid(&sha(b"fixed")), uuid(&sha(b"fixed")));
}
#[test]
fn bad_package_is_isolated_pending_and_reference_entries_are_not_published() {
    let (dir, mut rows) = fixtures(4);
    rows[0]["template"]["lean_check"]["state"] = json!("pending");
    rows[1]["template"]["coverage"]["comparison"] = json!({"relation":"covered"});
    std::fs::write(dir.path().join(s(&rows[2]["package"]["path"])), b"tampered").unwrap();
    index(dir.path(), &rows);
    let report = plan(dir.path()).unwrap();
    assert_eq!(report["total"], 4);
    assert_eq!(report["locally_publishable"], 1);
    let mut j = MemoryJournal::default();
    let mut r = MockReceiver::new(&rows);
    run(dir.path(), 1000, &mut j, &mut r);
    assert_eq!(r.calls.len(), 1);
}
#[test]
fn unknown_acceptance_replays_the_same_key_and_exact_request() {
    let (dir, rows) = fixtures(1);
    let mut j = MemoryJournal::default();
    let mut r = MockReceiver::new(&rows);
    r.replies.push_back(None);
    run(dir.path(), 1000, &mut j, &mut r);
    assert_eq!(r.accepted.len(), 1);
    run(dir.path(), 5000, &mut j, &mut r);
    assert_eq!(r.accepted.len(), 1);
    assert_eq!(r.calls[0], r.calls[1]);
    assert_eq!(
        j.state.unwrap()["records"]
            .as_object()
            .unwrap()
            .values()
            .next()
            .unwrap()["status"],
        "accepted"
    );
}
#[test]
fn runner_loss_after_receiver_acceptance_keeps_original_publication() {
    let (dir, rows) = fixtures(1);
    let mut j = MemoryJournal {
        fail_save: Some(3),
        ..Default::default()
    };
    let mut r = MockReceiver::new(&rows);
    assert!(reconcile_with(dir.path(), SUBJECT, 1, 10, 1000, &mut j, &mut r).is_err());
    assert_eq!(r.accepted.len(), 1);
    j.fail_save = None;
    run(dir.path(), 5000, &mut j, &mut r);
    assert_eq!(r.calls[0], r.calls[1]);
    assert_eq!(r.accepted.len(), 1);
}
#[test]
fn changed_or_withdrawn_sources_hold_original_without_replacement_or_deletion() {
    let (dir, mut rows) = fixtures(1);
    let mut j = MemoryJournal::default();
    let mut r = MockReceiver::new(&rows);
    run(dir.path(), 1000, &mut j, &mut r);
    rows[0]["template"]["lean_check"]["state"] = json!("pending");
    index(dir.path(), &rows);
    let report = run(dir.path(), 5000, &mut j, &mut r);
    assert_eq!(report["records"]["source_holds"], 1);
    assert_eq!(r.calls.len(), 1);
    index(dir.path(), &[]);
    run(dir.path(), 9000, &mut j, &mut r);
    assert_eq!(r.calls.len(), 1);
    assert_eq!(r.accepted.len(), 1);
}
#[test]
fn stale_live_snapshot_does_not_trigger_publication() {
    let (dir, rows) = fixtures(1);
    let mut j = MemoryJournal::default();
    let mut r = MockReceiver::new(&rows);
    r.sources.clear();
    let report = run(dir.path(), 1000, &mut j, &mut r);
    assert_eq!(report["remote_mutations"], 0);
    assert!(r.calls.is_empty());
    r.sources
        .insert(s(&rows[0]["identity"]).into(), rows[0].clone());
    run(dir.path(), 5000, &mut j, &mut r);
    assert_eq!(r.accepted.len(), 1);
}
#[test]
fn partial_503_saves_assigned_identity_and_honors_reset_before_recovery() {
    let (dir, rows) = fixtures(1);
    let mut j = MemoryJournal::default();
    let mut r = MockReceiver::new(&rows);
    r.stage = "failed";
    r.replies.push_back(Some(503));
    run(dir.path(), 1000, &mut j, &mut r);
    assert!(j.state.as_ref().unwrap()["records"]
        .as_object()
        .unwrap()
        .values()
        .next()
        .unwrap()["remote"]["id"]
        .is_string());
    run(dir.path(), 9000, &mut j, &mut r);
    assert_eq!(r.calls.len(), 1);
    r.stage = "provisioning";
    run(dir.path(), 10000, &mut j, &mut r);
    assert_eq!(r.accepted.len(), 1);
    assert_eq!(r.calls[1].2.as_deref(), Some("000000000000000000000001"));
}
#[test]
fn pending_receipt_does_not_starve_new_targets_and_in_flight_capacity_is_bounded() {
    let (dir, rows) = fixtures(3);
    let mut j = MemoryJournal::default();
    let mut r = MockReceiver::new(&rows);
    run(dir.path(), 1000, &mut j, &mut r);
    run(dir.path(), 5000, &mut j, &mut r);
    assert_eq!(r.accepted.len(), 2);
    reconcile_with(dir.path(), SUBJECT, 25, 2, 9000, &mut j, &mut r).unwrap();
    assert_eq!(r.accepted.len(), 2);
}
#[test]
fn ready_requires_independent_public_target_and_environment_readback() {
    let (dir, rows) = fixtures(1);
    let mut j = MemoryJournal::default();
    let mut r = MockReceiver::new(&rows);
    r.stage = "ready";
    r.ready_ok = false;
    let report = run(dir.path(), 1000, &mut j, &mut r);
    assert_eq!(
        report["records"]["status_counts"]["awaiting_public_readback"],
        1
    );
    r.ready_ok = true;
    let report = run(dir.path(), 5000, &mut j, &mut r);
    assert_eq!(report["records"]["status_counts"]["ready"], 1);
}
#[test]
fn caller_rotation_and_duplicate_inventory_fail_before_any_effect() {
    let (dir, mut rows) = fixtures(1);
    let mut j = MemoryJournal::default();
    let mut r = MockReceiver::new(&rows);
    run(dir.path(), 1000, &mut j, &mut r);
    assert!(reconcile_with(dir.path(), "different-subject", 1, 10, 5000, &mut j, &mut r).is_err());
    assert_eq!(r.calls.len(), 1);
    rows.push(rows[0].clone());
    index(dir.path(), &rows);
    assert!(plan(dir.path()).is_err());
}

#[test]
fn actual_git_ledger_fences_concurrent_senders_and_preserves_immutable_requests() {
    use crate::github::ledger_tests::Git;
    let original = BTreeMap::from([(
        "jobs/other.json".to_owned(),
        b"original unrelated job".to_vec(),
    )]);
    let mut api = Git::new(&original);
    let mut peer = api.peer();
    let mut first = Ledger::new(&mut api, "production-state").unwrap();
    let mut second = Ledger::new(&mut peer, "production-state").unwrap();
    assert!(Journal::load(&mut first).unwrap().is_none());
    assert!(Journal::load(&mut second).unwrap().is_none());
    let state = json!({"schema":SCHEMA,"destination":DESTINATION,"subject":SUBJECT,"records":{}});
    let path = request_path(&sha(b"identity"));
    Journal::save(
        &mut first,
        &state,
        BTreeMap::from([(path.clone(), b"exact original request".to_vec())]),
    )
    .unwrap();
    assert!(Journal::save(&mut second, &state, BTreeMap::new()).is_err());
    assert!(Journal::save(
        &mut first,
        &state,
        BTreeMap::from([(path, b"replacement".to_vec())])
    )
    .is_err());
    assert!(Journal::save(
        &mut first,
        &state,
        BTreeMap::from([("jobs/other.json".into(), b"changed".to_vec())])
    )
    .is_err());
    drop(first);
    drop(second);
    let files = api.objects.lock().unwrap().files();
    assert_eq!(files["jobs/other.json"], original["jobs/other.json"]);
}

#[test]
fn a_new_valid_source_revision_does_not_create_another_topic() {
    let (dir, mut rows) = fixtures(1);
    let mut j = MemoryJournal::default();
    let mut r = MockReceiver::new(&rows);
    run(dir.path(), 1000, &mut j, &mut r);
    rows[0]["target"]["reading"]["en"]["title"] = json!("Revised source title");
    let path = dir.path().join(s(&rows[0]["package"]["path"]));
    let mut package = read(&path).unwrap();
    package["target"] = rows[0]["target"].clone();
    let bytes = serde_json::to_vec(&package).unwrap();
    std::fs::write(path, &bytes).unwrap();
    rows[0]["package"]["sha256"] = json!(sha(&bytes));
    index(dir.path(), &rows);
    assert_eq!(plan(dir.path()).unwrap()["locally_publishable"], 1);
    let report = run(dir.path(), 5000, &mut j, &mut r);
    assert_eq!(report["records"]["source_holds"], 1);
    assert_eq!(r.calls.len(), 1);
    assert_eq!(r.accepted.len(), 1);
}

#[test]
fn altered_saved_key_and_receiver_identity_are_never_accepted_as_retries() {
    let (dir, rows) = fixtures(1);
    let mut j = MemoryJournal::default();
    let mut r = MockReceiver::new(&rows);
    run(dir.path(), 1000, &mut j, &mut r);
    let publication = r.accepted.values_mut().next().unwrap();
    publication["id"] = json!("f".repeat(24));
    let report = run(dir.path(), 5000, &mut j, &mut r);
    assert_eq!(report["records"]["status_counts"]["attention"], 1);
    let record = j.state.as_mut().unwrap()["records"]
        .as_object_mut()
        .unwrap()
        .values_mut()
        .next()
        .unwrap();
    record["idempotencyKey"] = json!("00000000-0000-8000-8000-000000000000");
    assert!(reconcile_with(dir.path(), SUBJECT, 1, 10, 9000, &mut j, &mut r).is_err());
    assert_eq!(r.accepted.len(), 1);
}

#[test]
fn api_timestamp_serialization_is_equivalent_while_source_and_target_bytes_stay_exact() {
    let (_, mut rows) = fixtures(1);
    let local = &mut rows[0];
    local["template"]["coverage"]["comparison"] =
        json!({"checked_at":"2026-12-06T18:15:18.926975911+00:00"});
    local["template"]["lean_check"]["checked_at"] = json!("2026-12-07T01:00:00+08:00");
    let mut api = local.clone();
    api["template"]["coverage"]["comparison"]["checked_at"] =
        json!("2026-12-06T18:15:18.926975911Z");
    api["template"]["lean_check"]["checked_at"] = json!("2026-12-06T17:00:00Z");
    assert_eq!(
        entry_fingerprint(local).unwrap(),
        entry_fingerprint(&api).unwrap()
    );
    api["target"]["lean"] = json!(format!("{}\n", s(&local["target"]["lean"])));
    assert_ne!(
        entry_fingerprint(local).unwrap(),
        entry_fingerprint(&api).unwrap()
    );
    api = local.clone();
    api["source"]["sha256"] = json!("0".repeat(64));
    assert_ne!(
        entry_fingerprint(local).unwrap(),
        entry_fingerprint(&api).unwrap()
    );
}

#[test]
fn a_prepared_record_without_an_http_attempt_still_requires_a_free_capacity_slot() {
    let (dir, rows) = fixtures(2);
    let mut j = MemoryJournal::default();
    let mut r = MockReceiver::new(&rows);
    let first = s(&rows[0]["identity"]).to_owned();
    r.sources.remove(&first);
    reconcile_with(dir.path(), SUBJECT, 1, 1, 1000, &mut j, &mut r).unwrap();
    assert!(r.calls.is_empty());
    reconcile_with(dir.path(), SUBJECT, 1, 1, 2000, &mut j, &mut r).unwrap();
    assert_eq!(r.accepted.len(), 1);
    r.sources.insert(first, rows[0].clone());
    reconcile_with(dir.path(), SUBJECT, 25, 1, 6000, &mut j, &mut r).unwrap();
    assert_eq!(r.accepted.len(), 1);
}
