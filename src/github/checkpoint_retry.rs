//! A statement-check append does not invalidate a held job transition. Recover
//! only a definite rejected ref update across those independent evidence files.
//! Job, capacity, reservation, artifact and same-check races still fail closed.
//! The explicit Lean4Human observation path depends only on its own namespace;
//! it may preserve one unrelated job commit without acquiring launch ownership.
use super::*;

#[derive(Clone, Copy)]
enum Scope {
    StatementChecks,
    Lean4HumanObservation,
}

fn rejected_ref(error: &Error) -> bool {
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
            .is_some_and(|v| v["message"] == "Update is not a fast forward")
}

fn independent_check(path: &str) -> bool {
    matches(r"^prepared-checks/[a-f0-9]{64}\.json$", path)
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
        fresh.branch == original.branch && fresh.parent != original.parent,
        "checkpoint ref rejection has no compatible advanced branch",
    )?;
    let paths: std::collections::BTreeSet<_> = original
        .entries
        .keys()
        .chain(fresh.entries.keys())
        .collect();
    for path in paths {
        if original.entries.get(path) != fresh.entries.get(path) {
            compatible(
                !files.contains_key(path)
                    && match scope {
                        Scope::StatementChecks => independent_check(path),
                        Scope::Lean4HumanObservation => !path.starts_with("lean4human-sync/"),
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
        // A single intervening commit also rules out a job changing and then
        // being reverted between snapshots. Longer histories need an explicit
        // fresh read and the caller's ordinary domain reconciliation.
        comparison["status"] == "ahead"
            && comparison["ahead_by"] == 1
            && comparison["base_commit"]["sha"] == original.parent
            && comparison["merge_base_commit"]["sha"] == original.parent,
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
