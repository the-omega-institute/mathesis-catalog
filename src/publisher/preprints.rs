//! Extend the existing publisher with explicitly public, immutable Core preprints.
//! Core owns desired author access; GitHub owns actual grants and commit receipts.
use crate::{
    common::*,
    github::{Api, Http, ORG},
};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

fn managed(path: &str) -> bool {
    path == "PREPRINTS.md" || path == ".mathesis/preprints.json" || path.starts_with("preprints/")
}
pub(super) fn validate(stage: &Path, config: &Value) -> Result<Vec<Value>> {
    let root = stage.join("preprints");
    if config["preprint_publication"] != true {
        ensure(
            !root.exists(),
            "preprint stage exists without publisher opt-in",
        )?;
        return Ok(vec![]);
    }
    let index = read(&root.join("index.json"))?;
    let base = format!(
        "{}/api/v1",
        s(&config["api_base"])
            .trim_end_matches('/')
            .trim_end_matches("/api/v1")
    );
    ensure(
        index["schema"] == "mathesis.preprint-repositories.v1" && index["api_base"] == base,
        "preprint stage API or schema differs",
    )?;
    let rows = index["repositories"]
        .as_array()
        .ok_or_else(|| Error::Invalid("missing preprint repositories".into()))?;
    let mut names = BTreeSet::new();
    for row in rows {
        let paper = s(&row["paper"]);
        let repo = s(&row["repository"]);
        ensure(
            matches(r"^[0-9a-f-]{36}$", paper)
                && repo == format!("paper-{paper}")
                && names.insert(repo),
            "invalid or duplicate preprint repository identity",
        )?;
        ensure(
            row["schema"] == "mathesis.preprint-repository.v1"
                && row["api_base"] == base
                && row["access"]["paper"] == paper,
            "preprint repository manifest differs",
        )?;
        let dir = root.join(repo);
        ensure(
            read(&dir.join(".mathesis/preprints.json"))? == *row,
            "preprint repository marker differs",
        )?;
        let actual = files(&dir, &[])?;
        let hashes: BTreeMap<String, String> = actual
            .iter()
            .filter(|(p, _)| p.as_str() != ".mathesis/preprints.json")
            .map(|(p, b)| (p.clone(), sha(b)))
            .collect();
        ensure(
            serde_json::to_value(hashes)? == row["files"] && actual.keys().all(|p| managed(p)),
            "preprint stage inventory or ownership differs",
        )?;
        let history: BTreeSet<u64> = row["access"]["managed_identities"]
            .as_array()
            .ok_or_else(|| Error::Invalid("missing authorized GitHub history".into()))?
            .iter()
            .filter_map(|g| g["id"].as_u64())
            .collect();
        ensure(
            row["access"]["maintainers"].as_array().is_some_and(|all| {
                all.iter().all(|g| {
                    g["id"]
                        .as_u64()
                        .is_some_and(|id| id > 0 && history.contains(&id))
                })
            }) && history.len() <= 500,
            "maintainer ID has no Core authorization history",
        )?;
    }
    Ok(rows.clone())
}

fn current_access(http: &Http, row: &Value) -> Result<Value> {
    let last = row["releases"]
        .as_array()
        .and_then(|all| all.last())
        .ok_or_else(|| Error::Invalid("preprint has no releases".into()))?;
    let base = s(&row["api_base"]);
    let id = s(&last["id"]);
    ensure(
        matches(r"^[0-9a-f-]{36}$", id),
        "invalid public release identity",
    )?;
    let current = http.json(
        &format!("{base}/preprints/{id}/repository"),
        2 * 1024 * 1024,
    )?;
    ensure(
        current == row["access"],
        "paper repository access changed since staging; stage again",
    )?;
    for release in row["releases"].as_array().unwrap() {
        let id = s(&release["id"]);
        ensure(
            matches(r"^[0-9a-f-]{36}$", id),
            "invalid public preprint identity",
        )?;
        let public = http.json(&format!("{base}/preprints/{id}"), 16 * 1024 * 1024)?;
        ensure(
            public["paper"] == row["paper"]
                && public["version"] == release["version"]
                && public["digest"] == release["sha256"],
            "public preprint changed since stage validation",
        )?;
    }
    Ok(current)
}
fn user(api: &mut dyn Api, id: u64) -> Result<Value> {
    ensure(id > 0, "invalid GitHub numeric identity")?;
    let user = api
        .call("GET", &format!("/user/{id}"), None, false)?
        .ok_or_else(|| Error::Retryable("GitHub identity read unavailable".into()))?;
    ensure(
        user["id"].as_u64() == Some(id)
            && matches(r"^[A-Za-z0-9][A-Za-z0-9-]{0,99}$", s(&user["login"])),
        "GitHub account no longer matches its numeric binding",
    )?;
    Ok(user)
}
fn invitations(api: &mut dyn Api, repo: &str) -> Result<Vec<Value>> {
    let mut all = vec![];
    for page in 1..=10 {
        let result = api
            .call(
                "GET",
                &format!("/repos/{ORG}/{repo}/invitations?per_page=100&page={page}"),
                None,
                false,
            )?
            .ok_or_else(|| Error::Retryable("GitHub invitations unavailable".into()))?;
        let items = result
            .as_array()
            .ok_or_else(|| Error::Invalid("invalid invitation inventory".into()))?;
        all.extend(items.iter().cloned());
        if items.len() < 100 {
            return Ok(all);
        }
    }
    Err(Error::Dependency(
        "invitation inventory exceeds the bounded reconciliation limit".into(),
    ))
}
fn can_write(value: Option<&Value>) -> bool {
    value.is_some_and(|v| ["write", "maintain", "admin"].contains(&s(&v["permission"])))
}
pub(super) fn reconcile_access(api: &mut dyn Api, repo: &str, access: &Value) -> Result<Value> {
    let selected = access["maintainers"]
        .as_array()
        .ok_or_else(|| Error::Invalid("missing selected maintainers".into()))?;
    let history = access["managed_identities"]
        .as_array()
        .ok_or_else(|| Error::Invalid("missing authorized maintainer history".into()))?;
    let desired: BTreeSet<_> = selected.iter().filter_map(|g| g["id"].as_u64()).collect();
    let pending = invitations(api, repo)?;
    let mut receipts = vec![];
    // Revocation is based only on Core's append-only authorizations. An editable
    // Git marker cannot nominate another account for permission deletion.
    for old in history {
        let id = old["id"]
            .as_u64()
            .ok_or_else(|| Error::Invalid("invalid historical account".into()))?;
        if desired.contains(&id) {
            continue;
        }
        for invitation in pending
            .iter()
            .filter(|v| v["invitee"]["id"].as_u64() == Some(id))
        {
            let key = invitation["id"]
                .as_u64()
                .ok_or_else(|| Error::Invalid("invalid invitation receipt".into()))?;
            api.call(
                "DELETE",
                &format!("/repos/{ORG}/{repo}/invitations/{key}"),
                None,
                true,
            )?;
        }
        let account = user(api, id)?;
        let login = s(&account["login"]);
        let permission = api.call(
            "GET",
            &format!("/repos/{ORG}/{repo}/collaborators/{login}/permission"),
            None,
            true,
        )?;
        if permission
            .as_ref()
            .is_some_and(|p| p["permission"] == "admin")
        {
            receipts
                .push(json!({"id":id,"status":"organization_administrator_authority_retained"}));
            continue;
        }
        if can_write(permission.as_ref()) {
            api.call(
                "DELETE",
                &format!("/repos/{ORG}/{repo}/collaborators/{login}"),
                None,
                true,
            )?;
        }
        let after = api.call(
            "GET",
            &format!("/repos/{ORG}/{repo}/collaborators/{login}/permission"),
            None,
            true,
        )?;
        ensure(!can_write(after.as_ref()),"revoked maintainer retains inherited write access; organization owner action is required")?;
        receipts.push(json!({"id":id,"status":"direct_write_and_pending_invitation_revoked"}));
    }
    for desired in selected {
        let id = desired["id"]
            .as_u64()
            .ok_or_else(|| Error::Invalid("invalid maintainer ID".into()))?;
        let account = user(api, id)?;
        let login = s(&account["login"]);
        let path = format!("/repos/{ORG}/{repo}/collaborators/{login}/permission");
        let before = api.call("GET", &path, None, true)?;
        if !can_write(before.as_ref())
            && !pending
                .iter()
                .any(|v| v["invitee"]["id"].as_u64() == Some(id))
        {
            api.call(
                "PUT",
                &format!("/repos/{ORG}/{repo}/collaborators/{login}"),
                Some(&json!({"permission":"push"})),
                false,
            )?;
        }
        let after = api.call("GET", &path, None, true)?;
        if can_write(after.as_ref()) {
            receipts.push(json!({"id":id,"login":login,"status":"write_observed"}));
        } else {
            ensure(
                invitations(api, repo)?
                    .iter()
                    .any(|v| v["invitee"]["id"].as_u64() == Some(id)),
                "GitHub write or pending invitation was not observed",
            )?;
            receipts.push(json!({"id":id,"login":login,"status":"invited_awaiting_acceptance"}));
        }
    }
    let final_pending = invitations(api, repo)?;
    ensure(
        !final_pending.iter().any(|i| {
            i["invitee"]["id"].as_u64().is_some_and(|id| {
                !desired.contains(&id) && history.iter().any(|g| g["id"].as_u64() == Some(id))
            })
        }),
        "a revoked invitation remains active",
    )?;
    Ok(json!(receipts))
}

pub(super) fn apply(
    api: &mut dyn Api,
    stage: &Path,
    rows: &[Value],
    receipts: &mut Value,
) -> Result<()> {
    let http = Http::new()?;
    // Resolve every public package and live access plan before the first write.
    for row in rows {
        current_access(&http, row)?;
    }
    for row in rows {
        let name = s(&row["repository"]);
        let paper = s(&row["paper"]);
        let description = format!("Mathesis public preprints for paper {paper}");
        let info = match api.repo(name, true)? {
            Some(info) => info,
            None => {
                api.call("POST",&format!("/orgs/{ORG}/repos"),Some(&json!({"name":name,"description":description,"private":false,"auto_init":true})),false)?;
                api.repo(name, false)?.ok_or_else(|| {
                    Error::Retryable("new public repository not yet readable".into())
                })?
            }
        };
        ensure(
            info["owner"]["login"] == ORG
                && info["name"] == name
                && info["private"] == false
                && info["archived"] != true,
            "preprint repository identity, visibility or archive state differs",
        )?;
        let state = api.state(name)?;
        if let Some(marker) = state.entries.get(".mathesis/preprints.json") {
            let previous: Value = serde_json::from_slice(&api.blob(name, marker)?)?;
            ensure(
                previous["paper"] == paper,
                "repository belongs to another paper",
            )?;
            for old in previous["releases"]
                .as_array()
                .ok_or_else(|| Error::Invalid("invalid previous preprint inventory".into()))?
            {
                ensure(
                    row["releases"].as_array().unwrap().iter().any(|v| v == old),
                    "public version history cannot be removed or replaced",
                )?;
            }
            let previous_files = previous["files"]
                .as_object()
                .ok_or_else(|| Error::Invalid("missing frozen preprint file inventory".into()))?;
            for (path, hash) in previous_files
                .iter()
                .filter(|(p, _)| p.starts_with("preprints/"))
            {
                let entry = state
                    .entries
                    .get(path)
                    .ok_or_else(|| Error::Conflict("frozen preprint file was removed".into()))?;
                ensure(
                    row["files"][path] == *hash && *hash == sha(&api.blob(name, entry)?),
                    "frozen preprint bytes cannot be replaced by regeneration or GitHub edits",
                )?;
            }
        } else {
            ensure(
                info["description"] == description
                    && state.entries.keys().all(|p| p == "README.md"),
                "existing repository has no matching publication binding",
            )?;
        }
        let mut projected = files(&stage.join("preprints").join(name), &[])?;
        if !state.entries.contains_key(".mathesis/preprints.json")
            && state.entries.keys().all(|p| p == "README.md")
        {
            projected.insert("README.md".into(),b"# Mathesis paper\n\nRead [public preprint versions](PREPRINTS.md). Research drafts and notes may be maintained alongside the frozen preprints; exact public versions remain authoritative on Mathesis.\n".to_vec());
        }
        let branch = &state.branch;
        ensure(
            matches(r"^[A-Za-z0-9._-]{1,100}$", branch),
            "unsupported preprint default branch",
        )?;
        let protection_path = format!("/repos/{ORG}/{name}/branches/{branch}/protection");
        if api.call("GET", &protection_path, None, true)?.is_none() {
            api.call("PUT",&protection_path,Some(&json!({"required_status_checks":null,"enforce_admins":true,"required_pull_request_reviews":null,"restrictions":null,"allow_force_pushes":false,"allow_deletions":false})),false)?;
        }
        let protected = api
            .call("GET", &protection_path, None, false)?
            .ok_or_else(|| Error::Retryable("branch protection readback unavailable".into()))?;
        ensure(
            protected["allow_force_pushes"]["enabled"] == false
                && protected["allow_deletions"]["enabled"] == false,
            "public version history permits force-push or deletion",
        )?;
        current_access(&http, row)?;
        let access = reconcile_access(api, name, &row["access"])?;
        let commit = api.sync(
            name,
            &projected,
            &|p| managed(p),
            "Publish author-selected Mathesis preprint versions",
            Some(state),
            &BTreeMap::new(),
        )?;
        receipts[format!("preprint:{paper}")] = json!({"repository":format!("{ORG}/{name}"),"repository_id":info["id"],"commit":commit,"access":access,"policy_generation":row["access"]["generation"],"protection":"force_push_and_deletion_disabled"});
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn private_and_unmanaged_stage_paths_are_never_publisher_owned() {
        assert!(managed("preprints/v1/manifest.json"));
        assert!(managed(".mathesis/preprints.json"));
        assert!(!managed("drafts/private.md"));
        assert!(!managed(".github/workflows/publish.yml"));
        assert!(!managed("README.md"));
        assert!(!managed("referee/report.json"));
    }
    struct Fake {
        calls: Vec<(String, String)>,
        pending: bool,
    }
    impl Api for Fake {
        fn call(&mut self, m: &str, p: &str, _: Option<&Value>, _: bool) -> Result<Option<Value>> {
            self.calls.push((m.into(), p.into()));
            if p == "/user/42" {
                return Ok(Some(json!({"id":42,"login":"renamed-author"})));
            }
            if p.contains("/invitations?") {
                return Ok(Some(if self.pending {
                    json!([{"id":7,"invitee":{"id":42}}])
                } else {
                    json!([])
                }));
            }
            if m == "DELETE" && p.ends_with("/invitations/7") {
                self.pending = false;
                return Ok(None);
            }
            if p.ends_with("/permission") {
                return Ok(Some(json!({"permission":"none"})));
            }
            Err(Error::Invalid(format!("unexpected test route {m} {p}")))
        }
    }
    #[test]
    fn revocation_cancels_a_pending_invitation_using_the_numeric_identity() {
        let mut api = Fake {
            calls: vec![],
            pending: true,
        };
        let receipt = reconcile_access(
            &mut api,
            "paper-test",
            &json!({"maintainers":[],"managed_identities":[{"id":42,"login":"old-name"}]}),
        )
        .unwrap();
        assert!(!api.pending);
        assert_eq!(
            receipt[0]["status"],
            "direct_write_and_pending_invitation_revoked"
        );
        assert!(api
            .calls
            .iter()
            .any(|(m, p)| m == "DELETE" && p.ends_with("/invitations/7")));
        assert!(!api.calls.iter().any(|(_, p)| p.contains("old-name")));
    }
}

/// The existing repository mapping remains the sole allocator for accepted papers.
/// Permission work can continue after a source becomes private; no manuscript,
/// report or new repository is created from this public GitHub-only plan.
pub(super) fn stage_paper_access(
    http: &Http,
    config: &Value,
    mapping: &Value,
    stage: &Path,
) -> Result<()> {
    if config["preprint_publication"] != true {
        return Ok(());
    }
    let base = format!(
        "{}/api/v1",
        s(&config["api_base"])
            .trim_end_matches('/')
            .trim_end_matches("/api/v1")
    );
    let mut rows = vec![];
    for (work, name) in object(mapping)? {
        if !matches(r"^WP-[0-9]{4}-[0-9]{4,}$", work) {
            continue;
        }
        let access = http.json(
            &format!("{base}/papers/{work}/repository-access"),
            2 * 1024 * 1024,
        )?;
        ensure(
            access["paper"] == *work,
            "author repository plan belongs to another record",
        )?;
        if access["maintainers"].as_array().is_some_and(Vec::is_empty)
            && access["managed_identities"]
                .as_array()
                .is_some_and(Vec::is_empty)
        {
            continue;
        }
        rows.push(json!({"record":work,"repository":name,"api_base":base,"access":access}));
    }
    write(
        &stage.join("paper-repository-access.json"),
        &json!({"schema":"mathesis.author-repository-access.v1","entries":rows}),
    )?;
    Ok(())
}
pub(super) fn validate_paper_access(
    stage: &Path,
    config: &Value,
    mapping: &Value,
) -> Result<Vec<Value>> {
    if config["preprint_publication"] != true {
        return Ok(vec![]);
    }
    let value = read(&stage.join("paper-repository-access.json"))?;
    ensure(
        value["schema"] == "mathesis.author-repository-access.v1",
        "invalid author repository stage",
    )?;
    let rows = value["entries"]
        .as_array()
        .ok_or_else(|| Error::Invalid("missing author repository plans".into()))?;
    let base = format!(
        "{}/api/v1",
        s(&config["api_base"])
            .trim_end_matches('/')
            .trim_end_matches("/api/v1")
    );
    let mut records = BTreeSet::new();
    for row in rows {
        let record = s(&row["record"]);
        let repo = s(&row["repository"]);
        ensure(
            matches(r"^WP-[0-9]{4}-[0-9]{4,}$", record)
                && matches(r"^[A-Za-z0-9][A-Za-z0-9._-]{0,99}$", repo)
                && records.insert(record),
            "invalid author repository identity",
        )?;
        ensure(
            ![
                "catalog",
                "contribute",
                "formalization",
                "paper-template",
                "production-state",
                "mathesis-papers.github.io",
                ".github",
            ]
            .contains(&repo),
            "paper access cannot grant core repository authority",
        )?;
        ensure(
            mapping[record] == repo && row["api_base"] == base && row["access"]["paper"] == record,
            "author repository plan left its admitted mapping",
        )?;
        let history: BTreeSet<_> = row["access"]["managed_identities"]
            .as_array()
            .ok_or_else(|| Error::Invalid("missing author authorization history".into()))?
            .iter()
            .filter_map(|g| g["id"].as_u64())
            .collect();
        ensure(
            history.len() <= 500
                && row["access"]["maintainers"].as_array().is_some_and(|g| {
                    g.iter().all(|g| {
                        g["id"]
                            .as_u64()
                            .is_some_and(|id| id > 0 && history.contains(&id))
                    })
                }),
            "author access has no numeric-identity authorization",
        )?;
    }
    Ok(rows.clone())
}
pub(super) fn apply_paper_access(
    api: &mut dyn Api,
    rows: &[Value],
    receipts: &mut Value,
) -> Result<()> {
    let http = Http::new()?;
    for row in rows {
        let record = s(&row["record"]);
        let repo = s(&row["repository"]);
        let current = http.json(
            &format!("{}/papers/{record}/repository-access", s(&row["api_base"])),
            2 * 1024 * 1024,
        )?;
        ensure(
            current == row["access"],
            "author repository access changed since staging; stage again",
        )?;
        let Some(info) = api.repo(repo, true)? else {
            continue;
        };
        ensure(
            info["owner"]["login"] == ORG
                && info["name"] == repo
                && info["private"] == false
                && info["archived"] != true,
            "existing paper repository identity or visibility differs",
        )?;
        let state = api.state(repo)?;
        let entry = state
            .entries
            .get("paper.json")
            .ok_or_else(|| Error::Conflict("paper has no original publication binding".into()))?;
        let paper: Value = serde_json::from_slice(&api.blob(repo, entry)?)?;
        ensure(
            paper["work"]["work"] == record && paper["work"]["record"] == record,
            "repository is not bound to this accepted paper",
        )?;
        let grants = reconcile_access(api, repo, &current)?;
        if !receipts["author_repository_access"].is_object() {
            receipts["author_repository_access"] = json!({});
        }
        receipts["author_repository_access"][repo] = json!({"record":record,"repository_id":info["id"],"generation":current["generation"],"access":grants,"branch_rules":"existing platform rules preserved"});
    }
    Ok(())
}

#[cfg(test)]
mod access_tests {
    use super::*;
    use std::io::{Read, Write};
    fn one_json(value: Value) -> (String, std::thread::JoinHandle<()>) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}/api/v1", listener.local_addr().unwrap());
        let thread = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(std::time::Duration::from_secs(5)))
                .unwrap();
            let mut request = Vec::new();
            while !request.windows(4).any(|b| b == b"\r\n\r\n") {
                let mut bytes = [0; 4096];
                let n = stream.read(&mut bytes).unwrap();
                if n == 0 {
                    break;
                }
                request.extend_from_slice(&bytes[..n]);
            }
            assert!(String::from_utf8_lossy(&request)
                .starts_with("GET /api/v1/papers/WP-2026-0001/repository-access "));
            let body = serde_json::to_vec(&value).unwrap();
            write!(stream,"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",body.len()).unwrap();
            stream.write_all(&body).unwrap();
        });
        (base, thread)
    }
    struct ReadOnly;
    impl Api for ReadOnly {
        fn call(&mut self, _: &str, _: &str, _: Option<&Value>, _: bool) -> Result<Option<Value>> {
            panic!("stale authorization must fail before any GitHub operation")
        }
    }
    #[test]
    fn changed_author_access_aborts_before_github_repository_or_permission_work() {
        let (base, thread) =
            one_json(json!({"paper":"WP-2026-0001","generation":2,"maintainers":[]}));
        let rows = vec![
            json!({"record":"WP-2026-0001","repository":"existing-paper","api_base":base,"access":{"paper":"WP-2026-0001","generation":1,"maintainers":[{"id":42}]}}),
        ];
        assert!(apply_paper_access(&mut ReadOnly, &rows, &mut json!({})).is_err());
        thread.join().unwrap();
    }
    #[test]
    fn staged_author_grants_cannot_escape_mapping_or_nominate_unbound_accounts() {
        let stage = tempfile::tempdir().unwrap();
        let config = json!({"preprint_publication":true,"api_base":"https://mathesis.example"});
        let mapping = json!({"WP-2026-0001":"existing-paper"});
        let row = json!({"record":"WP-2026-0001","repository":"existing-paper","api_base":"https://mathesis.example/api/v1","access":{"paper":"WP-2026-0001","maintainers":[{"id":42}],"managed_identities":[{"id":42}]}});
        let save = |row: &Value| {
            write(
                &stage.path().join("paper-repository-access.json"),
                &json!({"schema":"mathesis.author-repository-access.v1","entries":[row]}),
            )
            .unwrap()
        };
        save(&row);
        assert!(validate_paper_access(stage.path(), &config, &mapping).is_ok());
        let mut altered = row.clone();
        altered["repository"] = json!("catalog");
        save(&altered);
        assert!(validate_paper_access(stage.path(), &config, &mapping).is_err());
        let mut altered = row.clone();
        altered["access"]["maintainers"] = json!([{"id":99}]);
        save(&altered);
        assert!(validate_paper_access(stage.path(), &config, &mapping).is_err());
        let mut altered = row;
        altered["api_base"] = json!("https://untrusted.example/api/v1");
        save(&altered);
        assert!(validate_paper_access(stage.path(), &config, &mapping).is_err());
    }
    struct Pending {
        invited: bool,
        calls: Vec<String>,
    }
    impl Api for Pending {
        fn call(&mut self, m: &str, p: &str, _: Option<&Value>, _: bool) -> Result<Option<Value>> {
            self.calls.push(format!("{m} {p}"));
            if p == "/user/42" {
                return Ok(Some(json!({"id":42,"login":"current-login"})));
            }
            if p.contains("/invitations?") {
                return Ok(Some(if self.invited {
                    json!([{"id":7,"invitee":{"id":42}}])
                } else {
                    json!([])
                }));
            }
            if p.ends_with("/permission") {
                return Ok(Some(json!({"permission":"none"})));
            }
            if m == "PUT" && p.ends_with("/collaborators/current-login") {
                self.invited = true;
                return Ok(Some(json!({"id":7})));
            }
            panic!("unexpected mock operation {m} {p}");
        }
    }
    #[test]
    fn pending_invitations_are_read_back_without_claiming_applied_write() {
        let mut api = Pending {
            invited: false,
            calls: vec![],
        };
        let access = json!({"maintainers":[{"id":42,"login":"obsolete-login"}],"managed_identities":[{"id":42}]});
        let receipt = reconcile_access(&mut api, "existing-paper", &access).unwrap();
        assert_eq!(receipt[0]["status"], "invited_awaiting_acceptance");
        assert!(api.invited);
        let writes = api.calls.iter().filter(|c| c.starts_with("PUT ")).count();
        reconcile_access(&mut api, "existing-paper", &access).unwrap();
        assert_eq!(
            api.calls.iter().filter(|c| c.starts_with("PUT ")).count(),
            writes
        );
        assert!(!api.calls.iter().any(|c| c.contains("obsolete-login")));
    }
}
