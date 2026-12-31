//! A statement-check append does not invalidate a held job transition. Recover
//! only a definite rejected ref update across those independent evidence files.
//! Job, capacity, reservation, artifact and same-check races still fail closed.
//! The explicit Lean4Human observation path depends only on its own namespace;
//! it may preserve one unrelated job commit without acquiring launch ownership.
//! Symmetrically, a job transition does not depend on the Lean4Human delivery
//! namespace. Intake checkpoints that namespace many times a minute, so a job
//! transition may also pass a bounded run of commits when every one of them is
//! read individually and touches nothing outside `lean4human-sync/`.
use super::*;

/// Maximum number of independent commits to inspect after a definite refusal.
const MAX_INDEPENDENT_COMMITS: u64 = 60;
/// GitHub lists at most this many files for one commit; a full list may be cut.
const COMMIT_FILE_LIMIT: usize = 300;

#[derive(Clone, Copy)]
enum Scope {
    StatementChecks { local_source: bool },
    Lean4HumanObservation,
}

/// GitHub's two definite refusals of a non-force ref update. The second is its
/// answer when another update of the same ref is in progress or has just
/// landed; production writers observed it for every contended checkpoint.
const REJECTED_REF_MESSAGES: [&str; 2] = [
    "Update is not a fast forward",
    "Reference cannot be updated",
];

// Recognize only the definite non-force refusal recorded by the original
// production-state writer. Never infer this from an arbitrary HTTP 422.
#[cfg(feature = "pipeline")]
pub(crate) fn saved_state_refusal(message: &str) -> bool {
    let Some(core) = routing::CORES
        .iter()
        .find(|c| c.old == "mathesis-papers/production-state")
    else {
        return false;
    };
    message
        .strip_prefix(&format!(
            "GitHub PATCH /repositories/{}/git/refs/heads/main: HTTP 422None; github=",
            core.id
        ))
        .and_then(|raw| serde_json::from_str::<Value>(raw).ok())
        .is_some_and(|d| REJECTED_REF_MESSAGES.contains(&s(&d["message"])))
}

pub(super) fn rejected_ref(error: &Error) -> bool {
    let Error::Http {
        service,
        method,
        path,
        status,
        diagnostic,
        ..
    } = error
    else {
        return false;
    };
    service == "GitHub"
        && method == "PATCH"
        && *status == 422
        && path.contains("/git/refs/heads/")
        && diagnostic
            .strip_prefix("; github=")
            .and_then(|s| serde_json::from_str::<Value>(s).ok())
            .is_some_and(|v| REJECTED_REF_MESSAGES.contains(&s(&v["message"])))
}

fn independent_check(path: &str) -> bool {
    matches(r"^prepared-checks/[a-f0-9]{64}\.json$", path)
}

fn lean4human_path(path: &str) -> bool {
    path.starts_with("lean4human-sync/")
}

pub(super) fn lean4human_change(file: &Value) -> bool {
    file["filename"].as_str().is_some_and(lean4human_path)
        && file["previous_filename"]
            .as_str()
            .is_none_or(lean4human_path)
}

pub(super) fn added_check(file: &Value) -> bool {
    file["status"] == "added"
        && file["previous_filename"].is_null()
        && file["filename"].as_str().is_some_and(independent_check)
}

/// Inspect each commit so a file changed and restored within the range
/// cannot disappear from the final tree comparison.
pub(super) fn only_commits(
    api: &mut dyn Api,
    comparison: &Value,
    allowed: fn(&Value) -> bool,
) -> Result<bool> {
    let Some(commits) = comparison["commits"].as_array() else {
        return Ok(false);
    };
    if comparison["ahead_by"].as_u64() != Some(commits.len() as u64)
        || !(2..=MAX_INDEPENDENT_COMMITS).contains(&(commits.len() as u64))
    {
        return Ok(false);
    }
    for commit in commits {
        let Some(sha) = commit["sha"].as_str() else {
            return Ok(false);
        };
        full_sha(sha)?;
        let Some(detail) = api.call(
            "GET",
            &format!("/repos/{ORG}/production-state/commits/{sha}"),
            None,
            false,
        )?
        else {
            return Ok(false);
        };
        let Some(files) = detail["files"].as_array() else {
            return Ok(false);
        };
        if files.is_empty() || files.len() >= COMMIT_FILE_LIMIT || !files.iter().all(allowed) {
            return Ok(false);
        }
    }
    Ok(true)
}

fn compatible(ok: bool, reason: &str) -> Result<()> {
    if ok {
        Ok(())
    } else {
        Err(Error::Conflict(reason.into()))
    }
}

fn refresh(
    api: &mut dyn Api,
    original: &State,
    files: &BTreeMap<String, Vec<u8>>,
    scope: Scope,
) -> Result<State> {
    let fresh = api.state("production-state")?;
    compatible(
        fresh.branch == original.branch,
        "checkpoint ref rejection has no compatible advanced branch",
    )?;
    if fresh.parent == original.parent {
        // The ref was contended but did not move: the refused update can be
        // offered again to the same parent within the fixed attempt budget.
        return Ok(fresh);
    }
    let paths: std::collections::BTreeSet<_> = original
        .entries
        .keys()
        .chain(fresh.entries.keys())
        .collect();
    let mut independent_run = true;
    for path in paths {
        if original.entries.get(path) != fresh.entries.get(path) {
            independent_run &= match scope {
                Scope::StatementChecks { .. } => lean4human_path(path),
                Scope::Lean4HumanObservation => {
                    independent_check(path) && !original.entries.contains_key(path)
                }
            };
            compatible(
                !files.contains_key(path)
                    && match scope {
                        Scope::StatementChecks { .. } => {
                            independent_check(path) || lean4human_path(path)
                        }
                        Scope::Lean4HumanObservation => !lean4human_path(path),
                    },
                CHECKPOINT_CONFLICT,
            )?;
        }
    }
    full_sha(&original.parent)?;
    full_sha(&fresh.parent)?;
    let comparison = api
        .call(
            "GET",
            &format!(
                "/repos/{ORG}/production-state/compare/{}...{}",
                original.parent, fresh.parent
            ),
            None,
            false,
        )?
        .ok_or_else(|| Error::Conflict("checkpoint ancestry unavailable".into()))?;
    compatible(
        comparison["status"] == "ahead"
            && comparison["base_commit"]["sha"] == original.parent
            && comparison["merge_base_commit"]["sha"] == original.parent,
        "checkpoint branch is not ahead of its original snapshot",
    )?;
    // Only receipt writers can cross a run of independent check appends.
    // Reuse the exact held bytes without invoking the receiver again.
    let single = comparison["ahead_by"] == 1;
    let allowed = match scope {
        Scope::StatementChecks { .. } => lean4human_change,
        Scope::Lean4HumanObservation => added_check,
    };
    compatible(
        single || (independent_run && only_commits(api, &comparison, allowed)?),
        "checkpoint branch is not one commit beyond its original snapshot",
    )?;
    Ok(fresh)
}

pub(super) fn sync(
    api: &mut dyn Api,
    files: &BTreeMap<String, Vec<u8>>,
    message: &str,
    current: State,
    local_source: bool,
) -> Result<()> {
    sync_with_scope(
        api,
        files,
        message,
        current,
        Scope::StatementChecks { local_source },
    )
}

pub(super) fn sync_lean4human_observation(
    api: &mut dyn Api,
    files: &BTreeMap<String, Vec<u8>>,
    message: &str,
    current: State,
) -> Result<()> {
    ensure(
        files.contains_key("lean4human-sync/state.json")
            && files.keys().all(|path| {
                matches(
                    r"^lean4human-sync/(state\.json|receipts/[a-f0-9]{64}\.json)$",
                    path,
                )
            }),
        "observation writes must contain only the original index and immutable receipts",
    )?;
    sync_with_scope(api, files, message, current, Scope::Lean4HumanObservation)
}

fn sync_with_scope(
    api: &mut dyn Api,
    files: &BTreeMap<String, Vec<u8>>,
    message: &str,
    mut current: State,
    scope: Scope,
) -> Result<()> {
    let local = matches!(scope, Scope::StatementChecks { local_source: true });
    let managed = |path: &str| files.contains_key(path);
    // A large upload can outlast an intake interval. Hold only the confirmed
    // blobs for this transition. refresh() rejects any change to a managed
    // path, so the same file delta applies to each verified parent.
    let staged = if local {
        Some(GitChanges::stage(
            api,
            "production-state",
            files,
            &managed,
            &current,
            &BTreeMap::new(),
        )?)
    } else {
        None
    };
    for attempt in 0..3 {
        let result = match &staged {
            Some(changes) => changes.commit(api, &current, message),
            None => api.sync(
                "production-state",
                files,
                &managed,
                message,
                Some(current.clone()),
                &BTreeMap::new(),
            ),
        };
        match result {
            Ok(_) => return Ok(()),
            Err(error) if attempt < 2 && rejected_ref(&error) => {
                let fresh = refresh(api, &current, files, scope)?;
                // Reading every intervening commit can outlast the next intake
                // update. A tip read is only a hint to repeat validation once,
                // never authority to rebase a reservation or a launch intent.
                current = if local && fresh.parent != current.parent && tip_moved(api, &fresh)? {
                    // Check the entire range from the refused parent. Splitting
                    // it here could admit a mixed history or exceed the limit.
                    refresh(api, &current, files, scope)?
                } else {
                    fresh
                };
            }
            Err(error) => return Err(error),
        }
    }
    unreachable!()
}

fn tip_moved(api: &mut dyn Api, checked: &State) -> Result<bool> {
    let path = format!(
        "/repos/{ORG}/production-state/git/ref/heads/{}",
        urlpart(&checked.branch)
    );
    let tip = api
        .call("GET", &path, None, false)?
        .ok_or_else(|| Error::Conflict("checkpoint ref unavailable".into()))?;
    let sha = s(&tip["object"]["sha"]);
    full_sha(sha)?;
    Ok(sha != checked.parent)
}
