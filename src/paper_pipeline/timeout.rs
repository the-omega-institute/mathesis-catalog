//! A dead local process can stop occupying the only authoring slot without
//! converting an uncertain model call into an output, an audit or a retry.
use super::*;
use crate::whole_paper::{self, Stage};

pub(super) fn deadline() -> Error {
    Error::Uncertain("bounded Codex deadline; retain original operation and logs".into())
}

fn gone(pid: i32) -> bool {
    #[cfg(unix)]
    {
        // A negative PID checks the whole process group created by local_codex.
        (unsafe { libc::kill(pid, 0) }) == -1
            && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH)
    }
    #[cfg(not(unix))]
    {
        let _ = pid;
        false
    }
}

fn scratch(dir: &Path) -> Result<[Vec<u8>; 3]> {
    let load = |name: &str, cap| {
        let path = confined(dir, name)?;
        ensure(path.is_file(), "missing timeout evidence")?;
        read_cap(&path, cap)
    };
    let events = load("events.jsonl", 8 << 20)?;
    let stderr = load("stderr.log", 256 << 10)?;
    let output = load("response.json", 0)?;
    let mut thread = false;
    let mut started = false;
    for line in events.split(|b| *b == b'\n').filter(|l| !l.is_empty()) {
        let row: Value = serde_json::from_slice(line)?;
        match s(&row["type"]) {
            "thread.started" if !thread && !s(&row["thread_id"]).is_empty() => thread = true,
            "turn.started" if thread && !started => started = true,
            "item.completed" if row["item"]["type"] == "error" => (),
            _ => {
                return Err(Error::Uncertain(
                    "unexpected local activity at deadline".into(),
                ))
            }
        }
    }
    ensure(started, "missing original turn start")?;
    Ok([events, stderr, output])
}

pub(super) fn park(
    op: &Value,
    store: &mut dyn Checkpoints,
    work: &Path,
    apply: bool,
) -> Result<()> {
    let key = s(&op["key"]);
    let stage = s(&op["identity"]["stage"]);
    ensure(
        matches(r"^[a-f0-9]{64}$", key)
            && matches!(
                stage,
                "proposal" | "audit" | "whole-paper-proposal" | "whole-paper-audit"
            )
            && op["kind"] == OPERATION
            && op["execution_backend"] == "local-codex"
            && op["request"]["workspace_id"] == "local"
            && op["phase"] == "authoring"
            && op["local_started"] == true
            && [
                "agent_id",
                "lifecycle_id",
                "local_receipt",
                "local_exit_code",
                "local_exit_success",
                "cleanup_complete",
                "output_sha256",
                "output_saved",
                "local_timeout",
            ]
            .iter()
            .all(|name| op[name].is_null()),
        "not an uncompleted local authoring operation",
    )?;
    ensure(work.symlink_metadata()?.is_dir(), "invalid local workspace")?;
    let dir = confined(work, key)?;
    ensure(
        op["local_output"] == json!(dir.join("response.json")),
        "original local path differs",
    )?;
    let pid = op["local_pid"]
        .as_i64()
        .and_then(|p| i32::try_from(p).ok())
        .filter(|p| *p > 1)
        .ok_or_else(|| Error::Uncertain("unknown local process".into()))?;
    ensure(
        gone(pid) && gone(-pid),
        "local process or group still present",
    )?;
    let bytes = scratch(&dir)?;
    let path = format!("paper-sources/{key}/timeout.json");
    for other in [
        output_path(op, stage),
        format!("paper-sources/{key}/events.jsonl"),
        format!("paper-sources/{key}/stderr.log"),
        path.clone(),
    ] {
        ensure(
            store.bytes(&other)?.is_none(),
            "original operation already has remote evidence",
        )?;
    }
    let evidence = packed(
        &json!({"schema":"mathesis.local-deadline.v1","key":key,"pid":pid,
        "request_sha256":sha(&provider::request_bytes(op)?),"events":b64(&bytes[0]),"stderr":b64(&bytes[1]),
        "response":b64(&bytes[2]),"reason":"deadline_without_completed_output"}),
    );
    ensure(
        store.get(key)?.as_ref() == Some(op) && scratch(&dir)? == bytes && gone(pid) && gone(-pid),
        "local timeout checkpoint or evidence changed",
    )?;
    if !apply {
        return Ok(());
    }
    let mut parked = op.clone();
    parked["phase"] = json!("needs_attention");
    parked["local_timeout"] = json!({"path":path,"sha256":sha(&evidence),"at":now()});
    // One private ledger CAS. Never write a successful receipt or an empty
    // provider output to the normal output path.
    store.preserve(&parked, &path, &evidence)?;
    // A Git ref can briefly return the pre-write snapshot. Retry only reads,
    // only while seeing the exact old operation or missing evidence.
    let mut confirmed = false;
    for delay in [0, 2, 4, 8] {
        std::thread::sleep(Duration::from_secs(delay));
        let current = store.get(key)?;
        if current.as_ref() == Some(op) {
            continue;
        }
        ensure(
            current.as_ref() == Some(&parked),
            "timeout checkpoint differs",
        )?;
        if let Some(saved) = store.bytes(&path)? {
            confirmed = saved == evidence;
            break;
        }
    }
    ensure(
        confirmed && confined(work, key)? == dir && scratch(&dir)? == bytes,
        "timeout evidence readback differs",
    )?;
    for name in ["events.jsonl", "stderr.log", "response.json"] {
        fs::remove_file(dir.join(name))?;
    }
    if dir.read_dir()?.next().is_none() {
        fs::remove_dir(dir)?;
    }
    Ok(())
}

// Older binaries already reaped the process on this exact error but only
// recorded it on the parent. Accept no other failure or stage retrospectively.
fn recover(store: &mut dyn Checkpoints, work: &Path, key: &str, apply: bool) -> Result<()> {
    ensure(
        matches(r"^[a-f0-9]{64}$", key),
        "invalid selected operation",
    )?;
    let op = store
        .get(key)?
        .ok_or_else(|| Error::Invalid("missing selected operation".into()))?;
    let run_key = s(&op["identity"]["run"]);
    ensure(matches(r"^[a-f0-9]{64}$", run_key), "invalid parent key")?;
    let run = store
        .get(run_key)?
        .ok_or_else(|| Error::Invalid("missing deadline parent".into()))?;
    ensure(
        run["key"] == run_key
            && run["phase"] == "provider_uncertain"
            && run["execution_backend"] == "local-codex"
            && run["execution_workspace"] == "local"
            && run["last_error"]["message"] == deadline().to_string()
            && run["last_error"]["uncertain"] == true
            && run["children"] == json!([])
            && run["proposal_sha256"].is_null()
            && matches!(arr(&run["operations"]),[o] if o["key"]==key && o["stage"]=="whole-paper-proposal" && o["phase"]=="authoring"),
        "not the selected whole-paper deadline",
    )?;
    let plan = whole::saved_plan(&run)?;
    whole::check_revision(&run, store)?;
    let expected = whole_paper::operation(
        &plan,
        Stage::Proposal,
        None,
        "local-codex",
        "local",
        provider::ORIGIN,
    )?;
    let mut original = op.clone();
    let fields = original
        .as_object_mut()
        .ok_or_else(|| Error::Invalid("invalid operation".into()))?;
    for field in ["local_started", "local_pid", "local_output"] {
        fields.remove(field);
    }
    original["phase"] = json!("intent");
    ensure(
        same_paper_request(&original["request"], &expected["request"])?
            && original["request_serialized"].is_string(),
        "deadline request differs",
    )?;
    provider::request_bytes(&original)?;
    for name in ["request", "request_serialized"] {
        original[name] = expected[name].clone();
    }
    ensure(
        plan.source_preparation.is_some()
            && original == expected
            && original["key"] == key
            && store.get(run_key)?.as_ref() == Some(&run),
        "original deadline identity changed",
    )?;
    park(&op, store, work, apply)
}

pub fn retire_timeout(work: &Path, key: &str, apply: bool) -> Result<Value> {
    let lock = fs::File::open(work)?;
    lock.try_lock_exclusive()
        .map_err(|_| Error::Conflict("on-prem tick already active".into()))?;
    let mut api = crate::github::Github::environment()?;
    let mut ledger = Ledger::local_sources(&mut api, "production-state")?;
    recover(&mut ledger, work, key, apply)?;
    Ok(
        json!({"status":if apply {"needs_attention"} else {"confirmed_deadline"},"provider_calls":0,"proof_credit":false}),
    )
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn verified_deadline_frees_only_capacity_and_never_completes_or_restarts_work() {
        let temp = tempfile::tempdir().unwrap();
        let work = temp.path();
        let mut store = Rehearsal::open(&work.join("checkpoints")).unwrap();
        let plan = whole_paper::tests::source_first_fixture_in("mathesis-papers/example");
        let mut op = whole_paper::operation(
            &plan,
            Stage::Proposal,
            None,
            "local-codex",
            "local",
            provider::ORIGIN,
        )
        .unwrap();
        let key = s(&op["key"]).to_owned();
        let dir = work.join(&key);
        fs::create_dir(&dir).unwrap();
        let events = concat!(
            "{\"type\":\"thread.started\",\"thread_id\":\"fixture\"}\n",
            "{\"type\":\"turn.started\"}\n"
        )
        .as_bytes();
        fs::write(dir.join("events.jsonl"), events).unwrap();
        fs::write(dir.join("stderr.log"), b"fixture diagnostic").unwrap();
        fs::write(dir.join("response.json"), b"").unwrap();
        fs::write(dir.join("unrelated"), b"untouched").unwrap();
        op["phase"] = json!("authoring");
        op["local_started"] = json!(true);
        op["local_output"] = json!(dir.join("response.json"));
        op["local_pid"] = json!(std::process::id());
        let mut run = whole::start(plan).unwrap();
        run["execution_backend"] = json!("local-codex");
        run["execution_workspace"] = json!("local");
        run["phase"] = json!("provider_uncertain");
        run["last_error"] = json!({"message":deadline().to_string(),"uncertain":true});
        run["operations"] = json!([{"key":key,"stage":"whole-paper-proposal","phase":"authoring"}]);
        store.create(&run).unwrap();
        store.create(&op).unwrap();
        assert!(recover(&mut store, work, &key, true).is_err());
        let mut process = Command::new("true").spawn().unwrap();
        process.wait().unwrap();
        op["local_pid"] = json!(process.id());
        store.save(&op).unwrap();
        let mut unrelated = run.clone();
        unrelated["last_error"]["message"] = json!("unknown transport outcome");
        store.save(&unrelated).unwrap();
        assert!(recover(&mut store, work, &key, true).is_err());
        store.save(&run).unwrap();
        let mut altered = op.clone();
        altered["request"]["initial_message"] = json!("changed");
        store.save(&altered).unwrap();
        assert!(recover(&mut store, work, &key, true).is_err());
        store.save(&op).unwrap();
        fs::write(dir.join("response.json"), b"partial response").unwrap();
        assert!(recover(&mut store, work, &key, true).is_err());
        fs::write(dir.join("response.json"), b"").unwrap();
        fs::write(
            dir.join("events.jsonl"),
            [events, b"{\"type\":\"turn.completed\"}\n"].concat(),
        )
        .unwrap();
        assert!(recover(&mut store, work, &key, true).is_err());
        fs::write(dir.join("events.jsonl"), events).unwrap();
        recover(&mut store, work, &key, false).unwrap();
        assert_eq!(store.get(&key).unwrap().unwrap(), op);
        assert_eq!(local_slots(&store.jobs().unwrap()).unwrap(), 0);
        recover(&mut store, work, &key, true).unwrap();
        let parked = store.get(&key).unwrap().unwrap();
        assert_eq!(parked["phase"], "needs_attention");
        assert_eq!(parked["request_serialized"], op["request_serialized"]);
        assert!(parked["local_receipt"].is_null() && parked["output_saved"].is_null());
        assert_eq!(local_slots(&store.jobs().unwrap()).unwrap(), 1);
        assert_eq!(store.get(s(&run["key"])).unwrap().unwrap(), run);
        let bytes = store
            .bytes(s(&parked["local_timeout"]["path"]))
            .unwrap()
            .unwrap();
        assert_eq!(sha(&bytes), parked["local_timeout"]["sha256"]);
        let saved: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(unb64(s(&saved["events"])).unwrap(), events);
        assert_eq!(unb64(s(&saved["stderr"])).unwrap(), b"fixture diagnostic");
        assert!(store
            .bytes(&output_path(&parked, "whole-paper-proposal"))
            .unwrap()
            .is_none());
        assert_eq!(dir.read_dir().unwrap().count(), 1);
        assert!(dir.join("unrelated").is_file());
        assert!(recover(&mut store, work, &key, true).is_err());
        assert_eq!(store.get(&key).unwrap().unwrap(), parked);
    }
}
