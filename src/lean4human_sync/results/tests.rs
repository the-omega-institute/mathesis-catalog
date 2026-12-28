use super::*;
use base64::{engine::general_purpose::STANDARD, Engine};
use std::cell::RefCell;

const SUBJECT: &str = "fixture-machine";
const ID: &str = "L4H-20261209-120000-ABCD-ResultFixture";
#[derive(Default)]
struct Memory {
    state: Value,
    files: BTreeMap<String, Vec<u8>>,
    saves: usize,
    fail: bool,
}
impl Journal for Memory {
    fn load(&mut self) -> Result<Option<Value>> {
        Ok(Some(self.state.clone()))
    }
    fn artifact(&mut self, path: &str) -> Result<Vec<u8>> {
        self.files
            .get(path)
            .cloned()
            .ok_or_else(|| Error::Dependency("missing fixture artifact".into()))
    }
    fn save(&mut self, state: &Value, files: BTreeMap<String, Vec<u8>>) -> Result<()> {
        if self.fail {
            return Err(Error::Uncertain("fixture CAS failure".into()));
        }
        for (p, b) in files {
            if let Some(old) = self.files.insert(p, b.clone()) {
                assert_eq!(old, b);
            }
        }
        self.state = state.clone();
        self.saves += 1;
        Ok(())
    }
}
struct Public {
    bytes: BTreeMap<String, Vec<u8>>,
    calls: RefCell<Vec<String>>,
    fail: Option<String>,
}
impl Fetch for Public {
    fn fetch(&self, url: &str, cap: usize) -> Result<Vec<u8>> {
        self.calls.borrow_mut().push(url.into());
        if self.fail.as_deref() == Some(url) {
            return Err(Error::Uncertain("fixture interrupted public GET".into()));
        }
        let bytes = self
            .bytes
            .get(url)
            .ok_or_else(|| Error::Dependency(format!("missing fixture URL {url}")))?;
        ensure(bytes.len() <= cap, "fixture response over bound")?;
        Ok(bytes.clone())
    }
}
fn put(files: &mut BTreeMap<String, Vec<u8>>, value: &Value) -> String {
    let bytes = serde_json::to_vec(value).unwrap();
    let path = receipt_path(&sha(&bytes));
    files.insert(path.clone(), bytes);
    path
}
fn fixture() -> (Memory, Public, String) {
    let source = "Exact original source, retained even after a newer manuscript release.";
    let lean = "import Mathlib\ndef wishpool_target_prop : Prop := ∀ n : ℕ, n = n\n";
    let identity = "mathesis-papers/fixture/original-target";
    let key = sha(identity.as_bytes());
    let env =
        json!({"lean_toolchain":"leanprover/lean4:v4.35.0","mathlib_revision":"d".repeat(40)});
    let package = json!({"schema":"mathesis.prepared-paper-target-package.v1","identity":identity,"work":"original-work","version":1,"archive_sha256":"a".repeat(64),
        "repository":{"id":123,"origin":"mathesis-papers/fixture","current":"mathesis-papers/fixture","revision":"b".repeat(40),"tree":"c".repeat(40)},
        "source":{"kind":"collected","url":"https://github.com/mathesis-papers/fixture/blob/original/source.md","path":"source.md","revision":"b".repeat(40),"sha256":sha(source.as_bytes()),"bytes":source.len(),"authors":["Original Author"],"locator":"Theorem 1","prior_credit":"Original author attribution"},
        "target":{"id":"original-target","kind":"written-result","lean":lean,"sha256":sha(lean.as_bytes()),"environment":env},"source_utf8":source});
    let request = json!({"leanStatement":lean,"targetRegistration":{"authors":["Original Author"]},"source":"Exact original source citation"});
    let publication = json!({"id":"0123456789abcdef01234567","problemId":ID,"publishedBy":SUBJECT,"content":request,"stage":"ready","repository":{"id":"12345"}});
    let mut memory = Memory::default();
    let package_bytes = serde_json::to_vec(&package).unwrap();
    let package_sha = sha(&package_bytes);
    memory.files.insert(
        format!("lean4human-sync/packages/{package_sha}.json"),
        package_bytes,
    );
    let request_bytes = serde_json::to_vec(&request).unwrap();
    let request_sha = sha(&request_bytes);
    memory.files.insert(request_path(&key), request_bytes);
    let receipt_path = put(&mut memory.files, &publication);
    memory.state = json!({"schema":super::super::SCHEMA,"destination":DESTINATION,"subject":SUBJECT,"records":{&key:{"identity":identity,"idempotencyKey":uuid(&key),"packageSha256":package_sha,"requestSha256":request_sha,"entryFingerprint":"e".repeat(64),"catalogRevision":"f".repeat(40),"receiptPath":receipt_path,"targetSha256":sha(lean.as_bytes()),"environment":env,"sourceState":"current","remote":{"id":publication["id"],"problemId":ID,"stage":"ready","repositoryId":"12345"}}}});
    let repository = format!("https://github.com/lean4human/{ID}");
    let baseline = "1".repeat(40);
    let problem = json!({"problemId":ID,"status":"unproved","leanStatement":lean,"repository":{"id":"12345","url":repository},"target":{"id":"proposition","digest":sha(lean.as_bytes()),"baselineSha":baseline,"sourcePath":"lean/targets/proposition/Target.lean","proofPath":"lean/proofs/proposition/Solution.lean"}});
    let registry = json!({"environment":env,"targets":{"proposition":{"target_digest":sha(lean.as_bytes()),"state":"ready"}}});
    let base = format!("{DESTINATION}/api/v1/problems/{ID}");
    let prefix = format!("https://raw.githubusercontent.com/lean4human/{ID}/{baseline}");
    let public = Public {
        bytes: BTreeMap::from([
            (base.clone(), serde_json::to_vec(&problem).unwrap()),
            (
                format!("{base}/proofs"),
                serde_json::to_vec(&json!({"status":"unproved","proofs":[],"nextCursor":null}))
                    .unwrap(),
            ),
            (
                format!("{prefix}/lean/targets.json"),
                serde_json::to_vec(&registry).unwrap(),
            ),
            (
                format!("{prefix}/lean/targets/proposition/Target.lean"),
                lean.as_bytes().to_vec(),
            ),
        ]),
        calls: RefCell::new(vec![]),
        fail: None,
    };
    (memory, public, key)
}
fn read(memory: &mut Memory, public: &Public, clock: i64) -> Value {
    read_with(SUBJECT, 10, clock, memory, public).unwrap()
}
fn reported(public: &mut Public, status: &str, rows: Vec<Value>, next: Option<String>) {
    let base = format!("{DESTINATION}/api/v1/problems/{ID}");
    let mut problem: Value = serde_json::from_slice(&public.bytes[&base]).unwrap();
    problem["status"] = json!(status);
    public
        .bytes
        .insert(base.clone(), serde_json::to_vec(&problem).unwrap());
    public.bytes.insert(
        format!("{base}/proofs"),
        serde_json::to_vec(&json!({"status":status,"proofs":rows,"nextCursor":next})).unwrap(),
    );
}
fn proof_row(n: u64) -> Value {
    let repository = format!("https://github.com/lean4human/{ID}");
    let sha = format!("{n:040x}");
    json!({"verdict":"proved","proofSha":sha,"proofUrl":format!("{repository}/commit/{sha}"),"runId":"99","runAttempt":1,"runUrl":format!("{repository}/actions/runs/99/attempts/1"),"pullRequestNumber":"7","pullRequestUrl":format!("{repository}/pull/7"),"author":{"githubId":"42","login":"original-author"}})
}
#[test]
fn public_projection_retains_exact_bytes_and_is_repeatable_without_new_sender_calls() {
    let (mut memory, public, key) = fixture();
    let first = read(&mut memory, &public, 1000);
    assert_eq!(
        first["entries"][0]["observation"]["reported_status"],
        "unproved"
    );
    assert_eq!(
        first["entries"][0]["observation"]["kernel_receipt"],
        Value::Null
    );
    for evidence in arr(&first["entries"][0]["observation"]["evidence"]) {
        let bytes = STANDARD.decode(s(&evidence["base64"])).unwrap();
        assert_eq!(sha(&bytes), evidence["sha256"]);
        assert_eq!(bytes, public.bytes[s(&evidence["url"])]);
    }
    let path = memory.state["records"][&key]["result_path"].clone();
    let count = memory.files.len();
    let again = read(&mut memory, &public, 2000);
    assert_eq!(
        first["entries"][0]["observation_sha256"],
        again["entries"][0]["observation_sha256"]
    );
    assert_eq!(path, memory.state["records"][&key]["result_path"]);
    assert_eq!(count, memory.files.len());
    assert!(public
        .calls
        .borrow()
        .iter()
        .all(|u| u.starts_with(DESTINATION)
            || u.starts_with("https://raw.githubusercontent.com/lean4human/")));
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../tests/fixtures/lean4human-results-index.json"
    ))
    .unwrap();
    assert_eq!(first, fixture);
}

#[test]
fn edited_display_metadata_keeps_result_reads_and_public_validation_on_the_original_target() {
    for mutation in 0..6 {
        let (mut memory, public, key) = fixture();
        let mut request: Value =
            serde_json::from_slice(&memory.files[&request_path(&key)]).unwrap();
        request["title"] = json!("Original title");
        request["statement"] = json!("Every natural number equals itself.");
        request["assumptions"] = json!("Natural numbers include zero.");
        request["translations"] =
            json!({"zh":{"title":"原题名","statement":"每个自然数都等于自身。"}});
        request["tags"] = json!([{"category":"form","key":"proved-in-source"}]);
        let request_bytes = serde_json::to_vec(&request).unwrap();
        memory.state["records"][&key]["requestSha256"] = json!(sha(&request_bytes));
        memory
            .files
            .insert(request_path(&key), request_bytes.clone());
        let old_path = s(&memory.state["records"][&key]["receiptPath"]).to_owned();
        let mut publication: Value = serde_json::from_slice(&memory.files[&old_path]).unwrap();
        publication["content"] = request;
        publication["content"]["title"] = json!("Revised title for readers");
        publication["content"]["translations"]["zh"]["title"] = json!("面向读者的新题名");
        publication["content"]["translations"]["en"] =
            json!({"title":"Revised title for readers","source":"The cited manuscript."});
        publication["content"]["references"] =
            json!([{"citation":"Original author's manuscript","url":"https://example.org/source"}]);
        match mutation {
            0 => {}
            1 => publication["content"]["statement"] = json!("Changed mathematical statement"),
            2 => publication["content"]["assumptions"] = json!("Only positive natural numbers"),
            3 => publication["content"]["translations"]["zh"]["statement"] = json!("另一命题。"),
            4 => {
                publication["content"]["targetRegistration"]["authors"] =
                    json!(["Different author"])
            }
            _ => publication["content"]["tags"][0]["key"] = json!("conjecture"),
        }
        let path = put(&mut memory.files, &publication);
        memory.state["records"][&key]["receiptPath"] = json!(path);
        let report = read(&mut memory, &public, 1000);
        if mutation == 0 {
            assert_eq!(
                memory.state["records"][&key]["result_read_state"],
                "complete"
            );
            validate_projection(&report).unwrap();
            assert_eq!(memory.files[&request_path(&key)], request_bytes);
        } else {
            assert_eq!(
                memory.state["records"][&key]["result_read_state"],
                "unavailable_or_mismatched"
            );
            assert!(memory.state["records"][&key]["result_path"].is_null());
        }
    }
}
#[test]
fn paged_late_results_remain_attributed_to_original_source_and_author() {
    let (mut memory, mut public, key) = fixture();
    read(&mut memory, &public, 1000);
    memory.state["records"][&key]["sourceState"] = json!("missing_from_snapshot");
    let rows = (1..=50).map(proof_row).collect::<Vec<_>>();
    let cursor = format!("{:040x}", 50);
    reported(&mut public, "proved", rows, Some(cursor.clone()));
    public.bytes.insert(
        format!("{DESTINATION}/api/v1/problems/{ID}/proofs?after={cursor}"),
        serde_json::to_vec(&json!({"status":"proved","proofs":[proof_row(51)],"nextCursor":null}))
            .unwrap(),
    );
    let result = read(&mut memory, &public, 2000);
    let observation = &result["entries"][0]["observation"];
    assert_eq!(observation["origin"]["version"], 1);
    assert_eq!(observation["origin"]["work"], "original-work");
    assert_eq!(observation["proofs"].as_array().unwrap().len(), 51);
    assert_eq!(observation["proofs"][50]["author"]["githubId"], "42");
    assert_eq!(observation["mathesis_credit"], false);
    assert_eq!(result["remote_mutations"], 0);
    let id = result["entries"][0]["observation_sha256"].clone();
    assert_eq!(
        read(&mut memory, &public, 3000)["entries"][0]["observation_sha256"],
        id
    );
}
#[test]
fn wrong_target_repository_environment_subject_and_original_bytes_are_never_accepted() {
    for mutation in 0..7 {
        let (mut memory, mut public, key) = fixture();
        match mutation {
            0 => {
                let url = format!("{DESTINATION}/api/v1/problems/{ID}");
                let mut p: Value = serde_json::from_slice(&public.bytes[&url]).unwrap();
                p["repository"]["id"] = json!("999");
                public.bytes.insert(url, serde_json::to_vec(&p).unwrap());
            }
            1 => {
                let url = format!("{DESTINATION}/api/v1/problems/{ID}");
                let mut p: Value = serde_json::from_slice(&public.bytes[&url]).unwrap();
                p["target"]["digest"] = json!("0".repeat(64));
                public.bytes.insert(url, serde_json::to_vec(&p).unwrap());
            }
            2 => {
                let url = public
                    .bytes
                    .keys()
                    .find(|k| k.ends_with("targets.json"))
                    .unwrap()
                    .clone();
                let mut p: Value = serde_json::from_slice(&public.bytes[&url]).unwrap();
                p["environment"]["mathlib_revision"] = json!("0".repeat(40));
                public.bytes.insert(url, serde_json::to_vec(&p).unwrap());
            }
            3 => {
                let path = s(&memory.state["records"][&key]["receiptPath"]).to_owned();
                memory.files.insert(path, b"changed".to_vec());
            }
            4 => {
                memory.state["subject"] = json!("wrong-machine");
                assert!(read_with(SUBJECT, 10, 1, &mut memory, &public).is_err());
                continue;
            }
            5 => {
                memory.files.insert(request_path(&key), b"changed".to_vec());
            }
            _ => {
                let url = public
                    .bytes
                    .keys()
                    .find(|k| k.ends_with("Target.lean"))
                    .unwrap()
                    .clone();
                public.bytes.insert(url, b"changed target".to_vec());
            }
        }
        let result = read(&mut memory, &public, 1000);
        assert!(arr(&result["entries"]).is_empty(), "mutation {mutation}");
        assert_eq!(
            memory.state["records"][&key]["result_read_state"],
            "unavailable_or_mismatched"
        );
    }
}
#[test]
fn incomplete_unavailable_changed_baseline_and_nonadvancing_pages_preserve_previous_result() {
    for mutation in 0..5 {
        let (mut memory, mut public, key) = fixture();
        let original = read(&mut memory, &public, 1000)["entries"][0]["observation_sha256"].clone();
        match mutation {
            0 => public.fail = Some(format!("{DESTINATION}/api/v1/problems/{ID}/proofs")),
            1 => {
                let cursor = format!("{:040x}", 1);
                reported(
                    &mut public,
                    "proved",
                    vec![proof_row(1)],
                    Some(cursor.clone()),
                );
                public.bytes.insert(
                    format!("{DESTINATION}/api/v1/problems/{ID}/proofs?after={cursor}"),
                    serde_json::to_vec(
                        &json!({"status":"proved","proofs":[proof_row(1)],"nextCursor":cursor}),
                    )
                    .unwrap(),
                );
            }
            2 => {
                reported(
                    &mut public,
                    "proved",
                    vec![proof_row(1)],
                    Some(format!("{:040x}", 2)),
                );
            }
            3 => {
                let url = format!("{DESTINATION}/api/v1/problems/{ID}");
                let mut p: Value = serde_json::from_slice(&public.bytes[&url]).unwrap();
                p["target"]["baselineSha"] = json!("2".repeat(40));
                public.bytes.insert(url, serde_json::to_vec(&p).unwrap());
            }
            _ => {
                reported(&mut public, "proved", vec![], None);
            }
        }
        let result = read(&mut memory, &public, 2000);
        assert_eq!(result["entries"][0]["observation_sha256"], original);
        assert_eq!(
            result["entries"][0]["last_read_state"],
            "unavailable_or_mismatched"
        );
        assert!(memory.state["records"][&key]["result_attempt_path"].is_string());
    }
}

#[test]
fn failed_get_keeps_safe_status_and_original_result_then_recovers_without_replacing_evidence() {
    struct FailedTarget<'a>(&'a Public, String);
    impl Fetch for FailedTarget<'_> {
        fn fetch(&self, url: &str, cap: usize) -> Result<Vec<u8>> {
            if url == self.1 {
                return Err(Error::Http {
                    service: "private service sentinel".into(),
                    method: "GET".into(),
                    path: "/private-path?token=secret-sentinel".into(),
                    status: 503,
                    code: Some("secret-sentinel".into()),
                    field: Some("private field sentinel".into()),
                    diagnostic: "Authorization: Bearer secret-sentinel".into(),
                });
            }
            self.0.fetch(url, cap)
        }
    }
    let (mut memory, public, key) = fixture();
    let first = read(&mut memory, &public, 1000);
    let original = memory.state["records"][&key].clone();
    let target = public
        .bytes
        .keys()
        .find(|url| url.ends_with("Target.lean"))
        .unwrap()
        .clone();
    let failed = read_with(
        SUBJECT,
        10,
        2000,
        &mut memory,
        &FailedTarget(&public, target.clone()),
    )
    .unwrap();
    assert_eq!(
        failed["entries"][0]["observation"],
        first["entries"][0]["observation"]
    );
    assert_eq!(
        memory.state["records"][&key]["result_path"],
        original["result_path"]
    );
    assert_eq!(
        memory.state["records"][&key]["requestSha256"],
        original["requestSha256"]
    );
    let path = s(&memory.state["records"][&key]["result_attempt_path"]).to_owned();
    let bytes = memory.files[&path].clone();
    let attempt: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(arr(&attempt["evidence"]).len(), 2);
    assert_eq!(attempt["failure"]["kind"], "http");
    assert_eq!(attempt["failure"]["http_status"], 503);
    assert_eq!(attempt["failure"]["last_attempted_url"], target);
    assert_eq!(attempt["failure"]["fetch_succeeded"], false);
    for private in [
        "secret-sentinel",
        "private-path",
        "private service",
        "private field",
    ] {
        assert!(!String::from_utf8_lossy(&bytes).contains(private));
    }
    assert!(failed["entries"][0]["observation"].get("failure").is_none());
    let recovered = read(&mut memory, &public, 3000);
    assert_eq!(recovered["entries"][0]["last_read_state"], "complete");
    assert_eq!(
        recovered["entries"][0]["observation"],
        first["entries"][0]["observation"]
    );
    assert_eq!(memory.state["records"][&key]["result_attempt_path"], path);
    assert_eq!(memory.files[&path], bytes);
}

#[test]
fn post_response_validation_and_json_failures_are_distinct_from_fetch_failure() {
    for malformed_json in [false, true] {
        let (mut memory, mut public, key) = fixture();
        let first = read(&mut memory, &public, 1000);
        let registry = public
            .bytes
            .keys()
            .find(|url| url.ends_with("targets.json"))
            .unwrap()
            .clone();
        public.bytes.insert(
            registry.clone(),
            if malformed_json {
                b"{\n private-parser-sentinel".to_vec()
            } else {
                serde_json::to_vec(&json!({"environment":{"private":"secret-sentinel"}})).unwrap()
            },
        );
        let failed = read(&mut memory, &public, 2000);
        let path = s(&memory.state["records"][&key]["result_attempt_path"]);
        let attempt: Value = serde_json::from_slice(&memory.files[path]).unwrap();
        let failure = &attempt["failure"];
        assert_eq!(failure["last_attempted_url"], registry);
        assert_eq!(failure["fetch_succeeded"], true);
        assert_eq!(arr(&attempt["evidence"]).len(), 2);
        if malformed_json {
            assert_eq!(failure["kind"], "json");
            assert_eq!(failure["line"], 2);
            assert!(failure["column"].as_u64().is_some());
        } else {
            assert_eq!(failure["kind"], "validation");
            assert_eq!(
                failure["reason"],
                "receiver environment or admitted target differs"
            );
        }
        assert!(!failure.to_string().contains("sentinel"));
        assert_eq!(
            failed["entries"][0]["observation"],
            first["entries"][0]["observation"]
        );
    }
}

#[test]
fn private_failure_context_drops_untrusted_error_text_and_url_credentials() {
    let (_, public, _) = fixture();
    let mut reads = Reads {
        fetch: &public,
        responses: vec![],
        total: 0,
        last_request: None,
    };
    let error = Error::Invalid("private-error-sentinel".into());
    assert_eq!(
        incomplete_failure(&error, &reads),
        json!({"kind":"validation"})
    );
    reads.last_request = Some((
        "https://lean4human.org/api/v1/problems/example?token=secret-sentinel#private-fragment"
            .into(),
        false,
    ));
    let context = incomplete_failure(&error, &reads);
    assert_eq!(
        context["last_attempted_url"],
        "https://lean4human.org/api/v1/problems/example"
    );
    assert!(!context.to_string().contains("sentinel"));
    for url in [
        "https://user:secret-sentinel@lean4human.org/api/v1/problems/example",
        "https://private.example/api/secret-sentinel",
    ] {
        reads.last_request = Some((url.into(), false));
        assert_eq!(
            incomplete_failure(&error, &reads),
            json!({"kind":"validation"})
        );
    }
}
#[test]
fn missing_attribution_can_arrive_late_and_cas_failure_retries_original_observation() {
    let (mut memory, mut public, key) = fixture();
    let mut row = proof_row(1);
    row["author"] = Value::Null;
    reported(&mut public, "proved", vec![row], None);
    let first = read(&mut memory, &public, 1000);
    reported(&mut public, "proved", vec![proof_row(1)], None);
    memory.fail = true;
    assert!(read_with(SUBJECT, 10, 2000, &mut memory, &public).is_err());
    memory.fail = false;
    let next = read(&mut memory, &public, 3000);
    assert_ne!(
        first["entries"][0]["observation_sha256"],
        next["entries"][0]["observation_sha256"]
    );
    assert_eq!(
        next["entries"][0]["observation"]["proofs"][0]["author"]["githubId"],
        "42"
    );
    assert_eq!(
        next["entries"][0]["observation"]["origin"]["identity"],
        memory.state["records"][&key]["identity"]
    );
}

#[test]
fn public_consumer_rejects_tampered_bytes_origins_and_fabricated_proof_credit() {
    let (mut memory, public, _) = fixture();
    let document = read(&mut memory, &public, 1000);
    for mutation in 0..5 {
        let mut changed = document.clone();
        let observation = &mut changed["entries"][0]["observation"];
        match mutation {
            0 => observation["evidence"][0]["base64"] = json!("e30="),
            1 => observation["receiver"]["target_sha256"] = json!("0".repeat(64)),
            2 => observation["origin"]["subject"] = json!("substituted-machine"),
            3 => observation["mathesis_credit"] = json!(true),
            _ => observation["origin"]["private_project"] = json!("forbidden"),
        }
        changed["entries"][0]["observation_sha256"] =
            json!(digest(&changed["entries"][0]["observation"]));
        assert!(
            validate_projection(&changed).is_err(),
            "mutation {mutation}"
        );
    }
}

#[test]
fn late_preprint_results_keep_the_exact_release_resources_and_author_binding() {
    let (mut memory, mut public, key) = fixture();
    let f: Value = serde_json::from_str(include_str!(
        "../../../tests/fixtures/preprint-preparation-input.json"
    ))
    .unwrap();
    let input: crate::preprint_source::PreparationInput =
        serde_json::from_value(f["input"].clone()).unwrap();
    let work = crate::preprint_source::work(&f["release"], &input).unwrap();
    let path = format!(
        "lean4human-sync/packages/{}.json",
        s(&memory.state["records"][&key]["packageSha256"])
    );
    let mut package: Value = serde_json::from_slice(&memory.files[&path]).unwrap();
    let origin = format!("mathesis-papers/paper-{}", input.release.paper);
    let identity = format!("{origin}/original-target");
    let new_key = sha(identity.as_bytes());
    package["identity"] = json!(identity);
    package["repository"]["origin"] = json!(origin);
    package["repository"]["current"] = json!(origin);
    package["source"]["kind"] = json!("preprint");
    package["source"]["preprint"] = work["preprint"].clone();
    package["work"] = work["work"].clone();
    package["version"] = work["current_version"].clone();
    package["archive_sha256"] = work["source"]["sha256"].clone();
    package["source"]["path"] = json!("preprints/v1/manuscript/source.md");
    package["source"]["url"] = json!(format!(
        "https://github.com/{origin}/blob/{}/preprints/v1/manuscript/source.md",
        "b".repeat(40)
    ));
    package["source"]["authors"] = f["release"]["authors"].clone();
    package["source_utf8"] = f["manuscript"].clone();
    package["source"]["sha256"] = json!(input.manuscript.sha256);
    package["source"]["bytes"] = json!(input.manuscript.bytes);
    let bytes = serde_json::to_vec(&package).unwrap();
    let package_sha = sha(&bytes);
    memory.files.insert(
        format!("lean4human-sync/packages/{package_sha}.json"),
        bytes,
    );
    let mut record = memory.state["records"]
        .as_object_mut()
        .unwrap()
        .remove(&key)
        .unwrap();
    record["identity"] = json!(identity);
    record["idempotencyKey"] = json!(uuid(&new_key));
    record["packageSha256"] = json!(package_sha);
    record["sourceState"] = json!("changed");
    let mut request: Value = serde_json::from_slice(&memory.files[&request_path(&key)]).unwrap();
    request["targetRegistration"]["authors"] = f["release"]["authors"].clone();
    let bytes = serde_json::to_vec(&request).unwrap();
    record["requestSha256"] = json!(sha(&bytes));
    memory.files.insert(request_path(&new_key), bytes);
    let mut receipt: Value =
        serde_json::from_slice(&memory.files[s(&record["receiptPath"])]).unwrap();
    receipt["content"] = request;
    record["receiptPath"] = json!(put(&mut memory.files, &receipt));
    memory.state["records"][&new_key] = record;
    reported(&mut public, "proved", vec![proof_row(1)], None);
    let result = read(&mut memory, &public, 1000);
    assert_eq!(
        result["entries"][0]["observation"]["origin"]["source"]["preprint"],
        work["preprint"]
    );
    assert_eq!(
        result["entries"][0]["observation"]["origin"]["work"],
        input.release.id
    );
}

#[test]
fn a_retained_ready_receipt_resumes_legacy_intake_only_when_both_receipts_match() {
    for wrong_subject in [false, true] {
        let (mut memory, public, key) = fixture();
        let ready_path = memory.state["records"][&key]["receiptPath"].clone();
        let mut pending: Value = serde_json::from_slice(&memory.files[s(&ready_path)]).unwrap();
        pending["stage"] = json!("provisioning");
        if wrong_subject {
            pending["publishedBy"] = json!("different publisher");
        }
        let old = put(&mut memory.files, &pending);
        memory.state["records"][&key]["publicationReceiptPath"] = json!(old);
        let ready = json!({"schema":"mathesis.lean4human-ready-readback.v1","identity":memory.state["records"][&key]["identity"],"problemId":ID,"repositoryId":"12345","baselineSha":"1".repeat(40),"target_sha256":memory.state["records"][&key]["targetSha256"],"environment":memory.state["records"][&key]["environment"],"target_url":format!("https://github.com/lean4human/{ID}/blob/{}/lean/targets/proposition/Target.lean","1".repeat(40))});
        let path = put(&mut memory.files, &ready);
        memory.state["records"][&key]["readyEvidencePath"] = json!(path);
        let result = read(&mut memory, &public, 1000);
        if wrong_subject {
            assert!(arr(&result["entries"]).is_empty());
            assert!(public.calls.borrow().is_empty());
            assert_eq!(memory.state["records"][&key]["publicationReceiptPath"], old);
        } else {
            assert_eq!(
                result["entries"][0]["observation"]["reported_status"],
                "unproved"
            );
            assert_eq!(
                memory.state["records"][&key]["publicationReceiptPath"],
                ready_path
            );
            assert!(memory.files.contains_key(&old));
        }
    }
}

#[test]
fn bound_publication_receipt_survives_a_later_unbound_http_error() {
    let (mut memory, public, key) = fixture();
    memory.state["records"][&key]["publicationReceiptPath"] =
        memory.state["records"][&key]["receiptPath"].clone();
    let error = put(
        &mut memory.files,
        &json!({"error":"temporarily unavailable"}),
    );
    memory.state["records"][&key]["receiptPath"] = json!(error);
    assert_eq!(
        read(&mut memory, &public, 1000)["entries"][0]["observation"]["reported_status"],
        "unproved"
    );
}

#[test]
fn native_sha256_commits_and_nullable_historical_run_attribution_are_retained() {
    let (mut memory, mut public, _) = fixture();
    let mut row = proof_row(1);
    let sha = "3".repeat(64);
    row["proofSha"] = json!(sha);
    row["proofUrl"] = json!(format!("https://github.com/lean4human/{ID}/commit/{sha}"));
    row["runAttempt"] = Value::Null;
    row["runUrl"] = Value::Null;
    row["author"] = Value::Null;
    reported(&mut public, "proved", vec![row.clone()], None);
    assert_eq!(
        read(&mut memory, &public, 1000)["entries"][0]["observation"]["proofs"][0],
        row
    );
}

#[test]
fn original_ready_readback_pins_the_exact_receiver_target_path() {
    let (mut memory, public, key) = fixture();
    let ready = json!({"schema":"mathesis.lean4human-ready-readback.v1","identity":memory.state["records"][&key]["identity"],"problemId":ID,"repositoryId":"12345","baselineSha":"1".repeat(40),"target_sha256":memory.state["records"][&key]["targetSha256"],"environment":memory.state["records"][&key]["environment"],"target_url":format!("https://github.com/lean4human/{ID}/blob/{}/lean/targets/another-target/Target.lean","1".repeat(40))});
    let path = put(&mut memory.files, &ready);
    memory.state["records"][&key]["readyEvidencePath"] = json!(path);
    assert!(arr(&read(&mut memory, &public, 1000)["entries"]).is_empty());
}
