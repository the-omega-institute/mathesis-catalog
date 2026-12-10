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

/// Intervening Lean4Human-only commits one job transition may pass.
const MAX_LEAN4HUMAN_COMMITS: u64 = 60;
/// GitHub lists at most this many files for one commit; a full list may be cut.
const COMMIT_FILE_LIMIT: usize = 300;

#[derive(Clone, Copy)]
enum Scope {
    StatementChecks,
    Lean4HumanObservation,
}

/// GitHub's two definite refusals of a non-force ref update. The second is its
/// answer when another update of the same ref is in progress or has just
/// landed; production writers observed it for every contended checkpoint.
const REJECTED_REF_MESSAGES: [&str; 2] = [
    "Update is not a fast forward",
    "Reference cannot be updated",
];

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

/// Every commit after `base` up to `head` changes only the Lean4Human delivery
/// namespace. Each commit is read on its own, so a job file that changed and
/// was restored inside the range is seen and refused.
pub(super) fn only_lean4human_commits(api: &mut dyn Api, comparison: &Value) -> Result<bool> {
    let Some(commits) = comparison["commits"].as_array() else {
        return Ok(false);
    };
    if comparison["ahead_by"].as_u64() != Some(commits.len() as u64) {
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
        if files.is_empty()
            || files.len() >= COMMIT_FILE_LIMIT
            || !files.iter().all(|file| {
                file["filename"].as_str().is_some_and(lean4human_path)
                    && file["previous_filename"]
                        .as_str()
                        .is_none_or(lean4human_path)
            })
        {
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
    let mut only_lean4human = true;
    for path in paths {
        if original.entries.get(path) != fresh.entries.get(path) {
            only_lean4human &= lean4human_path(path);
            compatible(
                !files.contains_key(path)
                    && match scope {
                        Scope::StatementChecks => independent_check(path) || lean4human_path(path),
                        Scope::Lean4HumanObservation => !lean4human_path(path),
                    },
                "production checkpoint advanced under another operator; reconcile original intent",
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
    // A single intervening commit also rules out a job changing and then
    // being reverted between snapshots. A longer history is accepted only for
    // a job transition whose every intervening commit is confined to the
    // Lean4Human namespace; anything else needs an explicit fresh read and the
    // caller's ordinary domain reconciliation.
    let single = comparison["ahead_by"] == 1;
    let lean4human_run = !single
        && matches!(scope, Scope::StatementChecks)
        && only_lean4human
        && comparison["ahead_by"]
            .as_u64()
            .is_some_and(|n| (2..=MAX_LEAN4HUMAN_COMMITS).contains(&n))
        && only_lean4human_commits(api, &comparison)?;
    compatible(
        single || lean4human_run,
        "checkpoint branch is not one commit beyond its original snapshot",
    )?;
    Ok(fresh)
}

pub(super) fn sync(
    api: &mut dyn Api,
    files: &BTreeMap<String, Vec<u8>>,
    message: &str,
    current: State,
) -> Result<()> {
    sync_with_scope(api, files, message, current, Scope::StatementChecks)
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
    for attempt in 0..3 {
        match api.sync(
            "production-state",
            files,
            &|p| files.contains_key(p),
            message,
            Some(current.clone()),
            &BTreeMap::new(),
        ) {
            Ok(_) => return Ok(()),
            Err(error) if attempt < 2 && rejected_ref(&error) => {
                current = refresh(api, &current, files, scope)?;
            }
            Err(error) => return Err(error),
        }
    }
    unreachable!()
}
