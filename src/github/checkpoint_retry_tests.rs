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
fn intake_preserves_four_concurrent_prepared_checks_and_the_original_receipt() {
    let path = "lean4human-sync/state.json";
    let old = json!({"original":"held"});
    let mut api = Git::new(&BTreeMap::from([(path.into(), packed(&old))]));
    api.wire_ref_errors = true;
    let mut peer = api.peer();
    api.at("POST", "/commits", move || {
        for digit in ['a', 'b', 'c', 'd'] {
            append_check(&mut peer, digit);
        }
    });
    let mut ledger = Ledger::new(&mut api, "production-state").unwrap();
    ledger.get_bytes(path).unwrap();
    let next = json!({"original":"held","observed":1});
    let receipt = packed(&json!({"original":"response"}));
    let saved = format!("lean4human-sync/receipts/{}.json", sha(&receipt));
    ledger
        .put_lean4human_intake_receipts(&next, BTreeMap::from([(saved.clone(), receipt.clone())]))
        .unwrap();
    drop(ledger);
    let objects = api.objects.lock().unwrap();
    assert_eq!(objects.rejected_refs, 1);
    let files = objects.files();
    assert_eq!(files[path], packed(&next));
    assert_eq!(files[&saved], receipt);
    for digit in ['a', 'b', 'c', 'd'] {
        let key = digit.to_string().repeat(64);
        assert_eq!(
            files[&format!("prepared-checks/{key}.json")],
            packed(&json!({"key":key,"state":"passed"}))
        );
    }
}

#[test]
fn intake_history_only_accepts_new_check_paths() {
    let path = format!("prepared-checks/{}.json", "a".repeat(64));
    let added = json!({"filename":path,"status":"added"});
    assert!(checkpoint_retry::added_check(&added));
    for file in [
        json!({"filename":path}),
        json!({"filename":path,"status":"removed"}),
        json!({"filename":path,"status":"modified"}),
        json!({"filename":path,"status":"added","previous_filename":"jobs/state.json"}),
        json!({"filename":"lean4human-sync/state.json","status":"added"}),
        json!({"filename":"prepared-checks/other.json","status":"added"}),
    ] {
        assert!(!checkpoint_retry::added_check(&file));
    }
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

#[cfg(feature = "pipeline")]
const INTAKE_INDEX: &str = "lean4human-sync/state.json";

#[cfg(feature = "pipeline")]
fn intake_git() -> Git {
    let mut api = Git::new(&BTreeMap::from([(
        INTAKE_INDEX.into(),
        packed(&json!({"original":"unchanged","observed":0})),
    )]));
    api.wire_ref_errors = true;
    api
}

#[cfg(feature = "pipeline")]
fn intake_commit(peer: &mut Git, observed: u64) {
    let mut ledger = Ledger::new(peer, "production-state").unwrap();
    ledger.get_bytes(INTAKE_INDEX).unwrap();
    ledger
        .put_lean4human_observation(
            &json!({"original":"unchanged","observed":observed}),
            BTreeMap::new(),
        )
        .unwrap();
}

#[cfg(feature = "pipeline")]
#[test]
fn job_transition_recovers_across_a_run_of_lean4human_only_commits() {
    let key = "a".repeat(64);
    let mut api = intake_git();
    let mut peer = api.peer();
    api.at("POST", "/commits", move || {
        for observed in 1..=3 {
            intake_commit(&mut peer, observed);
        }
    });
    let mut ledger = Ledger::new(&mut api, "production-state").unwrap();
    let job = json!({"key":key,"phase":"awaiting_preparation","original_intent":"keep"});
    ledger.create(&job).unwrap();
    assert_eq!(ledger.get(&key).unwrap(), Some(job));
    drop(ledger);
    let objects = api.objects.lock().unwrap();
    assert_eq!(objects.rejected_refs, 1);
    assert_eq!(
        objects.files()[INTAKE_INDEX],
        packed(&json!({"original":"unchanged","observed":3}))
    );
}

#[cfg(feature = "pipeline")]
#[test]
fn a_run_mixing_lean4human_commits_with_other_changes_still_needs_reconciliation() {
    for other_job in [true, false] {
        let mut api = intake_git();
        let mut peer = api.peer();
        api.at("POST", "/commits", move || {
            intake_commit(&mut peer, 1);
            if other_job {
                Ledger::new(&mut peer, "production-state")
                    .unwrap()
                    .create(&json!({"key":"b".repeat(64),"phase":"authoring"}))
                    .unwrap();
            } else {
                append_check(&mut peer, 'b');
            }
        });
        let mut ledger = Ledger::new(&mut api, "production-state").unwrap();
        let key = "a".repeat(64);
        let error = ledger
            .create(&json!({"key":key,"phase":"authoring"}))
            .unwrap_err()
            .to_string();
        assert!(
            error.contains(if other_job {
                "advanced under another operator"
            } else {
                "not one commit beyond"
            }),
            "{error}"
        );
        assert!(ledger.get(&key).unwrap().is_none());
    }
}

#[test]
fn each_commit_of_a_lean4human_run_is_read_and_must_stay_inside_the_namespace() {
    struct Commits(BTreeMap<String, Value>);
    impl Api for Commits {
        fn call(
            &mut self,
            _: &str,
            path: &str,
            _: Option<&Value>,
            _: bool,
        ) -> Result<Option<Value>> {
            Ok(self.0.get(path.rsplit('/').next().unwrap()).cloned())
        }
    }
    let (a, b) = ("a".repeat(40), "b".repeat(40));
    let comparison = json!({"ahead_by":2,"commits":[{"sha":a},{"sha":b}]});
    let inside = json!({"files":[{"filename":"lean4human-sync/state.json"}]});
    let check = |second: Value, comparison: &Value| {
        let mut api = Commits(BTreeMap::from([
            (a.clone(), inside.clone()),
            (b.clone(), second),
        ]));
        checkpoint_retry::only_commits(&mut api, comparison, checkpoint_retry::lean4human_change)
            .unwrap()
    };
    assert!(check(inside.clone(), &comparison));
    // A job file changed and later restored is absent from the endpoint diff.
    assert!(!check(
        json!({"files":[{"filename":"lean4human-sync/state.json"},{"filename":format!("jobs/{}.json","c".repeat(64))}]}),
        &comparison
    ));
    assert!(!check(
        json!({"files":[{"filename":"lean4human-sync/x.json","previous_filename":"jobs/x.json"}]}),
        &comparison
    ));
    assert!(!check(json!({"files":[]}), &comparison));
    assert!(!check(json!({"sha":b}), &comparison));
    let many: Vec<Value> = (0..300)
        .map(|i| json!({"filename":format!("lean4human-sync/receipts/{i}.json")}))
        .collect();
    assert!(!check(json!({"files":many}), &comparison));
    // GitHub lists at most 250 commits; a count that differs is not a full list.
    assert!(!check(
        inside.clone(),
        &json!({"ahead_by":3,"commits":[{"sha":a},{"sha":b}]})
    ));
}

#[cfg(feature = "pipeline")]
#[test]
fn a_ref_read_still_showing_the_previous_commit_is_reread_before_the_next_checkpoint() {
    /// After each accepted ref update, the next `stale` ref reads return the
    /// commit that update replaced.
    struct Lagging {
        git: Git,
        stale: usize,
        pending: usize,
        previous: Option<Value>,
        served_stale: usize,
    }
    impl Api for Lagging {
        fn call(
            &mut self,
            method: &str,
            path: &str,
            body: Option<&Value>,
            missing: bool,
        ) -> Result<Option<Value>> {
            let reference = path.ends_with("/git/ref/heads/main");
            if method == "GET" && reference && self.pending > 0 {
                self.pending -= 1;
                self.served_stale += 1;
                return Ok(self.previous.clone());
            }
            let before = if method == "PATCH" {
                let reference = path.replace("/git/refs/", "/git/ref/");
                self.git.call("GET", &reference, None, false)?
            } else {
                None
            };
            let reply = self.git.call(method, path, body, missing)?;
            if method == "PATCH" {
                self.previous = before;
                self.pending = self.stale;
            }
            Ok(reply)
        }
    }
    let path = "lean4human-sync/state.json";
    for (stale, accepted) in [(2, true), (4, false)] {
        let mut git = Git::new(&BTreeMap::from([(path.into(), packed(&json!({"n":0})))]));
        git.wire_ref_errors = true;
        let mut api = Lagging {
            git,
            stale,
            pending: 0,
            previous: None,
            served_stale: 0,
        };
        let mut ledger = Ledger::new(&mut api, "production-state").unwrap();
        ledger.get_bytes(path).unwrap();
        ledger
            .put_lean4human_intake_receipts(&json!({"n":1}), BTreeMap::new())
            .unwrap();
        let second = ledger.put_lean4human_intake_receipts(&json!({"n":2}), BTreeMap::new());
        assert_eq!(second.is_ok(), accepted, "{stale} stale reads");
        drop(ledger);
        assert_eq!(api.served_stale, stale.min(4));
        let objects = api.git.objects.lock().unwrap();
        assert_eq!(objects.rejected_refs, 0);
        assert_eq!(
            objects.files()[path],
            packed(&json!({"n":if accepted { 2 } else { 1 }}))
        );
    }
}

/// Refuses the first `refusals` ref updates the way GitHub refuses a contended
/// one, optionally after a peer writes an unrelated job.
#[cfg(feature = "pipeline")]
struct Contended {
    git: Git,
    refusals: usize,
    peer_job: bool,
    patches: usize,
}
#[cfg(feature = "pipeline")]
impl Api for Contended {
    fn call(
        &mut self,
        method: &str,
        path: &str,
        body: Option<&Value>,
        missing: bool,
    ) -> Result<Option<Value>> {
        if method == "PATCH" {
            self.patches += 1;
            if self.patches <= self.refusals {
                if self.peer_job {
                    let mut peer = self.git.peer();
                    Ledger::new(&mut peer, "production-state")
                        .unwrap()
                        .create(
                            &json!({"key":format!("{:064x}", self.patches),"phase":"authoring"}),
                        )
                        .unwrap();
                }
                return Err(Error::Http {
                    service: "GitHub".into(),
                    method: "PATCH".into(),
                    path: path.into(),
                    status: 422,
                    code: None,
                    field: None,
                    diagnostic: "; github={\"message\":\"Reference cannot be updated\"}".into(),
                });
            }
        }
        self.git.call(method, path, body, missing)
    }
}

#[cfg(feature = "pipeline")]
#[test]
fn a_contended_ref_refusal_is_a_definite_rejection_retried_within_the_fixed_budget() {
    let path = "lean4human-sync/state.json";
    // (refused updates, peer writes a job each time, checkpoint accepted)
    for (refusals, peer_job, accepted) in [
        (1, false, true),
        (2, false, true),
        (1, true, true),
        (3, false, false),
    ] {
        let mut git = Git::new(&BTreeMap::from([(path.into(), packed(&json!({"n":0})))]));
        git.wire_ref_errors = true;
        let mut api = Contended {
            git,
            refusals,
            peer_job,
            patches: 0,
        };
        let mut ledger = Ledger::new(&mut api, "production-state").unwrap();
        ledger.get_bytes(path).unwrap();
        let result = ledger.put_lean4human_intake_receipts(&json!({"n":1}), BTreeMap::new());
        assert_eq!(
            result.is_ok(),
            accepted,
            "{refusals} refusals, peer {peer_job}"
        );
        drop(ledger);
        let objects = api.git.objects.lock().unwrap();
        let files = objects.files();
        assert_eq!(
            files[path],
            packed(&json!({"n":if accepted { 1 } else { 0 }}))
        );
        assert_eq!(files.len(), if peer_job { 2 } else { 1 });
    }
}

#[test]
fn only_the_two_definite_ref_refusals_are_retried() {
    let refusal = |message: &str, status: u16, method: &str| Error::Http {
        service: "GitHub".into(),
        method: method.into(),
        path: "/repos/o/production-state/git/refs/heads/main".into(),
        status,
        code: None,
        field: None,
        diagnostic: format!("; github={}", json!({"message":message})),
    };
    for message in [
        "Update is not a fast forward",
        "Reference cannot be updated",
    ] {
        assert!(checkpoint_retry::rejected_ref(&refusal(
            message, 422, "PATCH"
        )));
        assert!(!checkpoint_retry::rejected_ref(&refusal(
            message, 409, "PATCH"
        )));
        assert!(!checkpoint_retry::rejected_ref(&refusal(
            message, 422, "POST"
        )));
    }
    assert!(!checkpoint_retry::rejected_ref(&refusal(
        "Validation Failed",
        422,
        "PATCH"
    )));
    assert!(!checkpoint_retry::rejected_ref(&refusal(
        "Server Error",
        500,
        "PATCH"
    )));
}

// The branch advances while the reader checks the previous range. An attempt
// based on that stale range cannot make progress, even if all writes are disjoint.
struct MovingTip {
    git: Git,
    updates: usize,
    patches: usize,
    comparisons: usize,
    change_job: bool,
}

impl Api for MovingTip {
    fn call(
        &mut self,
        method: &str,
        path: &str,
        body: Option<&Value>,
        missing: bool,
    ) -> Result<Option<Value>> {
        if method == "PATCH" {
            self.patches += 1;
        }
        if method == "GET" && path.contains("/compare/") {
            self.comparisons += 1;
            if self.comparisons <= self.updates {
                let mut peer = self.git.peer();
                if self.change_job {
                    Ledger::new(&mut peer, "production-state")?
                        .create(&json!({"key":"b".repeat(64),"phase":"authoring"}))?;
                } else {
                    intake_commit(&mut peer, self.comparisons as u64 + 1);
                }
            }
        }
        self.git.call(method, path, body, missing)
    }
}

fn moving_tip(updates: usize, change_job: bool) -> MovingTip {
    let mut git = intake_git();
    let mut peer = git.peer();
    git.at("POST", "/commits", move || intake_commit(&mut peer, 1));
    MovingTip {
        git,
        updates,
        patches: 0,
        comparisons: 0,
        change_job,
    }
}

#[test]
fn local_checkpoint_avoids_spending_retries_on_already_stale_snapshots() {
    let mut api = moving_tip(2, false);
    let job = json!({"key":"a".repeat(64),"phase":"awaiting_candidate_intake"});
    let mut ledger = Ledger::local_sources(&mut api, "production-state").unwrap();
    ledger.create(&job).unwrap();
    assert_eq!(ledger.get(s(&job["key"])).unwrap(), Some(job));
    let index = ledger.get_bytes(INTAKE_INDEX).unwrap().unwrap();
    assert_eq!(
        serde_json::from_slice::<Value>(&index).unwrap()["observed"],
        3
    );
    assert!(api.patches <= 3);
}

#[test]
fn local_checkpoint_rechecks_the_original_fence_if_a_job_advances_during_validation() {
    let mut api = moving_tip(1, true);
    let mut ledger = Ledger::local_sources(&mut api, "production-state").unwrap();
    let key = "a".repeat(64);
    let error = ledger
        .create(&json!({"key":key,"phase":"awaiting_preparation"}))
        .unwrap_err();
    assert!(error.to_string().contains("checkpoint advanced"));
    assert!(ledger.get(&key).unwrap().is_none());
    assert_eq!(api.patches, 1);
}

#[test]
fn moving_tip_cannot_expand_the_local_write_budget_or_the_hosted_read_budget() {
    for local in [true, false] {
        let mut api = moving_tip(usize::MAX, false);
        let mut ledger = if local {
            Ledger::local_sources(&mut api, "production-state")
        } else {
            Ledger::new(&mut api, "production-state")
        }
        .unwrap();
        let key = "a".repeat(64);
        assert!(ledger
            .create(&json!({"key":key,"phase":"awaiting_preparation"}))
            .is_err());
        assert!(ledger.get(&key).unwrap().is_none());
        assert_eq!(api.patches, 3);
        assert_eq!(api.comparisons, if local { 4 } else { 2 });
    }
}

// A large plan can take an entire intake interval to upload. A second upload
// of the same plan would lose the race again even after a fresh tip check.
struct DuringUpload {
    git: Git,
    uploads: usize,
    parents: Vec<String>,
    patches: usize,
}

impl Api for DuringUpload {
    fn call(
        &mut self,
        method: &str,
        path: &str,
        body: Option<&Value>,
        missing: bool,
    ) -> Result<Option<Value>> {
        if method == "POST" && path.ends_with("/git/blobs") {
            self.uploads += 1;
            intake_commit(&mut self.git.peer(), self.uploads as u64);
        }
        if method == "POST" && path.ends_with("/git/commits") {
            self.parents
                .push(s(&body.unwrap()["parents"][0]).to_owned());
        }
        if method == "PATCH" {
            self.patches += 1;
        }
        self.git.call(method, path, body, missing)
    }
}

#[test]
fn local_checkpoint_reuses_verified_blobs_but_rebuilds_the_commit_after_refusal() {
    let mut api = DuringUpload {
        git: intake_git(),
        uploads: 0,
        parents: Vec::new(),
        patches: 0,
    };
    let key = "a".repeat(64);
    let path = format!("whole-paper/{key}/plan.json");
    let plan = packed(&json!({"fixture":"p".repeat(560_000)}));
    let job = json!({"key":key, "phase":"awaiting_preparation", "plan_sha256":sha(&plan)});
    let mut ledger = Ledger::local_sources(&mut api, "production-state").unwrap();
    assert!(ledger.get(&key).unwrap().is_none());
    ledger
        .put(&job, BTreeMap::from([(path.clone(), plan.clone())]))
        .unwrap();
    assert_eq!(ledger.get(&key).unwrap(), Some(job.clone()));
    assert_eq!(ledger.get_bytes(&path).unwrap(), Some(plan.clone()));
    let index = ledger.get_bytes(INTAKE_INDEX).unwrap().unwrap();
    assert_eq!(
        serde_json::from_slice::<Value>(&index).unwrap()["observed"],
        2
    );
    ledger.put(&job, BTreeMap::from([(path, plan)])).unwrap();
    drop(ledger);
    assert_eq!(api.uploads, 2);
    assert_eq!(api.patches, 2);
    assert_eq!(api.parents.len(), 2);
    assert_ne!(api.parents[0], api.parents[1]);
}

#[test]
fn lost_reply_after_a_local_blob_retry_never_authorizes_another_write() {
    let mut git = intake_git();
    git.lose_ref_response = true;
    let mut api = DuringUpload {
        git,
        uploads: 0,
        parents: Vec::new(),
        patches: 0,
    };
    let job = json!({"key":"a".repeat(64), "phase":"authoring", "local_started":true});
    let mut ledger = Ledger::local_sources(&mut api, "production-state").unwrap();
    assert!(matches!(ledger.create(&job), Err(Error::Uncertain(_))));
    assert_eq!(ledger.get(s(&job["key"])).unwrap(), Some(job));
    drop(ledger);
    assert_eq!(api.uploads, 1);
    assert_eq!(api.patches, 2);
}
