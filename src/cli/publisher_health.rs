//! A successful publish can be older than the schedule during serialized
//! publication. A pending slot, a cancelled run or a run timestamp alone
//! never extends freshness. Site and browser checks are independent.
use super::*;
use chrono::{DateTime, Utc};

const REPOSITORY: &str = "the-omega-institute/mathesis-catalog";
const HOUR: i64 = 3600;
const RUNS: &str = "workflows/publish.yml/runs?branch=main&event=schedule&per_page=32";
const FAILURES: &str = "workflows/display-monitor.yml/runs?branch=main&status=failure&per_page=8";

fn get(path: &str) -> Result<Value> {
    let path = format!("/repos/{REPOSITORY}/actions/{path}");
    if let Ok(token) = std::env::var("GH_TOKEN") {
        ensure(!token.trim().is_empty(), "empty monitor credential")?;
        let bytes = Http::new()?
            .request(
                "GitHub",
                "GET",
                &format!("https://api.github.com{path}"),
                Some(&token),
                None,
                None,
                4 * 1024 * 1024,
                false,
            )?
            .ok_or_else(|| Error::Invalid("missing workflow facts".into()))?;
        return Ok(serde_json::from_slice(&bytes)?);
    }
    ensure(
        std::env::var_os("GITHUB_ACTIONS").is_none(),
        "missing monitor credential",
    )?;
    // Local operator readback uses the existing CLI identity.
    Ok(serde_json::from_str(&cmd(
        &["gh", "api", "--hostname", "github.com", &path],
        None,
    )?)?)
}

fn timestamp(value: &Value, now: i64) -> Result<i64> {
    let time = DateTime::parse_from_rfc3339(s(value))
        .map_err(|_| Error::Invalid("missing or invalid publisher timestamp".into()))?
        .timestamp();
    ensure(time > 0 && time <= now + 60, "publisher clock differs")?;
    Ok(time)
}

fn number(value: &Value) -> Result<u64> {
    value
        .as_u64()
        .filter(|id| *id > 0)
        .ok_or_else(|| Error::Invalid("missing publisher run or attempt".into()))
}

#[derive(Debug, PartialEq)]
struct Report {
    status: &'static str,
    run: u64,
    attempt: u64,
    success_age: Option<i64>,
    job: Option<(&'static str, i64)>,
    unresolved: Option<(u64, u64)>,
}

impl Report {
    fn healthy(&self) -> bool {
        matches!(self.status, "current" | "in_progress")
    }

    fn summary(&self) -> String {
        let Self {
            status,
            run,
            attempt,
            ..
        } = self;
        let age = self
            .success_age
            .map_or("unavailable".into(), |s| format!("{} min ago", s / 60));
        let job = self.job.map_or(String::new(), |(name, secs)| {
            format!(" · {name} running for {} min", secs / 60)
        });
        let incident = self.unresolved.map_or(String::new(), |(id,n)|
            format!(" · **unresolved** [failure {id}, attempt {n}](https://github.com/{REPOSITORY}/actions/runs/{id}/attempts/{n})"));
        format!("**Publisher {status}** · [run {run}, attempt {attempt}](https://github.com/{REPOSITORY}/actions/runs/{run}/attempts/{attempt}) · last success {age}{job}{incident}\n")
    }
}

fn inspect(now: i64, mut read: impl FnMut(&str) -> Result<Value>) -> Result<Report> {
    let response = read(RUNS)?;
    let rows = arr(&response["workflow_runs"]);
    ensure(
        !rows.is_empty() && rows.len() <= 32,
        "no bounded schedule history",
    )?;
    let mut latest = None;
    let mut success = None;
    let mut running = None;
    for row in rows {
        ensure(
            row["repository"]["full_name"] == REPOSITORY
                && row["head_repository"]["full_name"] == REPOSITORY
                && row["head_branch"] == "main"
                && row["event"] == "schedule"
                && row["path"] == ".github/workflows/publish.yml",
            "unexpected publisher run origin",
        )?;
        let run = number(&row["id"])?;
        let attempt = number(&row["run_attempt"])?;
        let updated = timestamp(&row["updated_at"], now)?;
        let conclusion = s(&row["conclusion"]);
        match s(&row["status"]) {
            "completed" if conclusion == "cancelled" => (),
            "completed" if !conclusion.is_empty() => {
                let ok = conclusion == "success";
                let key = (updated, run, attempt, ok);
                latest = Some(latest.map_or(key, |old| std::cmp::max(key, old)));
                if ok {
                    success = Some(success.map_or(updated, |old| updated.max(old)));
                }
            }
            "in_progress" if row["conclusion"].is_null() => {
                ensure(
                    running.replace((run, attempt)).is_none(),
                    "multiple active serialized publishers",
                )?;
            }
            "pending" | "queued" | "requested" | "waiting" if row["conclusion"].is_null() => (),
            _ => return Err(Error::Invalid("inconsistent publisher status".into())),
        }
    }
    let (finished, run, attempt, ok) = latest
        .ok_or_else(|| Error::Invalid("no terminal publication in schedule history".into()))?;
    let mut report = Report {
        status: "failed",
        run,
        attempt,
        success_age: success.map(|t| (now - t).max(0)),
        job: None,
        unresolved: None,
    };
    let Some(age) = report.success_age else {
        return Ok(report);
    };
    if !ok && (age >= 8 * HOUR || !running.is_some_and(|(id, _)| id > run)) {
        return Ok(report);
    }
    let failure = (!ok).then(|| Report { ..report });
    report.status = if age <= 3 * HOUR {
        "current"
    } else {
        "stalled"
    };
    let Some((active, sequence)) = running else {
        return Ok(report);
    };
    let response = read(&format!(
        "runs/{active}/attempts/{sequence}/jobs?per_page=100"
    ))?;
    let jobs = arr(&response["jobs"]);
    ensure(
        !jobs.is_empty()
            && response["total_count"].as_u64() == Some(jobs.len() as u64)
            && jobs
                .iter()
                .all(|j| j["run_id"] == active && j["run_attempt"] == sequence),
        "incomplete or mismatched publisher jobs",
    )?;
    // The independent check can run after a failed projection. Do not let
    // that second job hide an already failed publication.
    if jobs.iter().any(|job| {
        job["name"] == "publish" && job["status"] == "completed" && job["conclusion"] != "success"
    }) {
        report.run = active;
        report.attempt = sequence;
        report.status = "failed";
        return Ok(report);
    }
    for job in jobs {
        if job["status"] != "in_progress" {
            continue;
        }
        ensure(report.job.is_none(), "multiple active publication jobs")?;
        let (name, limit) = match s(&job["name"]) {
            "publish" => ("publish", 4 * HOUR),
            "prepared-lean-check" => ("prepared-lean-check", 2 * HOUR),
            _ => return Err(Error::Invalid("unknown publisher job".into())),
        };
        let started = timestamp(&job["started_at"], now)?;
        let elapsed = (now - started).max(0);
        report.run = active;
        report.attempt = sequence;
        report.job = Some((name, elapsed));
        let mut progress = false;
        for step in arr(&job["steps"])
            .iter()
            .filter(|s| s["status"] == "in_progress")
        {
            ensure(
                !progress && timestamp(&step["started_at"], now)? >= started,
                "inconsistent running step",
            )?;
            progress = true;
        }
        report.status = if age >= 8 * HOUR || elapsed >= limit {
            "stalled"
        } else if progress {
            "in_progress"
        } else if age <= 3 * HOUR {
            "current"
        } else {
            "stalled"
        };
    }
    if let Some(failed) = failure {
        if report.status != "in_progress" || !recorded(&mut read, now, finished, run, attempt)? {
            return Ok(failed);
        }
        report.status = "recovering";
        report.unresolved = Some((run, attempt));
    }
    Ok(report)
}

// An unrelated red monitor, a failed build or a different attempt is not
// evidence that this incident was surfaced. Never use a bare run timestamp.
fn recorded(
    read: &mut impl FnMut(&str) -> Result<Value>,
    now: i64,
    finished: i64,
    run: u64,
    attempt: u64,
) -> Result<bool> {
    let history = read(FAILURES)?;
    let marker = format!("Recorded publisher failure {run}-{attempt}");
    for row in arr(&history["workflow_runs"]).iter().take(8) {
        if row["repository"]["full_name"] != REPOSITORY
            || row["head_repository"]["full_name"] != REPOSITORY
            || row["path"] != ".github/workflows/display-monitor.yml"
            || row["head_branch"] != "main"
            || !matches!(s(&row["event"]), "schedule" | "workflow_run")
            || row["status"] != "completed"
            || row["conclusion"] != "failure"
            || timestamp(&row["updated_at"], now)? < finished
        {
            continue;
        }
        let id = number(&row["id"])?;
        let n = number(&row["run_attempt"])?;
        let data = read(&format!("runs/{id}/attempts/{n}/jobs?per_page=100"))?;
        if arr(&data["jobs"]).iter().any(|job| {
            job["run_id"] == id
                && job["run_attempt"] == n
                && job["name"] == "publisher-health"
                && job["conclusion"] == "failure"
                && arr(&job["steps"])
                    .iter()
                    .any(|step| step["name"] == marker && step["conclusion"] == "success")
        }) {
            return Ok(true);
        }
    }
    Ok(false)
}

pub(super) fn check() -> Result<()> {
    let observe = || {
        inspect(Utc::now().timestamp(), get)
            .map_err(|err| Error::Dependency(format!("publisher observation unavailable: {err}")))
    };
    let mut report = observe()?;
    if report.status == "stalled" {
        // A job or step can finish between the run and job reads.
        std::thread::sleep(std::time::Duration::from_secs(5));
        report = observe()?;
    }
    let summary = report.summary();
    append_env("GITHUB_STEP_SUMMARY", &summary)?;
    print!("{summary}");
    if report.status == "failed" {
        append_env(
            "GITHUB_OUTPUT",
            &format!("incident={}-{}\n", report.run, report.attempt),
        )?;
    }
    if report.status == "recovering"
        && std::env::var("GITHUB_EVENT_NAME").as_deref() == Ok("schedule")
    {
        println!(
            "::notice::Same unresolved failure already reported. Successor has an active step."
        );
        return Ok(());
    }
    ensure(
        report.healthy(),
        format!(
            "publisher {} - run {} attempt {}",
            report.status, report.run, report.attempt
        ),
    )
}

#[cfg(test)]
mod tests;
