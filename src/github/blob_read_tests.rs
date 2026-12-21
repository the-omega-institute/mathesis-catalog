use super::*;
use std::{cell::RefCell, collections::VecDeque};

const PAPER: &str = "10.5281-zenodo.23919065-fixture";
const BYTES: &[u8] = b"original fixed source\n";

struct Script {
    path: String,
    replies: VecDeque<Result<Option<Value>>>,
    calls: usize,
}

impl Api for Script {
    fn call(
        &mut self,
        method: &str,
        path: &str,
        body: Option<&Value>,
        missing: bool,
    ) -> Result<Option<Value>> {
        assert_eq!((method, path), ("GET", self.path.as_str()));
        assert!(body.is_none());
        assert!(!missing);
        self.calls += 1;
        self.replies.pop_front().expect("unexpected extra Git call")
    }
}

fn path(repo: &str, oid: &str) -> String {
    format!("/repos/{ORG}/{repo}/git/blobs/{oid}")
}

fn refusal(repo: &str, oid: &str, message: &str) -> Error {
    Error::Http {
        service: "GitHub".into(),
        method: "GET".into(),
        path: path(repo, oid),
        status: 409,
        code: None,
        field: None,
        diagnostic: github_diagnostic(
            &HeaderMap::new(),
            &packed(&json!({"message":message})),
            None,
        ),
    }
}

fn receipt(bytes: &[u8]) -> Value {
    json!({"encoding":"base64","content":b64(bytes)})
}

fn empty_server_response(repo: &str, oid: &str) -> Error {
    Error::Http {
        service: "GitHub".into(),
        method: "GET".into(),
        path: path(repo, oid),
        status: 500,
        code: None,
        field: None,
        diagnostic: github_diagnostic(&HeaderMap::new(), b"", None),
    }
}

#[test]
fn empty_server_response_retries_only_the_same_blob_and_verifies_bytes() {
    let oid = blob_sha(BYTES);
    let (result, waits, calls) = run(
        PAPER,
        &oid,
        vec![
            Err(empty_server_response(PAPER, &oid)),
            Ok(Some(receipt(BYTES))),
        ],
    );
    assert_eq!(result.unwrap(), BYTES);
    assert_eq!(waits, [Duration::from_secs(1)]);
    assert_eq!(calls, 2);
}

#[test]
fn empty_server_responses_and_repository_conflicts_share_one_budget() {
    let oid = blob_sha(BYTES);
    let (result, waits, calls) = run(
        PAPER,
        &oid,
        vec![
            Err(empty_server_response(PAPER, &oid)),
            Err(refusal(PAPER, &oid, BLOB_REPOSITORY_EMPTY)),
            Err(empty_server_response(PAPER, &oid)),
            Err(empty_server_response(PAPER, &oid)),
        ],
    );
    assert!(blob_empty_server_response(
        &result.unwrap_err(),
        &path(PAPER, &oid)
    ));
    assert_eq!(waits, GIT_OBJECT_RETRY_DELAYS.map(Duration::from_secs));
    assert_eq!(calls, 4);
}

#[test]
fn empty_server_response_requires_exact_http_scope_and_empty_body_evidence() {
    let oid = blob_sha(BYTES);
    for selector in [
        "status",
        "service",
        "method",
        "path",
        "code",
        "field",
        "missing",
        "bad_json",
        "length",
        "digest",
        "message",
        "message_digest",
        "private_body",
    ] {
        let mut error = empty_server_response(PAPER, &oid);
        if let Error::Http {
            service,
            method,
            path,
            status,
            code,
            field,
            diagnostic,
        } = &mut error
        {
            match selector {
                "status" => *status = 503,
                "service" => *service = PAPER_SOURCE.into(),
                "method" => *method = "POST".into(),
                "path" => path.push_str("/other"),
                "code" => *code = Some("other".into()),
                "field" => *field = Some("other".into()),
                "missing" => diagnostic.clear(),
                "bad_json" => *diagnostic = "; github={".into(),
                "private_body" => {
                    *diagnostic =
                        github_diagnostic(&HeaderMap::new(), b"private-empty-server-error", None)
                }
                _ => {
                    let mut evidence = json!({"response_prefix_bytes":0,
                        "response_prefix_sha256":sha(b"")});
                    match selector {
                        "length" => evidence["response_prefix_bytes"] = json!(1),
                        "digest" => evidence["response_prefix_sha256"] = json!(sha(b"x")),
                        "message" => evidence["message"] = json!(BLOB_REPOSITORY_EMPTY),
                        _ => {
                            evidence["message_sha256"] =
                                json!(sha(BLOB_REPOSITORY_EMPTY.as_bytes()))
                        }
                    }
                    *diagnostic = format!("; github={evidence}");
                }
            }
        }
        assert!(!format!("{error}").contains("private-empty-server-error"));
        let (result, waits, calls) = run(PAPER, &oid, vec![Err(error)]);
        assert!(result.is_err(), "{selector}");
        assert!(waits.is_empty(), "{selector}");
        assert_eq!(calls, 1, "{selector}");
    }
}

#[test]
fn empty_server_response_is_limited_to_doi_repositories_and_full_ids() {
    let oid = blob_sha(BYTES);
    for (repo, oid) in [
        ("mathesis-catalog", oid.as_str()),
        ("mathesis-production-state", oid.as_str()),
        ("ordinary-paper", oid.as_str()),
        ("10.5281-zenodo.23919065-fixture/other", oid.as_str()),
        (PAPER, "not-a-git-oid"),
    ] {
        let (result, waits, calls) = run(repo, oid, vec![Err(empty_server_response(repo, oid))]);
        assert!(result.is_err());
        assert!(waits.is_empty());
        assert_eq!(calls, 1);
    }
}

#[test]
fn other_error_after_empty_server_response_stops_without_replay() {
    let oid = blob_sha(BYTES);
    let (result, waits, calls) = run(
        PAPER,
        &oid,
        vec![
            Err(empty_server_response(PAPER, &oid)),
            Err(refusal(PAPER, &oid, "other conflict")),
        ],
    );
    assert!(result.is_err());
    assert_eq!(waits, [Duration::from_secs(1)]);
    assert_eq!(calls, 2);
}

#[test]
fn malformed_readback_after_empty_server_response_is_never_accepted() {
    let oid = blob_sha(BYTES);
    for reply in [
        None,
        Some(json!({"encoding":"utf8","content":"original fixed source\n"})),
        Some(json!({"encoding":"base64","content":"!invalid!"})),
        Some(receipt(b"different bytes")),
    ] {
        let (result, waits, calls) = run(
            PAPER,
            &oid,
            vec![Err(empty_server_response(PAPER, &oid)), Ok(reply)],
        );
        assert!(result.is_err());
        assert_eq!(waits, [Duration::from_secs(1)]);
        assert_eq!(calls, 2);
    }
}

fn run(
    repo: &str,
    oid: &str,
    replies: Vec<Result<Option<Value>>>,
) -> (Result<Vec<u8>>, Vec<Duration>, usize) {
    let mut api = Script {
        path: path(repo, oid),
        replies: replies.into(),
        calls: 0,
    };
    let waits = RefCell::new(vec![]);
    let result = read_blob(&mut api, repo, &json!({"sha":oid}), |delay| {
        waits.borrow_mut().push(delay)
    });
    assert!(api.replies.is_empty());
    (result, waits.into_inner(), api.calls)
}

#[test]
fn exact_empty_repository_refusal_repeats_only_the_same_blob_get() {
    let oid = blob_sha(BYTES);
    let mut legacy = refusal(PAPER, &oid, BLOB_REPOSITORY_EMPTY);
    if let Error::Http { diagnostic, .. } = &mut legacy {
        *diagnostic = format!(
            "; github={}",
            json!({"message_sha256":sha(BLOB_REPOSITORY_EMPTY.as_bytes())})
        );
    }
    let (result, waits, calls) = run(
        PAPER,
        &oid,
        vec![
            Err(legacy),
            Err(refusal(PAPER, &oid, BLOB_REPOSITORY_EMPTY)),
            Ok(Some(receipt(BYTES))),
        ],
    );
    assert_eq!(result.unwrap(), BYTES);
    assert_eq!(waits, [1, 2].map(Duration::from_secs));
    assert_eq!(calls, 3);
}

#[test]
fn persistent_empty_repository_has_a_fixed_read_budget() {
    let oid = blob_sha(BYTES);
    let (result, waits, calls) = run(
        PAPER,
        &oid,
        (0..4)
            .map(|_| Err(refusal(PAPER, &oid, BLOB_REPOSITORY_EMPTY)))
            .collect(),
    );
    assert!(blob_repository_empty(
        &result.unwrap_err(),
        &path(PAPER, &oid)
    ));
    assert_eq!(waits, GIT_OBJECT_RETRY_DELAYS.map(Duration::from_secs));
    assert_eq!(calls, 4);
}

#[test]
fn other_statuses_services_methods_paths_and_unknown_errors_are_not_retried() {
    let oid = blob_sha(BYTES);
    let mut errors = Vec::new();
    for status in [401, 403, 404, 422, 500, 503] {
        let mut error = refusal(PAPER, &oid, BLOB_REPOSITORY_EMPTY);
        if let Error::Http { status: value, .. } = &mut error {
            *value = status;
        }
        errors.push(error);
    }
    for selector in ["service", "method", "path", "message"] {
        let mut error = refusal(PAPER, &oid, BLOB_REPOSITORY_EMPTY);
        if let Error::Http {
            service,
            method,
            path,
            diagnostic,
            ..
        } = &mut error
        {
            match selector {
                "service" => *service = PAPER_SOURCE.into(),
                "method" => *method = "POST".into(),
                "path" => path.push_str("/other"),
                _ => {
                    *diagnostic = format!(
                        "; github={}",
                        json!({"message":"other refusal", "message_sha256":sha(BLOB_REPOSITORY_EMPTY.as_bytes())})
                    )
                }
            }
        }
        errors.push(error);
    }
    errors.extend([
        refusal(PAPER, &oid, "private-unknown-refusal"),
        Error::Retryable("read interrupted".into()),
        Error::Uncertain("unclassified".into()),
    ]);
    for error in errors {
        let (result, waits, calls) = run(PAPER, &oid, vec![Err(error)]);
        assert!(result.is_err());
        assert!(waits.is_empty());
        assert_eq!(calls, 1);
    }
}

#[test]
fn retry_is_limited_to_doi_repositories_and_full_git_blob_ids() {
    let oid = blob_sha(BYTES);
    for (repo, oid) in [
        ("catalog", oid.as_str()),
        ("formalization", oid.as_str()),
        ("mathesis-production-state", oid.as_str()),
        ("ordinary-paper", oid.as_str()),
        ("10.5281-zenodo.23919065-fixture/other", oid.as_str()),
        (PAPER, "not-a-git-oid"),
    ] {
        let (result, waits, calls) = run(
            repo,
            oid,
            vec![Err(refusal(repo, oid, BLOB_REPOSITORY_EMPTY))],
        );
        assert!(result.is_err());
        assert!(waits.is_empty());
        assert_eq!(calls, 1);
    }
}

#[test]
fn a_different_error_after_a_retry_stops_immediately() {
    let oid = blob_sha(BYTES);
    let (result, waits, calls) = run(
        PAPER,
        &oid,
        vec![
            Err(refusal(PAPER, &oid, BLOB_REPOSITORY_EMPTY)),
            Err(refusal(PAPER, &oid, "different conflict")),
        ],
    );
    assert!(result.is_err());
    assert_eq!(waits, [Duration::from_secs(1)]);
    assert_eq!(calls, 2);
}

#[test]
fn readback_encoding_and_exact_git_identity_remain_required() {
    let oid = blob_sha(BYTES);
    for reply in [
        None,
        Some(json!({"encoding":"utf8","content":"original fixed source\n"})),
        Some(json!({"encoding":"base64","content":"!invalid!"})),
        Some(receipt(b"different bytes")),
    ] {
        let (result, waits, calls) = run(
            PAPER,
            &oid,
            vec![Err(refusal(PAPER, &oid, BLOB_REPOSITORY_EMPTY)), Ok(reply)],
        );
        assert!(result.is_err());
        assert_eq!(waits, [Duration::from_secs(1)]);
        assert_eq!(calls, 2);
    }
}

#[test]
fn ordinary_success_uses_one_read_and_preserves_exact_bytes() {
    for repo in [PAPER, "catalog"] {
        let oid = blob_sha(BYTES);
        let mut api = Script {
            path: path(repo, &oid),
            replies: VecDeque::from([Ok(Some(receipt(BYTES)))]),
            calls: 0,
        };
        assert_eq!(api.blob(repo, &json!({"sha":oid})).unwrap(), BYTES);
        assert_eq!(api.calls, 1);
        assert!(api.replies.is_empty());
    }
}

#[test]
fn the_fixed_public_message_is_recognized_without_echoing_arbitrary_fields() {
    assert_eq!(
        sha(BLOB_REPOSITORY_EMPTY.as_bytes()),
        "0e63b99c70ddd8d590fcfac50d4b0c9d6c8a4758c66e12e7501d32b12382756d"
    );
    for message in [BLOB_REPOSITORY_EMPTY, "private-unknown-refusal"] {
        let diagnostic = github_diagnostic(
            &HeaderMap::new(),
            &packed(&json!({"message":message,"private":"private-unknown-refusal"})),
            None,
        );
        assert!(!diagnostic.contains("private-unknown-refusal"));
        if message == BLOB_REPOSITORY_EMPTY {
            assert!(diagnostic.contains(BLOB_REPOSITORY_EMPTY));
        }
    }
}
