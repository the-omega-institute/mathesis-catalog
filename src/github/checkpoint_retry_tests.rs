use super::ledger_tests::Git;
use super::*;

fn git() -> Git {
    let mut api = Git::new(&BTreeMap::new());
    api.wire_ref_errors = true;
    api
}

fn append_check(api: &mut Git, digit: char) {
    let key = digit.to_string().repeat(64);
    let mut peer = Ledger::new(api, "production-state").unwrap();
    assert!(peer.prepared_check(&key).unwrap().is_none());
    peer.save_prepared_check(&key, &json!({"key":key,"state":"passed"}))
        .unwrap();
}

#[test]
fn job_transition_recovers_across_a_disjoint_statement_check_append() {
    let key = "a".repeat(64);
    let mut api = git();
    let mut peer = api.peer();
    api.at("POST", "/commits", move || append_check(&mut peer, 'b'));
    let mut ledger = Ledger::new(&mut api, "production-state").unwrap();
    let job = json!({"key":key,"phase":"awaiting_preparation","original_intent":"keep"});
    ledger.create(&job).unwrap();
    assert_eq!(ledger.get(&key).unwrap(), Some(job));
    drop(ledger);
    let objects = api.objects.lock().unwrap();
    assert_eq!(objects.rejected_refs, 1);
    assert!(objects
        .files()
        .contains_key(&format!("prepared-checks/{}.json", "b".repeat(64))));
}

#[test]
fn disjoint_statement_checks_retain_both_receipts_after_a_ref_race() {
    let mut api = git();
    let mut peer = api.peer();
    api.at("POST", "/commits", move || append_check(&mut peer, 'b'));
    append_check(&mut api, 'a');
    let objects = api.objects.lock().unwrap();
    assert_eq!(objects.rejected_refs, 1);
    for digit in ['a', 'b'] {
        assert!(objects.files().contains_key(&format!(
            "prepared-checks/{}.json",
            digit.to_string().repeat(64)
        )));
    }
}

#[test]
fn a_same_check_race_requires_explicit_receipt_reconciliation() {
    let mut api = git();
    let mut peer = api.peer();
    api.at("POST", "/commits", move || append_check(&mut peer, 'a'));
    let key = "a".repeat(64);
    let mut ledger = Ledger::new(&mut api, "production-state").unwrap();
    ledger.prepared_check(&key).unwrap();
    let error = ledger
        .save_prepared_check(&key, &json!({"key":key,"state":"failed"}))
        .unwrap_err();
    assert!(error.to_string().contains("checkpoint advanced"));
    assert_eq!(
        ledger.prepared_check(&key).unwrap().unwrap()["state"],
        "passed"
    );
}

#[test]
fn another_job_still_invalidates_the_original_capacity_snapshot() {
    let mut api = git();
    let mut peer = api.peer();
    api.at("POST", "/commits", move || {
        Ledger::new(&mut peer, "production-state")
            .unwrap()
            .create(&json!({"key":"b".repeat(64),"phase":"authoring"}))
            .unwrap();
    });
    let mut ledger = Ledger::new(&mut api, "production-state").unwrap();
    assert!(ledger
        .create(&json!({"key":"a".repeat(64),"phase":"authoring"}))
        .is_err());
    assert!(ledger.get(&"a".repeat(64)).unwrap().is_none());
    assert!(ledger.get(&"b".repeat(64)).unwrap().is_some());
}

#[test]
fn an_uncertain_ref_response_is_not_replayed() {
    let mut api = git();
    api.lose_ref_response = true;
    let mut ledger = Ledger::new(&mut api, "production-state").unwrap();
    let key = "a".repeat(64);
    let error = ledger
        .create(&json!({"key":key,"phase":"authoring"}))
        .unwrap_err();
    assert!(matches!(error, Error::Uncertain(_)));
    assert!(ledger.get(&key).unwrap().is_some());
    drop(ledger);
    assert_eq!(api.objects.lock().unwrap().rejected_refs, 0);
}

#[test]
fn repeated_independent_check_races_have_a_fixed_retry_budget() {
    struct Busy {
        git: Git,
        writes: usize,
    }
    impl Api for Busy {
        fn call(
            &mut self,
            method: &str,
            path: &str,
            body: Option<&Value>,
            missing: bool,
        ) -> Result<Option<Value>> {
            if method == "PATCH" {
                self.writes += 1;
                append_check(
                    &mut self.git.peer(),
                    char::from_digit(self.writes as u32, 16).unwrap(),
                );
            }
            self.git.call(method, path, body, missing)
        }
    }
    let mut api = Busy {
        git: git(),
        writes: 0,
    };
    let mut ledger = Ledger::new(&mut api, "production-state").unwrap();
    let key = "a".repeat(64);
    assert!(ledger
        .create(&json!({"key":key,"phase":"authoring"}))
        .is_err());
    assert!(ledger.get(&key).unwrap().is_none());
    drop(ledger);
    assert_eq!(api.writes, 3);
    assert_eq!(api.git.objects.lock().unwrap().rejected_refs, 3);
}

#[test]
fn a_longer_intervening_history_requires_explicit_reconciliation() {
    let mut api = git();
    let mut peer = api.peer();
    api.at("POST", "/commits", move || {
        append_check(&mut peer, 'b');
        append_check(&mut peer, 'c');
    });
    let mut ledger = Ledger::new(&mut api, "production-state").unwrap();
    let key = "a".repeat(64);
    let error = ledger
        .create(&json!({"key":key,"phase":"authoring"}))
        .unwrap_err();
    assert!(error.to_string().contains("not one commit beyond"));
    assert!(ledger.get(&key).unwrap().is_none());
    drop(ledger);
    assert_eq!(api.objects.lock().unwrap().rejected_refs, 1);
}

#[test]
fn other_ref_validation_errors_are_not_retried() {
    struct InvalidRef {
        git: Git,
        writes: usize,
    }
    impl Api for InvalidRef {
        fn call(
            &mut self,
            method: &str,
            path: &str,
            body: Option<&Value>,
            missing: bool,
        ) -> Result<Option<Value>> {
            if method == "PATCH" {
                self.writes += 1;
                return Err(Error::Http {
                    service: "GitHub".into(),
                    method: method.into(),
                    path: path.into(),
                    status: 422,
                    code: None,
                    field: None,
                    diagnostic: "; github={\"message\":\"Validation Failed\"}".into(),
                });
            }
            self.git.call(method, path, body, missing)
        }
    }
    let mut api = InvalidRef {
        git: git(),
        writes: 0,
    };
    let mut ledger = Ledger::new(&mut api, "production-state").unwrap();
    assert!(ledger.create(&json!({"key":"a".repeat(64)})).is_err());
    drop(ledger);
    assert_eq!(api.writes, 1);
}

#[cfg(feature = "pipeline")]
#[test]
fn lean4human_observation_preserves_an_unrelated_job_and_its_own_receipt() {
    let path = "lean4human-sync/state.json";
    let old = json!({"original":"unchanged","observed":0});
    let updated = json!({"original":"unchanged","observed":1});
    let receipt = b"original public response".to_vec();
    let receipt_path = format!("lean4human-sync/receipts/{}.json", sha(&receipt));
    let mut api = Git::new(&BTreeMap::from([(path.into(), packed(&old))]));
    api.wire_ref_errors = true;
    let mut peer = api.peer();
    api.at("POST", "/commits", move || {
        Ledger::new(&mut peer, "production-state")
            .unwrap()
            .create(&json!({"key":"b".repeat(64),"phase":"authoring"}))
            .unwrap();
    });
    let mut ledger = Ledger::new(&mut api, "production-state").unwrap();
    ledger.get_bytes(path).unwrap();
    ledger
        .put_lean4human_observation(
            &updated,
            BTreeMap::from([(receipt_path.clone(), receipt.clone())]),
        )
        .unwrap();
    drop(ledger);
    let objects = api.objects.lock().unwrap();
    assert_eq!(objects.rejected_refs, 1);
    let files = objects.files();
    assert_eq!(files[path], packed(&updated));
    assert_eq!(files[&receipt_path], receipt);
    assert!(files.contains_key(&format!("jobs/{}.json", "b".repeat(64))));
}

#[cfg(feature = "pipeline")]
#[test]
fn intake_receipt_checkpoint_recovers_unrelated_jobs_but_fences_sync_state_and_evidence() {
    for collision in ["job", "index", "receipt"] {
        let path = "lean4human-sync/state.json";
        let old = json!({"original_id":"unchanged","stage":"submitting_review"});
        let updated = json!({"original_id":"unchanged","stage":"awaiting_receiver_admission"});
        let response = b"the exact already returned receiver response".to_vec();
        let response_path = format!("lean4human-sync/receipts/{}.json", sha(&response));
        let mut api = Git::new(&BTreeMap::from([(path.into(), packed(&old))]));
        api.wire_ref_errors = true;
        let mut peer = api.peer();
        let previous = old.clone();
        api.at("POST", "/commits", move || {
            let mut ledger = Ledger::new(&mut peer, "production-state").unwrap();
            if collision == "job" {
                ledger
                    .create(&json!({"key":"b".repeat(64),"phase":"material_production"}))
                    .unwrap();
            } else {
                ledger.get_bytes(path).unwrap();
                let (state, files) = if collision == "index" {
                    (json!({"original_id":"another operator"}), BTreeMap::new())
                } else {
                    let bytes = b"another sync receipt".to_vec();
                    (
                        previous,
                        BTreeMap::from([(
                            format!("lean4human-sync/receipts/{}.json", sha(&bytes)),
                            bytes,
                        )]),
                    )
                };
                ledger.put_lean4human_sync(&state, files).unwrap();
            }
        });
        let mut ledger = Ledger::new(&mut api, "production-state").unwrap();
        ledger.get_bytes(path).unwrap();
        let result = ledger.put_lean4human_intake_receipts(
            &updated,
            BTreeMap::from([(response_path.clone(), response.clone())]),
        );
        if collision == "job" {
            result.unwrap();
        } else {
            assert!(matches!(result, Err(Error::Conflict(_))));
        }
        drop(ledger);
        let objects = api.objects.lock().unwrap();
        assert_eq!(objects.rejected_refs, 1);
        let files = objects.files();
        if collision == "job" {
            assert_eq!(files[path], packed(&updated));
            assert_eq!(files[&response_path], response);
            assert!(files.contains_key(&format!("jobs/{}.json", "b".repeat(64))));
        } else {
            assert_ne!(files[path], packed(&updated));
            assert!(!files.contains_key(&response_path));
        }
    }
}

#[cfg(feature = "pipeline")]
#[test]
fn lean4human_index_or_evidence_changes_require_domain_reconciliation() {
    for evidence_only in [false, true] {
        let path = "lean4human-sync/state.json";
        let old = json!({"original":"keep","observed":0});
        let winner = if evidence_only {
            old.clone()
        } else {
            json!({"original":"other"})
        };
        let expected = winner.clone();
        let mut api = Git::new(&BTreeMap::from([(path.into(), packed(&old))]));
        api.wire_ref_errors = true;
        let mut peer = api.peer();
        api.at("POST", "/commits", move || {
            let mut ledger = Ledger::new(&mut peer, "production-state").unwrap();
            ledger.get_bytes(path).unwrap();
            let files = if evidence_only {
                BTreeMap::from([(
                    format!("lean4human-sync/receipts/{}.json", "a".repeat(64)),
                    b"winner".to_vec(),
                )])
            } else {
                BTreeMap::new()
            };
            ledger.put_lean4human_sync(&winner, files).unwrap();
        });
        let mut ledger = Ledger::new(&mut api, "production-state").unwrap();
        ledger.get_bytes(path).unwrap();
        let error = ledger
            .put_lean4human_observation(&json!({"original":"keep","observed":1}), BTreeMap::new())
            .unwrap_err();
        assert!(matches!(error, Error::Conflict(_)));
        drop(ledger);
        assert_eq!(api.objects.lock().unwrap().files()[path], packed(&expected));
    }
}

#[cfg(feature = "pipeline")]
#[test]
fn observation_cannot_write_requests_or_replay_an_uncertain_commit() {
    let path = "lean4human-sync/state.json";
    let old = json!({"original":"keep"});
    let mut api = Git::new(&BTreeMap::from([(path.into(), packed(&old))]));
    api.wire_ref_errors = true;
    api.lose_ref_response = true;
    let mut ledger = Ledger::new(&mut api, "production-state").unwrap();
    ledger.get_bytes(path).unwrap();
    assert!(ledger
        .put_lean4human_observation(
            &old,
            BTreeMap::from([(
                format!("lean4human-sync/requests/{}.json", "a".repeat(64)),
                b"new request".to_vec()
            )])
        )
        .is_err());
    let error = ledger
        .put_lean4human_observation(&json!({"original":"keep","observed":1}), BTreeMap::new())
        .unwrap_err();
    assert!(matches!(error, Error::Uncertain(_)));
    drop(ledger);
    let objects = api.objects.lock().unwrap();
    assert_eq!(objects.rejected_refs, 0);
    assert_eq!(objects.files().len(), 1);
}

#[cfg(feature = "pipeline")]
#[test]
fn observation_retains_a_fixed_retry_budget_across_busy_job_writers() {
    struct Busy {
        git: Git,
        writes: usize,
    }
    impl Api for Busy {
        fn call(
            &mut self,
            method: &str,
            path: &str,
            body: Option<&Value>,
            missing: bool,
        ) -> Result<Option<Value>> {
            if method == "PATCH" {
                self.writes += 1;
                let mut peer = self.git.peer();
                Ledger::new(&mut peer, "production-state")
                    .unwrap()
                    .create(&json!({"key":format!("{:064x}", self.writes),"phase":"authoring"}))
                    .unwrap();
            }
            self.git.call(method, path, body, missing)
        }
    }
    let path = "lean4human-sync/state.json";
    let old = json!({"original":"keep"});
    let mut git = Git::new(&BTreeMap::from([(path.into(), packed(&old))]));
    git.wire_ref_errors = true;
    let mut api = Busy { git, writes: 0 };
    let mut ledger = Ledger::new(&mut api, "production-state").unwrap();
    ledger.get_bytes(path).unwrap();
    assert!(ledger
        .put_lean4human_observation(&json!({"original":"keep","observed":1}), BTreeMap::new())
        .is_err());
    drop(ledger);
    assert_eq!(api.writes, 3);
    let objects = api.git.objects.lock().unwrap();
    assert_eq!(objects.rejected_refs, 3);
    assert_eq!(objects.files()[path], packed(&old));
    assert_eq!(objects.files().len(), 4);
}

#[cfg(feature = "pipeline")]
#[test]
fn observation_does_not_rebase_over_a_longer_intervening_history() {
    let path = "lean4human-sync/state.json";
    let old = json!({"original":"keep"});
    let mut api = Git::new(&BTreeMap::from([(path.into(), packed(&old))]));
    api.wire_ref_errors = true;
    let mut peer = api.peer();
    api.at("POST", "/commits", move || {
        for digit in ['b', 'c'] {
            Ledger::new(&mut peer, "production-state")
                .unwrap()
                .create(&json!({"key":digit.to_string().repeat(64),"phase":"authoring"}))
                .unwrap();
        }
    });
    let mut ledger = Ledger::new(&mut api, "production-state").unwrap();
    ledger.get_bytes(path).unwrap();
    let error = ledger
        .put_lean4human_observation(&json!({"original":"keep","observed":1}), BTreeMap::new())
        .unwrap_err();
    assert!(error.to_string().contains("not one commit beyond"));
    drop(ledger);
    assert_eq!(api.objects.lock().unwrap().files()[path], packed(&old));
}
