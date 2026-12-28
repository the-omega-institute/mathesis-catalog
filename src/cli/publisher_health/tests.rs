use super::*;

const NOW: i64 = 1_800_000_000;
fn at(age: i64) -> String {
    DateTime::from_timestamp(NOW - age, 0).unwrap().to_rfc3339()
}
fn run(id: u64, age: i64, status: &str, conclusion: Option<&str>) -> Value {
    json!({"repository":{"full_name":REPOSITORY},"head_repository":{"full_name":REPOSITORY},
        "id":id,"run_attempt":2,"head_branch":"main","event":"schedule","path":".github/workflows/publish.yml",
        "status":status,"conclusion":conclusion,"updated_at":at(age)})
}
fn jobs(name: &str, age: i64) -> Value {
    json!({"total_count":1,"jobs":[{"run_id":4,"run_attempt":2,"name":name,"status":"in_progress",
        "started_at":at(age),"steps":[{"status":"in_progress","started_at":at(age/2)}]}]})
}
fn history(age: i64) -> Value {
    json!({"workflow_runs":[
        run(6,12,"pending",None),run(5,60,"completed",Some("cancelled")),
        run(4,age-10,"in_progress",None),run(3,age,"completed",Some("success"))]})
}
fn observe(history: Value, jobs: Value) -> Result<Report> {
    inspect(NOW, |path| match path {
        RUNS => Ok(history.clone()),
        FAILURES => Ok(json!({"workflow_runs":[]})),
        "runs/4/attempts/2/jobs?per_page=100" => Ok(jobs.clone()),
        _ => panic!("unexpected path {path}"),
    })
}

#[test]
fn serialized_publisher_needs_live_job_and_step_within_existing_budget() {
    for (name, limit) in [("publish", 4 * HOUR), ("prepared-lean-check", 2 * HOUR)] {
        let report = observe(history(3 * HOUR + 60), jobs(name, limit - 1)).unwrap();
        assert_eq!(report.status, "in_progress");
        assert!(report.healthy());
        assert_eq!(report.run, 4);
        assert_eq!(report.attempt, 2);
        assert_eq!(
            observe(history(5 * HOUR), jobs(name, limit))
                .unwrap()
                .status,
            "stalled"
        );
        assert_eq!(
            observe(history(8 * HOUR), jobs(name, 60)).unwrap().status,
            "stalled"
        );
    }
    let mut waiting = jobs("publish", 1);
    waiting["jobs"][0]["steps"][0]["status"] = json!("queued");
    assert_eq!(
        observe(history(3 * HOUR + 1), waiting).unwrap().status,
        "stalled"
    );
    for age in [3 * HOUR, 3 * HOUR + 1] {
        let mut h = history(age);
        h["workflow_runs"].as_array_mut().unwrap().remove(2);
        assert_eq!(observe(h, Value::Null).unwrap().healthy(), age <= 3 * HOUR);
    }
}

#[test]
fn failed_attempt_is_immediate_and_only_a_new_success_clears_it() {
    let mut checking = jobs("prepared-lean-check", 5);
    checking["jobs"]
        .as_array_mut()
        .unwrap()
        .push(json!({"run_id":4,
        "run_attempt":2,"name":"publish","status":"completed","conclusion":"failure"}));
    checking["total_count"] = json!(2);
    assert_eq!(observe(history(130), checking).unwrap().status, "failed");
    for reason in ["failure", "timed_out", "action_required", "startup_failure"] {
        let mut h = history(120);
        let rows = h["workflow_runs"].as_array_mut().unwrap();
        rows.push(run(1, 90, "completed", Some(reason)));
        let report = observe(h.clone(), jobs("publish", 45)).unwrap();
        assert_eq!(report.status, "failed");
        assert!(!report.healthy());
        assert!(report.summary().contains("/runs/1/attempts/2"));
        h["workflow_runs"][2] = run(4, 3, "completed", Some("success"));
        assert_eq!(observe(h, Value::Null).unwrap().status, "current");
    }
}

#[test]
fn unknown_or_mismatched_evidence_does_not_infer_progress() {
    let unavailable = inspect(NOW, |_| Err(Error::Dependency("HTTP 403".into()))).unwrap_err();
    assert!(unavailable.to_string().contains("403"));
    assert!(observe(json!({}), Value::Null).is_err());
    for (pointer, value) in [
        ("/jobs/0/run_attempt", json!(1)),
        ("/total_count", json!(2)),
        ("/jobs/0/run_id", json!(99)),
        ("/jobs/0/name", json!("material-access")),
        ("/jobs/0/steps/0/started_at", json!(at(5 * HOUR))),
    ] {
        let mut data = jobs("publish", 3 * HOUR);
        *data.pointer_mut(pointer).unwrap() = value;
        assert!(observe(history(4 * HOUR), data).is_err());
    }
    for (field, value) in [
        ("event", "workflow_dispatch"),
        ("head_branch", "other"),
        ("updated_at", "bad"),
    ] {
        let mut data = history(4 * HOUR);
        data["workflow_runs"][3][field] = json!(value);
        assert!(observe(data, jobs("publish", 300)).is_err());
    }
}

#[test]
fn only_a_receipted_failure_and_a_live_successor_can_share_a_notice() {
    let mut h = history(4 * HOUR);
    h["workflow_runs"]
        .as_array_mut()
        .unwrap()
        .push(run(3, 600, "completed", Some("failure")));
    h["workflow_runs"][3]["id"] = json!(2);
    let mut previous = run(17, 400, "completed", Some("failure"));
    previous["path"] = json!(".github/workflows/display-monitor.yml");
    let marker = json!({"run_id":17,"run_attempt":2,"name":"publisher-health","conclusion":"failure",
        "steps":[{"name":"Recorded publisher failure 3-2","conclusion":"success"}]});
    let check = |h: &Value, job: Value, receipt: &Value| {
        inspect(NOW, |path| match path {
            RUNS => Ok(h.clone()),
            "runs/4/attempts/2/jobs?per_page=100" => Ok(job.clone()),
            FAILURES => Ok(json!({"workflow_runs":[previous]})),
            "runs/17/attempts/2/jobs?per_page=100" => Ok(json!({"jobs":[receipt]})),
            _ => panic!("unexpected path {path}"),
        })
        .unwrap()
    };
    let result = check(&h, jobs("publish", 300), &marker);
    assert_eq!(result.status, "recovering");
    assert!(!result.healthy());
    assert!(
        result.summary().contains("unresolved") && result.summary().contains("/runs/3/attempts/2")
    );
    for (pointer, wrong) in [
        ("/run_attempt", json!(3)),
        ("/steps/0/name", json!("Recorded publisher failure 3-1")),
        ("/steps/0/conclusion", json!("skipped")),
        ("/name", json!("monitor / inspect")),
    ] {
        let mut bad = marker.clone();
        *bad.pointer_mut(pointer).unwrap() = wrong;
        assert_eq!(check(&h, jobs("publish", 300), &bad).status, "failed");
    }
    assert_eq!(
        check(&h, jobs("publish", 4 * HOUR), &marker).status,
        "failed"
    );
    h["workflow_runs"][2]["status"] = json!("pending");
    assert_eq!(check(&h, Value::Null, &marker).status, "failed");
}

#[test]
fn site_probes_are_separate_and_publisher_is_read_only() {
    let config: Value =
        serde_json::from_str(include_str!("../../../.github/display-monitor.json")).unwrap();
    let probes = arr(&config["checks"])
        .iter()
        .map(|row| s(&row["id"]))
        .collect::<Vec<_>>();
    assert!(probes.contains(&"home") && probes.contains(&"material-index"));
    assert!(!probes.contains(&"publisher-freshness"));
    assert_eq!(config["browser"][0]["id"], "reader");
    let workflow = include_str!("../../../.github/workflows/display-monitor.yml");
    let job = workflow
        .split_once("  publisher-health:")
        .unwrap()
        .1
        .split_once("\n  monitor:")
        .unwrap()
        .0;
    assert!(
        job.contains("actions: read") && job.contains("contents: read") && !job.contains(": write")
    );
    assert!(job.contains("GH_TOKEN:") && job.contains("mathesis-catalog-control publisher-health"));
    assert!(!job.contains("secrets.") && !job.contains("head_sha"));
    let publish = include_str!("../../../.github/workflows/publish.yml");
    for (name, minutes) in [("publish", 240), ("prepared-lean-check", 120)] {
        assert!(publish
            .split_once(&format!("\n  {name}:"))
            .unwrap()
            .1
            .split_once("    steps:")
            .unwrap()
            .0
            .contains(&format!("timeout-minutes: {minutes}")));
    }
}
