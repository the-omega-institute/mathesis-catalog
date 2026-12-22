use super::*;
use std::{cell::RefCell, collections::VecDeque};

const PAPER: &str = "10.5281-zenodo.25429982-fixture";

struct Expected {
    method: &'static str,
    path: String,
    body: Option<Value>,
    missing: bool,
    response: Result<Option<Value>>,
}

struct Script(VecDeque<Expected>);

impl Api for Script {
    fn call(
        &mut self,
        method: &str,
        path: &str,
        body: Option<&Value>,
        missing: bool,
    ) -> Result<Option<Value>> {
        let next = self.0.pop_front().expect("unexpected Git operation");
        assert_eq!(
            (method, path, missing),
            (next.method, next.path.as_str(), next.missing)
        );
        assert_eq!(body, next.body.as_ref());
        next.response
    }
}

fn state(branch: &str) -> State {
    State {
        branch: branch.into(),
        parent: "a".repeat(40),
        tree: "b".repeat(40),
        entries: BTreeMap::new(),
    }
}

fn ref_path(repo: &str, branch: &str) -> String {
    format!("/repos/{ORG}/{repo}/git/refs/heads/{branch}")
}

fn refusal(repo: &str, branch: &str, message: &str) -> Error {
    Error::Http {
        service: "GitHub".into(),
        method: "PATCH".into(),
        path: ref_path(repo, branch),
        status: 422,
        code: None,
        field: None,
        diagnostic: github_diagnostic(
            &HeaderMap::new(),
            &serde_json::to_vec(&json!({"message":message})).unwrap(),
            None,
        ),
    }
}

fn patch(repo: &str, branch: &str, response: Result<Option<Value>>) -> Expected {
    Expected {
        method: "PATCH",
        path: ref_path(repo, branch),
        body: Some(json!({"sha":"d".repeat(40),"force":false})),
        missing: false,
        response,
    }
}

fn read_commit(response: Result<Option<Value>>) -> Expected {
    Expected {
        method: "GET",
        path: format!("/repos/{ORG}/{PAPER}/git/commits/{}", "d".repeat(40)),
        body: None,
        missing: true,
        response,
    }
}

fn exact_commit() -> Value {
    json!({"sha":"d".repeat(40),"tree":{"sha":"c".repeat(40)},"parents":[{"sha":"a".repeat(40)}]})
}

fn run(script: &mut Script, repo: &str, branch: &str) -> (Result<()>, Vec<Duration>) {
    let waits = RefCell::new(vec![]);
    let result = update_ref(
        script,
        repo,
        &state(branch),
        &json!({"sha":"c".repeat(40)}),
        &json!({"sha":"d".repeat(40)}),
        |delay| waits.borrow_mut().push(delay),
    );
    assert!(script.0.is_empty());
    (result, waits.into_inner())
}

#[test]
fn retries_same_non_forced_ref_only_after_exact_commit_readback() {
    let mut legacy = refusal(PAPER, "main", REF_COMMIT_MISSING);
    if let Error::Http { diagnostic, .. } = &mut legacy {
        *diagnostic = format!(
            "; github={}",
            json!({"message_sha256":sha(REF_COMMIT_MISSING.as_bytes())})
        );
    }
    let mut script = Script(VecDeque::from([
        patch(PAPER, "main", Err(legacy)),
        read_commit(Ok(None)),
        read_commit(Ok(Some(exact_commit()))),
        patch(
            PAPER,
            "main",
            Err(refusal(PAPER, "main", REF_COMMIT_MISSING)),
        ),
        read_commit(Ok(Some(exact_commit()))),
        patch(PAPER, "main", Ok(Some(json!({})))),
    ]));
    let (result, waits) = run(&mut script, PAPER, "main");
    result.unwrap();
    assert_eq!(waits, [1, 2, 4].map(Duration::from_secs));
}

fn rejected_reads(visible: [bool; 3]) -> VecDeque<Expected> {
    let rejected = || {
        patch(
            PAPER,
            "main",
            Err(refusal(PAPER, "main", REF_COMMIT_MISSING)),
        )
    };
    let mut expected = VecDeque::from([rejected()]);
    for found in visible {
        expected.push_back(read_commit(Ok(found.then(exact_commit))));
        if found {
            expected.push_back(rejected());
        }
    }
    expected
}

fn read_head(response: Result<Option<Value>>) -> Expected {
    Expected {
        method: "GET",
        path: format!("/repos/{ORG}/{PAPER}/git/ref/heads/main"),
        body: None,
        missing: false,
        response,
    }
}

fn original_head() -> Value {
    json!({"ref":"refs/heads/main","object":{"type":"commit","sha":"a".repeat(40)}})
}

#[test]
fn missing_commit_has_a_fixed_budget_and_no_patch_after_404() {
    for visible in [[false; 3], [false, true, true], [true, true, false]] {
        let mut script = Script(rejected_reads(visible));
        let (result, waits) = run(&mut script, PAPER, "main");
        assert!(ref_commit_missing(
            &result.unwrap_err(),
            &ref_path(PAPER, "main")
        ));
        assert_eq!(waits, GIT_OBJECT_RETRY_DELAYS.map(Duration::from_secs));
    }
}

#[test]
fn repeated_verified_refusals_allow_one_last_guarded_patch() {
    for response in [
        Ok(Some(json!({}))),
        Err(refusal(PAPER, "main", REF_COMMIT_MISSING)),
        Err(Error::Uncertain("transport failure".into())),
    ] {
        let success = response.is_ok();
        let mut script = Script(rejected_reads([true; 3]));
        script.0.extend([
            read_commit(Ok(Some(exact_commit()))),
            read_head(Ok(Some(original_head()))),
            patch(PAPER, "main", response),
        ]);
        let (result, waits) = run(&mut script, PAPER, "main");
        assert_eq!(result.is_ok(), success);
        assert_eq!(waits, [1, 2, 4, 8].map(Duration::from_secs));
    }
}

#[test]
fn last_ref_retry_requires_fresh_commit_and_unchanged_branch() {
    let mut changed = exact_commit();
    changed["tree"]["sha"] = json!("e".repeat(40));
    for commit in [None, Some(changed)] {
        let mut script = Script(rejected_reads([true; 3]));
        script.0.push_back(read_commit(Ok(commit)));
        assert!(run(&mut script, PAPER, "main").0.is_err());
    }
    for (field, value) in [
        ("/ref", "refs/heads/other".into()),
        ("/object/type", "tag".into()),
        ("/object/sha", "e".repeat(40)),
        ("/object/sha", "d".repeat(40)),
    ] {
        let mut head = original_head();
        *head.pointer_mut(field).unwrap() = Value::String(value);
        let mut script = Script(rejected_reads([true; 3]));
        script.0.extend([
            read_commit(Ok(Some(exact_commit()))),
            read_head(Ok(Some(head))),
        ]);
        assert!(run(&mut script, PAPER, "main").0.is_err());
    }
}

#[test]
fn changed_commit_tree_or_parent_cannot_authorize_another_ref_patch() {
    for pointer in ["/sha", "/tree/sha", "/parents/0/sha", "/parents"] {
        let mut seen = exact_commit();
        *seen.pointer_mut(pointer).unwrap() = if pointer == "/parents" {
            json!([])
        } else {
            json!("e".repeat(40))
        };
        let mut script = Script(VecDeque::from([
            patch(
                PAPER,
                "main",
                Err(refusal(PAPER, "main", REF_COMMIT_MISSING)),
            ),
            read_commit(Ok(Some(seen))),
        ]));
        let (result, waits) = run(&mut script, PAPER, "main");
        assert!(matches!(result, Err(Error::Invalid(_))));
        assert_eq!(waits, [Duration::from_secs(1)]);
    }
}

#[test]
fn other_refusals_and_uncertain_ref_updates_are_not_retried() {
    let mut errors = vec![
        refusal(PAPER, "main", "Update is not a fast forward"),
        refusal(PAPER, "main", "Reference cannot be updated"),
        Error::Uncertain("GitHub PATCH transport failed".into()),
    ];
    for status in [403, 500] {
        let mut error = refusal(PAPER, "main", REF_COMMIT_MISSING);
        if let Error::Http { status: value, .. } = &mut error {
            *value = status;
        }
        errors.push(error);
    }
    for error in errors {
        let mut script = Script(VecDeque::from([patch(PAPER, "main", Err(error))]));
        let (result, waits) = run(&mut script, PAPER, "main");
        assert!(result.is_err());
        assert!(waits.is_empty());
    }
    // A conflict after an exact read is terminal as well.
    let mut script = Script(VecDeque::from([
        patch(
            PAPER,
            "main",
            Err(refusal(PAPER, "main", REF_COMMIT_MISSING)),
        ),
        read_commit(Ok(Some(exact_commit()))),
        patch(
            PAPER,
            "main",
            Err(refusal(PAPER, "main", "Update is not a fast forward")),
        ),
    ]));
    let (result, waits) = run(&mut script, PAPER, "main");
    assert!(result.is_err());
    assert_eq!(waits, [Duration::from_secs(1)]);
}

#[test]
fn recovery_is_confined_to_original_doi_paper_main_refs() {
    for (repo, branch) in [("mathesis-production-state", "main"), (PAPER, "other")] {
        let mut script = Script(VecDeque::from([patch(
            repo,
            branch,
            Err(refusal(repo, branch, REF_COMMIT_MISSING)),
        )]));
        let (result, waits) = run(&mut script, repo, branch);
        assert!(result.is_err());
        assert!(waits.is_empty());
    }
    for (repo, branch) in [(PAPER, "main"), ("fixture", "main")] {
        let mut script = Script(VecDeque::from([patch(repo, branch, Ok(Some(json!({}))))]));
        let (result, waits) = run(&mut script, repo, branch);
        result.unwrap();
        assert!(waits.is_empty());
    }
}

#[test]
fn failed_commit_read_cannot_authorize_another_ref_patch() {
    let mut script = Script(VecDeque::from([
        patch(
            PAPER,
            "main",
            Err(refusal(PAPER, "main", REF_COMMIT_MISSING)),
        ),
        read_commit(Err(Error::Retryable("GitHub read failed".into()))),
    ]));
    let (result, waits) = run(&mut script, PAPER, "main");
    assert!(matches!(result, Err(Error::Retryable(_))));
    assert_eq!(waits, [Duration::from_secs(1)]);
}

#[test]
fn only_the_exact_missing_object_diagnostic_selects_recovery() {
    let path = ref_path(PAPER, "main");
    let error = refusal(PAPER, "main", REF_COMMIT_MISSING);
    assert!(ref_commit_missing(&error, &path));
    assert!(!ref_commit_missing(&error, "/another/ref"));
    assert!(!ref_commit_missing(
        &refusal(PAPER, "main", "Object does not exist: private value"),
        &path
    ));
    for selector in ["method", "service"] {
        let mut error = refusal(PAPER, "main", REF_COMMIT_MISSING);
        if let Error::Http {
            method, service, ..
        } = &mut error
        {
            if selector == "method" {
                *method = "POST".into();
            } else {
                *service = "other".into();
            }
        }
        assert!(!ref_commit_missing(&error, &path));
    }
}

#[test]
fn sync_preserves_uploaded_objects_when_recovering_the_original_ref() {
    let data = b"original checked page";
    let blob = blob_sha(data);
    let mut script = Script(VecDeque::from([
        Expected {
            method: "POST",
            path: format!("/repos/{ORG}/{PAPER}/git/blobs"),
            body: Some(json!({"content":b64(data),"encoding":"base64"})),
            missing: false,
            response: Ok(Some(json!({"sha":blob}))),
        },
        Expected {
            method: "POST",
            path: format!("/repos/{ORG}/{PAPER}/git/trees"),
            body: Some(
                json!({"base_tree":"b".repeat(40),"tree":[{"path":"page.html","mode":"100644","type":"blob","sha":blob}]}),
            ),
            missing: false,
            response: Ok(Some(json!({"sha":"c".repeat(40)}))),
        },
        Expected {
            method: "POST",
            path: format!("/repos/{ORG}/{PAPER}/git/commits"),
            body: Some(
                json!({"message":"publish","tree":"c".repeat(40),"parents":["a".repeat(40)]}),
            ),
            missing: false,
            response: Ok(Some(json!({"sha":"d".repeat(40)}))),
        },
        patch(
            PAPER,
            "main",
            Err(refusal(PAPER, "main", REF_COMMIT_MISSING)),
        ),
        read_commit(Ok(Some(exact_commit()))),
        patch(PAPER, "main", Ok(Some(json!({})))),
    ]));
    let result = script
        .sync(
            PAPER,
            &BTreeMap::from([("page.html".into(), data.to_vec())]),
            &|p| p == "page.html",
            "publish",
            Some(state("main")),
            &BTreeMap::new(),
        )
        .unwrap();
    assert_eq!(
        result,
        json!({"before":"a".repeat(40),"after":"d".repeat(40),"changed_paths":1})
    );
    assert!(script.0.is_empty());
}
