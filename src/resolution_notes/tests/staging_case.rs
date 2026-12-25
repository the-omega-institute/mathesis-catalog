use super::*;

const ID: &str = "L4H-20990101-000001-ABCD-SyntheticAlpha";
const WORK: &str = "lean4human-1ce49c2e1e9888ccbde878dd3d33f1fc36c8a4045dc1961fe72f00f57dca3d07";

#[derive(Clone, Copy)]
struct Topic {
    id: &'static str,
    work: &'static str,
    root: u64,
    digit: &'static str,
    form: &'static str,
}
const ALPHA: Topic = Topic {
    id: ID,
    work: WORK,
    root: 900001,
    digit: "1",
    form: "open-question",
};
const BETA: Topic = Topic {
    id: "L4H-20990102-000002-BCDE-SyntheticBeta",
    work: "lean4human-27f5f9b35723948580aa023f2972feb0a2ea25515b5b7957850a1ae5d383a455",
    root: 900002,
    digit: "2",
    form: "conjecture",
};

struct Fixture {
    topic: Topic,
    writer_root: String,
    solver_id: u64,
    input: Submission,
    detail: Value,
    paper: Value,
    manifest: Value,
    grant: Value,
    permit: Value,
    controls: BTreeMap<String, Value>,
    public: PublicEdition,
    solver_root: String,
}
fn site(id: &str) -> String {
    format!("https://just-for-staging.lean4human.org/api/v1/problems/{id}")
}
impl Fixture {
    fn new(joint: bool) -> Self {
        Self::for_topic(joint, ALPHA)
    }
    fn for_topic(joint: bool, topic: Topic) -> Self {
        let id = topic.id;
        let target = topic.digit.repeat(64);
        let mut notice = event();
        notice["issue"]["title"] = json!(format!("{PREFIX}{id}"));
        let input = submission(&notice).unwrap();
        let (mut detail, mut manifest, mut grant) = if joint { example() } else { personal() };
        let repo = format!("lean4human-staging/{id}");
        let url = format!("https://github.com/{repo}");
        let proof = "b".repeat(40);
        detail["problemId"] = json!(id);
        detail["tags"][0]["key"] = json!(topic.form);
        detail["repository"] = json!({"id":topic.root.to_string(),"url":url});
        detail["target"] =
            json!({"digest":target,"proofPath":"lean/proofs/proposition/Solution.lean"});
        detail["acceptedSolution"]["login"] = json!("solver");
        detail["status"] = json!("proved");
        detail["inscription"]["verdict"] = json!("proved");
        detail["inscription"]["runId"] = json!("123");
        detail["inscription"]["runAttempt"] = json!(1);
        detail["inscription"]["commitUrl"] = json!(format!("{url}/commit/{proof}"));
        manifest["problem"] = json!(id);
        manifest["target_sha256"] = json!(target);
        manifest["title"] = json!(format!("Offline integration fixture for {id}"));
        manifest["abstract"] =
            json!("Synthetic integration data only. No real approval or publication.");
        manifest["authorship"]["contributions"][0] = json!("Alex Example identified a boundary case, checked the example argument, approved this simulated text and takes responsibility for corrections.");
        if joint {
            manifest["authorship"]["contributions"][1] = json!("Researcher Example independently checked the argument and is responsible for the example team contribution.");
        }
        grant["problem"] = json!(id);
        let author = if joint {
            r"Alex Example \and The Omega Institute"
        } else {
            "Alex Example"
        };
        let tex = format!(
            r"\documentclass{{article}}\author{{{author}}}\title{{Offline fixture}}\begin{{document}}\maketitle Synthetic example only. {id}. Lean4Human The Omega Institute ChronoAI Pte. Ltd. CC BY 4.0 writer Example Agent \end{{document}}"
        );
        let mut zip = zip::ZipWriter::new(Cursor::new(vec![]));
        zip.start_file("note.tex", zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(tex.as_bytes()).unwrap();
        let source = zip.finish().unwrap().into_inner();
        let pdf = b"%PDF-1.6\n%%EOF\n";
        manifest["source_sha256"] = json!(sha(&source));
        manifest["pdf_sha256"] = json!(sha(pdf));
        let commit = "f".repeat(40);
        let base = format!("/api/v1/problems/{id}/solution-paper/{commit}");
        let paper = json!({"repository":repo,"commit":commit,"tag":format!("solution-paper-{commit}"),
            "targetDigest":target,"texSha256":sha(tex.as_bytes()),"pdfSha256":sha(pdf),"sourceSha256":sha(&source),
            "pdfUrl":format!("{base}/paper.pdf"),"sourceUrl":format!("{base}/source.zip")});
        let digest = sha(&packed(&manifest));
        let permit = json!([{"problem":id,"github_id":22,"login":"writer","commit":input.commit,
            "manifest_sha256":digest,"staging":{"repository_id":topic.root.to_string(),"paper_commit":commit,"tex_sha256":paper["texSha256"]}}]);
        let controls = approval_fixture(
            &json!({"problem":id,"authors":manifest["authors"],
            "writing_credit":{"commit":input.commit,"login":"writer","github_id":22}}),
            &digest,
        );
        let public = PublicEdition::new(&manifest, pdf, &source);
        Self {
            topic,
            writer_root: repo.clone(),
            solver_id: topic.root,
            input,
            detail,
            paper,
            manifest,
            grant,
            permit,
            controls,
            public,
            solver_root: repo,
        }
    }
    fn control(&self, path: &str) -> Result<Value> {
        if path
            == format!(
                "contents/controls/lean4human-staging.json?ref={}",
                "f".repeat(40)
            )
        {
            let bytes = packed(&self.permit);
            return Ok(
                json!({"type":"file","path":"controls/lean4human-staging.json","encoding":"base64",
                "size":bytes.len(),"sha":blob_sha(&bytes),"content":b64(&bytes)}),
            );
        }
        self.controls
            .get(path)
            .cloned()
            .ok_or_else(|| Error::Invalid("unknown control".into()))
    }
    fn edition(&self) -> Result<Edition> {
        match prepare(&self.input, Intake::Receive, self, &|path| {
            self.control(path)
        })? {
            Prepared::Edition(e) => Ok(e),
            _ => panic!("no preview on actual intake"),
        }
    }
}
impl Fetch for Fixture {
    fn fetch(&self, url: &str, cap: usize) -> Result<Vec<u8>> {
        let id = self.topic.id;
        let raw = format!(
            "https://raw.githubusercontent.com/writer/{id}/{}/paper",
            "d".repeat(40)
        );
        let bytes = if url == format!("https://api.github.com/repos/writer/{id}") {
            packed(&json!({"fork":true,"private":false,"owner":{"id":22},"full_name":format!("writer/{id}"),
                "source":{"id":self.topic.root,"full_name":self.writer_root}}))
        } else if url == format!("https://api.github.com/repos/solver/{id}") {
            packed(&json!({"fork":true,"private":false,"owner":{"id":10},"full_name":format!("solver/{id}"),
                "source":{"id":self.solver_id,"full_name":self.solver_root}}))
        } else if url == format!("https://raw.githubusercontent.com/solver/{id}/refs/heads/lean4human-paper/paper/authorization.json") {
            packed(&self.grant)
        } else if url == site(id) || url == format!("https://lean4human.org/api/v1/problems/{id}") { packed(&self.detail)
        } else if url == format!("{}/solution-paper",site(id)) { packed(&self.paper)
        } else if url == format!("{raw}/paper.json") { packed(&self.manifest)
        } else if url == format!("{raw}/paper.pdf") { self.public.pdf.clone()
        } else if url == format!("{raw}/source.zip") { self.public.source.clone()
        } else if url.starts_with("https://zenodo.org/") || url.starts_with("https://api.datacite.org/") {
            return self.public.fetch(url,cap);
        } else {return Err(Error::Invalid(format!("unregistered test URL {url}")))};
        assert!(bytes.len() <= cap);
        Ok(bytes)
    }
}
#[test]
fn staging_exact_edition_retains_both_tracks_and_uses_the_repository_work_key() {
    assert_eq!(
        WORK,
        format!(
            "lean4human-{}",
            sha(format!("lean4human-staging/{ID}").as_bytes())
        )
    );
    for joint in [true, false] {
        let fixture = Fixture::new(joint);
        let edition = fixture.edition().unwrap();
        assert_eq!(edition.work, WORK);
        let receipt: Value = serde_json::from_slice(&edition.receipt).unwrap();
        assert_eq!(receipt["staging"], fixture.permit[0]["staging"]);
        assert_eq!(receipt["authorize_zenodo"], joint);
        assert_eq!(
            receipt["authorship"].get("company_approval").is_some(),
            joint
        );
        assert_eq!(receipt["authorship"].get("archive_doi").is_some(), !joint);
        assert_eq!(receipt["merge_sha"], "c".repeat(40));
        assert_eq!(edition.pdf, fixture.public.pdf);
        assert_eq!(edition.source, fixture.public.source);
    }
}

#[test]
fn staging_never_accepts_a_missing_ambiguous_or_retargeted_grant() {
    for joint in [false, true] {
        let mut f = Fixture::new(joint);
        let entry = f.permit[0].clone();
        for value in [json!([]), json!([entry, entry]), entry.clone(), Value::Null] {
            f.permit = value;
            assert!(f.edition().is_err());
        }
        for key in [
            "problem",
            "github_id",
            "login",
            "commit",
            "manifest_sha256",
            "extra",
        ] {
            f.permit = json!([entry]);
            f.permit[0][key] = json!("x");
            assert!(f.edition().is_err(), "{key}");
        }
        for key in ["repository_id", "paper_commit", "tex_sha256", "url"] {
            f.permit = json!([entry]);
            f.permit[0]["staging"][key] = json!("x");
            assert!(f.edition().is_err(), "{key}");
        }
        f.permit = json!([entry]);
        f.solver_root = format!("lean4human/{ID}");
        assert!(f.edition().is_err());
        f.solver_root = format!("lean4human-staging/{ID}");
        f.grant["authorize_zenodo"] = json!(!joint);
        assert!(f.edition().is_err());
        f.grant["authorize_zenodo"] = json!(joint);
        f.manifest["staging"] = entry["staging"].clone();
        f.permit[0]["manifest_sha256"] = json!(sha(&packed(&f.manifest)));
        assert!(f.edition().is_err());
        let mut f = Fixture::new(joint);
        f.controls.retain(|k, _| k == "git/ref/heads/main");
        assert_eq!(f.edition().is_ok(), !joint);
        f.controls.clear();
        assert!(f.edition().is_err());
    }
}

#[test]
fn staging_rechecks_the_exact_site_proof_release_and_artifact_bytes() {
    let mut f = Fixture::new(false);
    let original = f.detail.clone();
    for pointer in [
        "/repository/id",
        "/repository/url",
        "/target/digest",
        "/target/proofPath",
        "/acceptedSolution/mergeSha",
        "/acceptedSolution/githubId",
        "/inscription/proofSha",
        "/inscription/commitUrl",
        "/inscription/runId",
        "/inscription/runAttempt",
        "/inscription/verdict",
    ] {
        f.detail = original.clone();
        *f.detail.pointer_mut(pointer).unwrap() = Value::Null;
        assert!(f.edition().is_err(), "{pointer}");
    }
    f.detail = original;
    let original = f.paper.clone();
    for key in [
        "repository",
        "commit",
        "targetDigest",
        "tag",
        "pdfUrl",
        "sourceUrl",
        "pdfSha256",
        "sourceSha256",
        "texSha256",
    ] {
        f.paper = original.clone();
        f.paper[key] = json!("https://example.invalid/file");
        assert!(f.edition().is_err(), "{key}");
    }
    f.paper = original.clone();
    f.paper["texSha256"] = json!("0".repeat(64));
    f.permit[0]["staging"]["tex_sha256"] = f.paper["texSha256"].clone();
    assert!(f.edition().is_err());
    f.paper = original;
    f.permit[0]["staging"]["tex_sha256"] = f.paper["texSha256"].clone();
    f.public.pdf[0] ^= 1;
    assert!(f.edition().is_err());
    f.public.pdf[0] ^= 1;
    f.public.source[0] ^= 1;
    assert!(f.edition().is_err());
    f.public.source[0] ^= 1;
    f.paper["doi"] = json!("10.5281/zenodo.51");
    assert!(f.edition().is_ok());
    f.paper["doi"] = json!("10.5281/zenodo.52");
    assert!(
        f.edition().is_err(),
        "a conflicting public version DOI must not pass"
    );
}

const NOTES_REF: &str = "git/ref/heads/lean4human-notes";
const NOTES: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const MAIN: &str = "ffffffffffffffffffffffffffffffffffffffff";

struct Readback {
    fixture: Fixture,
    originals: BTreeMap<&'static str, Vec<u8>>,
    catalog_reads: std::cell::RefCell<Vec<(String, usize)>>,
    receipt: Vec<u8>,
    index: Value,
    detail: Value,
    hint: Value,
}
impl Readback {
    fn new(joint: bool) -> Self {
        Self::for_topic(joint, ALPHA)
    }
    fn for_topic(joint: bool, topic: Topic) -> Self {
        let fixture = Fixture::for_topic(joint, topic);
        let id = topic.id;
        let work = topic.work;
        let e = fixture.edition().unwrap();
        let r: Value = serde_json::from_slice(&e.receipt).unwrap();
        let mut detail = json!({"id":work,"revision":"1","kind":"note","previous_version":null,
            "published_on":"2026-12-25T13:43:33Z",
            "lean":{"revision":r["proof_sha"],"url":format!("https://github.com/lean4human-staging/{id}/blob/{}/lean/proofs/proposition/Solution.lean","b".repeat(40))},
            "problems":[{"name":id,"source":{"kind":"url","locator":site(id)}}]});
        for name in [
            "staging",
            "authorship",
            "authors",
            "abstract",
            "license",
            "title",
            "writing_credit",
        ] {
            detail[name] = r[name].clone();
        }
        for (kind, bytes) in [("pdf", e.pdf.len()), ("source", e.source.len())] {
            detail[kind] = json!({"url":format!("/api/v1/collected-papers/{work}/files/{kind}?version=1"),
                "bytes":bytes,"sha256":r[format!("{kind}_sha256")]});
        }
        if joint {
            detail["resolution_archive"] = json!({"marker":"lean4human-staging-zenodo-v1","authorized_at":detail["published_on"],
                "version":1,"pdf_sha256":r["pdf_sha256"],"source_sha256":r["source_sha256"]});
        } else {
            detail["archive"] =
                json!({"doi":"10.5281/zenodo.51","concept_doi":"10.5281/zenodo.50"});
        }
        Self {
            fixture,
            originals: BTreeMap::from([("paper.pdf", e.pdf), ("source.zip", e.source)]),
            catalog_reads: Default::default(),
            detail,
            index: json!({(work):sha(&e.receipt)}),
            receipt: e.receipt,
            hint: json!({}),
        }
    }
    fn control(&self, path: &str) -> Result<Value> {
        if path == NOTES_REF {
            return Ok(
                json!({"ref":"refs/heads/lean4human-notes","object":{"type":"commit","sha":NOTES}}),
            );
        }
        self.fixture.control(path)
    }
    fn verify(&self) -> Result<Value> {
        staging::readback(self, &|path| self.control(path))
    }
}
impl Fetch for Readback {
    fn fetch(&self, url: &str, cap: usize) -> Result<Vec<u8>> {
        let work = self.fixture.topic.work;
        let raw = "https://raw.githubusercontent.com/the-omega-institute/mathesis-catalog/";
        let public = format!(
            "https://mathesis-omega-research.apps.chrono-ai.fun/api/v1/collected-papers/{work}"
        );
        if let Some(path) = url.strip_prefix(raw) {
            self.catalog_reads.borrow_mut().push((path.into(), cap));
            if path == format!("{NOTES}/index.json") {
                return Ok(packed(&self.index));
            }
            if path == format!("{NOTES}/{work}/paper.json") {
                return Ok(self.receipt.clone());
            }
            if path == format!("{MAIN}/controls/lean4human-archives.json") {
                return Ok(packed(&self.hint));
            }
            if let Some(bytes) = path
                .strip_prefix(&format!("{NOTES}/{work}/"))
                .and_then(|name| self.originals.get(name))
            {
                ensure(bytes.len() <= cap, "oversized Catalog original")?;
                return Ok(bytes.clone());
            }
            return Err(Error::Invalid(format!("missing Catalog object {path}")));
        }
        if url == format!("{public}?version=1") {
            return Ok(packed(&self.detail));
        }
        if url == format!("{public}/files/pdf?version=1") {
            return Ok(self.fixture.public.pdf.clone());
        }
        if url == format!("{public}/files/source?version=1") {
            return Ok(self.fixture.public.source.clone());
        }
        self.fixture.fetch(url, cap)
    }
}

#[test]
fn staging_readback_preserves_the_personal_doi_and_requires_the_new_joint_marker() {
    let mut private = Readback::new(false);
    let personal = private.verify().unwrap();
    assert_eq!(personal["verified"]["doi"], "10.5281/zenodo.51");
    assert!(personal.get("handoff").is_none());
    private.detail["resolution_archive"] = Value::Null;
    assert!(private.verify().is_err());
    let mut joint = Readback::new(true);
    let handoff = joint.verify().unwrap();
    assert_eq!(handoff["publication"], "not_performed");
    assert_eq!(handoff["status"], "manual_upload_required");
    assert_eq!(
        handoff["handoff"]["creators"][1]["person_or_org"]["type"],
        "organizational"
    );
    joint.detail["resolution_archive"]["marker"] = json!("lean4human-zenodo-v1");
    assert!(joint.verify().is_err());
    assert!(crate::cli::execute(vec![
        "resolution-notes".into(),
        "staging-readback".into(),
        "--apply".into()
    ])
    .is_err());
}

#[test]
fn staging_readback_requires_a_current_same_edition_and_frozen_receipt() {
    let mut r = Readback::new(true);
    let original = r.detail.clone();
    for path in [
        "/lean/url",
        "/lean/revision",
        "/problems/0/source/locator",
        "/revision",
        "/staging/repository_id",
        "/staging/tex_sha256",
        "/staging/paper_commit",
        "/authorship/company_approval",
        "/writing_credit/commit",
        "/resolution_archive/authorized_at",
        "/resolution_archive/pdf_sha256",
        "/source/url",
        "/pdf/bytes",
    ] {
        r.detail = original.clone();
        *r.detail.pointer_mut(path).unwrap() = json!("changed");
        assert!(r.verify().is_err(), "{path}");
    }
    r.detail = original;
    r.detail["staging"]["extra"] = Value::Null;
    assert!(r.verify().is_err());
    r.detail["staging"].as_object_mut().unwrap().remove("extra");
    r.receipt.push(b' ');
    assert!(r.verify().is_err());
    r.index[WORK] = json!(sha(&r.receipt));
    assert!(r.verify().is_err());
    r.receipt.pop();
    r.index[WORK] = json!(sha(&r.receipt));
    r.fixture.permit = json!([]);
    assert!(r.verify().is_err());
}

#[test]
fn staging_joint_citation_checks_the_organization_and_exact_concept() {
    let mut f = Readback::new(true);
    let doi = "10.5281/zenodo.51";
    f.hint = json!({(WORK):{"version":1,"company_approval":"e".repeat(40),"doi":doi}});
    f.fixture.public.datacite["data"]["attributes"]["creators"]
        .as_array_mut()
        .unwrap()
        .push(json!({"name":"The Omega Institute","nameType":"Personal"}));
    assert!(f.verify().is_err());
    f.fixture.public.datacite["data"]["attributes"]["creators"][1]["nameType"] =
        json!("Organizational");
    let report = f.verify().unwrap();
    assert_eq!(report["verified"]["doi"], doi);
    assert!(report.get("handoff").is_none());
    f.hint[WORK]["company_approval"] = json!("b".repeat(40));
    assert!(f.verify().is_err());
    f.hint = json!({});
    f.detail["archive"] = json!({"doi":doi,"concept_doi":"10.5281/zenodo.50"});
    f.fixture.paper["doi"] = json!(doi);
    assert_eq!(f.verify().unwrap()["publication"], "retained");
    f.detail["archive"]["concept_doi"] = json!(doi);
    assert!(f.verify().is_err());
}

#[test]
fn staging_readback_rejects_missing_or_different_catalog_originals() {
    for joint in [true, false] {
        for name in ["paper.pdf", "source.zip"] {
            let mut f = Readback::new(joint);
            let mut bytes = f.originals.remove(name).unwrap();
            assert!(f.verify().is_err(), "missing {name}, joint={joint}");
            bytes[0] ^= 1;
            f.originals.insert(name, bytes);
            assert!(f.verify().is_err(), "changed {name}, joint={joint}");
            f.originals.get_mut(name).unwrap().pop();
            assert!(f.verify().is_err(), "truncated {name}, joint={joint}");
        }
    }
}

#[test]
fn staging_readback_pins_the_index_receipt_originals_and_citation_to_their_revisions() {
    for joint in [true, false] {
        let f = Readback::new(joint);
        let refs = std::cell::RefCell::new(Vec::new());
        let report = staging::readback(&f, &|path| {
            if path.starts_with("git/ref/") {
                refs.borrow_mut().push(path.to_owned());
            }
            f.control(path)
        })
        .unwrap();
        assert_eq!(
            refs.into_inner(),
            [
                "git/ref/heads/main",
                NOTES_REF,
                NOTES_REF,
                "git/ref/heads/main"
            ]
        );
        assert_eq!(report["notes_commit"], NOTES);
        assert_eq!(report["controls_commit"], MAIN);
        let mut expected = vec![
            (format!("{NOTES}/index.json"), 1000 * 1024),
            (format!("{NOTES}/{WORK}/paper.json"), 128 * 1024),
            (
                format!("{NOTES}/{WORK}/paper.pdf"),
                f.fixture.public.pdf.len(),
            ),
            (
                format!("{NOTES}/{WORK}/source.zip"),
                f.fixture.public.source.len(),
            ),
        ];
        if joint {
            expected.push((
                format!("{MAIN}/controls/lean4human-archives.json"),
                1024 * 1024,
            ));
        }
        assert_eq!(f.catalog_reads.into_inner(), expected);
    }
}

#[test]
fn staging_readback_stops_at_an_absent_index_entry() {
    let mut f = Readback::new(true);
    f.index = json!({});
    assert!(f.verify().is_err());
    assert_eq!(
        f.catalog_reads.into_inner(),
        [(format!("{NOTES}/index.json"), 1000 * 1024)]
    );
}

#[test]
fn staging_readback_rejects_invalid_refs_or_a_change_of_control_revision() {
    let f = Readback::new(true);
    for invalid in [NOTES_REF, "git/ref/heads/main"] {
        for (pointer, value) in [
            ("/ref", "refs/heads/elsewhere"),
            ("/object/type", "tree"),
            ("/object/sha", "main"),
            ("/object/sha", "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaA"),
        ] {
            let result = staging::readback(&f, &|path| {
                let mut data = f.control(path)?;
                if path == invalid {
                    *data.pointer_mut(pointer).unwrap() = json!(value);
                }
                Ok(data)
            });
            assert!(
                result.is_err(),
                "accepted {invalid} with {pointer} = {value}"
            );
        }
    }
    for changed in [NOTES_REF, "git/ref/heads/main"] {
        let seen = std::cell::Cell::new(false);
        let result = staging::readback(&f, &|path| {
            let mut data = f.control(path)?;
            if path == changed && seen.replace(true) {
                data["object"]["sha"] = json!("9".repeat(40));
            }
            Ok(data)
        });
        assert!(result.is_err());
    }
}
#[test]
fn staging_switches_edition_by_permit_without_reusing_the_other_approval() {
    for topic in [ALPHA, BETA] {
        for joint in [true, false] {
            let mut r = Readback::for_topic(joint, topic);
            r.index["other-unrelated-entry"] = json!("0".repeat(64));
            let report = r.verify().unwrap();
            assert_eq!(report["work"], topic.work);
            assert_eq!(report["problem"], topic.id);
            assert_eq!(report["target_sha256"], topic.digit.repeat(64));
            assert_eq!(
                report["status"],
                if joint {
                    "manual_upload_required"
                } else {
                    "verified"
                }
            );
            let other = Fixture::for_topic(joint, if topic.id == ID { BETA } else { ALPHA });
            if joint {
                r.fixture.controls = other.controls;
                assert!(r.verify().is_err());
            }
            r.fixture.permit = other.permit;
            assert!(r.verify().is_err());
        }
    }
}

#[test]
fn staging_verifies_root_ids_and_rejects_cross_site_readback() {
    let mut f = Readback::new(false);
    f.fixture.solver_id = BETA.root;
    assert!(f.verify().is_err());
    f.fixture.solver_id = ALPHA.root;
    f.fixture.detail["repository"]["id"] = json!(BETA.root.to_string());
    f.fixture.permit[0]["staging"]["repository_id"] = json!(BETA.root.to_string());
    assert!(f.fixture.edition().is_err());
    let mut f = Readback::new(false);
    f.fixture.writer_root = format!("lean4human/{ID}");
    f.fixture.solver_root = f.fixture.writer_root.clone();
    f.fixture.detail["repository"]["url"] = json!(format!("https://github.com/lean4human/{ID}"));
    assert!(
        matches!(f.verify(), Err(Error::Invalid(reason)) if reason.contains("staging permit differs"))
    );
    // A same-named, independently verified production fork needs no staging permit.
    f.fixture.permit = json!([]);
    f.fixture.controls.clear();
    let edition = f.fixture.edition().unwrap();
    assert_eq!(
        edition.work,
        "lean4human-4e8d84702de11b7daef7f61a9eb0d0950d44e5e9c8fa6e8eacd6a4aeba2c8f09"
    );
    let receipt: Value = serde_json::from_slice(&edition.receipt).unwrap();
    assert!(receipt.get("staging").is_none());
    assert!(edition.staging_main.is_none());
}

#[test]
fn staging_bad_permit_stops_before_reading_notes() {
    let mut f = Readback::new(false);
    let entry = f.fixture.permit[0].clone();
    let mut positional = entry.clone();
    positional["staging"] = json!([
        entry["staging"]["repository_id"],
        entry["staging"]["paper_commit"],
        entry["staging"]["tex_sha256"]
    ]);
    for invalid in [
        json!([]),
        json!([entry, entry]),
        json!([{"problem":ID}]),
        json!([[
            entry["problem"],
            entry["github_id"],
            entry["login"],
            entry["commit"],
            entry["manifest_sha256"],
            entry["staging"]
        ]]),
        json!([positional]),
    ] {
        f.fixture.permit = invalid;
        assert!(f.verify().is_err());
    }
    for (path, value) in [
        ("/problem", json!("L4H-../other")),
        ("/login", json!("invalid/owner")),
        ("/commit", json!("main")),
        ("/github_id", json!(0)),
        ("/staging/repository_id", json!("0")),
        ("/staging/repository_id", json!("0900001")),
        ("/staging/repository_id", json!(900001)),
        ("/staging/tex_sha256", json!("A".repeat(64))),
        ("/staging/paper_commit", json!("HEAD")),
        ("/manifest_sha256", json!("bad")),
    ] {
        f.fixture.permit = json!([entry]);
        *f.fixture.permit[0].pointer_mut(path).unwrap() = value;
        assert!(f.verify().is_err(), "{path}");
    }
    assert!(f.catalog_reads.into_inner().is_empty());
}

#[test]
fn staging_target_is_bound_by_the_exact_manifest_and_release() {
    let mut f = Fixture::new(false);
    let other = json!(BETA.digit.repeat(64));
    f.paper["targetDigest"] = other.clone();
    assert!(f.edition().is_err());
    f.detail["target"]["digest"] = other.clone();
    assert!(f.edition().is_err());
    f.manifest["target_sha256"] = other;
    assert!(
        f.edition().is_err(),
        "the original permit must not cover a changed manifest"
    );
}
