use super::*;
use std::collections::{BTreeSet, VecDeque};

#[path = "citation_tests.rs"]
mod citation_tests;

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
    let c = fixture_candidate(dir.path(), row).unwrap();
    let request: Value = serde_json::from_slice(&c.request).unwrap();
    assert_eq!(request["leanStatement"], row["target"]["lean"]);
    assert_eq!(
        request["targetRegistration"]["authors"],
        f["release"]["authors"]
    );
    row["source"]["authors"] = json!(["Substituted Author"]);
    save(row);
    assert!(fixture_candidate(dir.path(), row).is_err());
}

fn fixture_candidate(root: &Path, row: &Value) -> Result<Candidate> {
    candidate(
        root,
        row,
        &editorial::works(root)?,
        &editorial::titles(root)?,
    )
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
                "reading":{"en":{"title":format!("Reflexivity {i}"),"statement":"Every natural number equals itself.","credit":"Original Author proved this result.","motivation":"Testing exact transport.","contribution":"Preserve the statement."},
                    "zh":{"title":format!("自反性 {i}"),"statement":"每个自然数等于其自身。","motivation":"测试字节对应。","contribution":"保留原命题。"}}},
            "selection":{"priority":"start_here","dependencies":[]},"provenance":{"proposal_sha256":"e".repeat(64),"audit_sha256":"f".repeat(64)},
            "template":{"schema":"mathesis.formalization-target-template.v1","role":"main_result","status":"awaiting_formalization","fields":{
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
    write(&dir.path().join("works.json"), &json!({"works":[{"work":"fixture","current_version":1,"source":{"sha256":"a".repeat(64)},"title":"Equality on natural numbers","published_on":"2026-11-04T00:00:00Z","authors":[{"name":"Original Author"}]}]})).unwrap();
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
    reads: Vec<String>,
    read_unavailable: bool,
    replies: VecDeque<Option<u16>>,
    stage: &'static str,
    ready_ok: bool,
    receiver_error: Option<&'static str>,
    retry_at: Option<i64>,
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
            reads: vec![],
            read_unavailable: false,
            replies: VecDeque::new(),
            stage: "provisioning",
            ready_ok: true,
            receiver_error: None,
            retry_at: Some(10000),
        }
    }
}
impl Receiver for MockReceiver {
    fn source(&mut self, id: &str) -> Result<Option<Value>> {
        Ok(self.sources.get(id).cloned())
    }
    fn publication(&mut self, id: &str) -> Result<Reply> {
        self.reads.push(id.into());
        ensure(!self.read_unavailable, "fixture receiver unavailable")?;
        let mut receipt = self
            .accepted
            .values()
            .find(|r| r["id"] == id)
            .ok_or_else(|| Error::Invalid("fixture publication missing".into()))?
            .clone();
        receipt["stage"] = json!(self.stage);
        receipt["provisioning"]["errorCode"] = json!(self.receiver_error);
        Ok(Reply {
            status: 200,
            bytes: serde_json::to_vec(&receipt)?,
            retry_at: None,
            disclosure: None,
        })
    }
    fn publish(&mut self, key: &str, bytes: &[u8], recover: Option<&str>) -> Result<Reply> {
        self.calls
            .push((key.into(), bytes.to_vec(), recover.map(str::to_owned)));
        let content: Value = serde_json::from_slice(bytes)?;
        // A definite refusal carries an error body and stores no publication.
        if self.replies.front() == Some(&Some(400)) {
            self.replies.pop_front();
            return Ok(Reply {
                status: 400,
                bytes: br#"{"error":"invalid_statement_slug"}"#.to_vec(),
                retry_at: None,
                disclosure: None,
            });
        }
        let n = self.accepted.len() + 1;
        let receipt=self.accepted.entry(key.into()).or_insert_with(||json!({
            "id":format!("{n:024x}"),"problemId":format!("L4H-20261209-120000-{n:04X}-Reflexivity"),
            "publishedBy":SUBJECT,"content":content,"stage":self.stage,
            "repository":{"id":format!("{n}"),"url":format!("https://github.com/lean4human/L4H-20261209-120000-{n:04X}-Reflexivity")},
            "provisioning":{"step":"awaiting_target","errorCode":null,"httpStatus":null,"requestId":null}
        }));
        receipt["stage"] = json!(self.stage);
        receipt["provisioning"]["errorCode"] = json!(self.receiver_error);
        match self.replies.pop_front().unwrap_or(Some(200)) {
            None => Err(Error::Uncertain(
                "fixture response lost after acceptance".into(),
            )),
            Some(status) => Ok(Reply {
                status,
                bytes: serde_json::to_vec(receipt)?,
                retry_at: self.retry_at,
                disclosure: None,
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
    assert_eq!(request["tags"][0]["key"], "proved-in-source");
    assert!(!s(&request["source"]).contains(s(&rows[0]["source"]["sha256"])));
    let reference = &request["references"][0];
    assert_eq!(
        reference["citation"],
        "Original Author. Equality on natural numbers (v1)."
    );
    assert_eq!(reference["url"], rows[0]["source"]["url"]);
    assert_eq!(reference["locator"], "Theorem 1");
    assert_eq!(
        reference["origin"],
        json!({"proposers":[], "sourceYear":2026})
    );
    assert_eq!(reference["role"], "written-proof");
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
fn uncertain_original_intent_is_confirmed_before_a_fresh_backlog_topic() {
    let (dir, rows) = fixtures(2);
    let mut j = MemoryJournal::default();
    let mut r = MockReceiver::new(&rows);
    r.replies.push_back(None);
    reconcile_with(dir.path(), SUBJECT, 1, 2, 1000, &mut j, &mut r).unwrap();
    let original = r.calls[0].clone();
    reconcile_with(dir.path(), SUBJECT, 1, 2, 5000, &mut j, &mut r).unwrap();
    assert_eq!(r.calls.len(), 2);
    assert_eq!(
        r.calls[1], original,
        "resolve original unknown acceptance before creating another topic"
    );
    assert_eq!(r.accepted.len(), 1);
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
fn http_200_with_failed_provisioning_pauses_batch_and_recovers_original_id_before_new_work() {
    let (dir, rows) = fixtures(3);
    let mut journal = MemoryJournal::default();
    let mut receiver = MockReceiver::new(&rows);
    receiver.stage = "failed";
    receiver.receiver_error = Some("installation_unavailable");
    let report = reconcile_with(
        dir.path(),
        SUBJECT,
        25,
        10,
        1000,
        &mut journal,
        &mut receiver,
    )
    .unwrap();
    assert_eq!(
        receiver.calls.len(),
        1,
        "a 200 failed receipt must stop new topics"
    );
    assert_eq!(report["records"]["status_counts"]["receiver_failed"], 1);
    assert_eq!(report["records"]["receiver_stage_counts"]["failed"], 1);
    assert_eq!(
        report["records"]["receiver_error_counts"]["installation_unavailable"],
        1
    );
    assert_eq!(
        report["events"][0]["receiver_error"],
        "installation_unavailable"
    );
    let saved = journal.state.as_ref().unwrap()["records"]
        .as_object()
        .unwrap()
        .values()
        .next()
        .unwrap();
    let id = s(&saved["remote"]["id"]).to_owned();
    let original = receiver.calls[0].clone();
    assert_eq!(saved["lastError"], "receiver_provisioning_failed");
    reconcile_with(
        dir.path(),
        SUBJECT,
        25,
        10,
        9999,
        &mut journal,
        &mut receiver,
    )
    .unwrap();
    assert_eq!(receiver.calls.len(), 1, "honor the provider deadline");
    receiver.stage = "provisioning";
    receiver.receiver_error = None;
    let report = reconcile_with(
        dir.path(),
        SUBJECT,
        1,
        10,
        10001,
        &mut journal,
        &mut receiver,
    )
    .unwrap();
    assert_eq!(receiver.calls.len(), 2);
    assert_eq!(receiver.calls[1], (original.0, original.1, Some(id)));
    assert_eq!(
        receiver.accepted.len(),
        1,
        "recover existing before filling backlog"
    );
    assert_eq!(report["records"]["status_counts"]["accepted"], 1);
    assert!(report["records"]["receiver_error_counts"]
        .as_object()
        .unwrap()
        .is_empty());
}

#[test]
fn historical_accepted_summary_exposes_provider_failure_without_rewriting_original_records() {
    let state = json!({"records": {
        "old":{"status":"accepted","sourceState":"current","remote":{"stage":"failed","provisioning":{"errorCode":"initial_tree_unavailable"}}},
        "waiting":{"status":"accepted","sourceState":"current","remote":{"stage":"provisioning","provisioning":{"errorCode":null}}}
    }});
    let original = state.clone();
    let report = summary(&state);
    assert_eq!(report["status_counts"]["receiver_failed"], 1);
    assert_eq!(report["status_counts"]["accepted"], 1);
    assert_eq!(
        report["receiver_error_counts"]["initial_tree_unavailable"],
        1
    );
    assert_eq!(state, original);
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
fn observation_validates_ready_originals_without_sending_new_or_uncertain_intents() {
    let (dir, rows) = fixtures(4);
    let mut j = MemoryJournal::default();
    let mut r = MockReceiver::new(&rows);
    reconcile_with(dir.path(), SUBJECT, 2, 2, 1000, &mut j, &mut r).unwrap();
    let inv = inventory(dir.path()).unwrap();
    let uncertain = &inv.candidates[s(&rows[2]["identity"])];
    let key = sha(uncertain.identity.as_bytes());
    let mut record = new_record(uncertain, &key, 1000);
    record["status"] = json!("sending");
    record["attempts"] = json!(1);
    j.state.as_mut().unwrap()["records"][&key] = record.clone();
    j.files.extend(original_files(uncertain, &key));
    r.stage = "ready";
    let report = reconcile_selected_with(
        dir.path(),
        SUBJECT,
        25,
        1,
        5000,
        &mut j,
        &mut r,
        &mut [],
        SyncMode::Observe(None),
    )
    .unwrap();
    assert_eq!(report["remote_mutations"], 0);
    assert_eq!(report["publication_reads"], 2);
    assert_eq!(report["records"]["status_counts"]["ready"], 2);
    assert_eq!(r.calls.len(), 2, "observation must never POST");
    assert_eq!(r.accepted.len(), 2);
    assert_eq!(j.state.as_ref().unwrap()["records"][&key], record);
    assert_eq!(
        j.state.as_ref().unwrap()["records"]
            .as_object()
            .unwrap()
            .len(),
        3
    );
    for saved in j.state.as_ref().unwrap()["records"]
        .as_object()
        .unwrap()
        .values()
    {
        assert_eq!(saved["attempts"], 1, "GET is not a publication attempt");
    }
}

#[test]
fn get_only_observer_cannot_clear_an_unconfirmed_write_disclosure() {
    let (dir, rows) = fixtures(1);
    let mut journal = MemoryJournal::default();
    let mut receiver = MockReceiver::new(&rows);
    run(dir.path(), 1000, &mut journal, &mut receiver);
    let key = sha(s(&rows[0]["identity"]).as_bytes());
    journal.state.as_mut().unwrap()["records"][&key]["agentDisclosureState"] = json!("pending");
    receiver.stage = "ready";
    let calls = receiver.calls.len();
    let report = reconcile_selected_with(
        dir.path(),
        SUBJECT,
        1,
        1,
        5000,
        &mut journal,
        &mut receiver,
        &mut [],
        SyncMode::Observe(None),
    )
    .unwrap();
    assert_eq!(report["remote_mutations"], 0);
    assert_eq!(receiver.calls.len(), calls);
    let record = &journal.state.as_ref().unwrap()["records"][&key];
    assert_eq!(record["status"], "awaiting_agent_disclosure_readback");
    assert!(record["readyEvidencePath"].is_null());
    assert_eq!(record["agentDisclosureState"], "pending");
}

#[test]
fn a_numbered_publication_that_failed_provisioning_is_recovered_after_ten_minutes() {
    let (dir, rows) = fixtures(2);
    let mut journal = MemoryJournal::default();
    let mut receiver = MockReceiver::new(&rows);
    receiver.retry_at = None;
    receiver.stage = "failed";
    receiver.receiver_error = Some("target_initialization_unconfirmed");
    let pass = |clock, journal: &mut MemoryJournal, receiver: &mut MockReceiver| {
        reconcile_with(dir.path(), SUBJECT, 25, 10, clock, journal, receiver).unwrap()
    };
    pass(1000, &mut journal, &mut receiver);
    assert_eq!(receiver.calls.len(), 1);
    let state = journal.state.clone().unwrap();
    assert_eq!(state["receiverNextAttemptAt"], 1600);
    let failed = state["records"]
        .as_object()
        .unwrap()
        .values()
        .next()
        .unwrap()
        .clone();
    assert_eq!(failed["nextAttemptAt"], 1600);
    assert_eq!(failed["lastError"], "receiver_provisioning_failed");
    let id = s(&failed["remote"]["id"]).to_owned();
    // Nothing is sent while the wait lasts, including the other new target.
    pass(1599, &mut journal, &mut receiver);
    assert_eq!(receiver.calls.len(), 1);
    receiver.stage = "provisioning";
    receiver.receiver_error = None;
    pass(1601, &mut journal, &mut receiver);
    assert_eq!(receiver.calls[1].2.as_deref(), Some(id.as_str()));
    assert_eq!(receiver.calls[1].1, receiver.calls[0].1);

    // An unavailable service without a retry time waits the same ten minutes;
    // a rate limit or an authorization refusal still waits an hour.
    for (status, wait) in [(503, 600), (500, 600), (429, 3600), (403, 3600)] {
        let (dir, rows) = fixtures(1);
        let mut journal = MemoryJournal::default();
        let mut receiver = MockReceiver::new(&rows);
        receiver.retry_at = None;
        receiver.replies.push_back(Some(status));
        reconcile_with(
            dir.path(),
            SUBJECT,
            25,
            10,
            1000,
            &mut journal,
            &mut receiver,
        )
        .unwrap();
        assert_eq!(
            journal.state.unwrap()["receiverNextAttemptAt"],
            1000 + wait,
            "{status}"
        );
    }
}

#[test]
fn observation_reports_failed_ids_without_recovery_and_can_select_one_original() {
    let (dir, rows) = fixtures(2);
    let mut j = MemoryJournal::default();
    let mut r = MockReceiver::new(&rows);
    reconcile_with(dir.path(), SUBJECT, 2, 2, 1000, &mut j, &mut r).unwrap();
    r.stage = "failed";
    r.receiver_error = Some("installation_unavailable");
    let report = reconcile_selected_with(
        dir.path(),
        SUBJECT,
        25,
        1,
        5000,
        &mut j,
        &mut r,
        &mut [],
        SyncMode::Observe(None),
    )
    .unwrap();
    assert_eq!(report["publication_reads"], 2);
    assert_eq!(report["records"]["status_counts"]["receiver_failed"], 2);
    assert_eq!(r.calls.len(), 2);
    assert_eq!(j.state.as_ref().unwrap()["nextAttemptAt"], 0);
    r.stage = "ready";
    r.receiver_error = None;
    let identity = s(&rows[1]["identity"]);
    let report = reconcile_selected_with(
        dir.path(),
        SUBJECT,
        25,
        1,
        9000,
        &mut j,
        &mut r,
        &mut [],
        SyncMode::Observe(Some(identity)),
    )
    .unwrap();
    assert_eq!(report["publication_reads"], 1);
    assert_eq!(report["records"]["status_counts"]["ready"], 1);
    assert_eq!(report["records"]["status_counts"]["receiver_failed"], 1);
    assert_eq!(r.calls.len(), 2);
    assert_eq!(report["events"][0]["identity"], identity);
}

#[test]
fn observation_read_failure_preserves_identity_and_never_falls_back_to_post() {
    let (dir, rows) = fixtures(1);
    let mut j = MemoryJournal::default();
    let mut r = MockReceiver::new(&rows);
    run(dir.path(), 1000, &mut j, &mut r);
    let key = sha(s(&rows[0]["identity"]).as_bytes());
    let original = j.state.as_ref().unwrap()["records"][&key]["remote"].clone();
    r.read_unavailable = true;
    let report = reconcile_selected_with(
        dir.path(),
        SUBJECT,
        25,
        1,
        5000,
        &mut j,
        &mut r,
        &mut [],
        SyncMode::Observe(None),
    )
    .unwrap();
    assert_eq!(report["remote_mutations"], 0);
    assert_eq!(report["publication_reads"], 1);
    assert_eq!(r.calls.len(), 1);
    let state = j.state.as_ref().unwrap();
    assert_eq!(state["records"][&key]["remote"], original);
    assert_eq!(
        state["records"][&key]["lastError"],
        "publication_read_unavailable"
    );
    assert_eq!(state["nextAttemptAt"], 8600);
}

#[test]
fn real_observation_journal_recovers_unrelated_job_race_with_no_receiver_post() {
    use crate::github::ledger_tests::Git;
    let (dir, rows) = fixtures(1);
    let mut memory = MemoryJournal::default();
    let mut receiver = MockReceiver::new(&rows);
    run(dir.path(), 1000, &mut memory, &mut receiver);
    let key = sha(s(&rows[0]["identity"]).as_bytes());
    let original = memory.state.as_ref().unwrap()["records"][&key]["remote"].clone();
    memory
        .files
        .insert(STATE.into(), packed(memory.state.as_ref().unwrap()));
    let mut api = Git::new(&memory.files);
    api.wire_ref_errors = true;
    let mut peer = api.peer();
    api.at("POST", "/commits", move || {
        Ledger::new(&mut peer, "production-state")
            .unwrap()
            .create(&json!({"key":"b".repeat(64),"phase":"authoring"}))
            .unwrap();
    });
    let mut journal = SyncJournal::observation(Ledger::new(&mut api, "production-state").unwrap());
    let report = reconcile_selected_with(
        dir.path(),
        SUBJECT,
        1,
        1,
        5000,
        &mut journal,
        &mut receiver,
        &mut [],
        SyncMode::Observe(None),
    )
    .unwrap();
    assert_eq!(report["remote_mutations"], 0);
    assert_eq!(report["publication_reads"], 1);
    assert_eq!(
        receiver.calls.len(),
        1,
        "only the original fixture publication was sent"
    );
    let saved = journal.load().unwrap().unwrap();
    assert_eq!(saved["records"][&key]["remote"], original);
    assert_eq!(saved["records"][&key]["attempts"], 1);
    drop(journal);
    let objects = api.objects.lock().unwrap();
    assert_eq!(objects.rejected_refs, 1);
    assert!(objects
        .files()
        .contains_key(&format!("jobs/{}.json", "b".repeat(64))));
}

#[test]
fn bounded_observation_visits_older_pending_ids_before_already_observed_failures() {
    let (dir, rows) = fixtures(2);
    let mut j = MemoryJournal::default();
    let mut r = MockReceiver::new(&rows);
    reconcile_with(dir.path(), SUBJECT, 2, 2, 1000, &mut j, &mut r).unwrap();
    let key = sha(s(&rows[0]["identity"]).as_bytes());
    let record = &mut j.state.as_mut().unwrap()["records"][&key];
    record["remote"]["stage"] = json!("failed");
    record["status"] = json!("receiver_failed");
    record["observedAt"] = json!(4000);
    let report = reconcile_selected_with(
        dir.path(),
        SUBJECT,
        1,
        1,
        9000,
        &mut j,
        &mut r,
        &mut [],
        SyncMode::Observe(None),
    )
    .unwrap();
    assert_eq!(report["events"][0]["identity"], rows[1]["identity"]);
    assert_eq!(r.calls.len(), 2);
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
fn acknowledged_request_survives_a_lagging_branch_read_but_rejected_writes_do_not() {
    use crate::github::{ledger_tests::Git, Api};
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    };
    struct Replica {
        git: Git,
        lagging: Arc<AtomicBool>,
    }
    impl Api for Replica {
        fn call(
            &mut self,
            method: &str,
            path: &str,
            body: Option<&Value>,
            missing: bool,
        ) -> Result<Option<Value>> {
            if self.lagging.load(Ordering::SeqCst)
                && method == "GET"
                && path.contains("/git/trees/")
            {
                return Ok(Some(json!({"tree":[],"truncated":false})));
            }
            self.git.call(method, path, body, missing)
        }
    }
    let lagging = Arc::new(AtomicBool::new(false));
    let git = Git::new(&BTreeMap::new());
    let mut api = Replica {
        git,
        lagging: lagging.clone(),
    };
    let path = request_path(&sha(b"acknowledged"));
    let bytes = b"exact frozen request".to_vec();
    let mut journal = SyncJournal::new(Ledger::new(&mut api, "production-state").unwrap());
    assert!(journal.load().unwrap().is_none());
    let state = json!({"schema":SCHEMA,"destination":DESTINATION,"subject":SUBJECT,"records":{}});
    journal
        .save(&state, BTreeMap::from([(path.clone(), bytes.clone())]))
        .unwrap();
    lagging.store(true, Ordering::SeqCst);
    assert!(
        Journal::artifact(&mut journal.ledger, &path).is_err(),
        "negative control reproduces the production missing-request failure"
    );
    assert_eq!(journal.artifact(&path).unwrap(), bytes);
    let rejected = request_path(&sha(b"not-acknowledged"));
    assert!(journal
        .save(
            &state,
            BTreeMap::from([(rejected.clone(), b"not committed".to_vec())])
        )
        .is_err());
    assert!(journal.artifact(&rejected).is_err());
    assert_eq!(journal.artifact(&path).unwrap(), bytes);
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

#[test]
fn personal_pilot_freezes_the_same_key_and_bytes_and_refuses_caller_changes_or_clobbers() {
    let (root, rows) = fixtures(1);
    let mut c = fixture_candidate(root.path(), &rows[0]).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let prepared = freeze_personal(&mut c, SUBJECT, dir.path()).unwrap();
    let request = std::fs::read(s(&prepared["request_file"])).unwrap();
    assert_eq!(request, c.request);
    assert_eq!(sha(&request), prepared["request_sha256"]);
    assert_eq!(
        prepared["idempotency_key"],
        uuid(&sha(c.identity.as_bytes()))
    );
    assert_eq!(
        freeze_personal(&mut c, SUBJECT, dir.path()).unwrap(),
        prepared
    );
    assert!(freeze_personal(&mut c, "another-subject", dir.path()).is_err());
    std::fs::write(s(&prepared["request_file"]), b"changed").unwrap();
    assert!(freeze_personal(&mut c, SUBJECT, dir.path()).is_err());
}

#[test]
fn accepted_pilot_is_adopted_by_live_read_without_post_or_duplicate_then_batch_continues() {
    let (root, rows) = fixtures(2);
    let identity = s(&rows[0]["identity"]);
    let c = fixture_candidate(root.path(), &rows[0]).unwrap();
    let key = sha(identity.as_bytes());
    let pilot = json!({"schema":SCHEMA,"destination":DESTINATION,"subject":SUBJECT,"record":new_record(&c,&key,100)});
    let mut receiver = MockReceiver::new(&rows);
    let receipt = receiver.publish(&uuid(&key), &c.request, None).unwrap();
    receiver.calls.clear();
    let mut journal = MemoryJournal::default();
    let result = adopt_with(
        root.path(),
        SUBJECT,
        identity,
        &pilot,
        &c.request,
        &receipt.bytes,
        1000,
        &mut journal,
        &mut receiver,
    )
    .unwrap();
    assert_eq!(result["remote_mutations"], 0);
    assert!(receiver.calls.is_empty());
    assert_eq!(journal.files[&request_path(&key)], c.request);
    let original_id = journal.state.as_ref().unwrap()["records"][&key]["remote"]["id"].clone();
    adopt_with(
        root.path(),
        SUBJECT,
        identity,
        &pilot,
        &c.request,
        &receipt.bytes,
        1100,
        &mut journal,
        &mut receiver,
    )
    .unwrap();
    reconcile_with(
        root.path(),
        SUBJECT,
        25,
        2000,
        2000,
        &mut journal,
        &mut receiver,
    )
    .unwrap();
    assert_eq!(receiver.calls.len(), 1);
    assert_ne!(receiver.calls[0].0, uuid(&key));
    assert_eq!(receiver.accepted.len(), 2);
    assert_eq!(
        journal.state.as_ref().unwrap()["records"][&key]["remote"]["id"],
        original_id
    );
    assert!(reconcile_with(
        root.path(),
        SUBJECT,
        25,
        10001,
        3000,
        &mut journal,
        &mut receiver
    )
    .is_err());
}

#[test]
fn adoption_preserves_historical_pre_form_request_and_refuses_changed_callers_and_keys() {
    let (root, rows) = fixtures(1);
    let identity = s(&rows[0]["identity"]);
    let mut c = fixture_candidate(root.path(), &rows[0]).unwrap();
    let mut content: Value = serde_json::from_slice(&c.request).unwrap();
    content.as_object_mut().unwrap().shift_remove("tags");
    c.request = serde_json::to_vec(&content).unwrap();
    let key = sha(identity.as_bytes());
    let pilot = json!({"schema":SCHEMA,"destination":DESTINATION,"subject":SUBJECT,"record":new_record(&c,&key,100)});
    let mut receiver = MockReceiver::new(&rows);
    let receipt = receiver.publish(&uuid(&key), &c.request, None).unwrap();
    receiver.calls.clear();
    let mut journal = MemoryJournal::default();
    assert!(adopt_with(
        root.path(),
        "other",
        identity,
        &pilot,
        &c.request,
        &receipt.bytes,
        1000,
        &mut journal,
        &mut receiver
    )
    .is_err());
    let mut changed = pilot.clone();
    changed["record"]["idempotencyKey"] = json!("00000000-0000-8000-8000-000000000000");
    assert!(adopt_with(
        root.path(),
        SUBJECT,
        identity,
        &changed,
        &c.request,
        &receipt.bytes,
        1000,
        &mut journal,
        &mut receiver
    )
    .is_err());
    assert_eq!(journal.saves, 0);
    let key = sha(identity.as_bytes());
    let mut prior = new_record(&c, &key, 900);
    prior["attempts"] = json!(1);
    prior["status"] = json!("sending");
    journal.state = Some(
        json!({"schema":SCHEMA,"destination":DESTINATION,"subject":SUBJECT,"records":{key.clone():prior},"nextAttemptAt":0}),
    );
    let edited = receiver.accepted.values_mut().next().unwrap();
    edited["content"]["title"] = json!("After admission");
    edited["content"]["translations"]["zh"]["title"] = json!("修订的题名");
    adopt_with(
        root.path(),
        SUBJECT,
        identity,
        &pilot,
        &c.request,
        &receipt.bytes,
        1000,
        &mut journal,
        &mut receiver,
    )
    .unwrap();
    assert_eq!(journal.files[&request_path(&key)], c.request);
    assert!(receiver.calls.is_empty());
    receiver.accepted.values_mut().next().unwrap()["publishedBy"] = json!("other");
    let saves = journal.saves;
    assert!(adopt_with(
        root.path(),
        SUBJECT,
        identity,
        &pilot,
        &c.request,
        &receipt.bytes,
        2000,
        &mut journal,
        &mut receiver
    )
    .is_err());
    assert_eq!(journal.saves, saves);
}

fn open_package(dir: &Path, row: &mut Value, form: Option<&str>) {
    row["template"]["role"] = json!("open_question");
    row["template"]["status"] = json!("open");
    row["target"]["kind"] = json!("open-question");
    let path = dir.join(s(&row["package"]["path"]));
    let mut package = read(&path).unwrap();
    package["target"] = row["target"].clone();
    if let Some(form) = form {
        package["source_form"] = json!(form);
    }
    let data = serde_json::to_vec(&package).unwrap();
    std::fs::write(path, &data).unwrap();
    row["package"]["sha256"] = json!(sha(&data));
}

#[test]
fn the_audited_open_form_controls_new_publications_and_missing_evidence_holds() {
    for (form, english, chinese) in [
        ("open-question", "Open question", "开放问题"),
        ("conjecture", "Conjecture", "猜想"),
    ] {
        let (dir, mut rows) = fixtures(1);
        open_package(dir.path(), &mut rows[0], Some(form));
        index(dir.path(), &rows);
        let mut journal = MemoryJournal::default();
        let mut receiver = MockReceiver::new(&rows);
        run(dir.path(), 1000, &mut journal, &mut receiver);
        let request: Value = serde_json::from_slice(&receiver.calls[0].1).unwrap();
        assert_eq!(
            request["tags"],
            json!([{"category":"form","key":form,"en":english,"zh":chinese}])
        );
        let receipt = receiver.accepted.values_mut().next().unwrap();
        receipt["content"]["tags"]
            .as_array_mut()
            .unwrap()
            .push(json!({"category":"form","key":"other"}));
        assert_eq!(
            run(dir.path(), 5000, &mut journal, &mut receiver)["records"]["status_counts"]
                ["attention"],
            1
        );
    }
    let (dir, mut rows) = fixtures(1);
    open_package(dir.path(), &mut rows[0], None);
    index(dir.path(), &rows);
    let mut journal = MemoryJournal::default();
    let mut receiver = MockReceiver::new(&rows);
    let report = run(dir.path(), 1000, &mut journal, &mut receiver);
    assert_eq!(
        report["blocked_counts"]["ambiguous_original_source_form"],
        1
    );
    assert!(receiver.calls.is_empty());
    let mut c = fixture_candidate(dir.path(), &rows[0]).unwrap();
    assert!(freeze_personal(&mut c, SUBJECT, tempfile::tempdir().unwrap().path()).is_err());
    rows[0]["template"]["status"] = json!("awaiting_formalization");
    assert!(fixture_candidate(dir.path(), &rows[0]).is_err());
}

#[test]
fn frozen_pre_form_pilot_and_unattended_journal_reuse_the_original_bytes() {
    let (dir, rows) = fixtures(1);
    let pilot = tempfile::tempdir().unwrap();
    let mut old = fixture_candidate(dir.path(), &rows[0]).unwrap();
    let mut content: Value = serde_json::from_slice(&old.request).unwrap();
    content.as_object_mut().unwrap().shift_remove("tags");
    old.request = serde_json::to_vec(&content).unwrap();
    let prepared = freeze_personal(&mut old, SUBJECT, pilot.path()).unwrap();
    let mut new = fixture_candidate(dir.path(), &rows[0]).unwrap();
    assert_ne!(new.request, old.request);
    assert_eq!(
        freeze_personal(&mut new, SUBJECT, pilot.path()).unwrap(),
        prepared
    );
    assert_eq!(new.request, old.request);
    let key = sha(old.identity.as_bytes());
    let state = json!({"schema":SCHEMA,"destination":DESTINATION,"subject":SUBJECT,
        "records":{key.clone():new_record(&old,&key,1000)},"nextAttemptAt":0});
    let mut journal = MemoryJournal::default();
    journal.save(&state, original_files(&old, &key)).unwrap();
    let mut receiver = MockReceiver::new(&rows);
    run(dir.path(), 1000, &mut journal, &mut receiver);
    assert_eq!(receiver.calls[0], (uuid(&key), old.request.clone(), None));
    receiver.accepted.values_mut().next().unwrap()["content"]["tags"] =
        json!([{"category":"form","key":"proved-in-source"}]);
    let report = run(dir.path(), 5000, &mut journal, &mut receiver);
    assert_eq!(receiver.calls[0], receiver.calls[1]);
    assert_eq!(receiver.accepted.len(), 1);
    assert_eq!(report["records"]["status_counts"]["accepted"], 1);
    let mut stale = state["records"][&key].clone();
    stale["entryFingerprint"] = json!("0".repeat(64));
    assert!(fixture_candidate(dir.path(), &rows[0])
        .unwrap()
        .select_frozen_request(&stale, old.request.clone())
        .is_err());
}

#[test]
fn a_generated_slug_has_the_receivers_new_repository_form() {
    // The receiver's own accepted and refused examples (api/src/problem_ids.rs).
    let new_form = |slug: &str| {
        (1..=63).contains(&slug.len())
            && slug.starts_with(|c: char| c.is_ascii_uppercase())
            && slug.bytes().all(|c| c.is_ascii_alphanumeric())
    };
    for accepted in ["A", "AddingZeroPreservesEveryNat", "OEISA380056Mod4"] {
        assert!(new_form(accepted));
    }
    for refused in [
        "",
        "123",
        "2AdicNorm",
        "lowercase",
        "P-Implies-Q",
        "A_B",
        "É",
    ] {
        assert!(!new_form(refused));
    }
    for (title, expected) in [
        (
            "Adding zero preserves every nat",
            "AddingZeroPreservesEveryNat",
        ),
        ("OEIS A380056 mod 4", "OEISA380056Mod4"),
        ("Rank-2 tensors and C*-algebras", "Rank2TensorsAndCAlgebras"),
        ("2-adic norm of a product", "On2AdicNormOfAProduct"),
        (
            "Thue–Morse prefixes: palindromes",
            "ThueMorsePrefixesPalindromes",
        ),
        ("The case n - 1 of the bound", "TheCaseN1OfTheBound"),
    ] {
        let slug = slug(title, "identity");
        assert_eq!(slug, expected);
        assert!(new_form(&slug) && !plain_text::contains_formula(&slug));
    }
    let long = slug(&"word ".repeat(40), "identity");
    assert!(long.len() == 63 && new_form(&long));
    let fallback = slug("∑ ≤ ∏", "identity");
    assert!(fallback.starts_with("MathesisTarget") && new_form(&fallback));
}

#[test]
fn a_formula_in_any_plain_display_field_holds_new_work_before_any_receiver_call() {
    for (language, field, pointer) in [
        ("en", "contribution", "/targetRegistration/value/en"),
        ("zh", "motivation", "/targetRegistration/value/zh"),
        ("en", "credit", "/targetRegistration/priorCredit"),
    ] {
        let (dir, mut rows) = fixtures(1);
        let row = &mut rows[0];
        row["target"]["reading"][language][field] =
            json!("The argument bounds $T_m$ by a constant for every m.");
        let path = dir.path().join(s(&row["package"]["path"]));
        let mut package = read(&path).unwrap();
        package["target"] = row["target"].clone();
        let bytes = serde_json::to_vec(&package).unwrap();
        std::fs::write(&path, &bytes).unwrap();
        row["package"]["sha256"] = json!(sha(&bytes));
        let prepared = fixture_candidate(dir.path(), row).unwrap();
        let hold = prepared.publication_hold.as_deref().unwrap();
        assert!(hold.starts_with(pointer), "{hold}");
        assert!(hold.contains("formula_in_plain_text"), "{hold}");
        let mut receiver = MockReceiver::new(&rows);
        let mut journal = MemoryJournal::default();
        index(dir.path(), &rows);
        let report = run(dir.path(), 1000, &mut journal, &mut receiver);
        assert_eq!(report["locally_publishable"], 0);
        assert!(receiver.calls.is_empty());
    }
    // The statement itself keeps its formulas.
    let (dir, mut rows) = fixtures(1);
    let row = &mut rows[0];
    row["target"]["reading"]["en"]["statement"] = json!("For every $m$, $T_m \\le 1$.");
    let path = dir.path().join(s(&row["package"]["path"]));
    let mut package = read(&path).unwrap();
    package["target"] = row["target"].clone();
    let bytes = serde_json::to_vec(&package).unwrap();
    std::fs::write(&path, &bytes).unwrap();
    row["package"]["sha256"] = json!(sha(&bytes));
    assert!(fixture_candidate(dir.path(), row)
        .unwrap()
        .publication_hold
        .is_none());
}

#[test]
fn formula_titles_hold_new_work_but_old_receipts_survive_display_corrections() {
    for (language, title) in [
        ("zh", r"$\int_0^1 T_m$ 的闭式"),
        ("en", "The norm of T_m"),
        ("en", "An estimate for ∑"),
    ] {
        let (dir, mut rows) = fixtures(1);
        let row = &mut rows[0];
        row["target"]["reading"][language]["title"] = json!(title);
        let path = dir.path().join(s(&row["package"]["path"]));
        let mut package = read(&path).unwrap();
        package["target"] = row["target"].clone();
        let bytes = serde_json::to_vec(&package).unwrap();
        std::fs::write(&path, &bytes).unwrap();
        row["package"]["sha256"] = json!(sha(&bytes));
        let mut prepared = fixture_candidate(dir.path(), row).unwrap();
        assert!(prepared
            .publication_hold
            .as_deref()
            .unwrap()
            .contains(language));
        let old = json!({
            "title":row["target"]["reading"]["en"]["title"],
            "statement":row["target"]["reading"]["en"]["statement"],
            "translations":{"zh":row["target"]["reading"]["zh"]},
            "source":"Mathesis: frozen machine provenance", "assumptions":"definitions: original",
            "leanInputKind":"file","leanStatement":row["target"]["lean"],
            "targetRegistration":{"kind":"written-result","locator":"original frozen location"}
        });
        prepared.request = serde_json::to_vec(&old).unwrap();
        let key = sha(prepared.identity.as_bytes());
        let mut receiver = MockReceiver::new(&rows);
        let mut journal = MemoryJournal::default();
        index(dir.path(), &rows);
        assert_eq!(
            run(dir.path(), 1000, &mut journal, &mut receiver)["locally_publishable"],
            0
        );
        assert!(receiver.calls.is_empty());
        let mut original = new_record(&prepared, &key, 0);
        let reply = receiver
            .publish(&uuid(&key), &prepared.request, None)
            .unwrap();
        observe(&mut original, &reply, &prepared, SUBJECT).unwrap();
        journal.save(&json!({"schema":SCHEMA,"destination":DESTINATION,"subject":SUBJECT,"records":{key.clone():original},"nextAttemptAt":0}),original_files(&prepared,&key)).unwrap();
        receiver.calls.clear();
        let receipt = receiver.accepted.values_mut().next().unwrap();
        receipt["content"]["title"] = json!("Original paper's revised title");
        receipt["content"]["translations"]["zh"]["title"] = json!("订正题名");
        let report = reconcile_selected_with(
            dir.path(),
            SUBJECT,
            1,
            1,
            5000,
            &mut journal,
            &mut receiver,
            &mut [],
            SyncMode::Observe(None),
        )
        .unwrap();
        assert_eq!(report["records"]["status_counts"]["accepted"], 1);
        assert_eq!(receiver.reads.len(), 1);
        assert!(receiver.calls.is_empty());
        assert_eq!(journal.files[&request_path(&key)], prepared.request);
    }
}

#[test]
fn reviewed_display_titles_unblock_new_work_without_recurating_or_rewriting_original_requests() {
    let (dir, mut rows) = fixtures(1);
    rows[0]["target"]["reading"]["en"]["title"] = json!("For every n, n=n");
    let package_path = dir.path().join(s(&rows[0]["package"]["path"]));
    let mut package = read(&package_path).unwrap();
    package["target"] = rows[0]["target"].clone();
    let package_bytes = serde_json::to_vec(&package).unwrap();
    std::fs::write(&package_path, &package_bytes).unwrap();
    rows[0]["package"]["sha256"] = json!(sha(&package_bytes));
    index(dir.path(), &rows);
    let original_row = rows[0].clone();
    let mut journal = MemoryJournal::default();
    let mut receiver = MockReceiver::new(&rows);
    assert_eq!(
        run(dir.path(), 1000, &mut journal, &mut receiver)["locally_publishable"],
        0
    );
    assert!(receiver.calls.is_empty());
    let path = dir.path().join("lean4human-editorial-titles.json");
    let entry = json!({"identity":rows[0]["identity"],"source_sha256":rows[0]["source"]["sha256"],
        "target_sha256":rows[0]["target"]["sha256"],"original":{"en":rows[0]["target"]["reading"]["en"]["title"],"zh":rows[0]["target"]["reading"]["zh"]["title"]},
        "replacement":{"en":"Reflexivity of equality on natural numbers","zh":"自然数等式的自反性"}});
    let document = |entry: &Value| json!({"schema":"mathesis.lean4human-editorial-titles.v1","entries":[entry]});
    for pointer in ["/source_sha256", "/target_sha256", "/original/en"] {
        let mut wrong = entry.clone();
        *wrong.pointer_mut(pointer).unwrap() = json!(if pointer == "/original/en" {
            "different original".into()
        } else {
            "0".repeat(64)
        });
        write(&path, &document(&wrong)).unwrap();
        assert_eq!(
            run(dir.path(), 1000, &mut journal, &mut receiver)["locally_publishable"],
            0
        );
        assert!(receiver.calls.is_empty());
    }
    write(&path, &document(&entry)).unwrap();
    assert_eq!(
        run(dir.path(), 1000, &mut journal, &mut receiver)["locally_publishable"],
        1
    );
    let request: Value = serde_json::from_slice(&receiver.calls[0].1).unwrap();
    assert_eq!(request["title"], entry["replacement"]["en"]);
    assert_eq!(
        request["translations"]["zh"]["title"],
        entry["replacement"]["zh"]
    );
    assert_eq!(
        request["statement"],
        rows[0]["target"]["reading"]["en"]["statement"]
    );
    assert_eq!(request["leanStatement"], rows[0]["target"]["lean"]);
    assert_eq!(std::fs::read(package_path).unwrap(), package_bytes);
    assert_eq!(rows[0], original_row);
    let sent = receiver.calls[0].clone();
    let mut edited = entry.clone();
    edited["replacement"]["en"] = json!("Natural-number equality reflexivity");
    write(&path, &document(&edited)).unwrap();
    run(dir.path(), 5000, &mut journal, &mut receiver);
    assert_eq!(receiver.calls[1], sent);
    let mut duplicate = document(&entry);
    duplicate["entries"]
        .as_array_mut()
        .unwrap()
        .push(entry.clone());
    write(&path, &duplicate).unwrap();
    assert!(editorial::titles(dir.path()).is_err());
    let mut formula = entry;
    formula["replacement"]["zh"] = json!("n=n");
    write(&path, &document(&formula)).unwrap();
    assert!(editorial::titles(dir.path()).is_err());
}

#[test]
fn reviewed_plain_text_replaces_a_formula_value_and_credit_only_while_it_matches_the_reading() {
    let (dir, mut rows) = fixtures(1);
    rows[0]["target"]["reading"]["en"]["contribution"] =
        json!("The proof bounds $T_m$ by a constant for every m.");
    rows[0]["target"]["reading"]["en"]["credit"] =
        json!("Proved by A. Author; the definition of $d(S,R)$ is from the cited source.");
    let package_path = dir.path().join(s(&rows[0]["package"]["path"]));
    let mut package = read(&package_path).unwrap();
    package["target"] = rows[0]["target"].clone();
    let package_bytes = serde_json::to_vec(&package).unwrap();
    std::fs::write(&package_path, &package_bytes).unwrap();
    rows[0]["package"]["sha256"] = json!(sha(&package_bytes));
    index(dir.path(), &rows);
    let mut journal = MemoryJournal::default();
    let mut receiver = MockReceiver::new(&rows);
    assert_eq!(
        run(dir.path(), 1000, &mut journal, &mut receiver)["locally_publishable"],
        0
    );
    assert!(receiver.calls.is_empty());

    let reading = &rows[0]["target"]["reading"];
    let value = |locale: &str| {
        format!(
            "{}\n\n{}",
            s(&reading[locale]["motivation"]),
            s(&reading[locale]["contribution"])
        )
    };
    let entry = json!({"identity":rows[0]["identity"],"source_sha256":rows[0]["source"]["sha256"],
        "target_sha256":rows[0]["target"]["sha256"],
        "value":{"original_sha256":editorial::text_pin(&[&value("en"), &value("zh")]),
            "en":"The comparison needs a uniform bound.\n\nThe proof bounds the truncated operator by a constant for every index.",
            "zh":"比较需要一致的上界。\n\n证明对每个指标给出截断算子的常数上界。"},
        "credit":{"original_sha256":editorial::text_pin(&[s(&reading["en"]["credit"]), s(&reading["zh"]["credit"])]),
            "en":"Proved by A. Author; the distance used is defined in the cited source.",
            "zh":"由 A. Author 证明；所用距离的定义见所引来源。"}});
    let path = dir.path().join("lean4human-editorial-text.json");
    let document = |entries: Vec<&Value>| json!({"schema":"mathesis.lean4human-editorial-text.v1","entries":entries});

    // A replacement pinned to other bytes holds the candidate.
    for pointer in [
        "/source_sha256",
        "/target_sha256",
        "/value/original_sha256",
        "/credit/original_sha256",
    ] {
        let mut stale = entry.clone();
        *stale.pointer_mut(pointer).unwrap() = json!("0".repeat(64));
        write(&path, &document(vec![&stale])).unwrap();
        let hold = fixture_candidate(dir.path(), &rows[0])
            .unwrap()
            .publication_hold
            .unwrap();
        assert!(hold.contains("editorial text no longer matches"), "{hold}");
    }
    // The file refuses a formula replacement, a duplicate and an empty entry.
    let mut formula = entry.clone();
    formula["value"]["zh"] = json!("比较需要上界。\n\n证明给出 $T_m$ 的上界。");
    write(&path, &document(vec![&formula])).unwrap();
    assert!(editorial::titles(dir.path()).is_err());
    // A value is a motivation paragraph and a contribution paragraph; a credit
    // replacement states both languages, since the source review states both.
    let mut one_paragraph = entry.clone();
    one_paragraph["value"]["en"] = json!("The proof bounds the truncated operator.");
    write(&path, &document(vec![&one_paragraph])).unwrap();
    assert!(editorial::titles(dir.path()).is_err());
    let mut english_only = entry.clone();
    english_only["credit"].as_object_mut().unwrap().remove("zh");
    write(&path, &document(vec![&english_only])).unwrap();
    assert!(editorial::titles(dir.path()).is_err());
    write(&path, &document(vec![&entry, &entry])).unwrap();
    assert!(editorial::titles(dir.path()).is_err());
    let mut empty = entry.clone();
    empty.as_object_mut().unwrap().remove("value");
    empty.as_object_mut().unwrap().remove("credit");
    write(&path, &document(vec![&empty])).unwrap();
    assert!(editorial::titles(dir.path()).is_err());
    // One replaced field leaves the other curated field held.
    let mut value_only = entry.clone();
    value_only.as_object_mut().unwrap().remove("credit");
    write(&path, &document(vec![&value_only])).unwrap();
    let hold = fixture_candidate(dir.path(), &rows[0])
        .unwrap()
        .publication_hold
        .unwrap();
    assert!(
        hold.starts_with("/targetRegistration/priorCredit"),
        "{hold}"
    );

    write(&path, &document(vec![&entry])).unwrap();
    assert_eq!(
        run(dir.path(), 2000, &mut journal, &mut receiver)["locally_publishable"],
        1
    );
    let request: Value = serde_json::from_slice(&receiver.calls[0].1).unwrap();
    assert_eq!(
        request["targetRegistration"]["value"]["en"],
        entry["value"]["en"]
    );
    assert_eq!(
        request["targetRegistration"]["value"]["zh"],
        entry["value"]["zh"]
    );
    assert_eq!(
        request["targetRegistration"]["priorCredit"],
        entry["credit"]["en"]
    );
    // The statement, the Lean text and the prepared package keep their bytes.
    assert_eq!(request["statement"], reading["en"]["statement"]);
    assert_eq!(request["leanStatement"], rows[0]["target"]["lean"]);
    assert_eq!(std::fs::read(&package_path).unwrap(), package_bytes);

    // The source review of the same original states the Chinese credit as
    // plain text: a formula there holds the publication before it is sent.
    let mut rows = rows;
    rows[0]["target"]["reading"]["en"]["credit"] = json!("Proved by A. Author.");
    rows[0]["target"]["reading"]["zh"]["credit"] =
        json!("由 A. Author 证明；$d(S,R)$ 的定义见所引来源。");
    package["target"] = rows[0]["target"].clone();
    let package_bytes = serde_json::to_vec(&package).unwrap();
    std::fs::write(&package_path, &package_bytes).unwrap();
    rows[0]["package"]["sha256"] = json!(sha(&package_bytes));
    let mut value_only = entry.clone();
    value_only.as_object_mut().unwrap().remove("credit");
    write(&path, &document(vec![&value_only])).unwrap();
    let hold = fixture_candidate(dir.path(), &rows[0])
        .unwrap()
        .publication_hold
        .unwrap();
    assert!(hold.starts_with("/review/reading/zh/credit"), "{hold}");
}

#[test]
fn a_refused_publication_is_offered_again_only_after_its_request_changes() {
    let (dir, rows) = fixtures(1);
    let key = sha(s(&rows[0]["identity"]).as_bytes());
    let mut journal = MemoryJournal::default();
    let mut receiver = MockReceiver::new(&rows);
    receiver.replies.push_back(Some(400));
    run(dir.path(), 1000, &mut journal, &mut receiver);
    let refused = journal.state.clone().unwrap()["records"][&key].clone();
    assert_eq!(refused["status"], "attention");
    assert_eq!(refused["lastError"], "publication_rejected");
    assert!(refused["remote"].is_null());
    let refused_bytes = journal.files[&request_path(&key)].clone();
    assert_eq!(receiver.calls.len(), 1);

    // The same request is never sent again, however much time passes.
    run(dir.path(), 900_000, &mut journal, &mut receiver);
    assert_eq!(receiver.calls.len(), 1);
    assert_eq!(journal.state.clone().unwrap()["records"][&key], refused);

    // A reviewed display change gives the publication a different request.
    let reading = &rows[0]["target"]["reading"];
    write(
        &dir.path().join("lean4human-editorial-titles.json"),
        &json!({"schema":"mathesis.lean4human-editorial-titles.v1","entries":[{
            "identity":rows[0]["identity"],"source_sha256":rows[0]["source"]["sha256"],
            "target_sha256":rows[0]["target"]["sha256"],
            "original":{"en":reading["en"]["title"],"zh":reading["zh"]["title"]},
            "replacement":{"en":"Reflexivity of equality on natural numbers","zh":"自然数等式的自反性"}}]}),
    )
    .unwrap();
    run(dir.path(), 900_200, &mut journal, &mut receiver);
    assert_eq!(receiver.calls.len(), 2);
    let (sent_key, sent, recover) = receiver.calls[1].clone();
    assert_eq!(sent_key, uuid(&key));
    assert_eq!(recover, None);
    assert_ne!(sent, refused_bytes);
    let request: Value = serde_json::from_slice(&sent).unwrap();
    assert_eq!(
        request["title"],
        "Reflexivity of equality on natural numbers"
    );
    let record = journal.state.clone().unwrap()["records"][&key].clone();
    assert_eq!(record["requestSha256"], sha(&sent));
    assert_eq!(record["requestPath"], request_path(&sha(&sent)));
    assert_eq!(journal.files[s(&record["requestPath"])], sent);
    // The refused bytes and their receipt remain in the ledger.
    assert_eq!(journal.files[&request_path(&key)], refused_bytes);
    assert_eq!(record["refusedRequests"].as_array().unwrap().len(), 1);
    let history = &record["refusedRequests"][0];
    assert_eq!(history["requestSha256"], refused["requestSha256"]);
    assert_eq!(history["receiptPath"], refused["receiptPath"]);
    assert_eq!(history["httpStatus"], 400);
    assert!(journal.files.contains_key(s(&history["receiptPath"])));
    assert!(record["remote"]["id"].is_string());
    assert_ne!(record["status"], "attention");

    // Later passes read the accepted original through its own request.
    run(dir.path(), 990_000, &mut journal, &mut receiver);
    let later = journal.state.clone().unwrap()["records"][&key].clone();
    assert_eq!(later["requestSha256"], sha(&sent));
    assert_eq!(later["refusedRequests"], record["refusedRequests"]);
}

#[test]
fn bibliography_uses_the_checked_quote_lines_and_holds_a_different_edition() {
    let (dir, rows) = fixtures(1);
    let mut row = rows[0].clone();
    let text = "Title\nαβ\nTheorem\nProof\n";
    let excerpt = "αβ\nTheorem\n";
    let start = "Title\n".len();
    row["source"]["locator"] = json!(format!(
        "same-side: bytes {start}..{} sha256 {}",
        start + excerpt.len(),
        sha(excerpt.as_bytes())
    ));
    let works = editorial::works(dir.path()).unwrap();
    let reference = |row: &Value| {
        editorial::reference(
            row,
            text,
            s(&row["source"]["url"]),
            row["source"]["authors"].as_array().unwrap(),
            &works,
        )
    };
    let r = reference(&row).unwrap();
    assert!(s(&r["url"]).ends_with("#L2-L3"));
    assert_eq!(r["translations"]["zh"]["locator"], "原稿第 2–3 行");
    row["source"]["locator"] = json!(format!(
        "quote_1: bytes 0..3 sha256 {}",
        sha(excerpt.as_bytes())
    ));
    assert!(reference(&row).is_err());
    row["source"]["locator"] = json!("Proposition 1");
    row["version"] = json!(2);
    assert!(reference(&row).is_err());
    for rejected in ["0 < p < 1", "2×4", "x²", "A₃(12n+7)"] {
        assert!(target_template::formula_title(rejected), "{rejected}");
    }
    for allowed in [
        "C² functions",
        "C¹² spaces",
        "U₂,₄",
        "PSL₂",
        "ℓ₁",
        "Tₘ",
        "Square metres (m²)",
    ] {
        assert!(!target_template::formula_title(allowed), "{allowed}");
    }
    assert!(!target_template::formula_title(
        "A164660 (2009), costs from $5 to $10"
    ));
}

/// Receiver clients of one pass that reach the same fixture receiver.
struct Shared(std::sync::Arc<std::sync::Mutex<MockReceiver>>);
impl Receiver for Shared {
    fn source(&mut self, id: &str) -> Result<Option<Value>> {
        self.0.lock().unwrap().source(id)
    }
    fn publication(&mut self, id: &str) -> Result<Reply> {
        self.0.lock().unwrap().publication(id)
    }
    fn publish(&mut self, key: &str, bytes: &[u8], recover: Option<&str>) -> Result<Reply> {
        self.0.lock().unwrap().publish(key, bytes, recover)
    }
    fn ready(&mut self, receipt: &Value, c: &Candidate) -> Result<Value> {
        self.0.lock().unwrap().ready(receipt, c)
    }
}
fn publish_with_clients(
    root: &Path,
    limit: usize,
    clients: usize,
    journal: &mut MemoryJournal,
    mock: &std::sync::Arc<std::sync::Mutex<MockReceiver>>,
) -> Value {
    let mut pool: Vec<Box<dyn Receiver + Send>> = (0..clients)
        .map(|_| Box::new(Shared(mock.clone())) as Box<dyn Receiver + Send>)
        .collect();
    reconcile_selected_with(
        root,
        SUBJECT,
        limit,
        10,
        1000,
        journal,
        &mut Shared(mock.clone()),
        &mut pool,
        SyncMode::Reconcile,
    )
    .unwrap()
}

#[test]
fn several_clients_publish_a_pass_in_batches_after_saving_every_intent() {
    let (dir, rows) = fixtures(5);
    let mock = std::sync::Arc::new(std::sync::Mutex::new(MockReceiver::new(&rows)));
    let mut journal = MemoryJournal::default();
    let report = publish_with_clients(dir.path(), 5, 2, &mut journal, &mock);
    assert_eq!(report["remote_mutations"], 5);
    assert_eq!(report["records"]["status_counts"]["accepted"], 5);
    let state = journal.state.unwrap();
    let mut ids = BTreeSet::new();
    for row in &rows {
        let record = &state["records"][sha(s(&row["identity"]).as_bytes())];
        assert_eq!(record["attempts"], 1);
        assert_eq!(record["httpStatus"], 200);
        assert!(journal.files.contains_key(s(&record["receiptPath"])));
        ids.insert(s(&record["remote"]["id"]).to_owned());
    }
    assert_eq!(ids.len(), 5);
    let mock = mock.lock().unwrap();
    assert_eq!(mock.calls.len(), 5);
    assert_eq!(
        mock.calls
            .iter()
            .map(|c| &c.0)
            .collect::<BTreeSet<_>>()
            .len(),
        5
    );
}

#[test]
fn an_unavailable_reply_records_its_whole_batch_and_sends_no_further_batch() {
    let (dir, rows) = fixtures(5);
    let mock = std::sync::Arc::new(std::sync::Mutex::new(MockReceiver::new(&rows)));
    {
        let mut mock = mock.lock().unwrap();
        mock.retry_at = None;
        mock.replies.push_back(Some(503));
        mock.replies.push_back(Some(200));
    }
    let mut journal = MemoryJournal::default();
    let report = publish_with_clients(dir.path(), 5, 2, &mut journal, &mock);
    // Both requests of the first batch were sent and both replies are saved.
    assert_eq!(mock.lock().unwrap().calls.len(), 2);
    assert_eq!(report["remote_mutations"], 2);
    let state = journal.state.unwrap();
    assert_eq!(state["receiverNextAttemptAt"], 1600);
    let records = state["records"].as_object().unwrap();
    assert_eq!(records.len(), 2);
    let statuses: BTreeSet<_> = records.values().map(|r| r["httpStatus"].as_u64()).collect();
    assert_eq!(statuses, BTreeSet::from([Some(200), Some(503)]));
    for record in records.values() {
        assert!(journal.files.contains_key(s(&record["receiptPath"])));
    }
}
