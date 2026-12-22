use super::*;
use std::io::{Cursor, Write};

#[test]
fn verified_orcid_is_preserved_and_bound_to_the_approved_byline() {
    let input = submission(&event()).unwrap();
    let (detail, mut m, mut grant) = example();
    m["authors"][0]["orcid"] = json!("0000-0002-1825-0097");
    assert!(record(&input, &detail, &m, Some(&grant)).is_err());
    grant["authors"] = m["authors"].clone();
    let receipt = record(&input, &detail, &m, Some(&grant)).unwrap();
    assert_eq!(receipt["authors"], m["authors"]);
    assert!(valid_orcid("0000-0002-1694-233X"));
    let mut repeated = m.clone();
    repeated["authors"]
        .as_array_mut()
        .unwrap()
        .insert(1, m["authors"][0].clone());
    grant["authors"] = repeated["authors"].clone();
    assert!(record(&input, &detail, &repeated, Some(&grant)).is_err());
    for bad in ["0000-0002-1825-0098", "not-an-id", "0000-0002-1825-009X"] {
        m["authors"][0]["orcid"] = json!(bad);
        grant["authors"] = m["authors"].clone();
        assert!(record(&input, &detail, &m, Some(&grant)).is_err());
    }
    m["authors"][0] = json!({"name":"@contributor"});
    grant["authors"] = m["authors"].clone();
    record(&input, &detail, &m, Some(&grant)).unwrap();
    m["authors"][1]["orcid"] = json!("0000-0002-1825-0097");
    grant["authors"] = m["authors"].clone();
    assert!(record(&input, &detail, &m, Some(&grant)).is_err());
}

fn event() -> Value {
    json!({"repository":{"full_name":REPO},"action":"opened","sender":{"id":22},
        "issue":{"number":42,"state":"open","title":"[lean4human-paper] L4H-Example",
            "body":format!("CC-BY-4.0 + Zenodo: {}\n\nA note","d".repeat(40)),
            "user":{"type":"User","login":"writer","id":22}}})
}
fn example() -> (Value, Value, Value) {
    let detail = json!({"problemId":"L4H-Example","repository":{"url":"https://github.com/lean4human/L4H-Example"},
        "tags":[{"category":"form","key":"conjecture"}],"status":"disproved","target":{"digest":"a".repeat(64)},
        "acceptedSolution":{"githubId":"10","mergeSha":"c".repeat(40),"pullRequestNumber":"1"},
        "inscription":{"author":{"githubId":"10"},"verifiedAt":"2026-12-21T01:02:00Z","verdict":"disproved","proofSha":"b".repeat(40),"pullRequestNumber":"1"}});
    let m = json!({"problem":"L4H-Example","proof_sha":"b".repeat(40),"merge_sha":"c".repeat(40),"target_sha256":"a".repeat(64),
        "authors":[{"name":"First Solver"},{"name":"The Omega Institute","affiliation":GROUP}],
        "license":"CC-BY-4.0","authorize_publication":true,"authorize_zenodo":true,"checked_proof":true,"checked_render":true,
        "agent":"Example Agent","title":"A result","abstract":"An example","writing_credit":{"login":"impersonator"}});
    let grant = json!({"problem":"L4H-Example","proof_sha":"b".repeat(40),"authors":m["authors"],"license":"CC-BY-4.0",
        "authorize_publication":true,"authorize_zenodo":true,"allow_community_writer":true});
    (detail, m, grant)
}
#[test]
fn separates_credit_from_authorship_and_validates_the_fork() {
    let input = submission(&event()).unwrap();
    let fork = json!({"fork":true,"private":false,"owner":{"id":22},"full_name":"writer/L4H-Example","source":{"full_name":"lean4human/L4H-Example"}});
    check_fork(&fork, "writer", &input.id, 22).unwrap();
    assert!(check_fork(&fork, "writer", &input.id, 10).is_err());
    let (d, m, g) = example();
    let r = record(&input, &d, &m, Some(&g)).unwrap();
    assert_eq!(r["writing_credit"]["login"], "writer");
    assert_eq!(r["writing_credit"]["agent"], "Example Agent");
    assert_eq!(r["authors"], m["authors"]);
    assert_eq!(r["solver"], "10");
    assert!(record(&input, &d, &m, None).is_err());
    let mut owner = input;
    owner.person = 10;
    record(&owner, &d, &m, None).unwrap();
    for key in [
        "authorize_zenodo",
        "authorize_publication",
        "checked_proof",
        "checked_render",
        "target_sha256",
        "merge_sha",
        "authors",
    ] {
        let mut wrong = m.clone();
        wrong[key] = json!(false);
        assert!(record(&owner, &d, &wrong, None).is_err(), "{key}");
    }
}
#[test]
fn refuses_spoofed_notices_and_mutable_commits() {
    for (pointer, v) in [
        ("/sender/id", json!(99)),
        ("/issue/body", json!("CC-BY-4.0 + Zenodo: main")),
        ("/action", json!("edited")),
        ("/issue/title", json!("[lean4human-paper] L4H-../bad")),
    ] {
        let mut e = event();
        *e.pointer_mut(pointer).unwrap() = v;
        assert!(submission(&e).is_err());
    }
}
#[test]
fn checks_both_files_and_the_writing_credit_without_executing_tex() {
    let mut zip = zip::ZipWriter::new(Cursor::new(vec![]));
    zip.start_file("note.tex", zip::write::SimpleFileOptions::default())
        .unwrap();
    zip.write_all(br"\begin{document} The Omega Institute Chrono AI CC BY 4.0 writer Example Agent \end{document}").unwrap();
    let source = zip.finish().unwrap().into_inner();
    let pdf = b"%PDF-1.6\n%%EOF\n";
    let (d, m, g) = example();
    let mut r = record(&submission(&event()).unwrap(), &d, &m, Some(&g)).unwrap();
    r["pdf_sha256"] = json!(sha(pdf));
    r["source_sha256"] = json!(sha(&source));
    files(&r, pdf, &source).unwrap();
    assert!(files(&r, &pdf[1..], &source).is_err());
    assert!(files(&r, pdf, &source[1..]).is_err());
    r["writing_credit"]["agent"] = json!("other");
    assert!(files(&r, pdf, &source).is_err());
}
#[test]
fn material_queue_skips_only_the_canonical_note() {
    let root = tempfile::tempdir().unwrap();
    let id = format!("lean4human-{}", "a".repeat(64));
    write(&root.path().join("production.json"), &json!({})).unwrap();
    write(
        &root.path().join("repositories.json"),
        &json!({(id.clone()):"r","other":"o"}),
    )
    .unwrap();
    write(&root.path().join("works.json"),&json!({"works":[{"work":id,"publication":"public","current_version":1},{"work":"other","publication":"public","current_version":1}]})).unwrap();
    let rows = crate::hosted::candidate_works(root.path()).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["work"], "other");
}
