use super::*;

fn mapping(row: &Value, original: &str, replacement: &str) -> Value {
    json!({"identity":row["identity"],"source_sha256":row["source"]["sha256"],
        "target_sha256":row["target"]["sha256"],
        "citation":{"original_sha256":editorial::text_pin(&[original]),
            "replacement":replacement}})
}

fn save(root: &Path, entries: Vec<Value>) {
    write(
        &root.join("lean4human-editorial-text.json"),
        &json!({"schema":"mathesis.lean4human-editorial-text.v1","entries":entries}),
    )
    .unwrap();
}

#[test]
fn citation_rendering_changes_only_the_reference_text_and_rejects_stale_pins() {
    let (dir, rows) = fixtures(2);
    let original_works = read(&dir.path().join("works.json")).unwrap();
    let baseline = fixture_candidate(dir.path(), &rows[0]).unwrap();
    let baseline: Value = serde_json::from_slice(&baseline.request).unwrap();
    let mut works = original_works;
    works["works"][0]["title"] = json!("Equality n=n on natural numbers");
    write(&dir.path().join("works.json"), &works).unwrap();
    let original = "Original Author. Equality n=n on natural numbers (v1).";
    let replacement = "Original Author. Equality on natural numbers (v1).";
    assert!(fixture_candidate(dir.path(), &rows[0])
        .unwrap()
        .publication_hold
        .unwrap()
        .starts_with("/references/0/citation"));
    let entry = mapping(&rows[0], original, replacement);
    for pointer in [
        "/source_sha256",
        "/target_sha256",
        "/citation/original_sha256",
    ] {
        let mut stale = entry.clone();
        *stale.pointer_mut(pointer).unwrap() = json!("0".repeat(64));
        save(dir.path(), vec![stale]);
        let c = fixture_candidate(dir.path(), &rows[0]).unwrap();
        assert!(c.publication_hold.unwrap().contains("no longer matches"));
        assert!(c.request.is_empty());
    }
    save(dir.path(), vec![entry.clone()]);
    let c = fixture_candidate(dir.path(), &rows[0]).unwrap();
    let request: Value = serde_json::from_slice(&c.request).unwrap();
    assert_eq!(request, baseline, "only the rendered citation changes");
    assert_eq!(read(&dir.path().join("works.json")).unwrap(), works);
    assert_eq!(plan(dir.path()).unwrap()["locally_publishable"], 1);
    let package: Value = read(&dir.path().join(s(&rows[0]["package"]["path"]))).unwrap();
    assert_eq!(package["target"], rows[0]["target"]);
    assert_eq!(package["source"], rows[0]["source"]);

    // Even a changed plain title invalidates the complete old citation pin.
    works["works"][0]["title"] = json!("A different equality paper");
    write(&dir.path().join("works.json"), &works).unwrap();
    assert!(fixture_candidate(dir.path(), &rows[0])
        .unwrap()
        .publication_hold
        .unwrap()
        .contains("bibliography"));
    works["works"][0]["current_version"] = json!(2);
    write(&dir.path().join("works.json"), &works).unwrap();
    assert!(fixture_candidate(dir.path(), &rows[0])
        .unwrap()
        .publication_hold
        .unwrap()
        .contains("citation work edition or authors differ"));
}

#[test]
fn citation_mapping_rejects_formula_oversize_unknown_and_duplicate_entries() {
    let (dir, rows) = fixtures(1);
    let original = "Original Author. Equality on natural numbers (v1).";
    let entry = mapping(&rows[0], original, original);
    for replacement in ["".to_owned(), "On x^2".into(), "中".repeat(683)] {
        let mut invalid = entry.clone();
        invalid["citation"]["replacement"] = json!(replacement);
        save(dir.path(), vec![invalid]);
        assert!(editorial::titles(dir.path()).is_err());
    }
    let mut unknown = entry.clone();
    unknown["citation"]["url"] = json!("https://example.org/substitute");
    save(dir.path(), vec![unknown]);
    assert!(editorial::titles(dir.path()).is_err());
    save(dir.path(), vec![entry.clone(), entry]);
    assert!(editorial::titles(dir.path()).is_err());
}

#[test]
fn citation_edit_keeps_the_accepted_original_bytes_key_and_observation_read_only() {
    let (dir, rows) = fixtures(1);
    let mut journal = MemoryJournal::default();
    let mut receiver = MockReceiver::new(&rows);
    run(dir.path(), 1000, &mut journal, &mut receiver);
    let original_call = receiver.calls[0].clone();
    let original_files = journal.files.clone();
    let old = "Original Author. Equality on natural numbers (v1).";
    save(
        dir.path(),
        vec![mapping(
            &rows[0],
            old,
            "Original Author. Equality on natural numbers, first version.",
        )],
    );
    let changed = fixture_candidate(dir.path(), &rows[0]).unwrap();
    assert_ne!(changed.request, original_call.1);
    reconcile_selected_with(
        dir.path(),
        SUBJECT,
        1,
        10,
        5000,
        &mut journal,
        &mut receiver,
        &mut [],
        SyncMode::Observe(None),
    )
    .unwrap();
    assert_eq!(receiver.calls, vec![original_call]);
    for (path, bytes) in original_files {
        assert_eq!(journal.files[&path], bytes);
    }
    let record =
        &journal.state.as_ref().unwrap()["records"][sha(s(&rows[0]["identity"]).as_bytes())];
    assert_eq!(record["requestSha256"], sha(&receiver.calls[0].1));
    assert_eq!(record["idempotencyKey"], receiver.calls[0].0);
}
