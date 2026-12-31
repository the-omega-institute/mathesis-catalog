//! The cluster receives a fresh public edition only. Private state, operations
//! (including revisions), model responses and publication authority stay out.
use super::*;
use crate::whole_paper::{self, Input, Plan, SourcePreparation, Stage};

pub const LIMIT: u64 = 56 * 1024 * 1024;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Packet {
    input: Input,
    edition: SourcePreparation,
    targets: BTreeMap<String, String>,
    archive: String,
    pdf_text: Option<String>,
}

fn public(edition: &SourcePreparation) -> Result<()> {
    let w = &edition.work;
    reconcile::source_identity(w)?;
    ensure(
        w["publication"] == "public"
            && w["license"] == "CC-BY-4.0"
            && edition.current_repository.starts_with("mathesis-papers/")
            && s(&w["source"]["url"]).starts_with(&format!(
                "/api/v1/collected-papers/{}/files/source?",
                s(&w["work"])
            )),
        "on-prem preparation requires a public Mathesis collection edition",
    )
}

/// Re-open the exact archive, bind every source member, partition the entire
/// manuscript and build the native producer packet. Never run manuscript code.
pub fn compute(bytes: &[u8]) -> Result<Value> {
    let p: Packet = serde_json::from_slice(bytes)?;
    public(&p.edition)?;
    let archive = unb64(&p.archive)?;
    let descriptor = &p.edition.work["source"];
    ensure(
        archive.len() <= crate::source_members::ARCHIVE_LIMIT
            && descriptor["bytes"] == archive.len()
            && descriptor["sha256"] == sha(&archive),
        "public archive identity changed",
    )?;
    let mut sources = BTreeMap::new();
    if let Some(pdf) = &p.edition.pdf_reading {
        let text = p
            .pdf_text
            .ok_or_else(|| Error::Invalid("missing official PDF reading".into()))?;
        sources.insert(pdf.text_member.path.clone(), text.into_bytes());
    } else {
        let package = crate::source_members::parse(&archive)?;
        ensure(
            p.pdf_text.is_none()
                && package.format == p.edition.archive_format
                && package.members.len() == p.edition.archive_members.len(),
            "archive scope changed",
        )?;
        for (name, data) in package.members {
            let member = p
                .edition
                .archive_members
                .get(&name)
                .ok_or_else(|| Error::Invalid("unexpected member".into()))?;
            ensure(
                sha(&data) == member.sha256 && sources.insert(member.path.clone(), data).is_none(),
                "member digest or path changed",
            )?;
        }
    }
    let targets = p
        .targets
        .into_iter()
        .map(|(k, v)| (k, v.into_bytes()))
        .collect();
    let plan = whole_paper::source_first_plan(
        &p.input,
        &sources,
        &targets,
        p.edition,
        &super::resources(),
    )?;
    result(&plan)
}

fn result(plan: &Plan) -> Result<Value> {
    let op = whole_paper::operation(
        plan,
        Stage::Proposal,
        None,
        "local-codex",
        "local",
        provider::ORIGIN,
    )?;
    Ok(
        json!({"schema":"mathesis.public-source-preparation.v1","plan":plan,
        "operation":op["key"],"prompt_sha256":sha(s(&op["request"]["initial_message"]).as_bytes())}),
    )
}

mod cluster;
mod restore;
use crate::{
    github::{Github, Http, ORG},
    paper_targets::whole_source::PublishedSources,
};
pub use restore::recover_proposal;

fn packet(plan: &Plan, archive: &[u8]) -> Result<Vec<u8>> {
    let edition = plan
        .source_preparation
        .as_ref()
        .ok_or_else(|| Error::Invalid("expected source-first plan".into()))?;
    public(edition)?;
    ensure(
        plan.revision.is_none()
            && edition.work["source"]["sha256"] == sha(archive)
            && edition.work["source"]["bytes"] == archive.len(),
        "source packet must be the published original",
    )?;
    let pdf_text = edition
        .pdf_reading
        .as_ref()
        .map(|_| plan.sources[0].text.clone());
    Ok(serde_json::to_vec(&Packet {
        input: plan.input.clone(),
        edition: edition.clone(),
        targets: plan.existing_targets.clone(),
        archive: b64(archive),
        pdf_text,
    })?)
}

fn verify(expected: &[u8], reply: &[u8]) -> Result<()> {
    // Compare the actual worker output. Object order affects prompt bytes.
    ensure(
        reply == expected,
        "untrusted cluster result differs from the authenticated local edition",
    )
}

pub struct Options<'a> {
    pub root: &'a Path,
    pub runtime: &'a Path,
    pub worker: &'a Path,
}

impl Options<'_> {
    fn prepare(&self, work: &str) -> Result<(Value, Value)> {
        // Fixed progress labels let the local supervisor classify a failure
        // even if it cannot safely retain a provider's error text.
        eprintln!("Mathesis public source stage=edition");
        let mapping = read(&self.root.join("repositories.json"))?;
        let name = s(&mapping[work]);
        ensure(
            matches(r"^[A-Za-z0-9][A-Za-z0-9._-]+$", name),
            "missing Mathesis repository",
        )?;
        let repo = format!("{ORG}/{name}");
        let config = read(&self.root.join("publisher.json"))?;
        let (reference, archive) = PublishedSources::direct_edition(self.root, config, &repo)?;
        eprintln!("Mathesis public source stage=packet");
        let plan: Plan = serde_json::from_value(reference["plan"].clone())?;
        let context = plan
            .source_preparation
            .as_ref()
            .ok_or_else(|| Error::Invalid("source context missing".into()))?;
        public(context)?;
        ensure(
            context.current_repository == repo && context.work["work"] == work,
            "publication mapping moved",
        )?;
        let expected = result(&plan)?;
        let id = cluster::Runtime {
            cli: self.runtime,
            worker: self.worker,
        }
        .submit(&packet(&plan, &archive)?, &serde_json::to_vec(&expected)?)?;
        eprintln!("Mathesis public source stage=receipt");
        let mut run = whole::start(plan.clone())?;
        run["published_source"] = reconcile::source_identity(&context.work)?;
        let receipt = json!({"schema":"mathesis.onprem-verified.v1","job":id,"source":run["published_source"],
            "source_revision":plan.input.base_revision,"members":plan.sources.len(),"blocks":plan.blocks.len(),
            "plan":run["key"],"prompt_sha256":expected["prompt_sha256"],"worker_sha256":sha(&read_cap(self.worker,48<<20)?),
            "provider_calls":0,"proof_credit":false});
        eprintln!("Mathesis public source stage=verified");
        Ok((run, receipt))
    }

    pub fn check(&self, work: &str) -> Result<Value> {
        Ok(self.prepare(work)?.1)
    }
}

pub(super) fn ours(row: &Value) -> bool {
    row["kind"] == whole::KIND
        && row["execution_backend"] == "local-codex"
        && row["execution_workspace"] == "local"
        && row["onprem"]["schema"] == "mathesis.onprem-verified.v1"
        && row["onprem"]["source"] == row["published_source"]
        && row["onprem"]["plan"] == row["key"]
}

fn active(row: &Value) -> bool {
    ours(row) && pending(row)
}

fn pending(row: &Value) -> bool {
    matches!(
        s(&row["phase"]),
        "awaiting_preparation" | "awaiting_audit" | "awaiting_candidate_intake"
    ) || refused_launch(row).is_some()
        || restore::refused(row)
}

// A definite ref refusal can occur between reserving capacity and saving
// local_started. The parent summary is a selector only, never launch authority.
fn refused_launch(row: &Value) -> Option<Stage> {
    if row["phase"] != "needs_repair"
        || row["last_error"]["uncertain"] != false
        || row["last_error"]["message"] != crate::github::CHECKPOINT_CONFLICT
        || !row["preparation_revision"].is_null()
        || !row["active_child"].is_null()
        || !row["children"].as_array().is_some_and(Vec::is_empty)
    {
        return None;
    }
    match arr(&row["operations"]) {
        [p] if p["stage"] == "whole-paper-proposal" && p["phase"] == "intent" => {
            Some(Stage::Proposal)
        }
        [p, a]
            if p["stage"] == "whole-paper-proposal"
                && p["phase"] == "awaiting_review"
                && p["cleanup_complete"] == true
                && p["local_receipt"].is_object()
                && a["stage"] == "whole-paper-audit"
                && a["phase"] == "intent" =>
        {
            Some(Stage::Audit)
        }
        _ => None,
    }
}

fn verify_unstarted(
    run: &Value,
    plan: &Plan,
    stage: Stage,
    store: &mut dyn Checkpoints,
    work: &Path,
) -> Result<()> {
    let proposal = if stage == Stage::Audit {
        let key = whole_paper::operation_key(plan, Stage::Proposal);
        let bytes = store
            .bytes(&format!("paper-sources/{key}/whole-paper-proposal.json"))?
            .ok_or_else(|| Error::Dependency("missing original proposal".into()))?;
        ensure(
            run["proposal_sha256"] == sha(&bytes),
            "original proposal changed",
        )?;
        Some(bytes)
    } else {
        None
    };
    let expected = whole_paper::operation(
        plan,
        stage,
        proposal.as_deref(),
        "local-codex",
        "local",
        provider::ORIGIN,
    )?;
    let key = s(&expected["key"]);
    let dir = work.join(key);
    let stage_name = s(&expected["identity"]["stage"]);
    ensure(
        arr(&run["operations"])
            .last()
            .is_some_and(|op| op["key"] == key)
            && store.get(key)?.as_ref() == Some(&expected)
            && store.bytes(&output_path(&expected, stage_name))?.is_none()
            && store
                .bytes(&format!("paper-sources/{key}/events.jsonl"))?
                .is_none()
            && store
                .bytes(&format!("paper-sources/{key}/stderr.log"))?
                .is_none()
            && !dir.is_symlink()
            && (!dir.try_exists()? || fs::read_dir(dir)?.next().is_none()),
        "local intent changed or has launch evidence; preserve the original operation",
    )
}

/// Only select a correction *through* its verified public source. The
/// original operation, its rejection and any audit stay on the private host.
/// Selection is read-only. The owning revision gate replays the exact evidence
/// before activation and again before admission.
fn correction<'a>(root: &'a Value, jobs: &'a [Value]) -> Result<Option<&'a Value>> {
    if !ours(root) || !root["plan"]["revision"].is_null() {
        return Ok(None);
    }
    let mut row = root;
    for depth in 0..=2 {
        if depth > 0 && pending(row) {
            return Ok(Some(row));
        }
        if depth == 2
            || !row["active_child"].is_null()
            || !row["children"].as_array().is_some_and(Vec::is_empty)
        {
            return Ok(None);
        }
        let mechanical = depth == 0
            && row["phase"] == "needs_repair"
            && row["last_error"]["uncertain"] == false
            && row["proposal_sha256"].is_null()
            && matches!(arr(&row["operations"]),[op] if op["stage"]=="whole-paper-proposal"
                && op["phase"]=="awaiting_review" && op["cleanup_complete"]==true && op["local_receipt"].is_object());
        let audit = row["phase"] == "requires_source_revision"
            && (depth == 0 || row["plan"]["revision"]["mechanical_rejection"].is_object());
        if !mechanical && !audit {
            return Ok(None);
        }
        if row["preparation_revision"].is_null() {
            return Ok(Some(row));
        }
        let key = &row["preparation_revision"]["key"];
        let child = jobs
            .iter()
            .find(|candidate| candidate["key"] == *key && key.is_string())
            .ok_or_else(|| {
                Error::Dependency("selected correction missing; preserve original source".into())
            })?;
        ensure(
            child["kind"] == whole::KIND
                && child["execution_backend"] == "local-codex"
                && child["execution_workspace"] == "local"
                && child["published_source"] == root["published_source"]
                && child["plan"]["revision"]["parent"]["key"] == row["key"],
            "selected correction is not the original local source",
        )?;
        row = child;
    }
    Ok(None)
}

fn covered(row: &Value, source: &Value) -> bool {
    row["work"] == source["work"]
        && row["version"] == source["version"]
        && row["archive_sha256"] == source["source_archive_sha256"]
}

fn candidates(root: &Path, jobs: &[Value]) -> Result<Vec<String>> {
    let cfg = read(&root.join("publisher.json"))?;
    let allow = read(&root.join("publish.json"))?;
    let (selected, mut keys) =
        crate::publisher::select_works(&cfg, &allow, &read(&root.join("works.json"))?["works"])?;
    let feed = read(&root.join("prepared-paper-targets-index.json"))?;
    ensure(feed["targets"].is_array(), "prepared feed absent")?;
    let mapping = read(&root.join("repositories.json"))?;
    keys.sort_by_key(|id| std::cmp::Reverse(s(&selected[id]["published_on"])));
    let mut pending = Vec::new();
    for id in keys {
        let w = &selected[&id];
        if crate::archive::resolution_id(&id)
            || !matches(r"^[a-z0-9][a-z0-9-]{0,159}$", &id)
            || !s(&w["source"]["url"])
                .starts_with(&format!("/api/v1/collected-papers/{id}/files/source?"))
            || w["license"] != "CC-BY-4.0"
            || !mapping[&id].is_string()
            || !w["repository_url"].is_null()
        {
            continue;
        }
        let source = reconcile::source_identity(w)?;
        let bank = root.join("prepared-batch").join(format!("{id}.json"));
        if jobs.iter().any(|job| job["published_source"] == source)
            || (bank.try_exists()? && covered(&read(&bank)?, &source))
            || arr(&feed["targets"])
                .iter()
                .any(|row| covered(row, &source))
        {
            continue;
        }
        pending.push(id);
    }
    Ok(pending)
}

impl Options<'_> {
    /// One tick of the existing collection runner. No CMA client is constructed.
    pub fn next(&self, workdir: &Path, apply: bool) -> Result<Value> {
        let config = read(&self.root.join("production.json"))?;
        let control = &config["whole_paper"];
        if config["enabled"] != true
            || control["enabled"] != true
            || control["new_admissions"] != true
        {
            return Ok(json!({"status":"disabled","provider_calls":0}));
        }
        fs::create_dir_all(workdir)?;
        let lock = fs::File::open(workdir)?;
        lock.try_lock_exclusive()
            .map_err(|_| Error::Conflict("on-prem tick already active".into()))?;
        let mut api = Github::environment()?;
        ensure(
            config["authoring_concurrency"]
                .as_u64()
                .is_some_and(|n| n > 0)
                && control["source_concurrency"]
                    .as_u64()
                    .is_some_and(|n| n > 0),
            "no source/authoring capacity configured",
        )?;
        let mut ledger = Ledger::local_sources(&mut api, s(&config["state_repository"]))?;
        let originals = ledger.jobs()?;
        if apply {
            cleanup(workdir, &originals, &mut ledger)?;
        }
        let keys = candidates(self.root, &originals)?;
        let mut open = originals.iter().find(|r| active(r)).map(|r| (r, r));
        if open.is_none() {
            for root in &originals {
                if let Some(row) = correction(root, &originals)? {
                    open = Some((root, row));
                    break;
                }
            }
        }
        let slots = local_slots(&originals)?;
        if !apply || (open.is_none() && (keys.is_empty() || slots == 0)) {
            return Ok(
                json!({"status":if !apply {"preview"} else if keys.is_empty() {"current"} else {"occupied"},
                "pending":keys.len(),"next":keys.first(),"resume":open.is_some(),"slots":slots,"provider_calls":0}),
            );
        }
        let mut run = if let Some((_, saved)) = open {
            let row = ledger
                .get(s(&saved["key"]))?
                .ok_or_else(|| Error::Conflict("missing original preparation".into()))?;
            ensure(&row == saved, "original preparation advanced")?;
            if pending(&row) {
                row
            } else {
                whole::revise(&row, &mut ledger)?
            }
        } else {
            let mut fresh = None;
            for key in keys.iter().take(3) {
                let (mut planned, receipt) = self.prepare(key)?;
                planned["onprem"] = receipt;
                planned["execution_backend"] = json!("local-codex");
                planned["execution_workspace"] = json!("local");
                let existing = ledger.reserve_source(&planned, &mut |original| {
                    if active(original) {
                        return Ok(true);
                    }
                    crate::paper_targets::whole_source::reserved_by(&planned, original)
                })?;
                if existing.is_none() {
                    fresh = Some(planned);
                    break;
                }
            }
            let Some(created) = fresh else {
                return Ok(json!({"status":"retained_original","provider_calls":0}));
            };
            created
        };
        if restore::refused(&run) {
            return restore::restore(&mut ledger, workdir, s(&run["key"]), true, &Http::new()?);
        }
        let plan = whole::saved_plan(&run)?;
        let edition = plan
            .source_preparation
            .as_ref()
            .ok_or_else(|| Error::Invalid("not source-first".into()))?;
        public(edition)?;
        let receipt =
            open.map_or_else(|| run["onprem"].clone(), |(root, _)| root["onprem"].clone());
        if plan.revision.is_some() {
            ensure(
                open.is_some()
                    && run["execution_backend"] == "local-codex"
                    && run["execution_workspace"] == "local"
                    && receipt["source"] == run["published_source"],
                "foreign preparation revision",
            )?;
            whole::activate_revision(&mut run, &mut ledger)?;
        } else {
            ensure(ours(&run), "foreign preparation")?;
        }
        let http = Http::new()?;
        let recovery = refused_launch(&run);
        if let Some(stage) = recovery {
            verify_unstarted(&run, &plan, stage, &mut ledger, workdir)?;
            ensure(
                reconcile::source_identity(&edition.work)? == run["published_source"]
                    && whole::publication::current_source(&edition.work, &http)?.is_some()
                    && ledger.get(s(&run["key"]))?.as_ref() == Some(&run),
                "original edition or local preparation moved during recovery",
            )?;
        }
        let mut gated = reconcile::Admissions {
            store: &mut ledger,
            public: &http,
            // No new admission during recovery, even if the held intent
            // disappears. A later tick can admit the next independent stage.
            enabled: recovery.is_none(),
        };
        let execution = Execution {
            backend: "local-codex",
            workspace: "local",
            work: workdir,
            capacity: Some(1),
            lanes: None,
        };
        let outcome = whole::advance(&mut run, None, &mut gated, None, &execution)?;
        let observed = ledger
            .get(&outcome.key)?
            .ok_or_else(|| Error::Dependency("missing saved source preparation".into()))?;
        ensure(observed == run, "source preparation readback changed")?;
        let refreshed = ledger.jobs()?;
        cleanup(workdir, &refreshed, &mut ledger)?;
        Ok(
            json!({"status":outcome.state,"key":outcome.key,"source":run["published_source"],
            "job":receipt["job"],"children":arr(&run["children"]).len(),"proof_credit":false}),
        )
    }
}

// Only discard a completed operation's three private scratch files after
// matching every byte against the immutable production artifacts. Never erase
// an uncertain invocation or any unrelated workspace contents.
fn cleanup(root: &Path, jobs: &[Value], ledger: &mut Ledger<'_>) -> Result<()> {
    for op in jobs {
        let key = s(&op["key"]);
        if op["kind"] != OPERATION
            || op["execution_backend"] != "local-codex"
            || op["output_saved"] != true
            || !op["local_receipt"].is_object()
            || !matches(r"^[a-f0-9]{64}$", key)
        {
            continue;
        }
        let dir = root.join(key);
        if !dir.is_dir() || dir.is_symlink() {
            continue;
        }
        let stage = s(&op["identity"]["stage"]);
        if !matches!(
            stage,
            "whole-paper-proposal" | "whole-paper-audit" | "proposal" | "audit"
        ) {
            continue;
        }
        for (name, remote, hash) in [
            (
                "response.json",
                output_path(op, stage),
                &op["output_sha256"],
            ),
            (
                "events.jsonl",
                format!("paper-sources/{key}/events.jsonl"),
                &op["local_receipt"]["events_sha256"],
            ),
            (
                "stderr.log",
                format!("paper-sources/{key}/stderr.log"),
                &op["local_receipt"]["stderr_sha256"],
            ),
        ] {
            let path = dir.join(name);
            if path.is_file() && !path.is_symlink() {
                let bytes = read_cap(&path, 8 << 20)?;
                ensure(
                    sha(&bytes) == *hash && ledger.get_bytes(&remote)?.as_ref() == Some(&bytes),
                    "local scratch differs from preserved original",
                )?;
                fs::remove_file(path)?;
            }
        }
        if dir.read_dir()?.next().is_none() {
            fs::remove_dir(dir)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejected_launch_requires_exact_untouched_reservation() {
        let root = tempfile::tempdir().unwrap();
        let work = root.path();
        let mut store = Rehearsal::open(&work.join("checkpoints")).unwrap();
        let plan = whole_paper::tests::source_first_fixture_in("mathesis-papers/example");
        let op = whole_paper::operation(
            &plan,
            Stage::Proposal,
            None,
            "local-codex",
            "local",
            provider::ORIGIN,
        )
        .unwrap();
        let key = s(&op["key"]);
        let row = json!({"phase":"needs_repair","children":[],
            "last_error":{"uncertain":false,"message":crate::github::CHECKPOINT_CONFLICT},
            "operations":[{"stage":"whole-paper-proposal","phase":"intent","key":key}]});
        assert!(pending(&row));
        let mut audit = row.clone();
        audit["operations"] = json!([
            {"stage":"whole-paper-proposal","phase":"awaiting_review","cleanup_complete":true,"local_receipt":{}},
            {"stage":"whole-paper-audit","phase":"intent"}]);
        assert_eq!(refused_launch(&audit), Some(Stage::Audit));
        assert!(verify_unstarted(&audit, &plan, Stage::Audit, &mut store, work).is_err());
        audit["operations"][0]["cleanup_complete"] = json!(false);
        assert!(refused_launch(&audit).is_none());
        for value in [
            json!("authoring"),
            json!("awaiting_review"),
            json!("provider_uncertain"),
        ] {
            let mut changed = row.clone();
            changed["operations"][0]["phase"] = value;
            assert!(!pending(&changed));
        }
        for error in [
            json!({"uncertain":true,"message":crate::github::CHECKPOINT_CONFLICT}),
            json!({"uncertain":false,"message":"other rejection"}),
        ] {
            let mut changed = row.clone();
            changed["last_error"] = error;
            assert!(!pending(&changed));
        }
        let verify =
            |store: &mut Rehearsal| verify_unstarted(&row, &plan, Stage::Proposal, store, work);
        assert!(verify(&mut store).is_err());
        store.create(&op).unwrap();
        verify(&mut store).unwrap();
        for (field, value) in [
            ("local_started", json!(true)),
            ("local_pid", json!(1)),
            ("execution_backend", json!("cma")),
            ("output_saved", json!(true)),
        ] {
            let mut changed = op.clone();
            changed[field] = value;
            store.save(&changed).unwrap();
            assert!(verify(&mut store).is_err());
        }
        store.save(&op).unwrap();
        fs::create_dir(work.join(key)).unwrap();
        verify(&mut store).unwrap();
        let label = format!("paper-sources/{key}/events.jsonl");
        store.preserve(&op, &label, b"observed").unwrap();
        assert!(verify(&mut store).is_err());
        fs::remove_file(work.join("checkpoints").join(label)).unwrap();
        verify(&mut store).unwrap();
        fs::write(work.join(key).join("events.jsonl"), b"").unwrap();
        assert!(verify(&mut store).is_err());
        assert_eq!(store.jobs().unwrap(), vec![op]);
    }

    #[test]
    fn only_completed_original_rejections_and_their_fenced_corrections_are_selected() {
        let mut parent = json!({"kind":whole::KIND,"execution_backend":"local-codex","execution_workspace":"local",
            "phase":"needs_repair","key":"p","published_source":{"work":"w"},"children":[],
            "onprem":{"schema":"mathesis.onprem-verified.v1","plan":"p","source":{"work":"w"}},
            "last_error":{"uncertain":false},"operations":[{"stage":"whole-paper-proposal","phase":"awaiting_review",
            "cleanup_complete":true,"local_receipt":{"thread_id":"original"}}]});
        assert_eq!(correction(&parent, &[]).unwrap(), Some(&parent));
        for key in ["local_receipt", "cleanup_complete"] {
            let mut invalid = parent.clone();
            invalid["operations"][0][key] = Value::Null;
            assert!(correction(&invalid, &[]).unwrap().is_none());
        }
        let mut uncertain = parent.clone();
        uncertain["last_error"]["uncertain"] = json!(true);
        assert!(correction(&uncertain, &[]).unwrap().is_none());
        parent["preparation_revision"] = json!({"key":"c"});
        assert!(correction(&parent, &[]).is_err());
        let mut child = parent.clone();
        child["key"] = json!("c");
        child["plan"] = json!({"revision":{"parent":{"key":"p"},"mechanical_rejection":{}}});
        child["onprem"] = Value::Null;
        child["preparation_revision"] = Value::Null;
        let mut refused = child.clone();
        refused["last_error"]["message"] = json!(crate::github::CHECKPOINT_CONFLICT);
        refused["operations"] = json!([{"stage":"whole-paper-proposal","phase":"intent"}]);
        assert_eq!(
            correction(&parent, std::slice::from_ref(&refused)).unwrap(),
            Some(&refused)
        );
        assert!(correction(&parent, std::slice::from_ref(&child))
            .unwrap()
            .is_none());
        for phase in [
            "awaiting_preparation",
            "awaiting_audit",
            "requires_source_revision",
        ] {
            child["phase"] = json!(phase);
            assert_eq!(
                correction(&parent, std::slice::from_ref(&child)).unwrap(),
                Some(&child)
            );
        }
        child["phase"] = json!("prepared");
        assert!(correction(&parent, std::slice::from_ref(&child))
            .unwrap()
            .is_none());
        child["execution_backend"] = json!("cma");
        assert!(correction(&parent, &[child]).is_err());
    }

    #[test]
    fn local_capacity_counts_uncertain_and_local_operations_but_not_known_remote_work() {
        let mut jobs = vec![
            json!({"schema":"mathesis.cma-content.v1","execution_backend":"cma",
            "phase":"intent","request":{"workspace_id":"external"}}),
        ];
        assert_eq!(local_slots(&jobs).unwrap(), 1);
        assert_eq!(admission(&jobs, 1).unwrap(), 0);
        jobs.push(json!({"phase":"intent"}));
        assert_eq!(local_slots(&jobs).unwrap(), 0);
        jobs[1] = json!({"phase":"authoring","execution_backend":"local-codex","request":{"workspace_id":"local"}});
        assert_eq!(local_slots(&jobs).unwrap(), 0);
        jobs[1]["phase"] = json!("published");
        jobs[0]["execution_workspace"] = json!("other");
        assert_eq!(local_slots(&jobs).unwrap(), 0);
    }

    #[test]
    fn only_our_original_active_resumes() {
        let mut row = json!({"kind":whole::KIND,"execution_backend":"local-codex","execution_workspace":"local",
            "phase":"awaiting_audit","key":"key","published_source":{"work":"a"},"onprem":{"schema":"mathesis.onprem-verified.v1",
                "plan":"key","source":{"work":"a"}}});
        assert!(active(&row));
        for phase in [
            "needs_repair",
            "provider_uncertain",
            "prepared",
            "published",
            "unknown",
        ] {
            let mut terminal = row.clone();
            terminal["phase"] = json!(phase);
            assert!(!active(&terminal));
        }
        row["execution_backend"] = json!("cma");
        assert!(!active(&row));
        row["execution_backend"] = json!("local-codex");
        row["key"] = json!("other");
        assert!(!active(&row));
    }

    #[test]
    fn unknown_edition_or_changed_response_cannot_launch() {
        let expected =
            serde_json::to_vec(&json!({"plan":{"a":1,"b":2},"prompt_sha256":"original"})).unwrap();
        verify(&expected, &expected).unwrap();
        for other in [
            json!({"plan":{"b":2,"a":1},"prompt_sha256":"original"}),
            json!({"plan":{"a":1,"b":2},"prompt_sha256":"wrong"}),
            Value::Null,
        ] {
            assert!(verify(&expected, &serde_json::to_vec(&other).unwrap()).is_err());
        }
        assert!(compute(br#"{"jobs":[]}"#).is_err());
    }

    #[test]
    fn bank_feed_and_existing_sources_take_precedence() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let hash = sha(b"source");
        let work = |id: &str| {
            json!({"work":id,"current_version":2,"source":{"sha256":hash,
            "url":format!("/api/v1/collected-papers/{id}/files/source?version=2")},
            "license":"CC-BY-4.0","publication":"public"})
        };
        let ids = ["bank", "feed", "old", "fresh", "held"];
        let mut works: Vec<_> = ids.iter().map(|id| work(id)).collect();
        let mut private = work("draft");
        private["publication"] = json!("private");
        works.push(private);
        let repos: BTreeMap<_, _> = ids.iter().map(|id| (*id, *id)).collect();
        for (path, v) in [
            (
                "publisher.json",
                json!({"publication_selection":"all_eligible"}),
            ),
            ("publish.json", json!([])),
            ("repositories.json", json!(repos)),
            ("works.json", json!({"works":works})),
            (
                "prepared-batch/bank.json",
                json!({"work":"bank","version":2,"archive_sha256":hash}),
            ),
            (
                "prepared-paper-targets-index.json",
                json!({"targets":[{"work":"feed","version":2,"archive_sha256":hash},
                {"work":"old","version":1,"archive_sha256":hash}]}),
            ),
        ] {
            atomic(&root.join(path), &packed(&v)).unwrap();
        }
        let held = json!({"execution_backend":"cma","phase":"provider_uncertain","published_source":reconcile::source_identity(&work("held")).unwrap()});
        assert_eq!(candidates(root, &[held]).unwrap(), ["fresh", "old"]);
    }
}
