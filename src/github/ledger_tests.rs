//! Shared real-Ledger/default-Api Git fixture and checkpoint fence regressions.
//! Storage models ordinary non-force Git ancestry, including equal commits.
use super::*;
use crate::{doi::Fetch, paper_pipeline as pipeline, provider};
use std::{cell::Cell, path::PathBuf};

#[derive(Default)]
pub(crate) struct Objects {
    pub(crate) head: String,
    pub(crate) blobs: BTreeMap<String, Vec<u8>>,
    trees: BTreeMap<String, BTreeMap<String, Value>>,
    commits: BTreeMap<String, Value>,
    pub(crate) rejected_refs: usize,
}
impl Objects {
    fn tree(&mut self, entries: BTreeMap<String, Value>) -> String {
        let id = blob_sha(&packed(&serde_json::to_value(&entries).unwrap()));
        self.trees.insert(id.clone(), entries);
        id
    }
    fn commit(&mut self, commit: Value) -> String {
        let id = blob_sha(&packed(&commit));
        self.commits.insert(id.clone(), commit);
        id
    }
    pub(crate) fn files(&self) -> BTreeMap<String, Vec<u8>> {
        let tree = s(&self.commits[&self.head]["tree"]["sha"]);
        self.trees[tree]
            .iter()
            .map(|(path, row)| (path.clone(), self.blobs[s(&row["sha"])].clone()))
            .collect()
    }
}

pub(crate) type Hook = (String, String, Box<dyn FnOnce()>);
pub(crate) struct Git {
    pub(crate) objects: Arc<Mutex<Objects>>,
    pub(crate) hook: Option<Hook>,
    pub(crate) lose_ref_response: bool,
    pub(crate) wire_ref_errors: bool,
    // Negative control for ordinary saves before transition discrimination.
    // Restore the fixed message, not a colliding entropy source.
    pub(crate) legacy_save_message: bool,
}
impl Git {
    pub(crate) fn new(files: &BTreeMap<String, Vec<u8>>) -> Self {
        let mut objects = Objects::default();
        let mut entries = BTreeMap::new();
        for (path, bytes) in files {
            let id = blob_sha(bytes);
            objects.blobs.insert(id.clone(), bytes.clone());
            entries.insert(
                path.clone(),
                json!({"path":path,"type":"blob","mode":"100644","sha":id}),
            );
        }
        let tree = objects.tree(entries);
        objects.head = objects.commit(json!({"tree":{"sha":tree},"parents":[]}));
        Self {
            objects: Arc::new(Mutex::new(objects)),
            hook: None,
            lose_ref_response: false,
            wire_ref_errors: false,
            legacy_save_message: false,
        }
    }
    pub(crate) fn peer(&self) -> Self {
        Self {
            objects: self.objects.clone(),
            hook: None,
            lose_ref_response: false,
            wire_ref_errors: self.wire_ref_errors,
            legacy_save_message: self.legacy_save_message,
        }
    }
    pub(crate) fn at(&mut self, method: &str, suffix: &str, hook: impl FnOnce() + 'static) {
        self.hook = Some((
            method.into(),
            format!("{}{suffix}", prefix()),
            Box::new(hook),
        ));
    }
}
fn prefix() -> String {
    format!("/repos/{ORG}/production-state/git")
}

#[test]
fn prepared_check_path_reads_retain_the_concurrent_write_fence() {
    let key = "a".repeat(64);
    let path = format!("prepared-checks/{key}.json");
    let old = json!({"key":key,"state":"passed","marker":1});
    let mut api = Git::new(&BTreeMap::from([(path.clone(), packed(&old))]));
    let mut peer = api.peer();
    let mut first = Ledger::new(&mut api, "production-state").unwrap();
    assert_eq!(first.prepared_check(&key).unwrap(), Some(old.clone()));
    let mut second = Ledger::new(&mut peer, "production-state").unwrap();
    second.prepared_check(&key).unwrap();
    let newer = json!({"key":key,"state":"passed","marker":2});
    second.save_prepared_check(&key, &newer).unwrap();
    assert!(first.save_prepared_check(&key, &old).is_err());
    drop(first);
    assert_eq!(api.objects.lock().unwrap().files()[&path], packed(&newer));
}

#[test]
fn publication_check_snapshot_is_fixed_bounded_and_cannot_write_checks() {
    struct Counted {
        git: Git,
        trees: usize,
    }
    impl Api for Counted {
        fn call(
            &mut self,
            method: &str,
            path: &str,
            body: Option<&Value>,
            missing: bool,
        ) -> Result<Option<Value>> {
            if method == "GET" && path.contains("?recursive=1") {
                self.trees += 1;
            }
            self.git.call(method, path, body, missing)
        }
    }
    let a = "a".repeat(64);
    let b = "b".repeat(64);
    let old = json!({"key":a,"state":"passed","target_sha256":"c".repeat(64)});
    let git = Git::new(&BTreeMap::from([(
        format!("prepared-checks/{a}.json"),
        packed(&old),
    )]));
    let mut peer = git.peer();
    let mut api = Counted { git, trees: 0 };
    let mut reader = Ledger::new(&mut api, "production-state").unwrap();
    let pin = reader.pin_prepared_checks().unwrap();
    assert_eq!(reader.prepared_check(&a).unwrap(), Some(old.clone()));
    for n in 0..1000 {
        assert!(reader
            .prepared_check(&format!("{n:064x}"))
            .unwrap()
            .is_none());
    }
    let mut writer = Ledger::new(&mut peer, "production-state").unwrap();
    assert!(writer.prepared_check(&b).unwrap().is_none());
    let new = json!({"key":b,"state":"passed"});
    writer.save_prepared_check(&b, &new).unwrap();
    assert_eq!(reader.pin_prepared_checks().unwrap(), pin);
    assert!(reader.prepared_check(&b).unwrap().is_none());
    assert_eq!(reader.prepared_check(&a).unwrap(), Some(old.clone()));
    assert!(reader.save_prepared_check(&a, &old).is_err());
    drop(reader);
    assert_eq!(api.trees, 1, "one index read for the entire publication");
    let mut fresh = Ledger::new(&mut api, "production-state").unwrap();
    assert_eq!(fresh.prepared_check(&b).unwrap(), Some(new));
}

impl Api for Git {
    fn call(
        &mut self,
        method: &str,
        path: &str,
        body: Option<&Value>,
        _: bool,
    ) -> Result<Option<Value>> {
        // Invoke outside the mutex. Another ordinary Ledger invocation runs to
        // completion while this one still holds its own original Git snapshot.
        if self
            .hook
            .as_ref()
            .is_some_and(|(m, p, _)| method == m && path == p)
        {
            self.hook.take().unwrap().2();
        }
        if method == "GET" && path == format!("/repos/{ORG}/production-state") {
            return Ok(Some(json!({"private":true,"default_branch":"main"})));
        }
        if let Some(range) = path.strip_prefix(&format!("/repos/{ORG}/production-state/compare/")) {
            assert_eq!(method, "GET");
            let (base, head) = range.split_once("...").unwrap();
            let objects = self.objects.lock().unwrap();
            let mut ancestor = head.to_owned();
            let mut count = 0;
            let mut commits = Vec::new();
            while ancestor != base {
                let Some(parent) = objects.commits[&ancestor]["parents"][0].as_str() else {
                    return Ok(Some(json!({"status":"diverged"})));
                };
                commits.push(json!({"sha":ancestor}));
                ancestor = parent.to_owned();
                count += 1;
            }
            commits.reverse();
            return Ok(Some(
                json!({"status":"ahead","ahead_by":count,"commits":commits,
                "base_commit":{"sha":base},"merge_base_commit":{"sha":base}}),
            ));
        }
        // GitHub's commit read lists the files one commit changed against its parent.
        if let Some(sha) = path.strip_prefix(&format!("/repos/{ORG}/production-state/commits/")) {
            assert_eq!(method, "GET");
            let objects = self.objects.lock().unwrap();
            let commit = &objects.commits[sha];
            let tree = &objects.trees[s(&commit["tree"]["sha"])];
            let parent = commit["parents"][0]
                .as_str()
                .map(|p| &objects.trees[s(&objects.commits[p]["tree"]["sha"])]);
            let names: std::collections::BTreeSet<&String> = tree
                .keys()
                .chain(parent.into_iter().flat_map(|t| t.keys()))
                .collect();
            let files: Vec<Value> = names
                .into_iter()
                .filter(|name| tree.get(*name) != parent.and_then(|t| t.get(*name)))
                .map(|name| {
                    let status = if !tree.contains_key(name) {
                        "removed"
                    } else if parent.is_some_and(|p| p.contains_key(name)) {
                        "modified"
                    } else {
                        "added"
                    };
                    json!({"filename":name,"status":status})
                })
                .collect();
            return Ok(Some(json!({"sha":sha,"files":files})));
        }
        let prefix = prefix();
        let suffix = path.strip_prefix(&prefix).expect("fixed ledger API");
        let mut objects = self.objects.lock().unwrap();
        let body = body.unwrap_or(&Value::Null);
        let result = match (method, suffix) {
            ("GET", "/ref/heads/main") => json!({"object":{"sha":objects.head}}),
            ("GET", p) if p.starts_with("/commits/") => objects.commits[&p[9..]].clone(),
            ("GET", p) if p.starts_with("/trees/") => {
                let id = p[7..].strip_suffix("?recursive=1").unwrap();
                json!({"truncated":false,"tree":objects.trees[id].values().collect::<Vec<_>>()})
            }
            ("GET", p) if p.starts_with("/blobs/") => {
                json!({"encoding":"base64","content":b64(&objects.blobs[&p[7..]])})
            }
            ("POST", "/blobs") => {
                assert_eq!(body["encoding"], "base64");
                let bytes = unb64(s(&body["content"]))?;
                let id = blob_sha(&bytes);
                objects.blobs.insert(id.clone(), bytes);
                json!({"sha":id})
            }
            ("POST", "/trees") => {
                let mut tree = objects.trees[s(&body["base_tree"])].clone();
                for row in arr(&body["tree"]) {
                    if row["sha"].is_null() {
                        tree.remove(s(&row["path"]));
                    } else {
                        tree.insert(s(&row["path"]).into(), row.clone());
                    }
                }
                json!({"sha":objects.tree(tree)})
            }
            ("POST", "/commits") => {
                // GitHub supplies timestamps at second precision. Holding
                // author/committer/time fixed makes identical Git inputs
                // deterministically coalesce, as in the ordinary race.
                let message = if self.legacy_save_message {
                    json!("Checkpoint exact-version material production")
                } else {
                    body["message"].clone()
                };
                let signature = json!({"name":"Fixture publisher","email":"fixture@example.invalid","date":"2026-12-01T00:00:00Z"});
                let commit = json!({"tree":{"sha":body["tree"]},"parents":body["parents"],"message":message,"author":signature,"committer":signature});
                json!({"sha":objects.commit(commit)})
            }
            ("PATCH", "/refs/heads/main") => {
                assert_eq!(body["force"], false);
                let target = s(&body["sha"]);
                // Model Git's fast-forward rule, not a stronger invented CAS.
                let mut ancestor = target.to_owned();
                while ancestor != objects.head {
                    let Some(parent) = objects.commits[&ancestor]["parents"][0].as_str() else {
                        objects.rejected_refs += 1;
                        if !self.wire_ref_errors {
                            return Err(Error::Conflict("fixture non-fast-forward ref".into()));
                        }
                        return Err(Error::Http {
                            service: "GitHub".into(),
                            method: "PATCH".into(),
                            path: path.into(),
                            status: 422,
                            code: None,
                            field: None,
                            diagnostic: "; github={\"message\":\"Update is not a fast forward\"}"
                                .into(),
                        });
                    };
                    ancestor = parent.to_owned();
                }
                objects.head = target.into();
                if self.lose_ref_response {
                    self.lose_ref_response = false;
                    return Err(Error::Uncertain("fixture lost ledger ref response".into()));
                }
                json!({"object":{"sha":target}})
            }
            _ => panic!("unexpected fixture API {method} {path}"),
        };
        Ok(Some(result))
    }
}

struct Public {
    row: Value,
    reads: Cell<usize>,
}
impl Public {
    fn new() -> Self {
        Self {
            row: json!({"identity":"fixture/paper/exact","state":"ready",
                "source_blob_sha256":"a".repeat(64),"target_sha256":"b".repeat(64),
                "environment":{"fixture":true},
                "admission":{"owner_admission":{"original":"owner-receipt"}},
                "elaboration":{"original":"elaboration-receipt"}}),
            reads: Cell::new(0),
        }
    }
    fn feed(&self) -> Value {
        json!({"schema":"mathesis.paper-targets-index.v1","targets":[self.row]})
    }
}
impl Fetch for Public {
    fn fetch(&self, url: &str, _: usize) -> Result<Vec<u8>> {
        self.reads.set(self.reads.get() + 1);
        if url == format!("{SITE}/{}", crate::paper_targets::FEED) {
            Ok(packed(&self.feed()))
        } else {
            assert_eq!(url, format!("{APP}/api/v1/formalization-requests"));
            Ok(packed(&json!({"revision":2,"paper_targets":[self.row]})))
        }
    }
}

fn original() -> (Value, BTreeMap<String, Vec<u8>>) {
    let resources = pipeline::resources();
    let mut run = json!({"key":"c".repeat(64),"kind":pipeline::KIND,"schema":pipeline::KIND,
        "phase":"awaiting_elaboration",
        "identity":{"intake":{"repository":"fixture/paper","target_id":"exact",
            "source":{"sha256":"a".repeat(64),"authors":["Original author"]}}},
        "registry":{"environment":{"fixture":true}},
        "proposal":{"target":{"target_digest":"b".repeat(64)}},
        "source_bytes":"Original synthetic source; no mathematical acceptance.",
        "resources_sha256":sha(&packed(&resources)),"resources":resources,
        "publication_receipts":[{"original":"first-receipt","author":"Original author"}],
        "opaque_evidence":{"original":[3,2,1]},"proof_credit":false});
    run["key"] = json!(sha(&packed(&run["identity"])));
    let mut op = pipeline::operation(&run, "audit", "cma", "collection", provider::LEGACY).unwrap();
    op["request_serialized"] = json!(format!(
        "\n{}\n",
        serde_json::to_string_pretty(&op["request"]).unwrap()
    ));
    let output = b"Original saved output bytes\n\n";
    op["phase"] = json!("awaiting_review");
    op["agent_id"] = json!("original-agent");
    op["lifecycle_id"] = json!("original-lifecycle");
    op["output_saved"] = json!(true);
    op["output_sha256"] = json!(sha(output));
    op["cleanup_complete"] = json!(true);
    op["opaque_original_receipt"] = json!({"author":"Original author","original":[7,1]});
    let wire = provider::request_bytes(&op).unwrap();
    let files = BTreeMap::from([
        (format!("jobs/{}.json", s(&run["key"])), packed(&run)),
        (format!("jobs/{}.json", s(&op["key"])), packed(&op)),
        (
            "jobs/unrelated.json".into(),
            b"\n{\"kind\":\"future-owner\",\"opaque\":[4,3]}\n".to_vec(),
        ),
        (
            format!("paper-sources/{}/audit.json", s(&op["key"])),
            output.to_vec(),
        ),
        ("sources/original-request.wire".into(), wire),
        (
            "sources/original-receipt.json".into(),
            b"{\"original\":true}\n".to_vec(),
        ),
    ]);
    (run, files)
}

fn publish_receipt(api: &mut dyn Api, key: &str) -> Value {
    let mut ledger = Ledger::new(api, "production-state").unwrap();
    let mut current = ledger.get(key).unwrap().unwrap();
    current["phase"] = json!("awaiting_discovery");
    current["publication_receipts"]
        .as_array_mut()
        .unwrap()
        .push(json!({"original":"concurrent-publication-receipt","author":"Original author"}));
    current["opaque_evidence"]["concurrent"] = json!({"retain":[9,8,7]});
    ledger.save(&current).unwrap();
    current
}

fn assert_preserved(
    files: &BTreeMap<String, Vec<u8>>,
    original: &BTreeMap<String, Vec<u8>>,
    key: &str,
) {
    assert_eq!(
        files.len(),
        original.len(),
        "no new author/operation/artifact"
    );
    let changed = format!("jobs/{key}.json");
    for (path, bytes) in original {
        if path != &changed {
            assert_eq!(
                &files[path], bytes,
                "original record/wire/output/receipt: {path}"
            );
        }
    }
}

// Exact pre-repair enumeration, retaining real Ledger writes and Api defaults.
// The negative control shows why ordinary non-force Git cannot repair a fence
// silently refreshed onto a newer head before a stale value is saved.
fn legacy_jobs(ledger: &mut Ledger<'_>) -> Result<Vec<Value>> {
    let state = ledger.api.state("production-state")?;
    let jobs = ledger.jobs_at(&state)?;
    for (name, row) in &state.entries {
        if name.starts_with("jobs/") && name.ends_with(".json") {
            ledger
                .expected
                .insert(name.clone(), Some(s(&row["sha"]).into()));
        }
    }
    Ok(jobs)
}

#[test]
fn nested_listing_retains_held_value_fence_and_legacy_control_loses_receipt() {
    for legacy in [false, true] {
        let (run, files) = original();
        let key = s(&run["key"]);
        let mut git = Git::new(&files);
        let mut peer = git.peer();
        let objects = git.objects.clone();
        let mut ledger = Ledger::new(&mut git, "production-state").unwrap();
        let mut held = ledger.get(key).unwrap().unwrap();
        let concurrent = publish_receipt(&mut peer, key);
        let listed = if legacy {
            legacy_jobs(&mut ledger)
        } else {
            ledger.jobs()
        }
        .unwrap();
        assert!(
            listed.contains(&concurrent),
            "listing still returns the current snapshot"
        );
        let public = Public::new();
        pipeline::observe_feed(&mut held, &public.feed()).unwrap();
        pipeline::readback(&mut held, &public).unwrap();
        assert_eq!(held["phase"], "published");
        let result = ledger.save(&held);
        let current_files = objects.lock().unwrap().files();
        let current: Value =
            serde_json::from_slice(&current_files[&format!("jobs/{key}.json")]).unwrap();
        if legacy {
            result.unwrap();
            assert_eq!(current["publication_receipts"], run["publication_receipts"]);
            assert!(current["opaque_evidence"]["concurrent"].is_null());
        } else {
            assert!(result
                .unwrap_err()
                .to_string()
                .contains("checkpoint advanced"));
            assert_eq!(current, concurrent);
            // Explicit refresh replaces both the held value and its fence.
            let mut refreshed = ledger.get(key).unwrap().unwrap();
            ledger.jobs().unwrap();
            pipeline::observe_feed(&mut refreshed, &public.feed()).unwrap();
            pipeline::readback(&mut refreshed, &public).unwrap();
            ledger.save(&refreshed).unwrap();
            ledger.jobs().unwrap();
            refreshed["retry_observation"] = json!(true);
            ledger.save(&refreshed).unwrap();
            assert_eq!(
                refreshed["publication_receipts"],
                concurrent["publication_receipts"]
            );
            assert_eq!(refreshed["opaque_evidence"], concurrent["opaque_evidence"]);
        }
        assert_eq!(
            objects.lock().unwrap().rejected_refs,
            0,
            "negative control is a legal fast-forward; fixed save fails at the value fence"
        );
        assert_preserved(&objects.lock().unwrap().files(), &files, key);
    }
}

// Schedule a separate ordinary publisher after the caller's explicit read,
// following its initial enumeration, before terminal cleanup's nested jobs().
// Only transport is wrapped: state/blob/sync all use the actual Api defaults.
struct PublishAfterRead {
    git: Git,
    peer: Git,
    path: String,
    reads: usize,
    key: String,
    published: Option<Value>,
}
impl Api for PublishAfterRead {
    fn call(
        &mut self,
        method: &str,
        path: &str,
        body: Option<&Value>,
        missing: bool,
    ) -> Result<Option<Value>> {
        let result = self.git.call(method, path, body, missing)?;
        if method == "GET" && path == self.path {
            self.reads += 1;
            if self.reads == 2 {
                self.published = Some(publish_receipt(&mut self.peer, &self.key));
            }
        }
        Ok(result)
    }
}

struct NoAuthoring;
impl pipeline::reconcile::Sources for NoAuthoring {
    fn candidates(&mut self) -> Result<Vec<Value>> {
        Ok(Vec::new())
    }
    fn same_source(&mut self, _: &Value, _: &Value) -> Result<bool> {
        panic!("no fresh sources")
    }
    fn plan(&mut self, _: &Value) -> Result<Value> {
        panic!("no new authoring")
    }
    fn repository(&mut self, _: &Value) -> Result<PathBuf> {
        panic!("saved child needs no source checkout")
    }
}

fn reconcile_saved(api: &mut dyn Api, public: &Public) -> Value {
    let temp = tempfile::tempdir().unwrap();
    pipeline::reconcile::reconcile(
        api,
        None,
        &mut NoAuthoring,
        &json!({"enabled":true,"state_repository":"production-state",
            "whole_paper":{"enabled":true,"new_admissions":false}}),
        &pipeline::reconcile::Controls {
            apply: true,
            work: temp.path(),
            workspace: "",
            feed: &public.feed(),
        },
        public,
    )
    .unwrap()
}

#[test]
fn ordinary_reconciler_waits_on_concurrent_receipt_then_recovers_without_reauthoring() {
    let (run, files) = original();
    let key = s(&run["key"]);
    let git = Git::new(&files);
    let objects = git.objects.clone();
    let mut api = PublishAfterRead {
        peer: git.peer(),
        git,
        path: format!("{}/blobs/{}", prefix(), blob_sha(&packed(&run))),
        reads: 0,
        key: key.into(),
        published: None,
    };
    let public = Public::new();
    let first = reconcile_saved(&mut api, &public);
    let concurrent = api
        .published
        .as_ref()
        .expect("external publication ran after explicit get");
    assert_eq!(
        api.reads, 2,
        "initial enumeration followed by explicit original read"
    );
    assert_eq!(first["originals"][0]["status"], "actionable_wait");
    assert!(s(&first["originals"][0]["gap"]).contains("checkpoint advanced"));
    let current_files = objects.lock().unwrap().files();
    let current: Value =
        serde_json::from_slice(&current_files[&format!("jobs/{key}.json")]).unwrap();
    assert_eq!(
        &current, concurrent,
        "stale owner observation cannot drop the new checkpoint"
    );
    assert_preserved(&current_files, &files, key);
    for _ in 0..2 {
        let retry = reconcile_saved(&mut api, &public);
        assert_eq!(retry["originals"][0]["status"], "resumed_original");
    }
    let final_files = objects.lock().unwrap().files();
    let recovered: Value =
        serde_json::from_slice(&final_files[&format!("jobs/{key}.json")]).unwrap();
    assert_eq!(recovered["phase"], "published");
    assert_eq!(
        recovered["publication_receipts"],
        current["publication_receipts"]
    );
    assert_eq!(recovered["opaque_evidence"], current["opaque_evidence"]);
    assert_eq!(recovered["identity"], run["identity"]);
    assert_eq!(recovered["proof_credit"], false);
    assert_eq!(public.reads.get(), 4);
    assert_preserved(&final_files, &files, key);
}

#[test]
fn listing_initial_snapshot_explicit_reads_and_absence_keep_distinct_fences() {
    for initial_read in [false, true] {
        let (run, files) = original();
        let key = s(&run["key"]);
        let path = format!("jobs/{key}.json");
        let mut git = Git::new(&files);
        let mut peer = git.peer();
        let mut ledger = Ledger::new(&mut git, "production-state").unwrap();
        let mut held = if initial_read {
            serde_json::from_slice(&ledger.get_bytes(&path).unwrap().unwrap()).unwrap()
        } else {
            ledger
                .jobs()
                .unwrap()
                .into_iter()
                .find(|r| r["key"] == key)
                .unwrap()
        };
        held["first_observation"] = json!(true);
        ledger.save(&held).unwrap();
        let concurrent = publish_receipt(&mut peer, key);
        assert!(ledger.jobs().unwrap().contains(&concurrent));
        assert!(ledger.save(&held).is_err());
        assert!(
            ledger.save(&concurrent).is_err(),
            "even a newer listed value requires an explicit refresh of an existing baseline"
        );
        // get_bytes, like get, deliberately refreshes the exact job's fence.
        let mut refreshed: Value =
            serde_json::from_slice(&ledger.get_bytes(&path).unwrap().unwrap()).unwrap();
        refreshed["explicit_refresh"] = json!(true);
        ledger.jobs().unwrap();
        ledger.save(&refreshed).unwrap();
        assert_eq!(
            refreshed["publication_receipts"],
            concurrent["publication_receipts"]
        );

        let fresh = json!({"key":"new","phase":"intent","opaque":"original"});
        assert!(ledger.get("new").unwrap().is_none());
        Ledger::new(&mut peer, "production-state")
            .unwrap()
            .create(&fresh)
            .unwrap();
        assert!(ledger.jobs().unwrap().contains(&fresh));
        assert!(
            ledger.save(&fresh).is_err(),
            "an observed absence cannot become an update via listing"
        );
        assert!(
            ledger.create(&fresh).is_err(),
            "creation stays absent-only after listing"
        );
        let mut refreshed = ledger.get("new").unwrap().unwrap();
        refreshed["opaque"] = json!("explicitly reconciled");
        ledger.save(&refreshed).unwrap();
        let another = json!({"key":"another","phase":"intent"});
        ledger.jobs().unwrap();
        ledger.create(&another).unwrap();
        ledger.jobs().unwrap();
        ledger.save(&another).unwrap();
    }
}

#[test]
fn lean4human_checkpoint_cas_retains_original_bytes_without_material_capacity() {
    let key = "a".repeat(64);
    let state_path = format!("lean4human/{key}/state.json");
    let request_path = format!("lean4human/{key}/request.json");
    let mut git = Git::new(&BTreeMap::new());
    let mut peer = git.peer();
    let mut first = Ledger::new(&mut git, "production-state").unwrap();
    let mut second = Ledger::new(&mut peer, "production-state").unwrap();
    assert!(first.get_bytes(&state_path).unwrap().is_none());
    assert!(second.get_bytes(&state_path).unwrap().is_none());
    let mut state = json!({"externalKey":key,"status":"awaiting_downstream"});
    let original = b"exact original request bytes".to_vec();
    first
        .put_lean4human(
            &state,
            [(request_path.clone(), original.clone())]
                .into_iter()
                .collect(),
        )
        .unwrap();
    assert!(second.put_lean4human(&state, Default::default()).is_err());
    assert!(first.jobs().unwrap().is_empty());
    state["status"] = json!("delivery_unknown");
    first.put_lean4human(&state, Default::default()).unwrap();
    assert_eq!(first.get_bytes(&request_path).unwrap().unwrap(), original);
    assert!(first
        .put_lean4human(
            &state,
            [(request_path, b"changed".to_vec())].into_iter().collect()
        )
        .is_err());
    assert!(first
        .put_lean4human(
            &state,
            [("jobs/unrelated.json".into(), b"unrelated".to_vec())]
                .into_iter()
                .collect()
        )
        .is_err());
}
