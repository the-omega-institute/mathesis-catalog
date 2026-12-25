use super::*;
use std::io::{Cursor, Write};
fn record(input: &Submission, detail: &Value, m: &Value, grant: Option<&Value>) -> Result<Value> {
    review(input, Origin::Production, detail, m, grant, Stage::Intake)
}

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
    repeated["authorship"]["contributions"]
        .as_array_mut()
        .unwrap()
        .insert(1, json!("Independent second review."));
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
        "authors":[{"name":"Alex Example"},{"name":"The Omega Institute","affiliation":"A project of ChronoAI Pte. Ltd., Singapore"}],
        "authorship":{"track":"joint","platform":"Lean4Human","project":"The Omega Institute","company":"ChronoAI Pte. Ltd.",
        "contributions":["Alex Example chose this Lean4Human problem and solved it by substitution, reviewed and approved the final manuscript and accepts responsibility for corrections.",
        "Researcher Example, the team contact, proved the extension to adding any fixed natural number by the same substitution and reviewed its scope. The authors share academic responsibility."],
        "ai_use":"Example Agent (Example Model, Example Writing Skill) helped with Lean verification and typesetting using Lean4Human software, methods and infrastructure.",
        "corresponding_author":0,"authors_approved":true},
        "pdf_sha256":"1".repeat(64),"source_sha256":"2".repeat(64),
        "license":"CC-BY-4.0","authorize_publication":true,"authorize_zenodo":true,"checked_proof":true,"checked_render":true,
        "agent":"Example Agent","title":"A result","abstract":"An example."});
    let grant = json!({"problem":"L4H-Example","proof_sha":"b".repeat(40),"authors":m["authors"],"license":"CC-BY-4.0",
        "authorize_publication":true,"authorize_zenodo":true,"allow_community_writer":true});
    (detail, m, grant)
}

fn personal() -> (Value, Value, Value) {
    let (d, mut m, mut grant) = example();
    m["authors"].as_array_mut().unwrap().pop();
    m["authorship"]["contributions"]
        .as_array_mut()
        .unwrap()
        .pop();
    m["authorship"]["track"] = json!("individual");
    m["authorship"]["archive_doi"] = json!("10.5281/zenodo.51");
    m["authorize_zenodo"] = json!(false);
    grant["authors"] = m["authors"].clone();
    grant["authorize_zenodo"] = json!(false);
    (d, m, grant)
}

#[test]
fn an_actual_automated_selection_is_disclosed_separately() {
    let input = submission(&event()).unwrap();
    for (d, mut m, grant) in [personal(), example()] {
        let selected_by_user = record(&input, &d, &m, Some(&grant)).unwrap();
        m["authorship"]["contributions"][0] = json!("Alex Example checked substitution, corrected its scope, reviewed and approved the final text and accepts responsibility for corrections.");
        if m["authorship"]["track"] == "joint" {
            m["authorship"]["contributions"][1] = json!("Researcher Example, the team contact, derived the substitution argument and reviewed its scope. The authors share academic responsibility.");
        }
        m["authorship"]["ai_use"] = json!("The delegated Example Agent selected the problem, derived the solution, ran Lean and drafted the text using Lean4Human methods and infrastructure.");
        let automated = record(&input, &d, &m, Some(&grant)).unwrap();
        assert_eq!(automated["authorship"], m["authorship"]);
        assert_ne!(
            automated["authorship"]["contributions"][0],
            selected_by_user["authorship"]["contributions"][0]
        );
        assert_ne!(
            automated["authorship"]["ai_use"],
            selected_by_user["authorship"]["ai_use"]
        );
        assert_eq!(
            automated["authorize_zenodo"],
            selected_by_user["authorize_zenodo"]
        );
        assert_eq!(
            automated["writing_credit"],
            selected_by_user["writing_credit"]
        );
    }
}

#[test]
fn one_person_uses_only_their_own_archive() {
    let input = submission(&event()).unwrap();
    let (d, m, mut grant) = personal();
    let r = record(&input, &d, &m, Some(&grant)).unwrap();
    assert_eq!(r["authorship"], m["authorship"]);
    assert_eq!(r["authorize_zenodo"], false);
    grant["authorize_zenodo"] = json!(true);
    assert!(record(&input, &d, &m, Some(&grant)).is_err());
}

#[test]
fn authorization_and_credit_are_closed_and_track_specific() {
    let mut input = submission(&event()).unwrap();
    input.person = 10;
    for (d, m, _) in [personal(), example()] {
        record(&input, &d, &m, None).unwrap();
        for (key, wrong) in [
            ("track", json!("other")),
            ("platform", json!("Other")),
            ("project", json!("Other")),
            ("company", json!("Other")),
            ("company_approval", json!("a".repeat(40))),
            ("additional", Value::Null),
            ("ai_use", json!("  ")),
            ("ai_use", json!("字".repeat(334))),
            ("corresponding_author", json!(1)),
            ("corresponding_author", json!(-1)),
            ("authors_approved", json!(false)),
            ("contributions", json!([])),
        ] {
            let mut bad = m.clone();
            bad["authorship"][key] = wrong;
            assert!(record(&input, &d, &bad, None).is_err(), "{key}");
        }
        for value in [" ", &"字".repeat(167)] {
            let mut bad = m.clone();
            bad["authorship"]["contributions"][0] = json!(value);
            assert!(record(&input, &d, &bad, None).is_err());
        }
        for impersonation in [
            "The Omega Institute",
            " lean4human ",
            "CHRONOAI PTE. LTD.",
            "The  Omega Institute",
        ] {
            let mut bad = m.clone();
            bad["authors"][0]["name"] = json!(impersonation);
            assert!(record(&input, &d, &bad, None).is_err());
        }
        let mut bad = m.clone();
        bad["authorize_zenodo"] = json!(m["authorize_zenodo"] != true);
        assert!(record(&input, &d, &bad, None).is_err());
        let mut bad = m.clone();
        bad["company_approval"] = json!("a".repeat(40));
        assert!(record(&input, &d, &bad, None).is_err());
    }
    let (d, mut joint, _) = example();
    joint["authorship"]["archive_doi"] = Value::Null;
    assert!(record(&input, &d, &joint, None).is_err());
    let (_, mut ind, _) = personal();
    for doi in ["", "10.5281/zenodo.0", "10.5281/zenodo.01", "10.1/abc"] {
        ind["authorship"]["archive_doi"] = json!(doi);
        assert!(record(&input, &d, &ind, None).is_err());
    }
}
#[test]
fn separates_credit_from_authorship_and_validates_the_fork() {
    let input = submission(&event()).unwrap();
    let fork = json!({"fork":true,"private":false,"owner":{"id":22},"full_name":"writer/L4H-Example","source":{"full_name":"lean4human/L4H-Example","id":12}});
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
    zip.write_all(br"\begin{document} Lean4Human The Omega Institute ChronoAI Pte. Ltd. CC BY 4.0 writer Example Agent \end{document}").unwrap();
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
fn approval_fixture(r: &Value, manifest: &str) -> BTreeMap<String, Value> {
    let main = "f".repeat(40);
    let revision = "e".repeat(40);
    let writer = &r["writing_credit"];
    let path = format!("lean4human-approvals/{}.json", s(&writer["commit"]));
    let approval = json!({"company":"ChronoAI Pte. Ltd.","approved":true,"version":1,
        "problem":r["problem"],"commit":writer["commit"],"github_id":writer["github_id"],"login":writer["login"],
        "manifest_sha256":manifest,"authors":r["authors"],"participants":["Researcher Example"],"contact":"Researcher Example"});
    let mut fixture = BTreeMap::from([
        (
            "git/ref/heads/main".into(),
            json!({"ref":"refs/heads/main","object":{"type":"commit","sha":main}}),
        ),
        (
            format!("commits?sha={main}&path=controls/{path}&per_page=1"),
            json!([{"sha":revision,"author":{"id":77},"committer":{"id":77,"type":"User"},"commit":{"verification":{"verified":true}}}]),
        ),
    ]);
    for (name, data, at) in [
        ("lean4human-representatives.json", json!([77]), &main),
        (&path, approval.clone(), &main),
        (&path, approval, &revision),
    ] {
        let bytes = packed(&data);
        fixture.insert(format!("contents/controls/{name}?ref={at}"),
            json!({"type":"file","path":format!("controls/{name}"),"encoding":"base64","size":bytes.len(),"sha":blob_sha(&bytes),"content":b64(&bytes)}));
    }
    fixture
}
#[test]
fn independent_approval_binds_the_frozen_submission_and_current_main() {
    let (d, m, g) = example();
    let r = record(&submission(&event()).unwrap(), &d, &m, Some(&g)).unwrap();
    let hash = sha(&packed(&m));
    let fixture = approval_fixture(&r, &hash);
    let confirm = |row: &Value, digest: &str, api: &BTreeMap<String, Value>| {
        let read = |path: &str| {
            api.get(path)
                .cloned()
                .ok_or_else(|| Error::Invalid("not found".into()))
        };
        evidence::company(row, digest, &evidence::main_revision(&read)?, read)
    };
    assert_eq!(confirm(&r, &hash, &fixture).unwrap(), "e".repeat(40));
    assert!(confirm(&r, &"0".repeat(64), &fixture).is_err());
    for path in fixture.keys() {
        let mut missing = fixture.clone();
        missing.remove(path);
        assert!(confirm(&r, &hash, &missing).is_err());
    }
    for path in [
        "/authors/0/name",
        "/writing_credit/login",
        "/writing_credit/commit",
        "/problem",
        "/authorship/contributions/1",
    ] {
        let mut bad = r.clone();
        *bad.pointer_mut(path).unwrap() = json!("changed");
        assert!(confirm(&bad, &hash, &fixture).is_err(), "{path}");
    }
    let mut self_approved = r.clone();
    self_approved["writing_credit"]["github_id"] = json!(77);
    assert!(confirm(
        &self_approved,
        &hash,
        &approval_fixture(&self_approved, &hash)
    )
    .is_err());
    for (path, value) in [
        ("/0/commit/verification/verified", json!(false)),
        ("/0/committer/id", json!(1)),
        ("/0/author/id", json!(22)),
        ("/0/sha", json!("main")),
    ] {
        let mut api = fixture.clone();
        let (_, log) = api
            .iter_mut()
            .find(|(p, _)| p.starts_with("commits?"))
            .unwrap();
        *log.pointer_mut(path).unwrap() = value;
        assert!(confirm(&r, &hash, &api).is_err());
    }
    let mut unregistered = fixture.clone();
    let (_, list) = unregistered
        .iter_mut()
        .find(|(p, _)| p.contains("representatives"))
        .unwrap();
    let bytes = packed(&json!([]));
    list["size"] = json!(bytes.len());
    list["sha"] = json!(blob_sha(&bytes));
    list["content"] = json!(b64(&bytes));
    assert!(confirm(&r, &hash, &unregistered).is_err());
}

struct PublicEdition {
    zenodo: Value,
    datacite: Value,
    pdf: Vec<u8>,
    source: Vec<u8>,
}
impl PublicEdition {
    fn new(r: &Value, pdf: &[u8], source: &[u8]) -> Self {
        let doi = "10.5281/zenodo.51";
        Self {
            zenodo: json!({"id":51,"doi":doi,"conceptdoi":"10.5281/zenodo.50","state":"done","submitted":true,
            "metadata":{"doi":doi,"access_right":"open","version":"1","title":r["title"],"license":{"id":"cc-by-4.0"},
            "contributors":[{"name":"Lean4Human","type":"Other"}],"relations":{"version":[{"parent":{"pid_value":"50"}}]},
            "creators":r["authors"]},"files":[{"key":"paper.pdf","size":pdf.len()},{"key":"source.zip","size":source.len()}]}),
            datacite: json!({"data":{"attributes":{"doi":doi,"state":"findable","creators":[{"name":"Example, Alex","nameType":"Personal"}]}}}),
            pdf: pdf.to_vec(),
            source: source.to_vec(),
        }
    }
    fn expected(&self) -> Value {
        json!({"pdf":{"sha256":sha(&self.pdf),"bytes":self.pdf.len()},"source":{"sha256":sha(&self.source),"bytes":self.source.len()}})
    }
}
impl Fetch for PublicEdition {
    fn fetch(&self, url: &str, cap: usize) -> Result<Vec<u8>> {
        let bytes = match url {
            "https://zenodo.org/api/records/51" => packed(&self.zenodo),
            "https://api.datacite.org/dois/10.5281/zenodo.51" => packed(&self.datacite),
            "https://zenodo.org/api/records/51/files/paper.pdf/content" => self.pdf.clone(),
            "https://zenodo.org/api/records/51/files/source.zip/content" => self.source.clone(),
            _ => panic!("unexpected fetch: {url}"),
        };
        assert!(bytes.len() <= cap);
        Ok(bytes)
    }
}
#[test]
fn personal_citation_requires_published_version_platform_credit_and_both_files() {
    let (_, mut work, _) = personal();
    work["current_version"] = json!(1);
    let mut public = PublicEdition::new(&work, b"%PDF-1.7", b"source");
    let expected = public.expected();
    let check = |f: &PublicEdition| evidence::published(&work, &expected, f);
    assert_eq!(check(&public).unwrap()["doi"], "10.5281/zenodo.51");
    for (path, value) in [
        ("/id", json!(50)),
        ("/state", json!("draft")),
        ("/submitted", json!(false)),
        ("/metadata/access_right", json!("restricted")),
        ("/metadata/version", json!("2")),
        ("/metadata/title", json!("other")),
        ("/metadata/license/id", json!("other")),
        ("/metadata/contributors/0/name", json!("other")),
        ("/metadata/contributors/0/type", json!("Researcher")),
        ("/metadata/creators/0/name", json!("Other")),
        ("/metadata/creators/0/orcid", json!("0000-0002-1825-0097")),
        (
            "/metadata/relations/version/0/parent/pid_value",
            json!("51"),
        ),
        ("/files/1/key", json!("other.pdf")),
    ] {
        let mut bad = PublicEdition::new(&work, &public.pdf, &public.source);
        bad.zenodo["metadata"]["creators"][0]["orcid"] = Value::Null;
        *bad.zenodo
            .pointer_mut(path)
            .unwrap_or_else(|| unreachable!("{path}")) = value;
        assert!(check(&bad).is_err(), "{path}");
    }
    public.pdf[0] ^= 1;
    assert!(check(&public).is_err());
    public.pdf[0] ^= 1;
    public.source[0] ^= 1;
    assert!(check(&public).is_err());
    public.source[0] ^= 1;
    public.datacite["data"]["attributes"]["creators"][0]["nameType"] = json!("Organizational");
    assert!(check(&public).is_err());
}

#[test]
fn missing_personal_version_only_permits_an_upload_outline() {
    let input = submission(&event()).unwrap();
    let (d, mut m, g) = personal();
    m["authorship"]
        .as_object_mut()
        .unwrap()
        .remove("archive_doi");
    assert!(record(&input, &d, &m, Some(&g)).is_err());
    let reviewed = review(&input, Origin::Production, &d, &m, Some(&g), Stage::Preview).unwrap();
    let outline = handoff(&reviewed, false);
    assert_eq!(outline["creators"][0]["person_or_org"]["type"], "personal");
    assert_eq!(
        outline["contributors"],
        json!([{"name":"Lean4Human","type":"Other"}])
    );
    assert!(outline.get("company_approval").is_none());
    m["authorship"]["archive_doi"] = Value::Null;
    assert!(review(&input, Origin::Production, &d, &m, Some(&g), Stage::Preview).is_err());
}

#[test]
fn accepts_exact_utf8_limits_and_multiple_people_but_rejects_a_team_contact() {
    let input = submission(&event()).unwrap();
    let (d, mut m, mut grant) = example();
    m["authorship"]["ai_use"] = json!("a".repeat(1000));
    m["authorship"]["contributions"][0] = json!(format!("{}ab", "字".repeat(166)));
    m["authors"]
        .as_array_mut()
        .unwrap()
        .insert(1, json!({"name":"Taylor Example"}));
    m["authorship"]["contributions"]
        .as_array_mut()
        .unwrap()
        .insert(1, json!("Corrected the scope."));
    m["authorship"]["corresponding_author"] = json!(1);
    grant["authors"] = m["authors"].clone();
    record(&input, &d, &m, Some(&grant)).unwrap();
    m["authorship"]["corresponding_author"] = json!(2);
    assert!(record(&input, &d, &m, Some(&grant)).is_err());
}

#[test]
fn individual_tex_credit_cannot_hide_in_comments_or_in_the_byline() {
    let (d, m, g) = personal();
    let mut r = record(&submission(&event()).unwrap(), &d, &m, Some(&g)).unwrap();
    let pdf = b"%PDF-1.6\n%%EOF\n";
    r["pdf_sha256"] = json!(sha(pdf));
    let good = r"\author{Alex Example}\begin{document} Lean4Human The Omega Institute ChronoAI Pte. Ltd. CC BY 4.0 writer Example Agent \end{document}";
    let mut check = |tex: &str| {
        let mut zip = zip::ZipWriter::new(Cursor::new(vec![]));
        zip.start_file("note.tex", zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(tex.as_bytes()).unwrap();
        let source = zip.finish().unwrap().into_inner();
        r["source_sha256"] = json!(sha(&source));
        files(&r, pdf, &source)
    };
    check(good).unwrap();
    for token in [
        "Lean4Human",
        "The Omega Institute",
        "ChronoAI Pte. Ltd.",
        "CC BY 4.0",
        "writer",
        "Example Agent",
    ] {
        assert!(
            check(&format!("{}\n% {token}", good.replace(token, "removed"))).is_err(),
            "{token}"
        );
    }
    assert!(check(&good.replace("writer", "other-writer")).is_err());
    assert!(
        check(&good.replace("Alex Example", r"{Alex Example} \and The Omega Institute")).is_err()
    );
}

#[test]
fn staging_accepts_only_canonical_ids_and_verified_numeric_roots() {
    let id = "L4H-20960229-235959-1234ABCD-Test-2";
    let fork = |id: &str, root: Value| {
        json!({"fork":true,"private":false,"owner":{"id":22},
        "full_name":format!("writer/{id}"),"source":{"full_name":format!("lean4human-staging/{id}"),"id":root}})
    };
    check_fork(&fork(id, json!(42)), "writer", id, 22).unwrap();
    for root in [json!(0), json!("42"), json!(-1), Value::Null] {
        assert!(check_fork(&fork(id, root), "writer", id, 22).is_err());
    }
    let longest = format!("L4H-20960229-235959-ABCD-{}", "A".repeat(75));
    assert!(staging::valid_problem(&longest));
    assert!(!staging::valid_problem(&format!("{longest}X")));
    for invalid in [
        "L4H-00000101-000000-ABCD-Test",
        "L4H-Example",
        "L4H-20990229-000000-1234-Test",
        "L4H-20960101-240000-1234-Test",
        "L4H-20960101-235960-1234-Test",
        "L4H-20960101-010101-12345-Test",
        "L4H-20960101-010101-123a-Test",
        "L4H-20960101-010101-1234-Test--2",
        "L4H-20960101-010101-1234-123",
    ] {
        assert!(
            check_fork(&fork(invalid, json!(42)), "writer", invalid, 22).is_err(),
            "{invalid}"
        );
    }
    let mut other = fork(id, json!(42));
    other["source"]["full_name"] = json!(format!("untrusted/{id}"));
    assert!(check_fork(&other, "writer", id, 22).is_err());
    other["source"]["full_name"] = json!(format!("lean4human/{id}"));
    assert!(matches!(
        check_fork(&other, "writer", id, 22),
        Ok(Origin::Production)
    ));
}

mod staging_case;
