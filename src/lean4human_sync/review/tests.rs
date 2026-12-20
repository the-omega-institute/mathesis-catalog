use super::*;

fn packet() -> Value {
    let target = "import Mathlib\ndef wishpool_target_prop : Prop := ∀ n : ℕ, n = n\n";
    json!({"context":{"revision":1,"sourceRevision":"a".repeat(40),"targetDigest":sha(target.as_bytes())},
        "target_utf8":target,"frozen_manuscript":"Every natural number equals itself."})
}
fn supported() -> Value {
    let mut correspondence = serde_json::Map::new();
    for k in [
        "source_statement",
        "definitions",
        "hypotheses",
        "conclusion",
        "correspondence",
        "scope",
    ] {
        correspondence.insert(
            k.into(),
            json!("Checked exact equality on natural numbers, including zero."),
        );
    }
    let mut audit = json!({"clause":"all","verdict":"matches"});
    for k in [
        "quantifiers",
        "definitions",
        "hypotheses",
        "conclusion",
        "boundary_cases",
        "nonvacuity",
        "dependencies",
        "scope_and_credit",
    ] {
        audit[k] = json!(
            "Every natural number, including zero; equality reflexivity, original author retained."
        );
    }
    json!({"disposition":"supported","reason":"The complete equality proposition matches the original source.",
        "proposal":{"reading":{"en":{"motivation":"Equality reflexivity.","contribution":"No proof submitted.","credit":"Original author."},"zh":{"motivation":"等式自反性。","contribution":"尚未提交证明。","credit":"原作者。"}},
        "clauses":[{"id":"all","excerpt":"Every natural number equals itself.","lean_fragment":"def wishpool_target_prop : Prop := ∀ n : ℕ, n = n"}],
        "review_scope":{"correspondence":correspondence,"domains":"Natural numbers.","boundary_cases":"Includes zero.","nonvacuity":"Zero exists.","dependencies":"Equality."}},
        "audit":{"disposition":"supported","source_completeness_argument":"The complete original equality statement and every definition in the full Target agree: every natural number including zero equals itself, with no additional hypotheses, omitted cases or new proof claim.","clauses":[audit]}})
}
#[test]
fn exact_review_request_uses_host_coordinates_and_enforces_real_clause_provenance() {
    let p = packet();
    let output = supported();
    let request = review_request(&output, &p).unwrap();
    assert_eq!(request["sourceRevision"], p["context"]["sourceRevision"]);
    for change in ["excerpt", "lean_fragment"] {
        let mut wrong = output.clone();
        wrong["proposal"]["clauses"][0][change] = json!("invented");
        assert!(review_request(&wrong, &p).is_err());
    }
    let mut wrong = output.clone();
    wrong["audit"]["clauses"][0]["clause"] = json!("unmatched");
    assert!(review_request(&wrong, &p).is_err());
    let mut wrong = output.clone();
    wrong["proposal"]["reading"]["en"]["statement"] = json!("unrequested");
    assert!(review_request(&wrong, &p).is_err());
    let mut wrong = output.clone();
    wrong["audit"]["clauses"][0]["quantifiers"] = json!("");
    assert!(review_request(&wrong, &p).is_err());
    let mut wrong = output.clone();
    wrong["audit"]["clauses"][0]["conclusion"] = json!("Each M_j is unitary.");
    assert!(
        review_request(&wrong, &p).is_err(),
        "brief conclusions still need the actual correspondence reasoning"
    );
}
#[test]
fn discrepancy_never_becomes_a_supported_submission() {
    assert!(review_request(
        &json!({"disposition":"requires_revision","reason":"Missing n>0 hypothesis"}),
        &packet()
    )
    .is_err());
}
#[test]
fn frozen_github_coordinate_cannot_select_a_different_repo_revision_or_file() {
    let mut context = json!({"sourceRevision":"a".repeat(40),"manuscriptUrl":format!("https://github.com/lean4human/L4H-fixture/blob/{}/README.md","a".repeat(40))});
    assert!(raw_coordinate(&context, "manuscriptUrl", "L4H-fixture").is_ok());
    for url in [
        "https://github.com/other/repo/blob/main/README.md".to_string(),
        format!(
            "https://github.com/lean4human/L4H-fixture/blob/{}/../README.md",
            "a".repeat(40)
        ),
    ] {
        context["manuscriptUrl"] = json!(url);
        assert!(raw_coordinate(&context, "manuscriptUrl", "L4H-fixture").is_err());
    }
}

#[derive(Default)]
struct Memory {
    state: Option<Value>,
    files: BTreeMap<String, Vec<u8>>,
    saves: usize,
    fail: Option<usize>,
}
impl Journal for Memory {
    fn load(&mut self) -> Result<Option<Value>> {
        Ok(self.state.clone())
    }
    fn artifact(&mut self, path: &str) -> Result<Vec<u8>> {
        self.files
            .get(path)
            .cloned()
            .ok_or_else(|| Error::Invalid("missing fixture artifact".into()))
    }
    fn save(&mut self, state: &Value, files: BTreeMap<String, Vec<u8>>) -> Result<()> {
        self.saves += 1;
        if self.fail == Some(self.saves) {
            return Err(Error::Conflict("fixture checkpoint lost".into()));
        }
        for (path, bytes) in files {
            if let Some(old) = self.files.get(&path) {
                assert_eq!(old, &bytes);
            }
            self.files.insert(path, bytes);
        }
        self.state = Some(state.clone());
        Ok(())
    }
}
struct Remote {
    publication: Value,
    context: Value,
    source: Vec<u8>,
    lean: Vec<u8>,
    recovered: Vec<String>,
    submissions: Vec<Vec<u8>>,
    admit: bool,
    lose_post: bool,
    tamper: bool,
    reject_review: Option<&'static str>,
    accepted_review: Option<Vec<u8>>,
    publication_status: u16,
    publication_retry_at: Option<i64>,
    publication_reads: usize,
    fail_recovery: bool,
    ready_error_status: Option<u16>,
    ready_reads: usize,
    review_response_status: Option<u16>,
    review_retry_at: Option<i64>,
    review_disclosure: Option<Value>,
    disclosure_verified: bool,
    disclosure_reads: usize,
    context_status: Option<u16>,
}
impl Remote {
    fn reply(&self) -> Reply {
        Reply {
            status: 200,
            bytes: packed(&self.publication),
            retry_at: None,
            disclosure: None,
        }
    }
}
impl Receiver for Remote {
    fn disclosure(&mut self, observation: &Value) -> Result<Value> {
        self.disclosure_reads += 1;
        let mut updated = observation.clone();
        updated["verified"] = json!(self.disclosure_verified);
        Ok(updated)
    }
    fn source(&mut self, _: &str) -> Result<Option<Value>> {
        panic!("no current discovery for a frozen original")
    }
    fn publication(&mut self, id: &str) -> Result<Reply> {
        assert_eq!(self.publication["id"], id);
        self.publication_reads += 1;
        if self.publication_status != 200 {
            return Ok(Reply {
                status: self.publication_status,
                bytes: packed(&json!({"error":"publication_read_unavailable"})),
                retry_at: self.publication_retry_at,
                disclosure: None,
            });
        }
        Ok(self.reply())
    }
    fn publish(&mut self, _: &str, _: &[u8], recover: Option<&str>) -> Result<Reply> {
        let id = recover.expect("new publication POST forbidden");
        assert_eq!(self.publication["id"], id);
        self.recovered.push(id.into());
        if self.fail_recovery {
            self.publication["stage"] = json!("failed");
            self.publication["provisioning"]["errorCode"] = json!("installation_unavailable");
            return Ok(self.reply());
        }
        self.publication["stage"] = json!(if self.admit { "ready" } else { "provisioning" });
        self.publication["provisioning"]["errorCode"] = Value::Null;
        Ok(self.reply())
    }
    fn ready(&mut self, _: &Value, _: &Candidate) -> Result<Value> {
        self.ready_reads += 1;
        if let Some(status) = self.ready_error_status {
            return Err(Error::Http {
                service: "public receiver".into(),
                method: "GET".into(),
                path: "/api/v1/problems/original".into(),
                status,
                code: None,
                field: None,
                diagnostic: String::new(),
            });
        }
        ensure(!self.tamper, "wrong public Target")?;
        Ok(json!({"public_http_status":200,"bound":true}))
    }
}
impl Intake for Remote {
    fn context(&mut self, _: &str) -> Result<Reply> {
        if let Some(status) = self.context_status {
            return Ok(Reply {
                status,
                bytes: packed(&json!({"error":"problem_not_published"})),
                retry_at: None,
                disclosure: None,
            });
        }
        Ok(Reply {
            status: 200,
            bytes: packed(&self.context),
            retry_at: None,
            disclosure: None,
        })
    }
    fn submit_review(&mut self, _: &str, bytes: &[u8]) -> Result<Reply> {
        self.submissions.push(bytes.into());
        if self.context["state"] == "submitted"
            && self
                .accepted_review
                .as_ref()
                .is_some_and(|old| old != bytes)
        {
            return Ok(Reply {
                status: 409,
                bytes: packed(&json!({"error":"accepted_review_differs"})),
                retry_at: None,
                disclosure: None,
            });
        }
        if let Some(error) = self.reject_review {
            return Ok(Reply {
                status: self.review_response_status.unwrap_or(
                    if matches!(error, "invalid_source_review" | "formula_in_plain_text") {
                        400
                    } else {
                        503
                    },
                ),
                bytes: packed(&json!({"error":error})),
                retry_at: self.review_retry_at,
                disclosure: None,
            });
        }
        self.context["state"] = json!("submitted");
        self.context["revision"] = json!(2);
        self.accepted_review = Some(bytes.into());
        if self.lose_post {
            self.lose_post = false;
            return Err(Error::Uncertain("review accepted, response lost".into()));
        }
        Ok(Reply {
            status: 200,
            bytes: packed(&self.context),
            retry_at: None,
            disclosure: self.review_disclosure.clone(),
        })
    }
    fn fetch(&mut self, url: &str) -> Result<Vec<u8>> {
        if url.ends_with("README.md") {
            Ok(s(&self.publication["content"]["statement"])
                .as_bytes()
                .into())
        } else if url.ends_with("Target.lean") {
            Ok(if self.tamper {
                b"different target".to_vec()
            } else {
                self.lean.clone()
            })
        } else if url.ends_with("source.tex") {
            Ok(self.source.clone())
        } else {
            panic!("unexpected source fetch {url}")
        }
    }
}

#[test]
fn an_accepted_review_waits_for_private_disclosure_gets_before_any_replay_or_admission() {
    let (dir, mut journal, mut remote, key) = original();
    let frozen = journal.files.clone();
    remote.review_disclosure = Some(json!({"schema":"mathesis.lean4human-agent-disclosure.v1",
        "id":"01234567-89ab-4cde-8fab-0123456789ab","verified":false}));
    let first = step("subject", 1, dir.path(), 1000, &mut journal, &mut remote).unwrap();
    assert_eq!(
        first["events"][0]["stage"],
        "agent_disclosure_readback_wait"
    );
    assert_eq!(remote.submissions.len(), 1);
    let review = remote.submissions[0].clone();
    let original_recoveries = remote.recovered.len();
    let waiting = step("subject", 1, dir.path(), 1300, &mut journal, &mut remote).unwrap();
    assert_eq!(
        waiting["events"][0]["stage"],
        "agent_disclosure_readback_wait"
    );
    assert_eq!(
        remote.submissions.len(),
        1,
        "private read failure cannot repeat the source-review POST"
    );
    assert_eq!(
        remote.recovered.len(),
        original_recoveries,
        "private read failure cannot recover admission"
    );
    remote.disclosure_verified = true;
    remote.review_disclosure = None;
    remote.admit = true;
    let ready = step("subject", 1, dir.path(), 1600, &mut journal, &mut remote).unwrap();
    assert_eq!(ready["events"][0]["stage"], "ready");
    assert_eq!(remote.disclosure_reads, 2);
    assert_eq!(remote.submissions, [review.clone(), review]);
    assert_eq!(
        journal.state.as_ref().unwrap()["records"][&key]["agentDisclosureState"],
        "verified"
    );
    for (path, bytes) in frozen {
        assert_eq!(
            journal.files[&path], bytes,
            "frozen business evidence stays exact"
        );
    }
}
fn original() -> (tempfile::TempDir, Memory, Remote, String) {
    let dir = tempfile::tempdir().unwrap();
    let run = |args: &[&str]| cmd(args, Some(dir.path())).unwrap();
    run(&["git", "init", "-q"]);
    run(&["git", "config", "user.name", "Fixture"]);
    run(&["git", "config", "user.email", "fixture@example.invalid"]);
    let lean = s(&packet()["target_utf8"]).to_owned();
    let source = b"Complete original manuscript: every natural number equals itself.".to_vec();
    let identity = "mathesis-papers/fixture/direct-a";
    let key = sha(identity.as_bytes());
    let digest = sha(lean.as_bytes());
    let reading = json!({"en":{"title":"Reflexivity","statement":"Every natural number equals itself.","motivation":"Equality","contribution":"Reflexivity","credit":"Original Author"},"zh":{"title":"自反性","statement":"每个自然数等于其自身。","motivation":"等式","contribution":"自反性","credit":"原作者"}});
    let env =
        json!({"lean_toolchain":"leanprover/lean4:v4.35.0","mathlib_revision":"d".repeat(40)});
    let provenance = json!({"whole_proposal_sha256":"1".repeat(64),"whole_audit_sha256":"2".repeat(64),"proposal_sha256":"3".repeat(64),"audit_sha256":"4".repeat(64)});
    let mut fields = json!({});
    for f in [
        "definitions",
        "domains",
        "quantifiers",
        "assumptions",
        "conclusions",
        "boundaries",
        "nonvacuity",
        "prerequisites",
    ] {
        fields[f] = json!(
            "All natural numbers, including zero; ordinary equality, with no extra assumptions."
        );
    }
    let src = json!({"path":"source.tex","sha256":sha(&source),"locator":"Theorem 1"});
    let entry = json!({"id":"direct-a","kind":"written-result","lean":lean,"target_sha256":digest,"environment":env,"source":src,
        "reading":reading,"audit":{"verdict":"matches","argument":"The audited full target is precisely equality reflexivity for all natural numbers, including zero."},"provenance":provenance,
        "template":{"fields":fields},"lean_check":{"state":"passed","target_sha256":digest}});
    let bank = json!({"schema":"mathesis.direct-prepared-batch.v1","work":"fixture","version":1,"archive_sha256":"b".repeat(64),"authors":["Original Author"],"repository":{"revision":"a".repeat(40)},"entries":[entry]});
    std::fs::create_dir(dir.path().join("prepared-batch")).unwrap();
    write(&dir.path().join("prepared-batch/fixture.json"), &bank).unwrap();
    run(&["git", "add", "."]);
    run(&["git", "commit", "-qm", "curated fixture"]);
    let catalog = run(&["git", "rev-parse", "HEAD"]);
    let mut src = src;
    src["authors"] = json!(["Original Author"]);
    src["revision"] = json!("a".repeat(40));
    src["url"] = json!(format!(
        "https://github.com/mathesis-papers/fixture/blob/{}/source.tex",
        "a".repeat(40)
    ));
    let package = json!({"schema":"mathesis.prepared-paper-target-package.v1","identity":identity,"work":"fixture","version":1,"archive_sha256":"b".repeat(64),"repository":{"revision":"a".repeat(40)},"source":src,"source_utf8":String::from_utf8(source.clone()).unwrap(),"target":{"id":"direct-a","kind":"written-result","lean":lean,"sha256":digest,"environment":env,"reading":reading}});
    let package = packed(&package);
    let package_sha = sha(&package);
    let content = json!({"title":"Reflexivity","statement":reading["en"]["statement"],"leanStatement":lean,"targetRegistration":{"kind":"written-result"},"translations":{"zh":{"title":"自反性","statement":reading["zh"]["statement"]}}});
    let request = packed(&content);
    let problem = "L4H-20261210-120000-0001-Reflexivity";
    let publication = json!({"id":"000000000000000000000001","problemId":problem,"publishedBy":"subject","content":content,"stage":"failed","repository":{"id":"1"},"provisioning":{"errorCode":"installation_unavailable"}});
    let record = json!({"identity":identity,"idempotencyKey":uuid(&key),"catalogRevision":catalog,"requestSha256":sha(&request),"packageSha256":package_sha,"targetSha256":digest,"environment":env,"sourceState":"current","status":"receiver_failed","remote":{"id":publication["id"],"problemId":problem,"stage":"failed","repositoryId":"1"}});
    let context = json!({"revision":1,"sourceRevision":"c".repeat(40),"targetDigest":digest,"repositoryUrl":format!("https://github.com/lean4human/{problem}"),"reviewerOperation":"fixture-independent-original","state":"awaiting_review",
        "manuscriptUrl":format!("https://github.com/lean4human/{problem}/blob/{}/README.md","c".repeat(40)),"targetUrl":format!("https://github.com/lean4human/{problem}/blob/{}/lean/targets/proposition/Target.lean","c".repeat(40))});
    let memory = Memory {
        state: Some(
            json!({"schema":SCHEMA,"destination":DESTINATION,"subject":"subject","records":{key.clone():record}}),
        ),
        files: BTreeMap::from([
            (request_path(&key), request),
            (
                format!("lean4human-sync/packages/{package_sha}.json"),
                package,
            ),
        ]),
        ..Default::default()
    };
    (
        dir,
        memory,
        Remote {
            publication,
            context,
            source,
            lean: lean.into_bytes(),
            recovered: vec![],
            submissions: vec![],
            admit: false,
            lose_post: false,
            tamper: false,
            reject_review: None,
            accepted_review: None,
            publication_status: 200,
            publication_retry_at: None,
            publication_reads: 0,
            fail_recovery: false,
            ready_error_status: None,
            ready_reads: 0,
            review_disclosure: None,
            disclosure_verified: false,
            disclosure_reads: 0,
            review_response_status: None,
            review_retry_at: None,
            context_status: None,
        },
        key,
    )
}

fn unresolved_binding_fixture() -> (tempfile::TempDir, Memory, Remote, String, Value) {
    let (dir, mut memory, mut remote, key) = original();
    remote.publication["stage"] = json!("provisioning");
    let record = &mut memory.state.as_mut().unwrap()["records"][&key];
    record["remote"] = Value::Null;
    record["status"] = json!("sending");
    record["attempts"] = json!(1);
    let pin = json!({"identity":record["identity"],"request_sha256":record["requestSha256"],"package_sha256":record["packageSha256"],
        "publication_id":remote.publication["id"],"problem_id":remote.publication["problemId"],"repository_id":remote.publication["repository"]["id"]});
    (dir, memory, remote, key, pin)
}
fn write_binding(root: &Path, pin: &Value) {
    write(
        &root.join("lean4human-original-bindings.json"),
        &json!({"schema":"mathesis.lean4human-original-bindings.v1","entries":[pin]}),
    )
    .unwrap();
}

#[test]
fn pinned_management_read_reconnects_only_the_original_intent_without_a_receiver_post() {
    let (dir, mut memory, mut remote, key, pin) = unresolved_binding_fixture();
    let old_files = memory.files.clone();
    let record = memory.state.as_ref().unwrap()["records"][&key].clone();
    write_binding(dir.path(), &pin);
    let events =
        super::bindings::reconnect(dir.path(), "subject", 1000, &mut memory, &mut remote).unwrap();
    assert_eq!(events[0]["stage"], "original_publication_reconnected");
    assert_eq!(events[0]["receiver_mutations"], 0);
    let bound = memory.state.as_ref().unwrap()["records"][&key].clone();
    assert_eq!(bound["remote"]["id"], pin["publication_id"]);
    assert_eq!(
        bound["originalResolution"]["evidence_kind"],
        "receiver_management_read"
    );
    assert_eq!(bound["originalResolution"]["verified"], true);
    assert_eq!(bound["status"], "accepted");
    for field in [
        "identity",
        "idempotencyKey",
        "requestSha256",
        "packageSha256",
        "attempts",
    ] {
        assert_eq!(bound[field], record[field]);
    }
    assert!(
        super::bindings::reconnect(dir.path(), "subject", 1100, &mut memory, &mut remote)
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        remote.publication_reads, 1,
        "a bound original is not looked up again"
    );
    assert!(remote.recovered.is_empty());
    assert!(remote.submissions.is_empty());
    for (path, bytes) in old_files {
        assert_eq!(memory.files[&path], bytes);
    }
    let continued = step("subject", 1, dir.path(), 1100, &mut memory, &mut remote).unwrap();
    assert_eq!(continued["events"][0]["stage"], "review_submitted");
    assert_eq!(
        remote.submissions.len(),
        1,
        "normal original-ID intake resumes after the GET-only binding"
    );
}

#[test]
fn original_binding_rejects_changed_pins_key_or_an_unattempted_intent_before_receiver_io() {
    for field in [
        "request_sha256",
        "package_sha256",
        "key",
        "attempts",
        "duplicate",
    ] {
        let (dir, mut memory, mut remote, key, mut pin) = unresolved_binding_fixture();
        match field {
            "key" => {
                memory.state.as_mut().unwrap()["records"][&key]["idempotencyKey"] =
                    json!("different")
            }
            "attempts" => memory.state.as_mut().unwrap()["records"][&key]["attempts"] = json!(0),
            "duplicate" => {
                memory.state.as_mut().unwrap()["records"]["other"] =
                    json!({"remote":{"id":pin["publication_id"]}})
            }
            _ => pin[field] = json!("0".repeat(64)),
        }
        write_binding(dir.path(), &pin);
        assert!(
            super::bindings::reconnect(dir.path(), "subject", 1000, &mut memory, &mut remote)
                .is_err()
        );
        assert_eq!(remote.publication_reads, 0);
        assert!(remote.recovered.is_empty());
        assert!(remote.submissions.is_empty());
        assert!(memory.state.as_ref().unwrap()["records"][&key]["remote"].is_null());
    }
}

#[test]
fn original_binding_retains_a_rejected_read_and_never_adopts_changed_identity_or_content() {
    for field in ["owner", "target", "title", "repository", "status"] {
        let (dir, mut memory, mut remote, key, pin) = unresolved_binding_fixture();
        match field {
            "owner" => remote.publication["publishedBy"] = json!("another-account"),
            "target" => remote.publication["content"]["leanStatement"] = json!("different Target"),
            "title" => remote.publication["content"]["title"] = json!("edited title"),
            "repository" => remote.publication["repository"]["id"] = json!("99"),
            "status" => remote.publication_status = 503,
            _ => unreachable!(),
        }
        write_binding(dir.path(), &pin);
        assert!(
            super::bindings::reconnect(dir.path(), "subject", 1000, &mut memory, &mut remote)
                .is_err()
        );
        let record = &memory.state.as_ref().unwrap()["records"][&key];
        assert!(record["remote"].is_null());
        assert_eq!(record["originalResolution"]["verified"], false);
        assert!(memory
            .files
            .contains_key(s(&record["originalResolution"]["responsePath"])));
        assert!(remote.recovered.is_empty());
        assert!(remote.submissions.is_empty());
    }
}

#[test]
fn original_binding_honors_existing_backoff_and_refuses_conflicting_confirmed_coordinates() {
    let (dir, mut memory, mut remote, key, pin) = unresolved_binding_fixture();
    write_binding(dir.path(), &pin);
    memory.state.as_mut().unwrap()["records"][&key]["nextAttemptAt"] = json!(2000);
    assert!(
        super::bindings::reconnect(dir.path(), "subject", 1000, &mut memory, &mut remote)
            .unwrap()
            .is_empty()
    );
    assert_eq!(remote.publication_reads, 0);
    super::bindings::reconnect(dir.path(), "subject", 2000, &mut memory, &mut remote).unwrap();
    memory.state.as_mut().unwrap()["records"][&key]["remote"]["repositoryId"] = json!("99");
    assert!(
        super::bindings::reconnect(dir.path(), "subject", 2100, &mut memory, &mut remote).is_err()
    );
    assert_eq!(remote.publication_reads, 1);
}
#[test]
fn publication_reads_defer_transient_errors_preserve_evidence_and_honor_deadlines() {
    for (status, retry_at) in [
        (503, None),
        (503, Some(1900)),
        (429, Some(1900)),
        (403, None),
    ] {
        let (dir, mut memory, mut remote, key) = original();
        remote.publication_status = status;
        remote.publication_retry_at = retry_at;
        let result = step("subject", 1, dir.path(), 1000, &mut memory, &mut remote);
        let record = &memory.state.as_ref().unwrap()["records"][&key];
        assert_eq!(record["sourceReview"]["publicationReadHttpStatus"], status);
        let saved: Value = serde_json::from_slice(
            &memory.files[s(&record["sourceReview"]["publicationReadResponsePath"])],
        )
        .unwrap();
        assert_eq!(saved["error"], "publication_read_unavailable");
        assert!(remote.recovered.is_empty() && remote.submissions.is_empty());
        if status == 403 {
            assert!(result.is_err(), "authorization failures stay explicit");
            continue;
        }
        let result = result.unwrap();
        assert_eq!(result["events"][0]["http_status"], status);
        let wait = step("subject", 1, dir.path(), 1001, &mut memory, &mut remote).unwrap();
        assert!(arr(&wait["events"]).is_empty());
        assert_eq!(remote.publication_reads, 1);
        if retry_at.is_some() {
            assert_eq!(wait["waiting_until"], 1900);
        }
        remote.publication_status = 200;
        remote.publication_retry_at = None;
        let resumed = step("subject", 1, dir.path(), 1901, &mut memory, &mut remote).unwrap();
        assert_eq!(resumed["events"][0]["stage"], "review_submitted");
        assert_eq!(remote.recovered.len(), 1);
        assert_eq!(
            memory.state.as_ref().unwrap()["records"]
                .as_object()
                .unwrap()
                .len(),
            1
        );
    }
}

#[test]
fn failed_admission_recovery_waits_on_the_original_id_instead_of_replaying_every_pass() {
    let (dir, mut memory, mut remote, key) = original();
    step("subject", 1, dir.path(), 1000, &mut memory, &mut remote).unwrap();
    remote.fail_recovery = true;
    let result = step("subject", 1, dir.path(), 1301, &mut memory, &mut remote).unwrap();
    assert_eq!(result["events"][0]["stage"], "recovery_wait");
    let record = &memory.state.as_ref().unwrap()["records"][&key];
    assert_eq!(record["status"], "receiver_failed");
    assert_eq!(record["sourceReview"]["nextAttemptAt"], 1301 + HOUR);
    let before = remote.recovered.len();
    step("subject", 1, dir.path(), 1302, &mut memory, &mut remote).unwrap();
    assert_eq!(remote.recovered.len(), before);
    // The receiver's GitHub App installation was unavailable: the whole intake
    // waits, so no other waiting publication is failed by a further call.
    let state = memory.state.as_ref().unwrap();
    assert_eq!(state["receiverNextAttemptAt"], 1301 + RECEIVER_UNAVAILABLE);
    let waiting = step("subject", 1, dir.path(), 1500, &mut memory, &mut remote).unwrap();
    assert_eq!(waiting["waiting_until"], 1301 + RECEIVER_UNAVAILABLE);
    // The same failure again on the already failed original is its own wait.
    let again = 1301 + HOUR + 1;
    let result = step("subject", 1, dir.path(), again, &mut memory, &mut remote).unwrap();
    assert_eq!(result["events"][0]["stage"], "recovery_wait");
    assert_eq!(remote.recovered.len(), before + 1);
    assert!(result["waiting_until"].is_null());
    assert_eq!(
        memory.state.as_ref().unwrap()["receiverNextAttemptAt"],
        1301 + RECEIVER_UNAVAILABLE
    );
}

#[test]
fn an_unpublished_original_waits_for_its_review_context_without_ending_the_pass() {
    let (dir, mut memory, mut remote, key) = original();
    remote.context_status = Some(409);
    let report = step("subject", 1, dir.path(), 1000, &mut memory, &mut remote).unwrap();
    assert_eq!(report["events"][0]["stage"], "review_context_wait");
    assert_eq!(report["events"][0]["http_status"], 409);
    assert!(report["waiting_until"].is_null());
    assert!(remote.submissions.is_empty());
    let review = &memory.state.as_ref().unwrap()["records"][&key]["sourceReview"];
    assert_eq!(review["stage"], "review_context_wait");
    assert_eq!(review["contextHttpStatus"], 409);
    assert_eq!(review["nextAttemptAt"], 1300);
    let saved: Value =
        serde_json::from_slice(&memory.files[s(&review["contextResponsePath"])]).unwrap();
    assert_eq!(saved["error"], "problem_not_published");
    let reads = remote.publication_reads;
    step("subject", 1, dir.path(), 1001, &mut memory, &mut remote).unwrap();
    assert_eq!(remote.publication_reads, reads);
    remote.context_status = None;
    let resumed = step("subject", 1, dir.path(), 1301, &mut memory, &mut remote).unwrap();
    assert_eq!(resumed["events"][0]["stage"], "review_submitted");

    // A definite refusal of the context read is still an explicit error.
    let (dir, mut memory, mut remote, _) = original();
    remote.context_status = Some(404);
    let error = step("subject", 1, dir.path(), 1000, &mut memory, &mut remote).unwrap_err();
    assert!(error
        .to_string()
        .contains("review context unavailable (HTTP 404)"));
}

#[test]
fn the_first_503_of_an_original_makes_the_intake_wait_and_a_repeat_does_not() {
    let (dir, mut memory, mut remote, key) = original();
    remote.reject_review = Some("review_repository_unavailable");
    let first = step("subject", 1, dir.path(), 1000, &mut memory, &mut remote).unwrap();
    assert_eq!(first["events"][0]["stage"], "review_submission_wait");
    assert_eq!(first["waiting_until"], 1000 + RECEIVER_UNAVAILABLE);
    let blocked = step("subject", 1, dir.path(), 1400, &mut memory, &mut remote).unwrap();
    assert!(arr(&blocked["events"]).is_empty());
    assert_eq!(remote.submissions.len(), 1);
    let repeat = step("subject", 1, dir.path(), 1601, &mut memory, &mut remote).unwrap();
    assert_eq!(repeat["events"][0]["stage"], "review_submission_wait");
    assert_eq!(remote.submissions.len(), 2);
    assert!(repeat["waiting_until"].is_null());
    let state = memory.state.as_ref().unwrap();
    assert_eq!(state["receiverNextAttemptAt"], 1000 + RECEIVER_UNAVAILABLE);
    assert_eq!(
        state["records"][&key]["sourceReview"]["nextAttemptAt"],
        1901
    );
}

#[test]
fn unrelated_source_backoff_does_not_block_frozen_original_intake() {
    let (dir, mut memory, mut remote, key) = original();
    memory.state.as_mut().unwrap()["nextAttemptAt"] = json!(9000);
    let report = step("subject", 1, dir.path(), 1000, &mut memory, &mut remote).unwrap();
    assert_eq!(report["events"][0]["stage"], "review_submitted");
    assert_eq!(remote.recovered.len(), 1);
    assert_eq!(remote.submissions.len(), 1);
    assert_eq!(
        memory.state.as_ref().unwrap()["records"][&key]["remote"]["id"],
        remote.publication["id"]
    );
}

#[test]
fn a_rejected_publication_binding_keeps_the_raw_response_without_any_post() {
    let (dir, mut memory, mut remote, key) = original();
    remote.publication["content"]["leanStatement"] = json!("changed target");
    assert!(step("subject", 1, dir.path(), 1000, &mut memory, &mut remote).is_err());
    let review = &memory.state.as_ref().unwrap()["records"][&key]["sourceReview"];
    assert_eq!(review["publicationReadHttpStatus"], 200);
    assert_eq!(
        memory.files[s(&review["publicationReadResponsePath"])],
        packed(&remote.publication)
    );
    assert!(remote.recovered.is_empty() && remote.submissions.is_empty());
}

#[test]
fn admission_ready_is_verified_immediately_and_delayed_public_reads_retry_without_another_post() {
    for public_status in [None, Some(404), Some(503)] {
        let (dir, mut memory, mut remote, key) = original();
        step("subject", 1, dir.path(), 1000, &mut memory, &mut remote).unwrap();
        let original_request = memory.files
            [s(&memory.state.as_ref().unwrap()["records"][&key]["sourceReview"]["requestPath"])]
        .clone();
        remote.admit = true;
        remote.ready_error_status = public_status;
        let report = step("subject", 1, dir.path(), 1301, &mut memory, &mut remote).unwrap();
        assert_eq!(remote.ready_reads, 1);
        let record = &memory.state.as_ref().unwrap()["records"][&key];
        assert!(record["sourceReview"]["admissionResponsePath"].is_string());
        if public_status.is_none() {
            assert_eq!(report["events"][0]["stage"], "ready");
            assert_eq!(record["status"], "ready");
            assert!(record["readyEvidencePath"].is_string());
        } else {
            assert_eq!(report["events"][0]["stage"], "awaiting_public_readback");
            assert!(record["readyEvidencePath"].is_null());
            assert!(record["sourceReview"]["publicReadbackError"].is_string());
            let posts = (remote.recovered.len(), remote.submissions.len());
            step("subject", 1, dir.path(), 1302, &mut memory, &mut remote).unwrap();
            assert_eq!(remote.ready_reads, 1);
            remote.ready_error_status = None;
            let resumed = step("subject", 1, dir.path(), 1422, &mut memory, &mut remote).unwrap();
            assert_eq!(resumed["events"][0]["stage"], "ready");
            assert_eq!((remote.recovered.len(), remote.submissions.len()), posts);
        }
        let record = &memory.state.as_ref().unwrap()["records"][&key];
        assert_eq!(
            memory.files[s(&record["sourceReview"]["requestPath"])],
            original_request
        );
        let ready_reply: Value =
            serde_json::from_slice(&memory.files[s(&record["publicationReceiptPath"])]).unwrap();
        assert_eq!(ready_reply["stage"], "ready");
    }
}

#[test]
fn a_ready_admission_with_changed_public_target_stays_an_explicit_error() {
    let (dir, mut memory, mut remote, key) = original();
    step("subject", 1, dir.path(), 1000, &mut memory, &mut remote).unwrap();
    remote.admit = true;
    remote.tamper = true;
    assert!(step("subject", 1, dir.path(), 1301, &mut memory, &mut remote).is_err());
    let record = &memory.state.as_ref().unwrap()["records"][&key];
    assert_ne!(record["status"], "ready");
    assert!(record["readyEvidencePath"].is_null());
    assert!(record["sourceReview"]["admissionResponsePath"].is_string());
    assert_eq!(
        record["sourceReview"]["publicReadbackError"],
        "wrong public Target"
    );
}

#[test]
fn curated_original_recovers_submits_and_becomes_ready_without_any_model_or_new_publication() {
    let (dir, mut memory, mut remote, key) = original();
    let report = step("subject", 1, dir.path(), 1000, &mut memory, &mut remote).unwrap();
    assert_eq!(report["new_publications"], 0);
    assert_eq!(remote.recovered.len(), 1);
    assert_eq!(remote.submissions.len(), 1);
    let request: Value = serde_json::from_slice(&remote.submissions[0]).unwrap();
    schema(&request, &serde_json::from_str(INPUT_SCHEMA).unwrap()).unwrap();
    assert!(s(&request["audit"]["source_completeness_argument"])
        .contains("Reused the existing Mathesis independent curation audit verbatim"));
    // The sender's last bound receipt predates source review and admission.
    let pending_bytes = remote.reply().bytes;
    let pending_path = format!("lean4human-sync/receipts/{}.json", sha(&pending_bytes));
    memory
        .files
        .insert(pending_path.clone(), pending_bytes.clone());
    memory.state.as_mut().unwrap()["records"][&key]["publicationReceiptPath"] = json!(pending_path);
    let original = remote.submissions[0].clone();
    remote.admit = true;
    step("subject", 1, dir.path(), 1301, &mut memory, &mut remote).unwrap();
    assert_eq!(remote.submissions[1], original);
    step("subject", 1, dir.path(), 1602, &mut memory, &mut remote).unwrap();
    assert_eq!(
        memory.state.as_ref().unwrap()["records"][&key]["status"],
        "ready"
    );
    let record = &memory.state.as_ref().unwrap()["records"][&key];
    let result_receipt: Value =
        serde_json::from_slice(&memory.files[s(&record["publicationReceiptPath"])]).unwrap();
    assert_eq!(result_receipt, remote.publication);
    assert_eq!(result_receipt["stage"], "ready");
    assert_eq!(memory.files[&pending_path], pending_bytes);
    assert_eq!(
        memory.state.as_ref().unwrap()["records"]
            .as_object()
            .unwrap()
            .len(),
        1
    );
}
#[test]
fn accepted_review_lost_response_resumes_the_same_saved_bytes_and_original_id() {
    let (dir, mut memory, mut remote, key) = original();
    remote.lose_post = true;
    assert!(step("subject", 1, dir.path(), 1000, &mut memory, &mut remote).is_err());
    assert!(
        memory.state.as_ref().unwrap()["records"][&key]["sourceReview"]["requestPath"].is_string()
    );
    let request = remote.submissions[0].clone();
    step("subject", 1, dir.path(), 1301, &mut memory, &mut remote).unwrap();
    assert_eq!(
        remote.submissions.len(),
        2,
        "resume must replay the original review"
    );
    assert!(
        remote.submissions.iter().all(|bytes| bytes == &request),
        "saved review bytes must remain exact"
    );
    assert_eq!(remote.recovered.len(), 2);
}
#[test]
fn changed_frozen_target_or_missing_curation_never_posts_supported_evidence() {
    for tamper in [true, false] {
        let (dir, mut memory, mut remote, key) = original();
        remote.tamper = tamper;
        if !tamper {
            let path = dir.path().join("prepared-batch/fixture.json");
            let mut bank = read(&path).unwrap();
            bank["entries"][0]["audit"]["argument"] = json!("");
            write(&path, &bank).unwrap();
            cmd(&["git", "add", "."], Some(dir.path())).unwrap();
            cmd(
                &["git", "commit", "-qm", "missing audit evidence"],
                Some(dir.path()),
            )
            .unwrap();
            memory.state.as_mut().unwrap()["records"][&key]["catalogRevision"] =
                json!(cmd(&["git", "rev-parse", "HEAD"], Some(dir.path())).unwrap());
        }
        assert!(step("subject", 1, dir.path(), 1000, &mut memory, &mut remote).is_err());
        assert!(remote.submissions.is_empty());
    }
}
#[test]
fn lost_checkpoint_before_review_post_preserves_original_intent_and_makes_no_submission() {
    let (dir, mut memory, mut remote, _) = original();
    memory.fail = Some(1);
    assert!(step("subject", 1, dir.path(), 1000, &mut memory, &mut remote).is_err());
    assert!(remote.submissions.is_empty());
    assert!(remote.recovered.is_empty());
}

#[test]
fn a_definitely_rejected_review_can_be_repaired_without_losing_the_original_request() {
    let (dir, mut memory, mut remote, key) = original();
    remote.reject_review = Some("invalid_source_review");
    let rejected = step("subject", 1, dir.path(), 1000, &mut memory, &mut remote).unwrap();
    assert_eq!(rejected["events"][0]["stage"], "review_rejected");
    assert_eq!(rejected["events"][0]["retry_at"], 1000 + HOUR);
    assert_eq!(rejected["records"]["review_rejections"], 1);
    // The same bytes are not posted again before the hourly revisit.
    let quiet = step("subject", 1, dir.path(), 1301, &mut memory, &mut remote).unwrap();
    assert_eq!(quiet["events"], json!([]));
    assert_eq!(remote.submissions.len(), 1);
    // The retained production-style legacy request carried a short conclusion
    // without the existing audit argument. The upgraded adapter must revise it
    // only after the definite rejection, keeping both byte-addressed artifacts.
    let mut old: Value = serde_json::from_slice(&remote.submissions[0]).unwrap();
    old["audit"]["clauses"][0]["conclusion"] = json!("Each M_j is unitary.");
    let bytes = packed(&old);
    let old_path = format!("lean4human-sync/receipts/{}.json", sha(&bytes));
    memory.files.insert(old_path.clone(), bytes);
    memory.state.as_mut().unwrap()["records"][&key]["sourceReview"]["requestPath"] =
        json!(old_path);
    remote.reject_review = None;
    let result = step(
        "subject",
        1,
        dir.path(),
        1001 + HOUR,
        &mut memory,
        &mut remote,
    )
    .unwrap();
    assert_eq!(result["events"][0]["stage"], "review_submitted");
    let review = &memory.state.as_ref().unwrap()["records"][&key]["sourceReview"];
    assert_eq!(review["rejectedRequestPaths"], json!([old_path]));
    assert_ne!(review["requestPath"], old_path);
    assert!(memory.files.contains_key(s(&review["requestPath"])));
    assert!(memory.files.contains_key(&old_path));
}

#[test]
fn a_formula_refusal_of_a_review_reading_concerns_that_original_and_the_pass_continues() {
    let (dir, mut memory, mut remote, key) = original();
    remote.reject_review = Some("formula_in_plain_text");
    let rejected = step("subject", 1, dir.path(), 1000, &mut memory, &mut remote).unwrap();
    assert_eq!(rejected["events"][0]["stage"], "review_rejected");
    assert_eq!(rejected["events"][0]["http_status"], 400);
    assert_eq!(rejected["events"][0]["retry_at"], 1000 + HOUR);
    assert_eq!(rejected["records"]["review_rejections"], 1);
    let review = memory.state.as_ref().unwrap()["records"][&key]["sourceReview"].clone();
    assert_eq!(review["stage"], "review_rejected");
    assert_eq!(review["lastError"], "formula_in_plain_text");
    assert!(memory.files.contains_key(s(&review["requestPath"])));
    assert!(memory
        .files
        .contains_key(s(&review["submissionResponsePath"])));
    // The refusal is not a receiver outage: no shared wait is set.
    assert!(memory.state.as_ref().unwrap()["receiverNextAttemptAt"]
        .as_i64()
        .is_none_or(|wait| wait <= 1000));
    let quiet = step("subject", 1, dir.path(), 1301, &mut memory, &mut remote).unwrap();
    assert_eq!(quiet["events"], json!([]));
    assert_eq!(remote.submissions.len(), 1);
}

fn retained_reading_entry(packet: &Value, reading: &Value) -> Value {
    let mut replacement = reading.clone();
    replacement["en"]["motivation"] =
        json!("Explain the same original statement in ordinary words for the source review.");
    replacement["en"]["contribution"] = json!(
        "The original author's unchanged argument establishes equality for every natural number."
    );
    replacement["zh"]["motivation"] =
        json!("用普通文字说明原命题在来源审核中的作用，数学命题保持一致。");
    replacement["zh"]["contribution"] =
        json!("原作者的既有论证给出每个自然数与其自身相等，保留原证明的范围。");
    json!({"identity":"mathesis-papers/fixture/direct-a","source_sha256":packet["source"]["sha256"],
        "target_sha256":packet["context"]["targetDigest"],"review":{"original_sha256":digest(reading),"replacement":replacement}})
}

#[test]
fn a_rejected_historical_reading_can_be_reworded_with_exact_original_bindings() {
    let (dir, mut memory, mut remote, key) = original();
    remote.reject_review = Some("formula_in_plain_text");
    step("subject", 1, dir.path(), 1000, &mut memory, &mut remote).unwrap();
    let record = memory.state.as_ref().unwrap()["records"][&key].clone();
    let old_path = record["sourceReview"]["requestPath"].clone();
    let original_files = memory.files.clone();
    let packet: Value =
        serde_json::from_slice(&memory.files[s(&record["sourceReview"]["inputPath"])]).unwrap();
    let old: Value = serde_json::from_slice(&remote.submissions[0]).unwrap();
    let entry = retained_reading_entry(&packet, &old["proposal"]["reading"]);
    write(
        &dir.path().join("lean4human-editorial-text.json"),
        &json!({"schema":"mathesis.lean4human-editorial-text.v1","entries":[entry.clone()]}),
    )
    .unwrap();
    remote.reject_review = None;
    let result = step(
        "subject",
        1,
        dir.path(),
        1001 + HOUR,
        &mut memory,
        &mut remote,
    )
    .unwrap();
    assert_eq!(result["events"][0]["stage"], "review_submitted");
    let revised: Value = serde_json::from_slice(&remote.submissions[1]).unwrap();
    assert_eq!(
        revised["proposal"]["reading"],
        entry["review"]["replacement"]
    );
    for field in ["sourceRevision", "targetDigest", "revision"] {
        assert_eq!(revised[field], old[field]);
    }
    assert_eq!(revised["proposal"]["clauses"], old["proposal"]["clauses"]);
    assert_eq!(
        revised["proposal"]["review_scope"],
        old["proposal"]["review_scope"]
    );
    assert_eq!(revised["audit"]["clauses"], old["audit"]["clauses"]);
    let current = &memory.state.as_ref().unwrap()["records"][&key];
    assert_eq!(current["requestSha256"], record["requestSha256"]);
    assert_eq!(current["idempotencyKey"], record["idempotencyKey"]);
    assert_eq!(current["remote"]["id"], record["remote"]["id"]);
    assert_eq!(
        current["sourceReview"]["rejectedRequestPaths"],
        json!([old_path])
    );
    for (path, bytes) in original_files {
        assert_eq!(memory.files[&path], bytes);
    }
    // An accepted replay must construct the same revised request next time.
    step(
        "subject",
        1,
        dir.path(),
        2001 + HOUR,
        &mut memory,
        &mut remote,
    )
    .unwrap();
    assert_eq!(remote.submissions[1], remote.submissions[2]);
}

#[test]
fn historical_reading_mapping_refuses_changed_source_target_identity_text_or_extra_fields() {
    let (dir, mut memory, mut remote, key) = original();
    remote.reject_review = Some("formula_in_plain_text");
    step("subject", 1, dir.path(), 1000, &mut memory, &mut remote).unwrap();
    let record = memory.state.as_ref().unwrap()["records"][&key].clone();
    let packet: Value =
        serde_json::from_slice(&memory.files[s(&record["sourceReview"]["inputPath"])]).unwrap();
    let old: Value = serde_json::from_slice(&remote.submissions[0]).unwrap();
    let entry = retained_reading_entry(&packet, &old["proposal"]["reading"]);
    for pointer in [
        "/identity",
        "/source_sha256",
        "/target_sha256",
        "/review/original_sha256",
    ] {
        let mut wrong = entry.clone();
        *wrong.pointer_mut(pointer).unwrap() = json!(if pointer == "/identity" {
            "mathesis-papers/other/direct-a".to_owned()
        } else {
            "0".repeat(64)
        });
        assert!(super::super::editorial::review_reading(
            &packet,
            &old["proposal"]["reading"],
            Some(&wrong)
        )
        .is_err());
    }
    for (field, value) in [
        ("statement", "Every number is positive."),
        ("motivation", "A sum $x+y$ proves the result."),
    ] {
        let mut wrong = entry.clone();
        wrong["review"]["replacement"]["en"][field] = json!(value);
        write(
            &dir.path().join("lean4human-editorial-text.json"),
            &json!({"schema":"mathesis.lean4human-editorial-text.v1","entries":[wrong]}),
        )
        .unwrap();
        assert!(super::super::editorial::review_text(
            dir.path(),
            "mathesis-papers/fixture/direct-a"
        )
        .is_err());
    }
}

#[test]
fn uncertain_review_outcome_resolves_old_bytes_before_a_pinned_reading_change() {
    let (dir, mut memory, mut remote, key) = original();
    remote.reject_review = Some("review_repository_unavailable");
    step("subject", 1, dir.path(), 1000, &mut memory, &mut remote).unwrap();
    let record = memory.state.as_ref().unwrap()["records"][&key].clone();
    let packet: Value =
        serde_json::from_slice(&memory.files[s(&record["sourceReview"]["inputPath"])]).unwrap();
    let old = remote.submissions[0].clone();
    let request: Value = serde_json::from_slice(&old).unwrap();
    let entry = retained_reading_entry(&packet, &request["proposal"]["reading"]);
    write(
        &dir.path().join("lean4human-editorial-text.json"),
        &json!({"schema":"mathesis.lean4human-editorial-text.v1","entries":[entry]}),
    )
    .unwrap();
    step("subject", 1, dir.path(), 2000, &mut memory, &mut remote).unwrap();
    assert_eq!(remote.submissions, [old.clone(), old]);
    assert_eq!(
        memory.state.as_ref().unwrap()["records"][&key]["sourceReview"]["requestPath"],
        record["sourceReview"]["requestPath"]
    );
}

#[test]
fn the_review_states_the_published_plain_wording_of_a_replaced_value_and_credit() {
    let (dir, mut memory, mut remote, key) = original();
    // The publication of this original carries reviewed plain-language wording.
    let mut content = remote.publication["content"].clone();
    content["targetRegistration"]["value"] = json!({
        "en":"The comparison needs this equality at every index.\n\nThe proof reads it off the definition.",
        "zh":"比较在每个指标处都需要这个等式。\n\n证明直接由定义读出。"});
    content["targetRegistration"]["priorCredit"] =
        json!("Stated and proved by the original author in the cited source.");
    let request = packed(&content);
    let record = &mut memory.state.as_mut().unwrap()["records"][&key];
    record["requestSha256"] = json!(sha(&request));
    memory.files.insert(request_path(&key), request);
    remote.publication["content"] = content.clone();
    write(
        &dir.path().join("lean4human-editorial-text.json"),
        &json!({"schema":"mathesis.lean4human-editorial-text.v1","entries":[{
            "identity":"mathesis-papers/fixture/direct-a",
            "source_sha256":"a".repeat(64),"target_sha256":"b".repeat(64),
            "value":{"original_sha256":"c".repeat(64),
                "en":content["targetRegistration"]["value"]["en"],
                "zh":content["targetRegistration"]["value"]["zh"]},
            "credit":{"original_sha256":"c".repeat(64),
                "en":content["targetRegistration"]["priorCredit"],
                "zh":"由原作者在所引来源中陈述并证明。"}}]}),
    )
    .unwrap();
    let result = step("subject", 1, dir.path(), 1000, &mut memory, &mut remote).unwrap();
    assert_eq!(result["events"][0]["stage"], "review_submitted");
    let review: Value = serde_json::from_slice(&remote.submissions[0]).unwrap();
    let reading = &review["proposal"]["reading"];
    assert_eq!(
        reading["en"]["motivation"],
        "The comparison needs this equality at every index."
    );
    assert_eq!(
        reading["en"]["contribution"],
        "The proof reads it off the definition."
    );
    assert_eq!(
        reading["zh"]["motivation"],
        "比较在每个指标处都需要这个等式。"
    );
    assert_eq!(reading["zh"]["contribution"], "证明直接由定义读出。");
    assert_eq!(
        reading["en"]["credit"],
        content["targetRegistration"]["priorCredit"]
    );
    assert_eq!(reading["zh"]["credit"], "由原作者在所引来源中陈述并证明。");
    assert!(s(&review["audit"]["source_completeness_argument"])
        .contains("published plain-language wording"));
    // The clause, the Target fragment and the audited fields keep the curated bytes.
    assert_eq!(
        review["proposal"]["clauses"][0]["excerpt"],
        "Every natural number equals itself."
    );
}

#[test]
fn a_publication_without_a_registered_replacement_keeps_the_curated_review_reading() {
    let (dir, mut memory, mut remote, key) = original();
    let mut content = remote.publication["content"].clone();
    // Historical requests carry other text in these fields; without a reviewed
    // replacement equal to the published text, the review is unchanged.
    content["targetRegistration"]["value"] =
        json!({"en":"Some earlier\n\nregistered wording","zh":"较早的\n\n登记文字"});
    content["targetRegistration"]["priorCredit"] = json!("{\"authors\":[]}");
    let request = packed(&content);
    let record = &mut memory.state.as_mut().unwrap()["records"][&key];
    record["requestSha256"] = json!(sha(&request));
    memory.files.insert(request_path(&key), request);
    remote.publication["content"] = content;
    step("subject", 1, dir.path(), 1000, &mut memory, &mut remote).unwrap();
    let review: Value = serde_json::from_slice(&remote.submissions[0]).unwrap();
    let reading = &review["proposal"]["reading"];
    assert_eq!(reading["en"]["motivation"], "Equality");
    assert_eq!(reading["en"]["contribution"], "Reflexivity");
    assert_eq!(reading["zh"]["motivation"], "等式");
    assert_eq!(reading["zh"]["contribution"], "自反性");
    assert!(s(&reading["en"]["credit"]).starts_with("Original Author"));
    assert!(!s(&review["audit"]["source_completeness_argument"])
        .contains("published plain-language wording"));
}

#[test]
fn transient_source_review_responses_keep_original_bytes_and_honor_retry_deadlines() {
    for (status, retry_at, due) in [
        (503, None, 1601),
        (503, Some(1700), 1701),
        (429, Some(1800), 1801),
    ] {
        let (dir, mut memory, mut remote, key) = original();
        remote.reject_review = Some("review_repository_unavailable");
        remote.review_response_status = Some(status);
        remote.review_retry_at = retry_at;
        let first = step("subject", 1, dir.path(), 1000, &mut memory, &mut remote).unwrap();
        assert_eq!(first["events"][0]["stage"], "review_submission_wait");
        let review = &memory.state.as_ref().unwrap()["records"][&key]["sourceReview"];
        assert_eq!(review["submissionHttpStatus"], status);
        assert_eq!(review["submissionRetryAt"], json!(retry_at));
        assert_eq!(review["lastError"], "review_repository_unavailable");
        let saved: Value =
            serde_json::from_slice(&memory.files[s(&review["submissionResponsePath"])]).unwrap();
        assert_eq!(saved["error"], "review_repository_unavailable");
        let original = remote.submissions[0].clone();
        let reads = remote.publication_reads;
        let wait = step("subject", 1, dir.path(), 1001, &mut memory, &mut remote).unwrap();
        assert!(arr(&wait["events"]).is_empty());
        assert_eq!(remote.submissions.len(), 1);
        assert_eq!(remote.publication_reads, reads);
        remote.reject_review = None;
        remote.review_response_status = None;
        remote.review_retry_at = None;
        let resumed = step("subject", 1, dir.path(), due, &mut memory, &mut remote).unwrap();
        assert_eq!(resumed["events"][0]["stage"], "review_submitted");
        assert_eq!(remote.submissions[1], original);
        assert_eq!(
            memory.state.as_ref().unwrap()["records"]
                .as_object()
                .unwrap()
                .len(),
            1
        );
    }
}

#[test]
fn a_503_body_cannot_authorize_replacing_an_uncertain_original_review() {
    let (dir, mut memory, mut remote, key) = original();
    remote.reject_review = Some("invalid_source_review");
    remote.review_response_status = Some(503);
    step("subject", 1, dir.path(), 1000, &mut memory, &mut remote).unwrap();
    let mut old: Value = serde_json::from_slice(&remote.submissions[0]).unwrap();
    old["audit"]["clauses"][0]["conclusion"] = json!("brief original review");
    let bytes = packed(&old);
    let path = format!("lean4human-sync/receipts/{}.json", sha(&bytes));
    memory.files.insert(path.clone(), bytes.clone());
    memory.state.as_mut().unwrap()["records"][&key]["sourceReview"]["requestPath"] = json!(path);
    step("subject", 1, dir.path(), 1601, &mut memory, &mut remote).unwrap();
    assert_eq!(remote.submissions[1], bytes);
    assert_eq!(
        memory.state.as_ref().unwrap()["records"][&key]["sourceReview"]["requestPath"],
        path
    );
    remote.review_response_status = Some(400);
    let resolved = step("subject", 1, dir.path(), 1902, &mut memory, &mut remote).unwrap();
    assert_eq!(
        resolved["events"][0]["stage"],
        "resolved_original_review_response"
    );
    assert_eq!(remote.submissions[2], bytes);
    remote.reject_review = None;
    remote.review_response_status = None;
    step("subject", 1, dir.path(), 1933, &mut memory, &mut remote).unwrap();
    assert_ne!(remote.submissions[3], bytes);
    assert_eq!(
        memory.state.as_ref().unwrap()["records"][&key]["sourceReview"]["rejectedRequestPaths"],
        json!([path])
    );
}

#[test]
fn accepted_review_replay_defers_a_503_before_any_admission_recovery() {
    let (dir, mut memory, mut remote, key) = original();
    step("subject", 1, dir.path(), 1000, &mut memory, &mut remote).unwrap();
    let original = remote.submissions[0].clone();
    let recoveries = remote.recovered.len();
    remote.reject_review = Some("review_repository_unavailable");
    let wait = step("subject", 1, dir.path(), 1301, &mut memory, &mut remote).unwrap();
    assert_eq!(wait["events"][0]["stage"], "review_submission_wait");
    assert_eq!(remote.recovered.len(), recoveries);
    assert_eq!(remote.submissions[1], original);
    assert_eq!(
        memory.state.as_ref().unwrap()["records"][&key]["sourceReview"]["submissionHttpStatus"],
        503
    );
    step("subject", 1, dir.path(), 1302, &mut memory, &mut remote).unwrap();
    assert_eq!(remote.submissions.len(), 2);
    remote.reject_review = None;
    step("subject", 1, dir.path(), 1902, &mut memory, &mut remote).unwrap();
    assert_eq!(remote.submissions[2], original);
    assert_eq!(remote.recovered.len(), recoveries + 1);
}

#[test]
fn a_temporary_error_requires_resolution_of_old_bytes_before_any_review_revision() {
    let (dir, mut memory, mut remote, key) = original();
    remote.reject_review = Some("review_repository_unavailable");
    let wait = step("subject", 1, dir.path(), 1000, &mut memory, &mut remote).unwrap();
    assert_eq!(wait["events"][0]["stage"], "review_submission_wait");
    let mut old: Value = serde_json::from_slice(&remote.submissions[0]).unwrap();
    old["audit"]["clauses"][0]["conclusion"] = json!("Each M_j is unitary.");
    let bytes = packed(&old);
    let old_path = format!("lean4human-sync/receipts/{}.json", sha(&bytes));
    memory.files.insert(old_path.clone(), bytes.clone());
    memory.state.as_mut().unwrap()["records"][&key]["sourceReview"]["requestPath"] =
        json!(old_path);
    remote.reject_review = Some("invalid_source_review");
    let result = step("subject", 1, dir.path(), 1601, &mut memory, &mut remote).unwrap();
    assert_eq!(
        result["events"][0]["stage"],
        "resolved_original_review_response"
    );
    assert!(
        remote.submissions[1] == bytes,
        "temporary failure must replay the old request first"
    );
    assert_eq!(
        memory.state.as_ref().unwrap()["records"][&key]["sourceReview"]["requestPath"],
        old_path
    );
    remote.reject_review = None;
    let result = step("subject", 1, dir.path(), 1632, &mut memory, &mut remote).unwrap();
    assert_eq!(result["events"][0]["stage"], "review_submitted");
    assert_ne!(
        memory.state.as_ref().unwrap()["records"][&key]["sourceReview"]["requestPath"],
        old_path
    );
}

#[test]
fn new_deliveries_wait_for_production_readiness_and_available_capacity() {
    let mut state = json!({"records":{"baseline":{"status":"ready","remote":{"id":"one"}}}});
    assert!(!replenishment_allowed(&state, 2).unwrap());
    state["records"]["second"] = json!({"status":"ready","remote":{"id":"two"}});
    assert!(replenishment_allowed(&state, 2).unwrap());
    state["records"]["pending"] = json!({"status":"accepted","remote":{"id":"three"}});
    assert!(!replenishment_allowed(&state, 1).unwrap());
    assert!(replenishment_allowed(&state, 2).unwrap());
    state["records"]["unknown"] = json!({"status":"sending","attempts":1});
    assert!(
        !replenishment_allowed(&state, 2).unwrap(),
        "unconfirmed originals consume delivery capacity"
    );
}

#[test]
fn waiting_admissions_do_not_starve_unused_capacity_or_each_other() {
    let waiting = |id: &str, at: i64| json!({"remote":{"id":id},"status":"accepted","sourceReview":{"requestPath":"retained original request","lastAttemptAt":at,"nextAttemptAt":990}});
    let mut state = json!({"records":{
        "older":waiting("one",700),
        "recent":waiting("two",800),
        "untouched":{"remote":{"id":"three"},"status":"accepted"},
        "deferred":{"remote":{"id":"four"},"status":"accepted","sourceReview":{"nextAttemptAt":5000}},
        "unknown":{"status":"sending"}
    }});
    assert_eq!(
        due_originals(&state, 1000, 2, 3).unwrap(),
        ["untouched", "older"],
        "free capacity must progress an untouched original before repeating all waiting reviews"
    );
    assert_eq!(
        due_originals(&state, 1000, 2, 2).unwrap(),
        ["older", "recent"]
    );
    state["records"]["untouched"]["sourceReview"] =
        json!({"requestPath":"newly saved request","lastAttemptAt":1000,"nextAttemptAt":1120});
    assert_eq!(
        due_originals(&state, 1201, 2, 3).unwrap(),
        ["older", "recent"]
    );
}

#[test]
fn configured_intake_capacity_bounds_original_source_submissions() {
    let (dir, mut memory, mut remote, key) = original();
    for k in ["busy1", "busy2"] {
        let mut busy = memory.state.as_ref().unwrap()["records"][&key].clone();
        busy["sourceReview"] = json!({"requestPath":"held original request","nextAttemptAt":9000});
        memory.state.as_mut().unwrap()["records"][k] = busy;
    }
    let result =
        step_with_capacity("subject", 4, dir.path(), 1000, &mut memory, &mut remote, 2).unwrap();
    assert!(arr(&result["events"]).is_empty());
    assert!(remote.submissions.is_empty());
    let result =
        step_with_capacity("subject", 4, dir.path(), 1001, &mut memory, &mut remote, 3).unwrap();
    assert_eq!(result["events"][0]["stage"], "review_submitted");
    assert_eq!(remote.submissions.len(), 1);
}

#[test]
fn a_same_owner_repair_is_adopted_only_after_receiver_confirmation_of_exact_accepted_bytes() {
    for matches_accepted in [true, false] {
        let (dir, mut memory, mut remote, key) = original();
        step("subject", 1, dir.path(), 1000, &mut memory, &mut remote).unwrap();
        let accepted = remote.submissions[0].clone();
        let mut legacy: Value = serde_json::from_slice(&accepted).unwrap();
        legacy["audit"]["clauses"][0]["conclusion"] = json!("brief old request");
        let bytes = packed(&legacy);
        let path = format!("lean4human-sync/receipts/{}.json", sha(&bytes));
        memory.files.insert(path.clone(), bytes);
        memory.state.as_mut().unwrap()["records"][&key]["sourceReview"]["requestPath"] =
            json!(path);
        if !matches_accepted {
            remote.accepted_review = Some(b"different externally accepted review".to_vec());
        }
        let result = step("subject", 1, dir.path(), 1301, &mut memory, &mut remote);
        if matches_accepted {
            result.unwrap();
            let review = &memory.state.as_ref().unwrap()["records"][&key]["sourceReview"];
            assert_eq!(review["supersededRequestPaths"], json!([path]));
            assert_eq!(memory.files[s(&review["requestPath"])], accepted);
        } else {
            assert!(result.is_err());
            assert_eq!(
                memory.state.as_ref().unwrap()["records"][&key]["sourceReview"]["requestPath"],
                path
            );
        }
    }
}

#[test]
fn pass_and_capacity_bounds_admit_a_large_backlog_and_reject_values_beyond_them() {
    let (dir, mut memory, mut remote, _) = original();
    for (limit, capacity) in [(26, 2), (0, 2), (4, 2001), (4, 0)] {
        assert!(step_with_capacity(
            "subject",
            limit,
            dir.path(),
            1000,
            &mut memory,
            &mut remote,
            capacity
        )
        .is_err());
    }
    assert!(remote.submissions.is_empty());
    let result = step_with_capacity(
        "subject",
        25,
        dir.path(),
        1000,
        &mut memory,
        &mut remote,
        2000,
    )
    .unwrap();
    assert_eq!(result["events"][0]["stage"], "review_submitted");
    assert!(result["events"][0]["elapsed_ms"].is_u64());
}

#[test]
fn a_spent_budget_never_skips_the_first_due_original_of_a_pass() {
    let (dir, mut memory, mut remote, _) = original();
    let result = step_until(
        "subject",
        25,
        dir.path(),
        1000,
        &mut memory,
        &mut remote,
        2000,
        &|| true,
    )
    .unwrap();
    assert_eq!(arr(&result["events"]).len(), 1);
    assert_eq!(remote.submissions.len(), 1);
}

#[test]
fn an_accepted_review_is_revisited_after_the_admission_interval() {
    let (dir, mut memory, mut remote, key) = original();
    step("subject", 1, dir.path(), 1000, &mut memory, &mut remote).unwrap();
    let next = memory.state.as_ref().unwrap()["records"][&key]["sourceReview"]["nextAttemptAt"]
        .as_i64()
        .unwrap();
    assert_eq!(next, 1000 + ADMISSION_RECHECK);
    let early = step("subject", 1, dir.path(), next - 1, &mut memory, &mut remote).unwrap();
    assert!(arr(&early["events"]).is_empty());
}

#[test]
fn new_deliveries_are_sized_to_the_remaining_execution_budget() {
    assert_eq!(new_deliveries(6, 0, 999, 1), Some(6));
    assert_eq!(new_deliveries(6, 1200, 0, 1), Some(6));
    assert_eq!(new_deliveries(6, 1200, 1000, 1), Some(2));
    assert_eq!(new_deliveries(6, 1200, 1150, 1), None);
    assert_eq!(new_deliveries(6, 1200, 1300, 1), None);
    // Concurrent publications fit proportionally more into the same budget.
    assert_eq!(new_deliveries(25, 1200, 1000, 4), Some(8));
    assert_eq!(new_deliveries(25, 1200, 0, 4), Some(25));
    assert_eq!(new_deliveries(6, 1200, 1190, 4), None);
}

#[test]
fn a_short_curated_credit_is_completed_only_from_the_frozen_source_authors() {
    let authors = json!(["Haobo Ma", "Wenlin Zhang"]);
    assert_eq!(
        complete_credit("Ma and Zhang.", "en", &authors).unwrap(),
        "Ma and Zhang. Original source authors: Haobo Ma, Wenlin Zhang."
    );
    assert_eq!(
        complete_credit("Ma 与 Zhang。", "zh", &authors).unwrap(),
        "Ma 与 Zhang。 原始来源作者：Haobo Ma、Wenlin Zhang。"
    );
    let full = "Stated by the authors of the original source.";
    assert_eq!(complete_credit(full, "en", &authors).unwrap(), full);
    assert!(complete_credit("Ma.", "en", &json!([])).is_err());
    assert!(complete_credit("  ", "en", &authors).is_err());
}

/// The single-original fixture with its record repeated under further keys.
/// These tests use a synthetic visit, so the copies need only be due.
fn due_fixture(copies: usize) -> (Memory, Vec<Box<dyn Intake + Send>>, Vec<String>) {
    let (_dir, mut memory, remote, key) = original();
    let mut keys = vec![key.clone()];
    let record = memory.state.as_ref().unwrap()["records"][&key].clone();
    for n in 1..copies {
        let copy = format!("{n:064x}");
        memory.state.as_mut().unwrap()["records"][&copy] = record.clone();
        keys.push(copy);
    }
    (memory, vec![Box::new(remote)], keys)
}
fn more_receivers(pool: &mut Vec<Box<dyn Intake + Send>>, total: usize) {
    while pool.len() < total {
        pool.push(Box::new(original().2));
    }
}
fn visited(memory: &Memory, key: &str) -> bool {
    memory.state.as_ref().unwrap()["records"][key]["visited"] == true
}

#[test]
fn workers_visit_originals_concurrently_and_one_thread_writes_every_checkpoint() {
    let (mut memory, mut pool, keys) = due_fixture(4);
    more_receivers(&mut pool, 2);
    // Two visits must be inside the receiver call at once for either to return.
    let together = std::sync::Barrier::new(2);
    let report = step_workers(
        "subject",
        25,
        1000,
        &mut memory,
        &mut pool,
        2000,
        &|| false,
        &|state, key, journal, _| {
            state["records"][key]["sourceReview"]["stage"] = json!("visiting");
            journal.save(state, BTreeMap::new())?;
            together.wait();
            let receipt = packed(&json!({"visited":key}));
            let path = format!("lean4human-sync/receipts/{}.json", sha(&receipt));
            state["records"][key]["visited"] = json!(true);
            journal.save(state, BTreeMap::from([(path.clone(), receipt.clone())]))?;
            assert_eq!(journal.artifact(&path)?, receipt);
            Ok(json!({"id":key,"stage":"visited"}))
        },
    )
    .unwrap();
    assert_eq!(report["workers"], 2);
    assert_eq!(arr(&report["events"]).len(), 4);
    assert!(arr(&report["events"])
        .iter()
        .all(|e| e["stage"] == "visited" && e["elapsed_ms"].is_u64()));
    // One intent, one stage and one result checkpoint per original, none lost.
    // Checkpoints of the two workers that arrive together share one ledger
    // write; the three checkpoints of one visit never do.
    assert!((6..=12).contains(&memory.saves), "{}", memory.saves);
    for key in &keys {
        let record = &memory.state.as_ref().unwrap()["records"][key];
        assert!(visited(&memory, key), "{key}");
        assert_eq!(record["sourceReview"]["lastAttemptAt"], 1000);
        assert_eq!(record["sourceReview"]["stage"], "visiting");
    }
    assert_eq!(memory.files.len(), original().1.files.len() + 4);
}

#[test]
fn a_shared_receiver_deadline_stops_the_workers_and_is_saved_in_the_one_index() {
    let (mut memory, mut pool, keys) = due_fixture(3);
    let report = step_workers(
        "subject",
        25,
        1000,
        &mut memory,
        &mut pool,
        2000,
        &|| false,
        &|state, key, journal, _| {
            state["records"][key]["visited"] = json!(true);
            state["receiverNextAttemptAt"] = json!(1500);
            journal.save(state, BTreeMap::new())?;
            Ok(json!({"id":key,"stage":"provider_backoff"}))
        },
    )
    .unwrap();
    assert_eq!(report["waiting_until"], 1500);
    assert_eq!(arr(&report["events"]).len(), 1);
    assert_eq!(
        memory.state.as_ref().unwrap()["receiverNextAttemptAt"],
        1500
    );
    assert_eq!(keys.iter().filter(|k| visited(&memory, k)).count(), 1);
    // A later pass honours the saved deadline before any visit.
    let waiting = step_workers(
        "subject",
        25,
        1400,
        &mut memory,
        &mut pool,
        2000,
        &|| false,
        &|_, _, _, _| panic!("no visit before the receiver deadline"),
    )
    .unwrap();
    assert_eq!(waiting["waiting_until"], 1500);
}

#[test]
fn a_failed_visit_or_checkpoint_ends_the_pass_without_replaying_the_stale_index() {
    // A visit error is returned after the checkpoints already written.
    let (mut memory, mut pool, keys) = due_fixture(3);
    let error = step_workers(
        "subject",
        25,
        1000,
        &mut memory,
        &mut pool,
        2000,
        &|| false,
        &|state, key, journal, _| {
            state["records"][key]["visited"] = json!(true);
            journal.save(state, BTreeMap::new())?;
            Err(Error::Invalid("fixture visit failed".into()))
        },
    )
    .unwrap_err();
    assert!(error.to_string().contains("fixture visit failed"));
    assert_eq!(keys.iter().filter(|k| visited(&memory, k)).count(), 1);

    // After a lost checkpoint, no later checkpoint of this pass is written.
    let (mut memory, mut pool, keys) = due_fixture(2);
    memory.fail = Some(2);
    let error = step_workers(
        "subject",
        25,
        1000,
        &mut memory,
        &mut pool,
        2000,
        &|| false,
        &|state, key, journal, _| {
            state["records"][key]["visited"] = json!(true);
            assert!(journal.save(state, BTreeMap::new()).is_err());
            journal.save(state, BTreeMap::new())?;
            Ok(json!({"id":key,"stage":"unreachable"}))
        },
    )
    .unwrap_err();
    assert!(error
        .to_string()
        .contains("earlier intake checkpoint failed"));
    assert_eq!(memory.saves, 2);
    assert!(keys.iter().all(|k| !visited(&memory, k)));
}

#[test]
fn a_spent_budget_still_visits_exactly_the_first_original_with_several_workers() {
    let (mut memory, mut pool, keys) = due_fixture(4);
    more_receivers(&mut pool, 3);
    let report = step_workers(
        "subject",
        25,
        1000,
        &mut memory,
        &mut pool,
        2000,
        &|| true,
        &|state, key, journal, _| {
            state["records"][key]["visited"] = json!(true);
            journal.save(state, BTreeMap::new())?;
            Ok(json!({"id":key,"stage":"visited"}))
        },
    )
    .unwrap();
    assert_eq!(arr(&report["events"]).len(), 1);
    assert_eq!(keys.iter().filter(|k| visited(&memory, k)).count(), 1);
    assert!(more_than_eight_workers_are_refused());
}
fn more_than_eight_workers_are_refused() -> bool {
    let (mut memory, mut pool, _) = due_fixture(1);
    more_receivers(&mut pool, 9);
    step_workers(
        "subject",
        25,
        1000,
        &mut memory,
        &mut pool,
        2000,
        &|| false,
        &|_, _, _, _| unreachable!(),
    )
    .is_err()
}

#[test]
fn a_worker_runs_the_same_original_visit_as_the_serial_pass() {
    let (dir, mut serial, mut remote, key) = original();
    let expected = step("subject", 1, dir.path(), 1000, &mut serial, &mut remote).unwrap();
    let (dir, mut memory, remote, same) = original();
    assert_eq!(same, key);
    let mut pool: Vec<Box<dyn Intake + Send>> = vec![Box::new(remote)];
    let root = dir.path();
    let report = step_workers(
        "subject",
        1,
        1000,
        &mut memory,
        &mut pool,
        2,
        &|| false,
        &|state, key, journal, receiver| {
            advance_one(state, key, "subject", 1000, root, journal, receiver)
        },
    )
    .unwrap();
    assert_eq!(report["events"][0]["stage"], expected["events"][0]["stage"]);
    assert_eq!(report["events"][0]["stage"], "review_submitted");
    assert_eq!(report["records"], expected["records"]);
    // The two fixtures are separate Git repositories, so revision-bound bytes
    // differ between them; the visit's shape and checkpoints do not.
    let shape = |memory: &Memory| {
        let review = &memory.state.as_ref().unwrap()["records"][&key]["sourceReview"];
        (
            review["stage"].clone(),
            review["lastAttemptAt"].clone(),
            review["nextAttemptAt"].clone(),
            review["submissionHttpStatus"].clone(),
            object(review).unwrap().keys().cloned().collect::<Vec<_>>(),
            memory.files.len(),
            memory.saves,
        )
    };
    assert_eq!(shape(&memory), shape(&serial));
}
