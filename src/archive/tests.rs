use super::*;
mod preprints;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

const RECORD: &str = "WP-2026-0007";
const BUCKET: &str = "https://zenodo.org/api/files/11111111-1111-4111-8111-111111111111";
#[derive(Default)]
struct Store {
    jobs: BTreeMap<String, Value>,
    writes: usize,
}
impl Checkpoints for Store {
    fn jobs(&mut self) -> Result<Vec<Value>> {
        Ok(self.jobs.values().cloned().collect())
    }
    fn get(&mut self, key: &str) -> Result<Option<Value>> {
        Ok(self.jobs.get(key).cloned())
    }
    fn create(&mut self, job: &Value) -> Result<()> {
        ensure(!self.jobs.contains_key(s(&job["key"])), "already exists")?;
        self.save(job)
    }
    fn save(&mut self, job: &Value) -> Result<()> {
        self.writes += 1;
        self.jobs.insert(s(&job["key"]).into(), job.clone());
        Ok(())
    }
}
#[derive(Default)]
struct Remote {
    deposits: BTreeMap<u64, Value>,
    files: BTreeMap<u64, BTreeMap<String, Vec<u8>>>,
    creates: usize,
    newversions: usize,
    publishes: usize,
    uploads: usize,
    metadata_puts: usize,
    calls: usize,
    lose_create: bool,
    hide_created: bool,
    lose_publish: bool,
    lose_newversion: bool,
    async_publish: bool,
    reject_create: bool,
    fail_upload: bool,
    source_timeout: bool,
    source_readback: Option<Vec<u8>>,
    draft_timeouts: Vec<&'static str>,
}
struct FakeRegistry {
    remote: Rc<RefCell<Remote>>,
    configured: bool,
}
impl FakeRegistry {
    fn new(remote: Rc<RefCell<Remote>>) -> Self {
        Self {
            remote,
            configured: true,
        }
    }
}
fn response(body: Value) -> Receipt {
    let bytes = packed(&body);
    Receipt {
        body,
        status: 200,
        sha256: sha(&bytes),
        bytes: bytes.len(),
    }
}
fn draft(id: u64, concept: u64, metadata: Value) -> Value {
    json!({"id":id,"conceptrecid":concept.to_string(),"submitted":false,"state":"unsubmitted","metadata":metadata,
    "files":[],"links":{"bucket":BUCKET}})
}
impl Registry for FakeRegistry {
    fn configured(&self) -> bool {
        self.configured
    }
    fn json(&mut self, method: &str, path: &str, body: Option<&Value>) -> Result<Receipt> {
        let mut remote = self.remote.borrow_mut();
        remote.calls += 1;
        if method == "GET" && path.starts_with("/api/deposit/depositions?") {
            let found = if remote.hide_created {
                vec![]
            } else {
                remote.deposits.values().cloned().collect::<Vec<_>>()
            };
            return Ok(response(json!(found)));
        }
        if method == "POST" && path == "/api/deposit/depositions" {
            remote.creates += 1;
            if remote.reject_create {
                remote.reject_create = false;
                return Err(Error::Http {
                    service: "Zenodo".into(),
                    method: method.into(),
                    path: path.into(),
                    status: 429,
                    code: None,
                    field: None,
                    diagnostic: String::new(),
                });
            }
            let id = 51;
            remote
                .deposits
                .insert(id, draft(id, 50, body.unwrap()["metadata"].clone()));
            if remote.lose_create {
                remote.lose_create = false;
                return Err(Error::Uncertain("lost create response".into()));
            }
            return Ok(response(remote.deposits[&id].clone()));
        }
        let parts: Vec<_> = path.trim_start_matches('/').split('/').collect();
        let id: u64 = parts[3].parse().unwrap();
        if method == "POST" && path.ends_with("/actions/newversion") {
            remote.newversions += 1;
            let mut next = remote.deposits[&id].clone();
            next["id"] = json!(id + 1);
            next["submitted"] = json!(false);
            next["state"] = json!("unsubmitted");
            next["links"]
                .as_object_mut()
                .unwrap()
                .remove("latest_draft");
            remote.deposits.insert(id + 1, next);
            let files = remote.files[&id].clone();
            remote.files.insert(id + 1, files);
            remote.deposits.get_mut(&id).unwrap()["links"]["latest_draft"] = json!(format!(
                "https://zenodo.org/api/deposit/depositions/{}",
                id + 1
            ));
            if remote.lose_newversion {
                remote.lose_newversion = false;
                return Err(Error::Uncertain("lost new-version response".into()));
            }
            return Ok(response(remote.deposits[&id].clone()));
        }
        if method == "POST" && path.ends_with("/actions/publish") {
            remote.publishes += 1;
            if remote.async_publish {
                return Err(Error::Uncertain(
                    "publication is asynchronously admitted".into(),
                ));
            }
            let deposit = remote.deposits.get_mut(&id).unwrap();
            deposit["submitted"] = json!(true);
            deposit["state"] = json!("done");
            if remote.lose_publish {
                remote.lose_publish = false;
                return Err(Error::Uncertain("lost publication response".into()));
            }
            return Ok(response(remote.deposits[&id].clone()));
        }
        if method == "PUT" {
            remote.metadata_puts += 1;
            remote.deposits.get_mut(&id).unwrap()["metadata"] = body.unwrap()["metadata"].clone();
        }
        Ok(response(remote.deposits[&id].clone()))
    }
    fn upload(&mut self, _: &str, name: &str, bytes: &[u8]) -> Result<Receipt> {
        let mut remote = self.remote.borrow_mut();
        remote.calls += 1;
        remote.uploads += 1;
        if remote.fail_upload {
            remote.fail_upload = false;
            return Err(Error::Uncertain("lost upload".into()));
        }
        let id = *remote.deposits.keys().max().unwrap();
        remote
            .files
            .entry(id)
            .or_default()
            .insert(name.into(), bytes.to_vec());
        let files: Vec<_> = remote.files[&id]
            .iter()
            .map(|(n, b)| json!({"filename":n,"filesize":b.len()}))
            .collect();
        remote.deposits.get_mut(&id).unwrap()["files"] = json!(files);
        if name == "source.archive" && std::mem::take(&mut remote.source_timeout) {
            if let Some(replacement) = remote.source_readback.take() {
                remote
                    .files
                    .get_mut(&id)
                    .unwrap()
                    .insert(name.into(), replacement);
            }
            return Err(Error::Http {
                service: "Zenodo".into(),
                method: "PUT".into(),
                path: name.into(),
                status: 504,
                code: None,
                field: None,
                diagnostic: String::new(),
            });
        }
        Ok(response(json!({})))
    }
    fn file(&mut self, url: &str, _: usize) -> Result<Vec<u8>> {
        let mut remote = self.remote.borrow_mut();
        if remote
            .draft_timeouts
            .last()
            .is_some_and(|name| url == format!("{BUCKET}/{name}"))
        {
            remote.draft_timeouts.pop();
            return Err(Error::Http {
                service: "Zenodo".into(),
                method: "GET".into(),
                path: url.into(),
                status: 504,
                code: None,
                field: None,
                diagnostic: String::new(),
            });
        }
        let id = *remote.deposits.keys().max().unwrap();
        remote
            .files
            .get(&id)
            .and_then(|files| files.get(url.rsplit('/').next().unwrap()))
            .cloned()
            .ok_or_else(|| Error::Dependency("draft file unavailable".into()))
    }
}
struct Source {
    detail: RefCell<Value>,
    remote: Rc<RefCell<Remote>>,
    reads: Cell<usize>,
    revoke_at: Cell<usize>,
    pdf: Vec<u8>,
    source: RefCell<Vec<u8>>,
}
fn source(remote: Rc<RefCell<Remote>>) -> Source {
    let pdf = b"%PDF-1.4 exact accepted manuscript".to_vec();
    let source = b"\\documentclass{article} exact accepted source".to_vec();
    Source {
        detail: RefCell::new(
            json!({"summary":{"record":RECORD,"public":true,"title":"A precise theorem","authors":[{"name":"Wenlin Zhang","affiliation":"National University of Singapore; Chrono AI, Singapore"},{"name":"Haobo Ma","affiliation":"Chrono AI, Singapore"}],"abstract_text":"A self-contained mathematical result.","kind":"paper","archive_consent":true,"accepted_at":"2026-12-01T00:00:00Z"},
        "publication":{"version":1},"archive":{"marker":CONSENT,"licence":"CC-BY-4.0","consent_time":"2026-12-01T00:01:00Z",
            "pdf":{"url":"/api/v1/papers/files/pdf","sha256":sha(&pdf),"bytes":pdf.len()},
            "source":{"url":"/api/v1/papers/files/source","sha256":sha(&source),"bytes":source.len()}}}),
        ),
        remote,
        reads: Cell::new(0),
        revoke_at: Cell::new(usize::MAX),
        pdf,
        source: RefCell::new(source),
    }
}
impl Fetch for Source {
    fn fetch(&self, url: &str, _: usize) -> Result<Vec<u8>> {
        if url=="https://raw.githubusercontent.com/the-omega-institute/mathesis-catalog/refs/heads/main/controls/lean4human-archives.json" {
            return Ok(packed(&json!({})));
        }
        if url.starts_with(&format!("{APP}/api/v1/collected-papers?")) {
            let d = self.detail.borrow();
            let items = if d["id"].is_string() {
                vec![d.clone()]
            } else {
                vec![]
            };
            return Ok(packed(&json!({"items":items,"next_before":null})));
        }
        if url.starts_with(&format!("{APP}/api/v1/collected-papers/")) {
            let mut d = self.detail.borrow_mut();
            if url == format!("{APP}{}", s(&d["pdf"]["url"])) {
                return Ok(self.pdf.clone());
            }
            if url == format!("{APP}{}", s(&d["source"]["url"])) {
                return Ok(self.source.borrow().clone());
            }
            assert_eq!(
                url,
                format!(
                    "{APP}/api/v1/collected-papers/{}{}",
                    s(&d["id"]),
                    if resolution_id(s(&d["id"])) {
                        "?version=1"
                    } else {
                        ""
                    }
                )
            );
            self.reads.set(self.reads.get() + 1);
            if self.reads.get() >= self.revoke_at.get() {
                d["resolution_archive"] = Value::Null;
                d["outreach_archive"] = Value::Null;
            }
            return Ok(packed(&d));
        }
        if url.starts_with(&format!("{APP}/api/v1/papers?")) {
            return Ok(packed(
                &json!({"items":if self.detail.borrow()["summary"]["public"]==true {vec![self.detail.borrow()["summary"].clone()]}else{vec![]},"next_before":null}),
            ));
        }
        if url == format!("{APP}/api/v1/papers/{RECORD}") {
            let n = self.reads.get() + 1;
            self.reads.set(n);
            if n >= self.revoke_at.get() {
                self.detail.borrow_mut()["summary"]["archive_consent"] = json!(false);
            }
            return Ok(packed(&self.detail.borrow()));
        }
        if url == format!("{APP}/api/v1/papers/files/pdf") {
            return Ok(self.pdf.clone());
        }
        if url == format!("{APP}/api/v1/papers/files/source") {
            return Ok(self.source.borrow().clone());
        }
        let suffix = url.strip_prefix("https://zenodo.org/api/records/").unwrap();
        let parts: Vec<_> = suffix.split('/').collect();
        let id: u64 = parts[0].parse().unwrap();
        let remote = self.remote.borrow();
        let Some(deposit) = remote
            .deposits
            .get(&id)
            .filter(|deposit| deposit["submitted"] == true)
        else {
            return Err(Error::Http {
                service: "Zenodo".into(),
                method: "GET".into(),
                path: url.into(),
                status: 404,
                code: None,
                field: None,
                diagnostic: String::new(),
            });
        };
        if parts.len() > 1 {
            return Ok(remote.files[&id][parts[2]].clone());
        }
        let mut metadata = deposit["metadata"].clone();
        metadata["doi"] = json!(format!("10.5281/zenodo.{id}"));
        metadata["license"] = json!({"id":"cc-by-4.0"});
        metadata["relations"] =
            json!({"version":[{"parent":{"pid_value":deposit["conceptrecid"]}}]});
        let files: Vec<_> = remote.files[&id]
            .iter()
            .map(|(name, data)| json!({"key":name,"size":data.len()}))
            .collect();
        Ok(packed(
            &json!({"id":id,"doi":format!("10.5281/zenodo.{id}"),"conceptdoi":format!("10.5281/zenodo.{}",s(&deposit["conceptrecid"])),"submitted":true,"state":"done","metadata":metadata,"files":files}),
        ))
    }
}
fn setup() -> (FakeRegistry, Source, Store) {
    let remote = Rc::new(RefCell::new(Remote::default()));
    (
        FakeRegistry::new(remote.clone()),
        source(remote),
        Store::default(),
    )
}

#[test]
fn dry_run_and_missing_credential_write_nothing() {
    let (mut registry, source, mut store) = setup();
    assert_eq!(
        reconcile_record(RECORD, false, &mut registry, &source, &mut store).unwrap()["status"],
        "planned"
    );
    registry.configured = false;
    assert_eq!(
        reconcile_record(RECORD, true, &mut registry, &source, &mut store).unwrap()["status"],
        "configuration_required"
    );
    assert!(store.jobs.is_empty());
    assert_eq!(store.writes, 0);
    assert_eq!(registry.remote.borrow().calls, 0);
}
#[test]
fn publishes_exact_author_metadata_and_original_files_once() {
    let (mut registry, source, mut store) = setup();
    let report = reconcile(true, &mut registry, &source, &mut store).unwrap();
    assert_eq!(report["entries"][0]["status"], "verified");
    assert_eq!(
        report["archive_index"]["entries"][0],
        json!({"kind":"record","id":RECORD,"version":1,"doi":"10.5281/zenodo.51"})
    );
    let again = reconcile_record(RECORD, true, &mut registry, &source, &mut store).unwrap();
    assert_eq!(again["status"], "verified");
    let remote = registry.remote.borrow();
    assert_eq!((remote.creates, remote.publishes), (1, 1));
    assert_eq!(remote.files[&51]["paper.pdf"], source.pdf);
    assert_eq!(remote.files[&51]["source.archive"], *source.source.borrow());
    assert_eq!(
        remote.deposits[&51]["metadata"]["creators"],
        source.detail.borrow()["summary"]["authors"]
    );
    assert!(remote.files[&51].contains_key("mathesis-archive.json"));
}
#[test]
fn lost_create_recovers_original_deposition_without_second_post() {
    let (mut registry, source, mut store) = setup();
    registry.remote.borrow_mut().lose_create = true;
    assert_eq!(
        reconcile_record(RECORD, true, &mut registry, &source, &mut store).unwrap()["status"],
        "uncertain"
    );
    assert_eq!(
        reconcile_record(RECORD, true, &mut registry, &source, &mut store).unwrap()["status"],
        "verified"
    );
    assert_eq!(registry.remote.borrow().creates, 1);
}
#[test]
fn uncertain_create_with_no_search_hit_never_recreates() {
    let (mut registry, source, mut store) = setup();
    {
        let mut r = registry.remote.borrow_mut();
        r.lose_create = true;
        r.hide_created = true;
    }
    for _ in 0..3 {
        assert_eq!(
            reconcile_record(RECORD, true, &mut registry, &source, &mut store).unwrap()["status"],
            "uncertain"
        );
    }
    assert_eq!(registry.remote.borrow().creates, 1);
    assert_eq!(registry.remote.borrow().publishes, 0);
}
#[test]
fn lost_publish_recovers_public_receipt_without_republishing() {
    let (mut registry, source, mut store) = setup();
    registry.remote.borrow_mut().lose_publish = true;
    assert_eq!(
        reconcile_record(RECORD, true, &mut registry, &source, &mut store).unwrap()["status"],
        "uncertain"
    );
    assert_eq!(
        reconcile_record(RECORD, true, &mut registry, &source, &mut store).unwrap()["status"],
        "verified"
    );
    assert_eq!(registry.remote.borrow().publishes, 1);
}
#[test]
fn known_rejection_and_idempotent_upload_can_resume() {
    let (mut registry, source, mut store) = setup();
    registry.remote.borrow_mut().reject_create = true;
    assert_eq!(
        reconcile_record(RECORD, true, &mut registry, &source, &mut store).unwrap()["status"],
        "retry_required"
    );
    registry.remote.borrow_mut().fail_upload = true;
    assert_eq!(
        reconcile_record(RECORD, true, &mut registry, &source, &mut store).unwrap()["status"],
        "uncertain"
    );
    assert_eq!(
        reconcile_record(RECORD, true, &mut registry, &source, &mut store).unwrap()["status"],
        "verified"
    );
    let remote = registry.remote.borrow();
    assert_eq!((remote.creates, remote.publishes), (2, 1));
}
#[test]
fn new_manuscript_edition_reuses_owned_concept() {
    let (mut registry, source, mut store) = setup();
    reconcile_record(RECORD, true, &mut registry, &source, &mut store).unwrap();
    source.detail.borrow_mut()["publication"]["version"] = json!(2);
    let result = reconcile_record(RECORD, true, &mut registry, &source, &mut store).unwrap();
    assert_eq!(result["verified"]["doi"], "10.5281/zenodo.52");
    assert_eq!(result["verified"]["concept_doi"], "10.5281/zenodo.50");
    let remote = registry.remote.borrow();
    assert_eq!(
        (remote.creates, remote.newversions, remote.publishes),
        (1, 1, 2)
    );
    assert_eq!(remote.deposits[&52]["metadata"]["version"], "2");
}

#[test]
fn lost_newversion_does_not_claim_an_unmarked_inherited_draft() {
    let (mut registry, source, mut store) = setup();
    reconcile_record(RECORD, true, &mut registry, &source, &mut store).unwrap();
    source.detail.borrow_mut()["publication"]["version"] = json!(2);
    registry.remote.borrow_mut().lose_newversion = true;
    assert_eq!(
        reconcile_record(RECORD, true, &mut registry, &source, &mut store).unwrap()["status"],
        "uncertain"
    );
    let result = reconcile_record(RECORD, true, &mut registry, &source, &mut store).unwrap();
    assert_eq!(result["status"], "uncertain");
    assert_eq!(registry.remote.borrow().newversions, 1);
    assert_eq!(registry.remote.borrow().publishes, 1);
}

#[test]
fn preexisting_manual_version_draft_is_never_claimed_or_changed() {
    let (mut registry, source, mut store) = setup();
    reconcile_record(RECORD, true, &mut registry, &source, &mut store).unwrap();
    registry
        .json(
            "POST",
            "/api/deposit/depositions/51/actions/newversion",
            None,
        )
        .unwrap();
    let before = {
        let remote = registry.remote.borrow();
        (remote.uploads, remote.metadata_puts, remote.publishes)
    };
    source.detail.borrow_mut()["publication"]["version"] = json!(2);
    assert_eq!(
        reconcile_record(RECORD, true, &mut registry, &source, &mut store).unwrap()["status"],
        "uncertain"
    );
    let remote = registry.remote.borrow();
    assert_eq!(
        (remote.uploads, remote.metadata_puts, remote.publishes),
        before
    );
}

#[test]
fn acknowledged_version_id_survives_a_later_upload_failure() {
    let (mut registry, source, mut store) = setup();
    reconcile_record(RECORD, true, &mut registry, &source, &mut store).unwrap();
    source.detail.borrow_mut()["publication"]["version"] = json!(2);
    registry.remote.borrow_mut().fail_upload = true;
    assert_eq!(
        reconcile_record(RECORD, true, &mut registry, &source, &mut store).unwrap()["status"],
        "uncertain"
    );
    let job = store
        .jobs
        .values()
        .find(|job| job["identity"]["version"] == 2)
        .unwrap();
    assert_eq!(job["deposit_id"], 52);
    assert_eq!(job["draft_identity"]["id"], 52);
    assert!(job["steps"]["new_version"]["receipt"].is_object());
    assert_eq!(
        reconcile_record(RECORD, true, &mut registry, &source, &mut store).unwrap()["status"],
        "verified"
    );
    assert_eq!(registry.remote.borrow().newversions, 1);
}

#[test]
fn uncertain_publish_allows_reads_only_even_if_draft_files_changed() {
    let (mut registry, source, mut store) = setup();
    registry.remote.borrow_mut().async_publish = true;
    assert_eq!(
        reconcile_record(RECORD, true, &mut registry, &source, &mut store).unwrap()["status"],
        "uncertain"
    );
    let before = {
        let mut remote = registry.remote.borrow_mut();
        remote
            .files
            .get_mut(&51)
            .unwrap()
            .insert("paper.pdf".into(), b"changed externally".to_vec());
        (remote.uploads, remote.metadata_puts, remote.publishes)
    };
    assert_eq!(
        reconcile_record(RECORD, true, &mut registry, &source, &mut store).unwrap()["status"],
        "uncertain"
    );
    let remote = registry.remote.borrow();
    assert_eq!(
        (remote.uploads, remote.metadata_puts, remote.publishes),
        before
    );
}

#[test]
fn superseded_or_private_sources_allow_only_original_publication_readback() {
    let (mut registry, source, mut store) = setup();
    registry.remote.borrow_mut().lose_publish = true;
    assert_eq!(
        reconcile_record(RECORD, true, &mut registry, &source, &mut store).unwrap()["status"],
        "uncertain"
    );
    source.detail.borrow_mut()["publication"]["version"] = json!(2);
    let report = reconcile(true, &mut registry, &source, &mut store).unwrap();
    assert_eq!(report["recovered_originals"][0]["status"], "verified");
    assert_eq!(report["entries"][0]["status"], "verified");
    assert_eq!(registry.remote.borrow().publishes, 2);
    let (mut registry, source, mut store) = setup();
    registry.remote.borrow_mut().lose_publish = true;
    reconcile_record(RECORD, true, &mut registry, &source, &mut store).unwrap();
    source.detail.borrow_mut()["summary"]["public"] = json!(false);
    registry.configured = false;
    let before = registry.remote.borrow().calls;
    let report = reconcile(true, &mut registry, &source, &mut store).unwrap();
    assert_eq!(report["recovered_originals"][0]["status"], "verified");
    assert!(arr(&report["entries"]).is_empty());
    assert_eq!(registry.remote.borrow().calls, before);
}

#[test]
fn public_record_shape_file_classes_and_producer_work_identity_are_required() {
    let (mut registry, source, mut store) = setup();
    *source.source.borrow_mut() = source.pdf.clone();
    {
        let mut detail = source.detail.borrow_mut();
        detail["archive"]["source"]["sha256"] = json!(sha(&source.pdf));
        detail["archive"]["source"]["bytes"] = json!(source.pdf.len());
    }
    reconcile_record(RECORD, true, &mut registry, &source, &mut store).unwrap();
    let publication = load(RECORD, &source).unwrap();
    registry
        .remote
        .borrow_mut()
        .files
        .get_mut(&51)
        .unwrap()
        .remove("source.archive");
    assert!(verify_public(51, &publication, &source)
        .unwrap_err()
        .to_string()
        .contains("class is missing or ambiguous"));
    registry
        .remote
        .borrow_mut()
        .files
        .get_mut(&51)
        .unwrap()
        .insert("source.archive".into(), source.pdf.clone());
    registry
        .remote
        .borrow_mut()
        .files
        .get_mut(&51)
        .unwrap()
        .insert("duplicate.zip".into(), source.pdf.clone());
    assert!(verify_public(51, &publication, &source).is_err());
    registry
        .remote
        .borrow_mut()
        .files
        .get_mut(&51)
        .unwrap()
        .remove("duplicate.zip");
    let mut wrong = publication.work.clone();
    wrong["work"] = json!("WP-2026-0008");
    let record: Value = serde_json::from_slice(
        &source
            .fetch("https://zenodo.org/api/records/51", CAP)
            .unwrap(),
    )
    .unwrap();
    let expected =
        json!({"pdf":publication.identity["pdf"],"source":publication.identity["source"]});
    assert!(verify_registry_record(&record, &wrong, &expected, &source)
        .unwrap_err()
        .to_string()
        .contains("another work"));
    let mut invalid = record.clone();
    invalid["submitted"] = json!(false);
    assert!(verify_registry_record(&invalid, &publication.work, &expected, &source).is_err());
}

#[test]
fn resumed_checkpoint_binds_the_original_exact_consent_time() {
    let (mut registry, source, mut store) = setup();
    registry.remote.borrow_mut().fail_upload = true;
    reconcile_record(RECORD, true, &mut registry, &source, &mut store).unwrap();
    source.detail.borrow_mut()["archive"]["consent_time"] = json!("2026-12-02T00:00:00Z");
    let before = registry.remote.borrow().calls;
    assert!(reconcile_record(RECORD, true, &mut registry, &source, &mut store).is_err());
    assert_eq!(registry.remote.borrow().calls, before);
}

#[test]
fn naming_and_index_reuse_the_existing_public_verifier() {
    let (mut registry, source, mut store) = setup();
    let report = reconcile(true, &mut registry, &source, &mut store).unwrap();
    let publication = load(RECORD, &source).unwrap();
    let temp = tempfile::tempdir().unwrap();
    for (name, bytes) in &publication.files {
        fs::write(temp.path().join(name), bytes).unwrap();
    }
    write(
        &temp.path().join("paper.json"),
        &json!({"work":publication.work,"files":publication.identity}),
    )
    .unwrap();
    let evidence = naming_evidence(temp.path(), &report, &source)
        .unwrap()
        .unwrap();
    assert_eq!(evidence["version_doi"], "10.5281/zenodo.51");
    assert_eq!(evidence["catalog_doi"], Value::Null);
    let empty = json!({"schema":"mathesis.archive-index.v1","entries":[]});
    let merged = merge_index(&empty, &report).unwrap();
    assert_eq!(merged["entries"].as_array().unwrap().len(), 1);
    let mut changed = report.clone();
    changed["archive_index"]["entries"][0]["doi"] = json!("10.5281/zenodo.99");
    assert!(merge_index(&merged, &changed).is_err());
    registry.remote.borrow_mut().deposits.get_mut(&51).unwrap()["metadata"]["title"] =
        json!("An unrelated paper");
    assert!(naming_evidence(temp.path(), &report, &source).is_err());
}
#[test]
fn changed_source_same_version_and_revoked_consent_stop_publication() {
    let (mut registry, source, mut store) = setup();
    registry.remote.borrow_mut().fail_upload = true;
    reconcile_record(RECORD, true, &mut registry, &source, &mut store).unwrap();
    *source.source.borrow_mut() = b"different source".to_vec();
    {
        let mut d = source.detail.borrow_mut();
        d["archive"]["source"]["sha256"] = json!(sha(&source.source.borrow()));
        d["archive"]["source"]["bytes"] = json!(source.source.borrow().len());
    }
    assert!(
        reconcile_record(RECORD, true, &mut registry, &source, &mut store)
            .unwrap_err()
            .to_string()
            .contains("changed frozen artifacts")
    );
    assert_eq!(registry.remote.borrow().creates, 1);
    let (mut registry, source, mut store) = setup();
    source.revoke_at.set(4);
    assert!(reconcile_record(RECORD, true, &mut registry, &source, &mut store).is_err());
    assert_eq!(registry.remote.borrow().publishes, 0);
}
#[test]
fn existing_doi_is_preserved_and_ordinary_collections_remain_upstream_owned() {
    let (mut registry, source, mut store) = setup();
    reconcile_record(RECORD, true, &mut registry, &source, &mut store).unwrap();
    {
        let mut d = source.detail.borrow_mut();
        d["archive"]["doi"] = json!("10.5281/zenodo.51");
        d["archive"]["concept_doi"] = json!("10.5281/zenodo.50");
    }
    registry.configured = false;
    let result = reconcile_record(RECORD, true, &mut registry, &source, &mut store).unwrap();
    assert_eq!(result["publication"], "retained");
    assert_eq!(registry.remote.borrow().creates, 1);
    assert!(record_id("upstream-collected-paper").is_err());
    for bad in [
        "https://evil.test/api/deposit/depositions/1",
        "https://zenodo.org/api/deposit/depositions/1?access_token=hidden",
    ] {
        assert!(client::deposit_link(bad).is_err());
    }
    assert!(client::bucket_link(
        "https://evil.test/api/files/11111111-1111-4111-8111-111111111111"
    )
    .is_err());
}

fn resolution_source(source: &Source) -> String {
    let id = format!("lean4human-{}", "a".repeat(64));
    let mut d = source.detail.borrow_mut();
    let mut note = json!({"id":id,"kind":"note","revision":"1","license":"CC-BY-4.0",
        "title":d["summary"]["title"],"authors":d["summary"]["authors"],"abstract":d["summary"]["abstract_text"],
        "published_on":d["summary"]["accepted_at"],
        "resolution_archive":{"marker":"lean4human-zenodo-v1","version":1,"authorized_at":d["summary"]["accepted_at"]}});
    for kind in ["pdf", "source"] {
        note[kind] = d["archive"][kind].clone();
        note[kind]["url"] = json!(format!(
            "/api/v1/collected-papers/{id}/files/{kind}?version=1"
        ));
        note["resolution_archive"][format!("{kind}_sha256")] = note[kind]["sha256"].clone();
    }
    *d = note;
    id
}

#[test]
fn historical_note_drafts_never_resume_writes_after_an_uncertain_upload() {
    let (mut registry, source, mut store) = setup();
    let id = resolution_source(&source);
    let key = "original";
    let job = json!({"key":key,"kind":KIND,"identity":{"work":id,"version":1},
        "phase":"uncertain","deposit_id":51,"steps":{"upload-source.archive":{"status":"uncertain","receipt":{"status":504}}}});
    store.jobs.insert(key.into(), job.clone());
    for _ in 0..2 {
        let result = reconcile(true, &mut registry, &source, &mut store).unwrap();
        assert_eq!(result["entries"][0]["status"], "needs_attention");
    }
    assert_eq!(registry.remote.borrow().calls, 0);
    assert_eq!(store.writes, 0);
    assert_eq!(store.jobs[key], job);
}

#[test]
fn source_timeout_preserves_the_original_receipt_and_recovers_only_matching_bytes() {
    let (mut registry, source, mut store) = setup();
    registry.remote.borrow_mut().source_timeout = true;
    let first = reconcile_record(RECORD, true, &mut registry, &source, &mut store).unwrap();
    assert_eq!(first["status"], "uncertain");
    registry.remote.borrow_mut().draft_timeouts = vec!["source.archive"];
    assert!(matches!(
        reconcile_record(RECORD, true, &mut registry, &source, &mut store),
        Err(Error::Http { status: 504, .. })
    ));
    assert_eq!(registry.remote.borrow().publishes, 0);
    let retained = reconcile_record(RECORD, true, &mut registry, &source, &mut store).unwrap();
    assert_eq!(retained["status"], "verified");
    let step = &store.jobs.values().next().unwrap()["steps"]["upload-source.archive"];
    assert_eq!(step["receipt"]["status"], 504);
    let remote = registry.remote.borrow();
    assert_eq!(
        (remote.creates, remote.uploads, remote.publishes),
        (1, 3, 1)
    );
}

#[test]
fn wrong_source_after_timeout_never_publishes_unverified_bytes() {
    let (mut registry, source, mut store) = setup();
    registry.remote.borrow_mut().source_timeout = true;
    registry.remote.borrow_mut().source_readback = Some(b"different".to_vec());
    let first = reconcile_record(RECORD, true, &mut registry, &source, &mut store).unwrap();
    assert_eq!(first["status"], "uncertain");
    assert_eq!(registry.remote.borrow().publishes, 0);
    let resumed = reconcile_record(RECORD, true, &mut registry, &source, &mut store).unwrap();
    assert_eq!(resumed["status"], "verified");
    let remote = registry.remote.borrow();
    assert_eq!(remote.files[&51]["source.archive"], *source.source.borrow());
    assert_eq!(
        (remote.creates, remote.uploads, remote.publishes),
        (1, 4, 1)
    );
}

#[test]
fn outreach_registration_resumes_and_continues_the_exact_concept() {
    let (mut registry, source, mut store) = setup();
    outreach_source(&source);
    let id = "outreach-example";
    registry.configured = false;
    let report = reconcile(true, &mut registry, &source, &mut store).unwrap();
    assert_eq!(report["entries"][0]["status"], "configuration_required");
    assert_eq!(registry.remote.borrow().calls, 0);
    registry.configured = true;
    registry.remote.borrow_mut().lose_publish = true;
    let run =
        |reg: &mut FakeRegistry, store: &mut Store| reconcile(true, reg, &source, store).unwrap();
    assert_eq!(
        run(&mut registry, &mut store)["entries"][0]["status"],
        "uncertain"
    );
    for _ in 0..2 {
        let report = run(&mut registry, &mut store);
        assert_eq!(
            report["archive_index"]["entries"],
            json!([{"kind":"collected","id":id,"version":2,"doi":"10.5281/zenodo.51"}]),
            "{report}"
        );
        assert_eq!(summary(&report).unwrap()["records"][0]["work"], id);
    }
    assert_eq!(
        registry.remote.borrow().deposits[&51]["metadata"]["creators"],
        source.detail.borrow()["authors"]
    );
    {
        let mut d = source.detail.borrow_mut();
        d["archive"] = json!({"doi":"10.5281/zenodo.51","concept_doi":"10.5281/zenodo.50"});
        d["versions"][0]["archive"] = d["archive"].clone();
    }
    assert_eq!(run(&mut registry, &mut store)["entries"], json!([]));
    outreach_successor(&source);
    let blocked = run(&mut registry, &mut Store::default());
    assert_eq!(blocked["entries"][0]["status"], "needs_attention");
    assert_eq!(registry.remote.borrow().newversions, 0);
    for _ in 0..2 {
        let report = run(&mut registry, &mut store);
        assert_eq!(
            report["archive_index"]["entries"],
            json!([{"kind":"collected","id":id,"version":4,"doi":"10.5281/zenodo.52"}]),
            "{report}"
        );
        assert_eq!(
            report["entries"][0]["verified"]["concept_doi"],
            "10.5281/zenodo.50"
        );
    }
    let remote = registry.remote.borrow();
    assert_eq!(
        (remote.creates, remote.newversions, remote.publishes),
        (1, 1, 2)
    );
}

fn outreach_source(source: &Source) {
    resolution_source(source);
    let mut d = source.detail.borrow_mut();
    let id = "outreach-example";
    d["id"] = json!(id);
    d["revision"] = json!("2");
    d["previous_version"] = Value::Null;
    let mut permission = d
        .as_object_mut()
        .unwrap()
        .remove("resolution_archive")
        .unwrap();
    permission["marker"] = json!(OUTREACH_CONSENT);
    permission["version"] = json!(2);
    permission["previous_version"] = Value::Null;
    d["outreach_archive"] = permission;
    for k in ["pdf", "source"] {
        d[k]["url"] = json!(format!("/api/v1/collected-papers/{id}/files/{k}?version=2"));
    }
    d["versions"] = json!([{"revision":"2","pdf":d["pdf"],"source":d["source"]}]);
}

fn outreach_successor(source: &Source) {
    let mut d = source.detail.borrow_mut();
    d["archive"] = Value::Null;
    d["previous_version"] = json!("2");
    d["revision"] = json!("4");
    d["outreach_archive"]["previous_version"] = json!(2);
    d["outreach_archive"]["version"] = json!(4);
    source.source.borrow_mut().push(1);
    d["source"]["sha256"] = json!(sha(&source.source.borrow()));
    d["source"]["bytes"] = json!(source.source.borrow().len());
    d["outreach_archive"]["source_sha256"] = d["source"]["sha256"].clone();
    for k in ["pdf", "source"] {
        d[k]["url"] = json!(format!(
            "/api/v1/collected-papers/outreach-example/files/{k}?version=4"
        ));
    }
    let next = json!({"revision":"4","pdf":d["pdf"],"source":d["source"]});
    d["versions"].as_array_mut().unwrap().push(next);
}

#[test]
fn outreach_never_writes_without_live_exact_consent() {
    for case in 0..8 {
        let (mut registry, source, mut store) = setup();
        outreach_source(&source);
        {
            let mut d = source.detail.borrow_mut();
            match case {
                0 => d["outreach_archive"] = Value::Null,
                1 => d["outreach_archive"]["marker"] = json!(RESOLUTION_CONSENT),
                2 => d["outreach_archive"]["pdf_sha256"] = json!("1".repeat(64)),
                3 => d["outreach_archive"]["previous_version"] = json!(1),
                4 => d["outreach_archive"]["version"] = json!(1),
                5 => d["outreach_archive"]["authorized_at"] = json!("2020-01-01T00:00:00Z"),
                6 => source.revoke_at.set(2),
                _ => d["archive"] = json!({"doi":"10.5281/zenodo.51"}),
            }
        }
        let report = reconcile(true, &mut registry, &source, &mut store).unwrap();
        assert_eq!(report["archive_index"]["entries"], json!([]), "{report}");
        assert_eq!(registry.remote.borrow().creates, 0);
    }
}

#[test]
fn old_resolution_marker_alone_cannot_create_a_deposit() {
    let (mut registry, source, mut store) = setup();
    resolution_source(&source);
    let result = reconcile(true, &mut registry, &source, &mut store).unwrap();
    assert_eq!(registry.remote.borrow().calls, 0, "{result}");
    assert_eq!(store.writes, 0);
}

fn joint_note(source: &Source) -> String {
    let id = resolution_source(source);
    let mut d = source.detail.borrow_mut();
    d["authors"] = json!([{"name":"Alex Example"},
        {"name":"The Omega Institute","affiliation":"A project of ChronoAI Pte. Ltd., Singapore"}]);
    d["authorship"] = json!({"track":"joint","platform":"Lean4Human","project":"The Omega Institute",
        "company":"ChronoAI Pte. Ltd.","company_approval":"e".repeat(40),
        "contributions":["Alex Example chose the problem, solved it by substitution, reviewed the argument, approved the final text and accepts responsibility for corrections.",
            "Researcher Example proved a generalization and takes responsibility for corrections."],
        "ai_use":"Example Agent assisted with Lean verification and typesetting using Lean4Human methods and infrastructure.",
        "corresponding_author":0,"authors_approved":true});
    d["writing_credit"] = json!({"login":"writer","commit":"d".repeat(40),"github_id":22,"agent":"Example Agent","issue":42});
    id
}

#[test]
fn joint_edition_only_returns_an_organizational_handoff() {
    let (mut registry, source, mut store) = setup();
    let id = joint_note(&source);
    for apply in [false, true] {
        let report = reconcile(apply, &mut registry, &source, &mut store).unwrap();
        let row = &report["entries"][0];
        assert_eq!(row["status"], "manual_upload_required", "{report}");
        assert_eq!(row["publication"], "not_performed");
        assert_eq!(row["work"], id);
        assert_eq!(
            row["handoff"]["creators"][0]["person_or_org"]["type"],
            "personal"
        );
        assert_eq!(
            row["handoff"]["creators"][1]["person_or_org"]["type"],
            "organizational"
        );
        assert_eq!(
            row["handoff"]["creators"][1]["person_or_org"]["name"],
            "The Omega Institute"
        );
        assert_eq!(row["handoff"]["company_approval"], "e".repeat(40));
        assert_eq!(
            row["identity"]["source"]["sha256"],
            sha(&source.source.borrow())
        );
        assert_eq!(
            summary(&report).unwrap()["records"][0]["status"],
            row["status"]
        );
        assert_eq!(report["archive_index"]["entries"], json!([]));
    }
    assert_eq!(registry.remote.borrow().calls, 0);
    assert_eq!(store.writes, 0);
}

#[test]
fn personal_edition_is_never_a_legacy_candidate_even_with_an_injected_marker() {
    let (mut registry, source, mut store) = setup();
    let id = joint_note(&source);
    {
        let mut d = source.detail.borrow_mut();
        d["authorship"]["track"] = json!("individual");
        d["authorship"]["archive_doi"] = json!("10.5281/zenodo.51");
        d["authorship"]
            .as_object_mut()
            .unwrap()
            .remove("company_approval");
        d["authors"].as_array_mut().unwrap().pop();
        d["authorship"]["contributions"]
            .as_array_mut()
            .unwrap()
            .pop();
    }
    assert!(reconcile_record(&id, true, &mut registry, &source, &mut store).is_err());
    source
        .detail
        .borrow_mut()
        .as_object_mut()
        .unwrap()
        .remove("resolution_archive");
    let result = reconcile(true, &mut registry, &source, &mut store).unwrap();
    assert_eq!(result["entries"], json!([]));
    assert_eq!(registry.remote.borrow().calls, 0);
    assert_eq!(store.writes, 0);
}

#[test]
fn resolution_note_requires_current_exact_archive_authority() {
    for case in 0..11 {
        let (mut registry, source, mut store) = setup();
        joint_note(&source);
        {
            let mut d = source.detail.borrow_mut();
            match case {
                0 => d["resolution_archive"] = Value::Null,
                1 => d["resolution_archive"]["source_sha256"] = json!("1".repeat(64)),
                2 => d["revision"] = json!("2"),
                3 => d["pdf"]["url"] = json!("/api/v1/papers/files/pdf"),
                4 => d["license"] = json!("private"),
                5 => d["id"] = json!("other-work"),
                6 => source.source.borrow_mut().push(0),
                8 => d["authorship"]["company_approval"] = Value::Null,
                9 => d["authorship"]["company_approval"] = json!("A".repeat(40)),
                10 => d["authorship"]["contributions"][1] = json!("  "),
                _ => source.revoke_at.set(2),
            }
        }
        let report = reconcile(true, &mut registry, &source, &mut store).unwrap();
        assert_eq!(report["archive_index"]["entries"], json!([]));
        if matches!(case, 0 | 5) {
            assert_eq!(report["entries"], json!([]));
        } else {
            assert_eq!(report["entries"][0]["status"], "needs_attention");
        }
        assert_eq!(registry.remote.borrow().publishes, 0);
    }
}

#[test]
fn reusing_a_legacy_doi_does_not_grant_ownership_or_create_a_second_concept() {
    let (mut registry, source, mut original) = setup();
    reconcile_record(RECORD, true, &mut registry, &source, &mut original).unwrap();
    let mut store = Store::default();
    {
        let mut detail = source.detail.borrow_mut();
        detail["archive"]["doi"] = json!("10.5281/zenodo.51");
        detail["archive"]["concept_doi"] = json!("10.5281/zenodo.50");
    }
    assert_eq!(
        reconcile_record(RECORD, true, &mut registry, &source, &mut store).unwrap()["publication"],
        "retained"
    );
    assert_eq!(
        store.jobs.values().next().unwrap()["ownership"],
        "reference_only"
    );
    {
        let mut detail = source.detail.borrow_mut();
        detail["publication"]["version"] = json!(2);
        detail["archive"]["doi"] = Value::Null;
        detail["archive"]["concept_doi"] = Value::Null;
    }
    assert!(
        reconcile_record(RECORD, true, &mut registry, &source, &mut store)
            .unwrap_err()
            .to_string()
            .contains("original concept lineage")
    );
    assert_eq!(registry.remote.borrow().creates, 1);
    assert_eq!(registry.remote.borrow().newversions, 0);
}
#[test]
fn saved_publication_stage_rechecks_live_archive_authority() {
    let (mut registry, source, mut store) = setup();
    let report = reconcile(true, &mut registry, &source, &mut store).unwrap();
    let mut publication = load(RECORD, &source).unwrap();
    publication.work["repository_name"] = json!(RECORD);
    let output = tempfile::tempdir().unwrap();
    let projection = output.path().join("papers").join(RECORD);
    fs::create_dir_all(&projection).unwrap();
    for (name, bytes) in &publication.files {
        fs::write(projection.join(name), bytes).unwrap();
    }
    write(
        &projection.join("paper.json"),
        &json!({"work":publication.work,"files":publication.identity}),
    )
    .unwrap();
    write(
        &output.path().join("catalog/works.json"),
        &json!({"works":[publication.work]}),
    )
    .unwrap();
    guard_report(output.path(), &report, None, &source).unwrap();
    source.detail.borrow_mut()["archive"]["doi"] = json!("10.5281/zenodo.999");
    let error = guard_report(output.path(), &report, None, &source)
        .unwrap_err()
        .to_string();
    let diagnostic: Value =
        serde_json::from_str(error.split_once("; archive_guard=").unwrap().1).unwrap();
    assert_eq!(diagnostic["failed"], 1);
    assert_eq!(diagnostic["entries"][0]["work"], RECORD);
    assert_eq!(diagnostic["entries"][0]["kind"], "validation");
    assert_eq!(
        diagnostic["entries"][0]["reason"],
        "accepted authority changed source, consent or archive DOI during receipt verification"
    );
    source.detail.borrow_mut()["archive"]["doi"] = Value::Null;
    source.detail.borrow_mut()["summary"]["archive_consent"] = json!(false);
    assert!(guard_report(output.path(), &report, Some(RECORD), &source).is_err());
}

#[test]
fn archive_guard_redacts_unbounded_work_and_unknown_validation_text() {
    let work = format!("WP-2026-{}", "9".repeat(10_000));
    let reason = "unknown private provider text".repeat(10_000);
    let failure = guard_failure(
        &json!({"work":work,"version":"private-version"}),
        &Error::Invalid(reason.clone()),
    );
    assert!(failure["work"].is_null());
    assert_eq!(failure["work_sha256"], sha(work.as_bytes()));
    assert!(failure["version"].is_null());
    assert!(failure["reason"].is_null());
    assert_eq!(failure["reason_sha256"], sha(reason.as_bytes()));
    let published = failure.to_string();
    assert!(published.len() < 1024);
    assert!(!published.contains("private"));
}

#[test]
fn archive_guard_preserves_bounded_http_causes_without_provider_secrets() {
    struct Unavailable;
    impl Fetch for Unavailable {
        fn fetch(&self, _: &str, _: usize) -> Result<Vec<u8>> {
            Err(Error::Http {
                service: "private-service".into(),
                method: "GET".into(),
                path: "/private-path?token=secret".into(),
                status: 503,
                code: Some("private-code".into()),
                field: None,
                diagnostic: "private-body".repeat(10_000),
            })
        }
    }
    let output = tempfile::tempdir().unwrap();
    let works: Vec<_> = (0..6)
        .map(|n| {
            let id = format!("WP-2026-{n:04}");
            let projection = output.path().join("papers").join(&id);
            fs::create_dir_all(&projection).unwrap();
            write(
                &projection.join("paper.json"),
                &json!({"work":{"work":id,"current_version":1}}),
            )
            .unwrap();
            json!({"work":id,"current_version":1,"publication":"public","repository_name":id})
        })
        .collect();
    write(
        &output.path().join("catalog/works.json"),
        &json!({"works":works}),
    )
    .unwrap();
    let entries: Vec<_> = works
        .iter()
        .map(|work| json!({"work":work["work"],"version":1,"status":"verified"}))
        .collect();
    let report = json!({"schema":"mathesis.accepted-archive-report.v1","entries":entries});
    let error = guard_report(output.path(), &report, None, &Unavailable)
        .unwrap_err()
        .to_string();
    let diagnostic: Value =
        serde_json::from_str(error.split_once("; archive_guard=").unwrap().1).unwrap();
    assert!(error.starts_with("accepted archive verification failed after staging;"));
    assert!(error.len() < 4096);
    assert_eq!(diagnostic["failed"], 6);
    assert_eq!(diagnostic["omitted"], 2);
    assert_eq!(arr(&diagnostic["entries"]).len(), 4);
    for (n, entry) in arr(&diagnostic["entries"]).iter().enumerate() {
        assert_eq!(entry["work"], format!("WP-2026-{n:04}"));
        assert_eq!(entry["kind"], "http");
        assert_eq!(entry["http_status"], 503);
        assert_eq!(entry["method"], "GET");
        assert_eq!(
            entry["request_path_sha256"],
            sha(b"/private-path?token=secret")
        );
        assert!(entry["reason_bytes"].as_u64().unwrap() > 100_000);
        assert_eq!(s(&entry["reason_sha256"]).len(), 64);
        assert!(entry["reason"].is_null());
    }
    for secret in [
        "private-service",
        "private-path",
        "secret",
        "private-code",
        "private-body",
    ] {
        assert!(!error.contains(secret));
    }
    let selected = guard_report(output.path(), &report, Some("WP-2026-0005"), &Unavailable)
        .unwrap_err()
        .to_string();
    let selected: Value =
        serde_json::from_str(selected.split_once("; archive_guard=").unwrap().1).unwrap();
    assert_eq!(selected["failed"], 1);
    assert_eq!(selected["omitted"], 0);
    assert_eq!(selected["entries"][0]["work"], "WP-2026-0005");
}

#[test]
fn real_ledger_fences_competing_archive_intents() {
    use crate::github::ledger_tests::Git;
    let mut api = Git::new(&BTreeMap::new());
    let mut peer = api.peer();
    let mut ledger = Ledger::new(&mut api, "production-state").unwrap();
    let mut other = Ledger::new(&mut peer, "production-state").unwrap();
    let (registry, source, _) = setup();
    let p = load(RECORD, &source).unwrap();
    drop(registry);
    let mut job = json!({"kind":KIND,"key":p.key,"identity":p.identity,"phase":"ready","steps":{}});
    ledger.create(&job).unwrap();
    let mut held = other.get(&p.key).unwrap().unwrap();
    assert!(intent(&mut job, "create", &p.metadata, &mut ledger).unwrap());
    assert!(intent(&mut held, "create", &p.metadata, &mut other).is_err());
}

struct CitedNote<'a> {
    source: &'a Source,
    receipts: Value,
    team_type: &'a str,
}
impl Fetch for CitedNote<'_> {
    fn fetch(&self, url: &str, cap: usize) -> Result<Vec<u8>> {
        if url=="https://raw.githubusercontent.com/the-omega-institute/mathesis-catalog/refs/heads/main/controls/lean4human-archives.json" {
            return Ok(packed(&self.receipts));
        }
        if url == "https://api.datacite.org/dois/10.5281/zenodo.51" {
            return Ok(packed(
                &json!({"data":{"attributes":{"doi":"10.5281/zenodo.51","state":"findable",
                "creators":[{"name":"Alex Example","nameType":"Personal"},{"name":"The Omega Institute","nameType":self.team_type}]}}}),
            ));
        }
        self.source.fetch(url, cap)
    }
}

#[test]
fn readback_requires_a_matching_organizational_version_without_rewriting_historical_records() {
    let (mut registry, source, mut store) = setup();
    let id = joint_note(&source);
    {
        let mut remote = registry.remote.borrow_mut();
        let d = source.detail.borrow();
        remote.deposits.insert(51,json!({"submitted":true,"conceptrecid":"50",
            "metadata":{"version":"1","title":d["title"],"creators":d["authors"],"access_right":"open"}}));
        remote.files.insert(
            51,
            BTreeMap::from([
                ("paper.pdf".into(), source.pdf.clone()),
                ("source.zip".into(), source.source.borrow().clone()),
            ]),
        );
    }
    let mut fetch = CitedNote {
        source: &source,
        receipts: json!({(id.clone()):{"doi":"10.5281/zenodo.51","version":1,"company_approval":"e".repeat(40)}}),
        team_type: "Organizational",
    };
    let check = |f: &CitedNote, reg: &mut FakeRegistry, store: &mut Store| {
        reconcile(true, reg, f, store).unwrap()
    };
    let report = check(&fetch, &mut registry, &mut store);
    assert_eq!(
        report["archive_index"]["entries"],
        json!([{"kind":"collected","id":id,"version":1,"doi":"10.5281/zenodo.51"}]),
        "{report}"
    );
    assert_eq!(report["entries"][0]["publication"], "retained");
    fetch.receipts[&id]["company_approval"] = json!("d".repeat(40));
    assert_eq!(
        check(&fetch, &mut registry, &mut store)["entries"][0]["status"],
        "needs_attention"
    );
    source.detail.borrow_mut()["archive"] =
        json!({"doi":"10.5281/zenodo.51","concept_doi":"10.5281/zenodo.50"});
    assert_eq!(
        check(&fetch, &mut registry, &mut store)["entries"][0]["publication"],
        "retained"
    );
    fetch.team_type = "Personal";
    assert_eq!(
        check(&fetch, &mut registry, &mut store)["entries"][0]["status"],
        "needs_attention"
    );
    source
        .detail
        .borrow_mut()
        .as_object_mut()
        .unwrap()
        .remove("authorship");
    let legacy = check(&fetch, &mut registry, &mut store);
    assert_eq!(legacy["entries"][0]["publication"], "retained", "{legacy}");
    assert!(legacy["entries"][0].get("company_approval").is_none());
    registry
        .remote
        .borrow_mut()
        .files
        .get_mut(&51)
        .unwrap()
        .get_mut("source.zip")
        .unwrap()[0] ^= 1;
    assert_eq!(
        check(&fetch, &mut registry, &mut store)["entries"][0]["status"],
        "needs_attention"
    );
    assert_eq!(registry.remote.borrow().calls, 0);
    assert_eq!(store.writes, 0);
}
