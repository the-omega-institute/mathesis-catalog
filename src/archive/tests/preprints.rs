use super::*;
use crate::archive::preprints as producer;

const RELEASE: &str = "22222222-2222-4222-8222-222222222222";
struct PublicSource {
    fixture: RefCell<Value>,
    registry: Source,
    reads: Cell<usize>,
    revoke_at: Cell<usize>,
}
fn setup_preprint() -> (FakeRegistry, PublicSource, Store) {
    let (registry, source, store) = setup();
    let fixture = serde_json::from_str(include_str!(
        "../../../tests/fixtures/preprint-archive-input.json"
    ))
    .unwrap();
    (
        registry,
        PublicSource {
            fixture: RefCell::new(fixture),
            registry: source,
            reads: Cell::new(0),
            revoke_at: Cell::new(usize::MAX),
        },
        store,
    )
}
impl Fetch for PublicSource {
    fn fetch(&self, url: &str, cap: usize) -> Result<Vec<u8>> {
        if url.starts_with("https://zenodo.org/") {
            return self.registry.fetch(url, cap);
        }
        let fixture = self.fixture.borrow();
        let id = s(&fixture["release"]["id"]);
        if url.starts_with(&format!("{APP}/api/v1/preprints?")) {
            return Ok(packed(
                &json!({"items":[fixture["release"]],"next_before":null}),
            ));
        }
        if url == format!("{APP}/api/v1/preprints/{id}/archive") {
            let n = self.reads.get() + 1;
            self.reads.set(n);
            return Ok(packed(if n >= self.revoke_at.get() {
                &Value::Null
            } else {
                &fixture["input"]
            }));
        }
        if url == format!("{APP}/api/v1/preprints/{id}") {
            return Ok(packed(&fixture["release"]));
        }
        if url == format!("{APP}/api/v1/preprints/{id}/source.md") {
            return Ok(s(&fixture["manuscript"]).as_bytes().to_vec());
        }
        let media = &fixture["input"]["media"][0];
        if url == format!("{APP}{}", s(&media["file"]["url"])) {
            return Ok(s(&fixture["media"]).as_bytes().to_vec());
        }
        panic!("unexpected public source route {url}");
    }
}
fn release(source: &PublicSource) -> String {
    s(&source.fixture.borrow()["release"]["id"]).into()
}
fn run(registry: &mut FakeRegistry, source: &PublicSource, store: &mut Store) -> Value {
    producer::reconcile_release(&release(source), true, registry, source, store).unwrap()
}
fn resign(f: &mut Value) {
    let mut manifest = f["release"].clone();
    manifest.as_object_mut().unwrap().remove("id");
    manifest.as_object_mut().unwrap().remove("digest");
    manifest["schema"] = json!("mathesis.preprint.v1");
    let digest = compact_digest(&manifest);
    f["release"]["digest"] = json!(digest);
    f["input"]["release"]["sha256"] = json!(digest);
    f["input"]["consent"]["release_sha256"] = json!(digest);
    let mut package = f["input"].clone();
    for k in ["consent", "doi", "concept_doi"] {
        package.as_object_mut().unwrap().remove(k);
    }
    f["input"]["consent"]["package_sha256"] = json!(compact_digest(&package));
}
fn edition(source: &PublicSource) {
    let mut f = source.fixture.borrow_mut();
    let next = "44444444-4444-4444-8444-444444444444";
    f["release"]["id"] = json!(next);
    f["release"]["version"] = json!(2);
    f["input"]["release"]["id"] = json!(next);
    f["input"]["release"]["version"] = json!(2);
    f["input"]["manuscript"]["url"] = json!(format!("/api/v1/preprints/{next}/source.md"));
    f["input"]["media"][0]["file"]["url"] = json!(format!(
        "/api/v1/preprints/{next}/resources/33333333-3333-4333-8333-333333333333/1/file"
    ));
    resign(&mut f);
}

#[test]
fn exact_publication_and_retry_preserve_bytes_rights_and_original_credits() {
    let (mut registry, source, mut store) = setup_preprint();
    let report = producer::reconcile(true, &mut registry, &source, &mut store).unwrap();
    assert_eq!(report["entries"][0]["status"], "verified");
    let index = producer::verified_index(&report, &source).unwrap();
    assert_eq!(index["entries"][0]["id"], RELEASE);
    assert_eq!(index["entries"][0]["doi"], "10.5281/zenodo.51");
    assert_eq!(
        run(&mut registry, &source, &mut store)["status"],
        "verified"
    );
    let remote = registry.remote.borrow();
    assert_eq!((remote.creates, remote.publishes), (1, 1));
    assert_eq!(
        remote.files[&51]["source.md"],
        s(&source.fixture.borrow()["manuscript"]).as_bytes()
    );
    let manifest: Value = serde_json::from_slice(&remote.files[&51]["release.json"]).unwrap();
    assert_eq!(manifest["source_revision"], 3);
    assert_eq!(manifest["resources"][0]["creator"], "original-contributor");
    assert_eq!(manifest["resources"][0]["rights"], "owned");
    assert_eq!(store.jobs.values().next().unwrap()["kind"], producer::KIND);
}
#[test]
fn absent_consent_notes_bad_rights_mixed_licenses_and_changed_bytes_never_write() {
    for case in 0..8 {
        let (mut registry, source, mut store) = setup_preprint();
        {
            let mut f = source.fixture.borrow_mut();
            match case {
                0 => f["input"] = Value::Null,
                1 => {
                    f["input"].as_object_mut().unwrap().remove("consent");
                }
                2 => f["input"]["kind"] = json!("note"),
                3 => f["release"]["resources"][0]["rights"] = json!("reference_only"),
                4 => f["input"]["media"][0]["file"]["license"] = json!("MIT"),
                5 => f["manuscript"] = json!("changed bytes"),
                6 => f["input"]["media"] = json!([]),
                _ => f["input"]["manuscript"]["url"] = json!("/api/v1/projects/private/files"),
            }
            if (2..=4).contains(&case) || case >= 6 {
                resign(&mut f);
            }
        }
        let result = producer::reconcile_release(RELEASE, true, &mut registry, &source, &mut store);
        if case == 0 {
            assert_eq!(result.unwrap()["status"], "not_eligible");
        } else {
            assert!(result.is_err(), "case {case}");
        }
        assert!(store.jobs.is_empty());
        assert_eq!(registry.remote.borrow().calls, 0);
    }
}
#[test]
fn dry_run_missing_credential_and_revoked_consent_have_no_public_effects() {
    let (mut registry, source, mut store) = setup_preprint();
    assert_eq!(
        producer::reconcile_release(RELEASE, false, &mut registry, &source, &mut store).unwrap()
            ["status"],
        "planned"
    );
    registry.configured = false;
    assert_eq!(
        run(&mut registry, &source, &mut store)["status"],
        "configuration_required"
    );
    assert_eq!(store.writes, 0);
    assert_eq!(registry.remote.borrow().calls, 0);
    registry.configured = true;
    source.revoke_at.set(source.reads.get() + 3);
    assert!(
        producer::reconcile_release(RELEASE, true, &mut registry, &source, &mut store).is_err()
    );
    assert_eq!(registry.remote.borrow().creates, 0);
}
#[test]
fn lost_create_and_publish_recover_only_original_identity_and_receipts() {
    for publish in [false, true] {
        let (mut registry, source, mut store) = setup_preprint();
        if publish {
            registry.remote.borrow_mut().lose_publish = true;
        } else {
            registry.remote.borrow_mut().lose_create = true;
        }
        assert_eq!(
            run(&mut registry, &source, &mut store)["status"],
            "uncertain"
        );
        let original = store.jobs.values().next().unwrap().clone();
        assert_eq!(
            run(&mut registry, &source, &mut store)["status"],
            "verified"
        );
        let settled = store.jobs.values().next().unwrap();
        assert_eq!(settled["identity"], original["identity"]);
        assert_eq!(settled["metadata"], original["metadata"]);
        let remote = registry.remote.borrow();
        assert_eq!((remote.creates, remote.publishes), (1, 1));
    }
}
#[test]
fn unknown_invisible_create_never_creates_another_concept() {
    let (mut registry, source, mut store) = setup_preprint();
    registry.remote.borrow_mut().lose_create = true;
    assert_eq!(
        run(&mut registry, &source, &mut store)["status"],
        "uncertain"
    );
    registry.remote.borrow_mut().hide_created = true;
    for _ in 0..3 {
        assert_eq!(
            run(&mut registry, &source, &mut store)["status"],
            "uncertain"
        );
    }
    assert_eq!(registry.remote.borrow().creates, 1);
    edition(&source);
    assert!(producer::reconcile_release(
        &release(&source),
        true,
        &mut registry,
        &source,
        &mut store
    )
    .is_err());
    assert_eq!(registry.remote.borrow().newversions, 0);
}
#[test]
fn new_version_reuses_owned_concept_and_lost_response_never_consumes_manual_draft() {
    for lose in [false, true] {
        let (mut registry, source, mut store) = setup_preprint();
        let first = run(&mut registry, &source, &mut store);
        assert_eq!(first["status"], "verified");
        let old_files = registry.remote.borrow().files[&51].clone();
        edition(&source);
        registry.remote.borrow_mut().lose_newversion = lose;
        let second = run(&mut registry, &source, &mut store);
        if lose {
            assert_eq!(second["status"], "uncertain");
            let uploads = registry.remote.borrow().uploads;
            for _ in 0..2 {
                assert_eq!(
                    run(&mut registry, &source, &mut store)["status"],
                    "uncertain"
                );
            }
            assert_eq!(registry.remote.borrow().uploads, uploads);
        } else {
            assert_eq!(
                second["verified"]["concept_doi"],
                first["verified"]["concept_doi"]
            );
            assert_eq!(second["verified"]["doi"], "10.5281/zenodo.52");
        }
        let remote = registry.remote.borrow();
        assert_eq!((remote.creates, remote.newversions), (1, 1));
        assert_eq!(remote.files[&51], old_files);
    }
}
#[test]
fn rejected_request_retries_same_intent_but_reference_only_lineage_cannot_fork() {
    let (mut registry, source, mut store) = setup_preprint();
    registry.remote.borrow_mut().reject_create = true;
    assert_eq!(
        run(&mut registry, &source, &mut store)["status"],
        "retry_required"
    );
    let mut original = store.jobs.values().next().unwrap()["steps"]["create"].clone();
    original.as_object_mut().unwrap().remove("earlier_attempts");
    assert_eq!(
        run(&mut registry, &source, &mut store)["status"],
        "verified"
    );
    assert_eq!(
        store.jobs.values().next().unwrap()["steps"]["create"]["earlier_attempts"][0],
        original
    );
    // A public citation alone cannot stand in for an owned mutation receipt.
    store.jobs.values_mut().next().unwrap()["ownership"] = json!("reference_only");
    edition(&source);
    assert!(producer::reconcile_release(
        &release(&source),
        true,
        &mut registry,
        &source,
        &mut store
    )
    .is_err());
    assert_eq!(registry.remote.borrow().newversions, 0);
}
#[test]
fn original_publish_can_settle_read_only_after_consent_disappears() {
    let (mut registry, source, mut store) = setup_preprint();
    registry.remote.borrow_mut().lose_publish = true;
    assert_eq!(
        run(&mut registry, &source, &mut store)["status"],
        "uncertain"
    );
    source.fixture.borrow_mut()["input"] = Value::Null;
    let calls = registry.remote.borrow().calls;
    let report = producer::reconcile(true, &mut registry, &source, &mut store).unwrap();
    assert_eq!(report["recovered_originals"][0]["status"], "verified");
    assert_eq!(report["entries"][0]["status"], "not_eligible");
    assert_eq!(registry.remote.borrow().calls, calls);
    assert_eq!(
        store.jobs.values().next().unwrap()["read_only_recovery"],
        true
    );
}
#[test]
fn existing_citations_and_frozen_source_cannot_be_replaced() {
    let (mut registry, source, mut store) = setup_preprint();
    let report = producer::reconcile(true, &mut registry, &source, &mut store).unwrap();
    let index = producer::verified_index(&report, &source).unwrap();
    assert_eq!(producer::merge_index(&index, &index).unwrap(), index);
    let mut changed = index.clone();
    changed["entries"][0]["doi"] = json!("10.5281/zenodo.99");
    assert!(producer::merge_index(&index, &changed).is_err());
    let mut f = source.fixture.borrow_mut();
    f["release"]["statement"] = json!("different source under same edition");
    resign(&mut f);
    drop(f);
    assert!(
        producer::reconcile_release(RELEASE, true, &mut registry, &source, &mut store).is_err()
    );
    assert!(producer::verified_index(&report, &source).is_err());
    assert_eq!(registry.remote.borrow().creates, 1);
}

#[test]
fn matching_foreign_deposition_without_original_create_intent_is_read_only() {
    let (mut registry, source, mut store) = setup_preprint();
    let planned =
        producer::reconcile_release(RELEASE, false, &mut registry, &source, &mut store).unwrap();
    // Recover the exact proposed metadata from an intent that never reached the
    // provider, then simulate an unrelated manually created matching draft.
    registry.remote.borrow_mut().reject_create = true;
    assert_eq!(
        run(&mut registry, &source, &mut store)["status"],
        "retry_required"
    );
    let metadata = store.jobs.values().next().unwrap()["metadata"]["metadata"].clone();
    store.jobs.clear();
    registry
        .remote
        .borrow_mut()
        .deposits
        .insert(51, draft(51, 50, metadata));
    let writes = registry.remote.borrow().creates;
    assert!(
        producer::reconcile_release(RELEASE, true, &mut registry, &source, &mut store).is_err()
    );
    assert_eq!(registry.remote.borrow().creates, writes);
    assert_eq!(registry.remote.borrow().uploads, 0);
    assert_eq!(registry.remote.borrow().publishes, 0);
    assert_eq!(store.jobs.values().next().unwrap()["key"], planned["key"]);
}

#[test]
fn public_metadata_and_manifest_tampering_cannot_become_a_doi_sidecar() {
    for case in 0..4 {
        let (mut registry, source, mut store) = setup_preprint();
        let report = producer::reconcile(true, &mut registry, &source, &mut store).unwrap();
        {
            let mut remote = registry.remote.borrow_mut();
            match case {
                0 => {
                    remote.deposits.get_mut(&51).unwrap()["metadata"]["publication_date"] =
                        json!("2020-01-01")
                }
                1 => {
                    remote.deposits.get_mut(&51).unwrap()["metadata"]["creators"][0]["name"] =
                        json!("Wrong author")
                }
                2 => {
                    remote
                        .files
                        .get_mut(&51)
                        .unwrap()
                        .insert("mathesis-archive.json".into(), b"{}".to_vec());
                }
                _ => {
                    remote
                        .files
                        .get_mut(&51)
                        .unwrap()
                        .insert("source.md".into(), b"wrong bytes".to_vec());
                }
            }
        }
        assert!(
            producer::verified_index(&report, &source).is_err(),
            "case {case}"
        );
        assert_eq!(registry.remote.borrow().publishes, 1);
    }
}

#[test]
fn archive_index_joins_the_original_release_in_the_shared_repository_stage() {
    let (mut registry, source, mut store) = setup_preprint();
    let report = producer::reconcile(true, &mut registry, &source, &mut store).unwrap();
    let index = producer::verified_index(&report, &source).unwrap();
    let row = &index["entries"][0];
    let stage = tempfile::tempdir().unwrap();
    let repository = json!({"paper":row["paper"],"repository":format!("paper-{}",s(&row["paper"])),
        "releases":[{"id":row["id"],"version":row["version"],"sha256":row["release_sha256"]}]});
    write(
        &stage.path().join("preprints/index.json"),
        &json!({"repositories":[repository]}),
    )
    .unwrap();
    producer::join_stage(stage.path(), &index).unwrap();
    let mut changed = index.clone();
    changed["entries"][0]["release_sha256"] = json!("f".repeat(64));
    assert!(producer::join_stage(stage.path(), &changed).is_err());
}

#[test]
fn listing_drift_and_transient_public_reads_are_distinct_without_registry_writes() {
    struct FaultSource<'a>(&'a PublicSource, bool);
    impl Fetch for FaultSource<'_> {
        fn fetch(&self, url: &str, cap: usize) -> Result<Vec<u8>> {
            if self.1 && url.ends_with("/archive") {
                return Err(Error::Retryable("temporary public read failure".into()));
            }
            let bytes = self.0.fetch(url, cap)?;
            if !self.1 && url.contains("/preprints?") {
                let mut listing: Value = serde_json::from_slice(&bytes)?;
                listing["items"][0]["version"] = json!(2);
                return Ok(packed(&listing));
            }
            Ok(bytes)
        }
    }
    for transient in [false, true] {
        let (mut registry, source, mut store) = setup_preprint();
        let report = producer::reconcile(
            true,
            &mut registry,
            &FaultSource(&source, transient),
            &mut store,
        )
        .unwrap();
        assert_eq!(
            report["entries"][0]["status"],
            if transient {
                "retry_required"
            } else {
                "needs_attention"
            }
        );
        assert_eq!(
            report["entries"][0]["error_class"],
            if transient {
                "transient_read_failure"
            } else {
                "source_or_archive_binding_failed"
            }
        );
        assert!(store.jobs.is_empty());
        assert_eq!(registry.remote.borrow().calls, 0);
    }
}
