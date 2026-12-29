//! A completed proposal can lose the final non-force ref race after the
//! local process has exited. Recover its bytes without running any stage.
use super::*;
use crate::doi::Fetch;

const STAGE: &str = "whole-paper-proposal";

pub(super) fn refused(run: &Value) -> bool {
    run["kind"] == whole::KIND
        && run["phase"] == "needs_repair"
        && run["execution_backend"] == "local-codex"
        && run["execution_workspace"] == "local"
        && run["last_error"]["uncertain"] == false
        && crate::github::saved_state_refusal(s(&run["last_error"]["message"]))
        && run["children"] == json!([])
        && [
            "proposal_sha256",
            "preparation_revision",
            "handoff",
            "active_child",
        ]
        .iter()
        .all(|k| run[*k].is_null())
        && matches!(arr(&run["operations"]),[op] if op["stage"]==STAGE && op["phase"]=="sources_ready")
}

// Require one finished turn whose final answer is byte-identical to the
// original output. Do not interpret an error, partial stream or tool invocation
// as the final answer. Startup configuration notices precede turn.started.
fn exact_turn(events: &[u8], response: &[u8]) -> Result<()> {
    let mut step = 0;
    for line in events.split(|b| *b == b'\n').filter(|l| !l.is_empty()) {
        let e: Value = serde_json::from_slice(line)?;
        match (step, s(&e["type"]), s(&e["item"]["type"])) {
            (0, "thread.started", _) if !s(&e["thread_id"]).is_empty() => step = 1,
            (1, "item.completed", "error") => (),
            (1, "turn.started", _) => step = 2,
            (2, "item.completed", "agent_message")
                if !response.is_empty() && s(&e["item"]["text"]).as_bytes() == response =>
            {
                step = 3
            }
            (3, "turn.completed", _) => step = 4,
            _ => {
                return Err(Error::Conflict(
                    "original local proposal event or answer differs".into(),
                ))
            }
        }
    }
    ensure(step == 4, "missing completed original proposal turn")
}

pub fn recover_proposal(work: &Path, key: &str, apply: bool) -> Result<Value> {
    ensure(work.symlink_metadata()?.is_dir(), "invalid local workspace")?;
    let lock = fs::File::open(work)?;
    lock.try_lock_exclusive()
        .map_err(|_| Error::Conflict("on-prem tick already active".into()))?;
    let mut api = Github::environment()?;
    let mut ledger = Ledger::local_sources(&mut api, "production-state")?;
    restore(&mut ledger, work, key, apply, &Http::new()?)
}

pub(super) fn restore(
    ledger: &mut Ledger<'_>,
    work: &Path,
    key: &str,
    apply: bool,
    public_reader: &dyn Fetch,
) -> Result<Value> {
    ensure(matches(r"^[a-f0-9]{64}$", key), "invalid run key")?;
    let mut run = ledger
        .get(key)?
        .ok_or_else(|| Error::Invalid("missing refused parent".into()))?;
    ensure(
        run["key"] == key && refused(&run),
        "not a refused local proposal save",
    )?;
    let plan = whole::saved_plan(&run)?;
    whole::check_revision(&run, ledger)?;
    let edition = plan
        .source_preparation
        .as_ref()
        .ok_or_else(|| Error::Invalid("no published source binding".into()))?;
    let mut root = &plan;
    while let Some(revision) = &root.revision {
        root = &revision.parent;
    }
    let original = if root.key == key {
        run.clone()
    } else {
        ledger
            .get(&root.key)?
            .ok_or_else(|| Error::Invalid("missing on-prem source".into()))?
    };
    ensure(
        ours(&original)
            && original["key"] == root.key
            && original["published_source"] == run["published_source"]
            && reconcile::source_identity(&edition.work)? == run["published_source"]
            && whole::publication::current_source(&edition.work, public_reader)?.is_some(),
        "original on-prem publication differs",
    )?;
    let expected = whole_paper::operation(
        &plan,
        Stage::Proposal,
        None,
        "local-codex",
        "local",
        provider::ORIGIN,
    )?;
    let id = s(&expected["key"]);
    let mut op = ledger
        .get(id)?
        .ok_or_else(|| Error::Invalid("missing held local proposal".into()))?;
    let dir = confined(work, id)?;
    ensure(
        op["local_started"] == true
            && op["local_exit_code"] == 0
            && op["local_exit_success"] == true
            && op["local_pid"].as_u64().is_some_and(|p| p > 1)
            && op["local_output"] == json!(dir.join("response.json"))
            && run["operations"] == json!([whole::operation_summary(STAGE, &op)])
            && ledger
                .get(&whole_paper::operation_key(&plan, Stage::Audit))?
                .is_none(),
        "proposal not complete or audit already exists",
    )?;
    provider::request_bytes(&op)?;
    let mut intent = op.clone();
    for field in [
        "local_started",
        "local_pid",
        "local_output",
        "local_exit_code",
        "local_exit_success",
    ] {
        intent.as_object_mut().unwrap().remove(field);
    }
    intent["phase"] = json!("intent");
    ensure(
        same_paper_request(&op["request"], &expected["request"])?
            && op["request_serialized"].is_string(),
        "saved local request differs",
    )?;
    for field in ["request", "request_serialized"] {
        intent[field] = expected[field].clone();
    }
    ensure(
        intent == expected,
        "proposal launch differs from original intent",
    )?;
    let load = |name: &str, cap| {
        let path = confined(&dir, name)?;
        ensure(path.is_file(), "missing original local proposal evidence")?;
        read_cap(&path, cap)
    };
    let response = load(
        "response.json",
        plan.resources["execution_policy"]["output_bytes"]
            .as_u64()
            .unwrap_or(CAP as u64)
            .min(CAP as u64) as usize,
    )?;
    let events = load("events.jsonl", 8 << 20)?;
    let errors = load("stderr.log", 256 << 10)?;
    exact_turn(&events, &response)?;
    for name in [
        "whole-paper-proposal.json",
        "events.jsonl",
        "stderr.log",
        "timeout.json",
    ] {
        ensure(
            ledger
                .get_bytes(&format!("paper-sources/{id}/{name}"))?
                .is_none(),
            "remote proposal evidence already exists",
        )?;
    }
    op["local_receipt"] = completion_receipt(&op, &events, &errors)?;
    record_output(&mut op, &response, true);
    run["operations"] = json!([whole::operation_summary(STAGE, &op)]);
    run["recovered_proposal_refusal"] = run["last_error"].take();
    phase(
        &mut run,
        Phase::AwaitingPreparation,
        "Validate the preserved original proposal through the ordinary preparation gate.",
    )?;
    if apply {
        ledger.restore_local_proposal(&run, &op, response, events, errors)?;
        ensure(
            ledger.get(key)?.as_ref() == Some(&run) && ledger.get(id)?.as_ref() == Some(&op),
            "local proposal checkpoint readback differs",
        )?;
        terminal_receipt(&op, ledger)?;
        cleanup(work, &[op], ledger)?;
    }
    Ok(
        json!({"status":if apply {"preserved"} else {"verified"},"key":key,"provider_calls":0,"proof_credit":false}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::github::ledger_tests::Git;

    struct Published(Value);
    impl Fetch for Published {
        fn fetch(&self, _: &str, _: usize) -> Result<Vec<u8>> {
            Ok(packed(&self.0))
        }
    }
    const EVENTS: &[u8] = br#"{"type":"thread.started","thread_id":"fixture"}
{"type":"item.completed","item":{"type":"error"}}
{"type":"turn.started"}
{"type":"item.completed","item":{"type":"agent_message","text":"original"}}
{"type":"turn.completed"}
"#;
    fn fixture(root: &Path) -> (Git, Value, Value, Published) {
        let plan = whole_paper::tests::source_first_fixture_in("mathesis-papers/example");
        let work = &plan.source_preparation.as_ref().unwrap().work;
        let source = reconcile::source_identity(work).unwrap();
        let public = Published(
            json!({"id":work["work"],"license":work["license"],"revision":"1","source":work["source"]}),
        );
        let mut op = whole_paper::operation(
            &plan,
            Stage::Proposal,
            None,
            "local-codex",
            "local",
            provider::ORIGIN,
        )
        .unwrap();
        let dir = root.join(s(&op["key"]));
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("response.json"), b"original").unwrap();
        fs::write(dir.join("events.jsonl"), EVENTS).unwrap();
        fs::write(dir.join("stderr.log"), b"original stderr").unwrap();
        op["phase"] = json!("sources_ready");
        op["local_output"] = json!(dir.join("response.json"));
        op["local_started"] = json!(true);
        op["local_pid"] = json!(12345);
        op["local_exit_code"] = json!(0);
        op["local_exit_success"] = json!(true);
        let mut run = whole::start(plan).unwrap();
        run["execution_backend"] = json!("local-codex");
        run["execution_workspace"] = json!("local");
        run["published_source"] = source.clone();
        run["onprem"] =
            json!({"schema":"mathesis.onprem-verified.v1","plan":run["key"],"source":source});
        run["phase"] = json!("needs_repair");
        run["operations"] = json!([whole::operation_summary(STAGE, &op)]);
        run["last_error"] = json!({"uncertain":false,"message":r#"GitHub PATCH /repositories/1464303124/git/refs/heads/main: HTTP 422None; github={"message":"Update is not a fast forward"}"#});
        let files = [&op, &run]
            .into_iter()
            .map(|v| (format!("jobs/{}.json", s(&v["key"])), packed(v)))
            .collect();
        (Git::new(&files), run, op, public)
    }

    #[test]
    fn refused_proposal_resumes_validation_with_exact_original_artifacts_only() {
        let root = tempfile::tempdir().unwrap();
        let work = root.path();
        let (mut git, run, op, public) = fixture(work);
        let head = git.objects.lock().unwrap().head.clone();
        let id = s(&run["key"]);
        let key = s(&op["key"]);
        assert!(active(&run));
        let mut ledger = Ledger::local_sources(&mut git, "production-state").unwrap();
        restore(&mut ledger, work, id, false, &public).unwrap();
        assert_eq!(ledger.get(id).unwrap().unwrap(), run);
        assert!(work.join(key).exists());
        assert_eq!(
            restore(&mut ledger, work, id, true, &public).unwrap()["provider_calls"],
            0
        );
        assert!(!work.join(key).exists());
        assert_eq!(ledger.jobs().unwrap().len(), 2);
        let parent = ledger.get(id).unwrap().unwrap();
        assert_eq!(parent["phase"], "awaiting_preparation");
        assert_eq!(parent["recovered_proposal_refusal"], run["last_error"]);
        assert!(parent["proposal_sha256"].is_null());
        let saved = ledger.get(key).unwrap().unwrap();
        assert_eq!(saved["request_serialized"], op["request_serialized"]);
        assert_eq!(saved["output_sha256"], sha(b"original"));
        assert_eq!(
            ledger
                .get_bytes(&output_path(&saved, STAGE))
                .unwrap()
                .unwrap(),
            b"original"
        );
        terminal_receipt(&saved, &mut ledger).unwrap();
        assert!(restore(&mut ledger, work, id, true, &public).is_err());
        assert_ne!(git.objects.lock().unwrap().head, head);
    }

    #[test]
    fn conflicting_or_ambiguous_proposals_leave_the_original_untouched() {
        for case in [
            "response",
            "event",
            "remote",
            "request",
            "source",
            "audit",
            "uncertain",
            "other ref",
            "wrong exit",
        ] {
            let root = tempfile::tempdir().unwrap();
            let work = root.path();
            let (mut git, mut run, mut op, mut public) = fixture(work);
            let path = work.join(s(&op["key"]));
            let mut setup = Ledger::local_sources(&mut git, "production-state").unwrap();
            setup.jobs().unwrap();
            match case{
                "response"=>fs::write(path.join("response.json"),b"other").unwrap(),
                "event"=>fs::write(path.join("events.jsonl"),[EVENTS,EVENTS].concat()).unwrap(),
                "remote"=>setup.preserve(&op,&output_path(&op,STAGE),b"other").unwrap(),
                "request"=>op["request"]["name"]=json!("replaced"),
                "source"=>public.0["revision"]=json!("2"),
                "audit"=>setup.create(&json!({"key":whole_paper::operation_key(&whole::saved_plan(&run).unwrap(),Stage::Audit)})).unwrap(),
                "uncertain"=>run["last_error"]["uncertain"]=json!(true),
                "other ref"=>run["last_error"]["message"]=json!(s(&run["last_error"]["message"]).replace("/main:","/other:")),
                "wrong exit"=>op["local_exit_code"]=json!(1),
                _=>unreachable!()
            }
            setup.save(&op).unwrap();
            setup.save(&run).unwrap();
            let head = git.objects.lock().unwrap().head.clone();
            let mut ledger = Ledger::local_sources(&mut git, "production-state").unwrap();
            assert!(
                restore(&mut ledger, work, s(&run["key"]), true, &public).is_err(),
                "{case}"
            );
            assert!(path.join("response.json").exists());
            assert_eq!(git.objects.lock().unwrap().head, head);
        }
    }

    #[test]
    fn racing_parent_change_cannot_leave_a_partial_proposal() {
        let root = tempfile::tempdir().unwrap();
        let (mut git, run, op, public) = fixture(root.path());
        let mut peer = git.peer();
        let mut moved = run.clone();
        moved["phase"] = json!("provider_uncertain");
        git.at("POST", "/commits", move || {
            let mut ledger = Ledger::new(&mut peer, "production-state").unwrap();
            ledger.get(s(&moved["key"])).unwrap();
            ledger.save(&moved).unwrap();
        });
        let mut ledger = Ledger::local_sources(&mut git, "production-state").unwrap();
        assert!(restore(&mut ledger, root.path(), s(&run["key"]), true, &public).is_err());
        assert_eq!(ledger.get(s(&op["key"])).unwrap().unwrap(), op);
        assert!(ledger
            .get_bytes(&output_path(&op, STAGE))
            .unwrap()
            .is_none());
        assert!(root
            .path()
            .join(s(&op["key"]))
            .join("response.json")
            .exists());
    }
}
