//! Recover readable members of an already published exact edition. The
//! original manuscript, publication bytes and previous history stay intact.
//! This stages local data for ordinary review; it performs no GitHub write.
use super::*;

pub fn recover_source(root: &Path, work: &Value) -> Result<Value> {
    ensure(
        work["publication"] == "public" && work["license"] == "CC-BY-4.0",
        "source recovery requires a current public CC-BY-4.0 work",
    )?;
    let version = work["current_version"]
        .as_u64()
        .filter(|v| *v > 0)
        .ok_or_else(|| Error::Invalid("source recovery edition missing".into()))?;
    let prefix = format!("versions/v{version}/publication/");
    let paper = read(&root.join(format!("{prefix}paper.json")))?;
    let archive = fs::read(root.join(format!("{prefix}source.archive")))?;
    ensure(
        paper["work"]["work"] == work["work"]
            && paper["work"]["current_version"] == work["current_version"]
            && paper["work"]["source"] == work["source"]
            && sha(&archive) == work["source"]["sha256"]
            && archive.len() as u64 == work["source"]["bytes"].as_u64().unwrap_or(0),
        "source recovery differs from the immutable published edition",
    )?;
    let history_path = ".mathesis/collection-history.json";
    let mut history = read(&root.join(history_path))?;
    ensure(
        history["schema"] == "mathesis.collection-history.v1" && history["work"] == work["work"],
        "source recovery history identity differs",
    )?;
    for (path, digest) in object(&history["sha256"])? {
        ensure(
            sha(&fs::read(confined(root, path)?)?) == *digest,
            format!("source recovery refuses changed historical bytes: {path}"),
        )?;
    }
    ensure(
        history["sha256"][format!("{prefix}source.archive")] == sha(&archive),
        "source recovery archive is not in the original publication history",
    )?;
    let projection = tempfile::tempdir()?;
    // The native materializer verifies the descriptor and emits bounded,
    // byte-preserving members. No archive-supplied program runs.
    let mut input = paper.clone();
    input["files"]["source"]["path"] = json!("source.archive");
    input["files"]["source"]
        .as_object_mut()
        .unwrap()
        .remove("original_path");
    write(&projection.path().join("paper.json"), &input)?;
    atomic(&projection.path().join("source.archive"), &archive)?;
    let extracted = tempfile::tempdir()?;
    let report = crate::source_members::materialize(projection.path(), extracted.path())?;
    ensure(
        report.state == "available",
        report
            .gap
            .clone()
            .unwrap_or_else(|| "source recovery unavailable".into()),
    )?;
    let mut updates = files(extracted.path(), &[])?;
    for (path, bytes) in &updates {
        ensure(
            !root.join(path).exists() || fs::read(confined(root, path)?)? == *bytes,
            format!("source recovery refuses an occupied edition member: {path}"),
        )?;
        history["sha256"][path] = json!(sha(bytes));
    }
    updates.insert(history_path.into(), packed(&history));
    if let Some((path, bytes)) = filemap::recovered_sources(root, &updates)? {
        updates.insert(path, bytes);
    }
    let marker_path = collection::MARKER;
    if root.join(marker_path).is_file() {
        let mut marker = read(&root.join(marker_path))?;
        ensure(
            marker["schema"] == collection::SCHEMA && marker["work"] == work["work"],
            "source recovery collection identity differs",
        )?;
        for (path, digest) in object(&marker["sha256"])? {
            ensure(
                sha(&fs::read(confined(root, path)?)?) == *digest,
                format!("source recovery refuses changed collection bytes: {path}"),
            )?;
        }
        for (path, bytes) in &updates {
            marker["sha256"][path] = json!(sha(bytes));
            marker["git_blobs"][path] = json!(blob_sha(bytes));
        }
        updates.insert(marker_path.into(), packed(&marker));
    }
    // Complete all checks before the first destination write.
    for (path, bytes) in &updates {
        atomic(&confined(root, path)?, bytes)?;
    }
    Ok(
        json!({"schema":"mathesis.source-member-recovery.v1","work":work["work"],
        "version":version,"archive_sha256":sha(&archive),"members":report.members,
        "changed_paths":updates.keys().collect::<Vec<_>>(),"publication":"local_review_only"}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(root: &Path) -> Value {
        let source =
            b"\\documentclass{article}\n\\begin{document}New exact result.\\end{document}\n";
        let work = json!({"work":"fixture","current_version":3,"publication":"public",
            "license":"CC-BY-4.0","source":{"sha256":sha(source),"bytes":source.len()}});
        let base = root.join("versions/v3/publication");
        atomic(&base.join("source.archive"), source).unwrap();
        write(&base.join("paper.json"), &json!({"work":work,
            "files":{"source":{"path":"source.archive","sha256":sha(source),"bytes":source.len()}}})).unwrap();
        atomic(
            &root.join("manuscript/main.tex"),
            b"old manuscript kept intact",
        )
        .unwrap();
        let history = json!({"schema":"mathesis.collection-history.v1","work":"fixture",
            "source_commit":"a".repeat(40),"sha256":{
                "versions/v3/publication/source.archive":sha(source),
                "versions/v3/publication/paper.json":sha(&fs::read(base.join("paper.json")).unwrap())}});
        write(&root.join(".mathesis/collection-history.json"), &history).unwrap();
        work
    }

    #[test]
    fn exact_edition_recovery_preserves_history_and_old_manuscript_and_is_idempotent() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let work = fixture(root);
        let before = files(root, &[]).unwrap();
        let report = recover_source(root, &work).unwrap();
        assert_eq!(report["version"], 3);
        assert_eq!(
            fs::read(root.join("versions/v3/manuscript/main.tex")).unwrap(),
            before["versions/v3/publication/source.archive"]
        );
        for (path, bytes) in &before {
            if path != ".mathesis/collection-history.json" {
                assert_eq!(fs::read(root.join(path)).unwrap(), *bytes);
            }
        }
        let stable = files(root, &[]).unwrap();
        recover_source(root, &work).unwrap();
        assert_eq!(files(root, &[]).unwrap(), stable);
    }

    #[test]
    fn drift_or_occupied_source_is_refused_before_any_writes() {
        for changed in ["archive", "member", "history"] {
            let temp = tempfile::tempdir().unwrap();
            let root = temp.path();
            let work = fixture(root);
            let path = match changed {
                "archive" => "versions/v3/publication/source.archive",
                "member" => "versions/v3/manuscript/main.tex",
                _ => "versions/v3/publication/paper.json",
            };
            atomic(&root.join(path), b"conflicting original").unwrap();
            let before = files(root, &[]).unwrap();
            assert!(recover_source(root, &work).is_err());
            assert_eq!(files(root, &[]).unwrap(), before);
        }
    }
}
