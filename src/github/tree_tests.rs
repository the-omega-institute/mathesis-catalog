use super::*;
use std::{cell::RefCell, collections::VecDeque};

const REPO: &str = "fixture";
const PATH: &str = "/repos/mathesis-papers/fixture/git/trees";
const BLOB_PATH: &str = "/repos/mathesis-papers/fixture/git/blobs";
const CONTENT: &[u8] = b"staged immutable bytes";
const PAGES: &str = "mathesis-papers.github.io";

struct PagesGit {
    repo: &'static str,
    baseline: State,
    entries: BTreeMap<String, Value>,
    objects: usize,
    reads: usize,
    commits: usize,
    refs: usize,
    corrupt_second_read: bool,
}

impl PagesGit {
    fn new(corrupt_second_read: bool) -> Self {
        let mut entries = BTreeMap::new();
        for (path, mode) in [
            ("swap", "100644"),
            ("collapse/child", "100644"),
            ("unmanaged", "120000"),
            ("CNAME", "100644"),
        ] {
            entries.insert(
                path.into(),
                json!({"path":path,"mode":mode,"type":"blob","sha":blob_sha(path.as_bytes())}),
            );
        }
        Self {
            repo: PAGES,
            baseline: State {
                branch: "main".into(),
                parent: "a".repeat(40),
                tree: "b".repeat(40),
                entries: entries.clone(),
            },
            entries,
            objects: 0,
            reads: 0,
            commits: 0,
            refs: 0,
            corrupt_second_read,
        }
    }

    fn oid(&self) -> String {
        if self.objects == 0 {
            self.baseline.tree.clone()
        } else {
            format!("{:040x}", self.objects)
        }
    }
}

impl Api for PagesGit {
    fn call(
        &mut self,
        method: &str,
        path: &str,
        data: Option<&Value>,
        _: bool,
    ) -> Result<Option<Value>> {
        let prefix = format!("/repos/{ORG}/{}/git/", self.repo);
        let response = match (method, path.strip_prefix(&prefix).unwrap()) {
            ("POST", "blobs") => {
                assert_eq!(self.objects, 0);
                let body = data.unwrap();
                assert_eq!(body["encoding"], "base64");
                json!({"sha":blob_sha(&unb64(s(&body["content"])).unwrap())})
            }
            ("POST", "trees") => {
                assert_eq!(self.reads, self.objects);
                let body = data.unwrap();
                assert_eq!(body["base_tree"], self.oid());
                let changes = body["tree"].as_array().unwrap();
                if self.objects == 0 {
                    assert_eq!(changes.len(), 2);
                    assert_eq!(changes[0]["path"], "collapse/child");
                    assert_eq!(changes[1]["path"], "swap");
                    assert!(changes[..2].iter().all(|row| row["sha"].is_null()));
                }
                assert!(changes.len() <= PAGES_TREE_BATCH);
                for row in changes {
                    let path = s(&row["path"]);
                    if row["sha"].is_null() {
                        assert!(self.entries.remove(path).is_some());
                    } else {
                        self.entries.insert(path.into(), row.clone());
                    }
                }
                self.objects += 1;
                json!({"sha":self.oid()})
            }
            ("GET", suffix) if suffix == format!("trees/{}?recursive=1", self.oid()) => {
                self.reads += 1;
                let mut rows: Vec<_> = self.entries.values().cloned().collect();
                if self.corrupt_second_read && self.reads == 2 {
                    let row = rows
                        .iter_mut()
                        .find(|row| row["path"] == "unmanaged")
                        .unwrap();
                    row["mode"] = json!("100644");
                }
                json!({"sha":self.oid(),"truncated":false,"tree":rows})
            }
            ("POST", "commits") => {
                self.commits += 1;
                assert_eq!(self.reads, self.objects);
                let body = data.unwrap();
                assert_eq!(body["tree"], self.oid());
                assert_eq!(body["parents"], json!([self.baseline.parent]));
                json!({"sha":"c".repeat(40)})
            }
            ("PATCH", "refs/heads/main") => {
                self.refs += 1;
                assert_eq!(self.commits, 1);
                assert_eq!(data.unwrap(), &json!({"sha":"c".repeat(40),"force":false}));
                json!({})
            }
            _ => panic!("unexpected Pages operation {method} {path}"),
        };
        Ok(Some(response))
    }
}

#[test]
fn pages_sync_verifies_each_subtree_before_one_commit_and_ref() {
    let mut files: BTreeMap<_, _> = (0..PAGES_TREE_BATCH * 2 - 3)
        .map(|index| {
            (
                format!("works/{index}/index.html"),
                format!("page {index}").into_bytes(),
            )
        })
        .collect();
    files.insert("swap/child".into(), b"new child".to_vec());
    files.insert("collapse".into(), b"new leaf".to_vec());
    for corrupt in [false, true] {
        let mut github = PagesGit::new(corrupt);
        let baseline = github.baseline.clone();
        let result = github.sync(
            PAGES,
            &files,
            &|path| path != "unmanaged" && path != "CNAME",
            "publish Pages",
            Some(baseline.clone()),
            &BTreeMap::new(),
        );
        if corrupt {
            assert!(result
                .unwrap_err()
                .to_string()
                .contains("unexpected or duplicate leaves"));
            assert_eq!(
                (github.objects, github.reads, github.commits, github.refs),
                (2, 2, 0, 0)
            );
        } else {
            assert_eq!(result.unwrap()["changed_paths"], PAGES_TREE_BATCH * 2 + 1);
            assert_eq!(
                (github.objects, github.reads, github.commits, github.refs),
                (3, 3, 1, 1)
            );
            assert_eq!(github.entries.len(), files.len() + 2);
            for path in ["unmanaged", "CNAME"] {
                assert_eq!(github.entries[path], baseline.entries[path]);
            }
        }
    }
}

#[test]
fn doi_paper_sync_batches_414_sha_only_changes_before_one_commit_and_ref() {
    const PAPER: &str = "10.5281-zenodo.24626945-human-in-the-loop-automated-research-verification-centered-scientific";
    // Exercise the failed request's 414-change size with file/directory transitions.
    let mut files: BTreeMap<_, _> = (0..410)
        .map(|index| {
            (
                format!("works/{index}/index.html"),
                format!("page {index}").into_bytes(),
            )
        })
        .collect();
    files.insert("swap/child".into(), b"new child".to_vec());
    files.insert("collapse".into(), b"new leaf".to_vec());
    for corrupt in [false, true] {
        let mut github = PagesGit::new(corrupt);
        github.repo = PAPER;
        let baseline = github.baseline.clone();
        let result = github.sync(
            PAPER,
            &files,
            &|path| path != "unmanaged" && path != "CNAME",
            "publish original paper projection",
            Some(baseline.clone()),
            &BTreeMap::new(),
        );
        if corrupt {
            assert!(result
                .unwrap_err()
                .to_string()
                .contains("unexpected or duplicate leaves"));
            assert_eq!(
                (github.objects, github.reads, github.commits, github.refs),
                (2, 2, 0, 0)
            );
        } else {
            assert_eq!(result.unwrap()["changed_paths"], 414);
            assert_eq!(
                (github.objects, github.reads, github.commits, github.refs),
                (5, 5, 1, 1)
            );
            assert_eq!(github.entries.len(), files.len() + 2);
            for path in ["unmanaged", "CNAME"] {
                assert_eq!(github.entries[path], baseline.entries[path]);
            }
        }
    }
}

#[test]
fn pages_composition_rejects_duplicate_paths_and_leaf_prefix_conflicts() {
    for paths in [["duplicate", "duplicate"], ["swap/child", "other"]] {
        let mut github = PagesGit::new(false);
        let state = github.baseline.clone();
        let changes = paths
            .map(|path| json!({"path":path,"mode":"100644","type":"blob","sha":blob_sha(CONTENT)}));
        assert!(create_pages_tree(&mut github, PAGES, &state, &changes, &BTreeMap::new()).is_err());
        assert_eq!(
            (github.objects, github.reads, github.commits, github.refs),
            (0, 0, 0, 0)
        );
    }
}

#[test]
fn prepared_json_uses_bounded_inline_trees_with_exact_unicode_bytes_and_no_blob_posts() {
    struct InlineGit {
        inner: PagesGit,
    }
    impl Api for InlineGit {
        fn call(
            &mut self,
            method: &str,
            path: &str,
            data: Option<&Value>,
            missing: bool,
        ) -> Result<Option<Value>> {
            let tree_path = format!("/repos/{ORG}/{PAGES}/git/trees");
            assert!(
                !(method == "POST" && path.ends_with("/git/blobs")),
                "prepared text must not upload one blob per file"
            );
            if method == "POST" && path == tree_path {
                let body = data.unwrap();
                assert_eq!(body["base_tree"], self.inner.oid());
                let rows = body["tree"].as_array().unwrap();
                assert!(rows.len() <= PAGES_TREE_BATCH);
                assert_eq!(self.inner.objects, self.inner.reads);
                for row in rows {
                    assert!(
                        row.get("sha").is_none(),
                        "Git API accepts content or SHA, not both"
                    );
                    let content = row["content"].as_str().unwrap();
                    let path = s(&row["path"]);
                    self.inner.entries.insert(
                        path.into(),
                        json!({"path":path,"mode":row["mode"],
                        "type":"blob","sha":blob_sha(content.as_bytes())}),
                    );
                }
                self.inner.objects += 1;
                return Ok(Some(json!({"sha":self.inner.oid()})));
            }
            self.inner.call(method, path, data, missing)
        }
    }
    let files: BTreeMap<_, _> = (0..PAGES_TREE_BATCH * 2 + 1)
        .map(|n| {
            (
                format!("prepared-paper-targets/{n:064x}.json"),
                packed(
                    &json!({"statement":"命题 α ≤ β; \\\\ and \"quotes\"\nnext line", "index":n}),
                ),
            )
        })
        .collect();
    for corrupt in [false, true] {
        let mut api = InlineGit {
            inner: PagesGit::new(corrupt),
        };
        let baseline = api.inner.baseline.clone();
        let result = api.sync(
            PAGES,
            &files,
            &|path| path.starts_with("prepared-paper-targets/"),
            "publish prepared data",
            Some(baseline.clone()),
            &BTreeMap::new(),
        );
        if corrupt {
            assert!(result.is_err());
            assert_eq!((api.inner.commits, api.inner.refs), (0, 0));
        } else {
            assert_eq!(result.unwrap()["changed_paths"], files.len());
            assert_eq!(
                (
                    api.inner.objects,
                    api.inner.reads,
                    api.inner.commits,
                    api.inner.refs
                ),
                (3, 3, 1, 1)
            );
            for (path, bytes) in &files {
                assert_eq!(api.inner.entries[path]["sha"], blob_sha(bytes));
            }
            for (path, row) in baseline.entries {
                assert_eq!(api.inner.entries[&path], row);
            }
        }
    }
    let path = format!("prepared-paper-targets/{}.json", "a".repeat(64));
    assert_eq!(inline_prepared_json("catalog", &path, b"{}"), Some("{}"));
    assert!(inline_prepared_json("production-state", &path, b"{}").is_none());
    assert!(inline_prepared_json(PAGES, "unmanaged.json", b"{}").is_none());
    assert!(inline_prepared_json(PAGES, &path, &[0xff]).is_none());
    assert!(inline_prepared_json(PAGES, &path, &vec![b'x'; 256 * 1024 + 1]).is_none());
}

fn unavailable(sha: String) -> Error {
    Error::GitTreeBlobUnavailable {
        path: PATH.into(),
        sha,
        diagnostic: String::new(),
    }
}

fn tree_observation_refusal(path: &str) -> Error {
    let mut error = http_at(422, "GET", path.split('?').next().unwrap());
    if let Error::Http { diagnostic, .. } = &mut error {
        *diagnostic = format!(
            "; github={}",
            json!({
                "message_sha256":"802e89694388ef1e5c966d8ce4055c456e2a5e0fcf2af059e41dd88dd9e6e067",
                "response_prefix_bytes":164,
                "response_prefix_sha256":"9aa3b16b4ac72e8416868eea03fb74481e7c94aed7a4fd383044e5ab58c79d77"
            })
        );
    }
    error
}

#[test]
fn tree_readback_is_bounded_and_excludes_unrelated_refusals() {
    struct Refused<'a> {
        path: &'a str,
        observed: bool,
        calls: usize,
    }
    impl Api for Refused<'_> {
        fn call(
            &mut self,
            method: &str,
            path: &str,
            body: Option<&Value>,
            missing: bool,
        ) -> Result<Option<Value>> {
            assert_eq!(
                (method, path, body, missing),
                ("GET", self.path, None, false)
            );
            self.calls += 1;
            if self.observed {
                Err(tree_observation_refusal(path))
            } else {
                Err(http_at(422, "GET", path.split('?').next().unwrap()))
            }
        }
    }
    const PAPER: &str = "10.5281-zenodo.25246849-fixture";
    let oid = "c".repeat(40);
    let endpoint = format!("/repos/{ORG}/{PAPER}/git/trees/{oid}");
    assert!(!created_tree_refused(
        &tree_observation_refusal(&endpoint),
        PATH
    ));
    for (repo, observed, calls) in [
        (PAPER, true, 4),
        (PAPER, false, 1),
        (PAGES, true, 1),
        ("production-state", true, 1),
    ] {
        let path = format!("/repos/{ORG}/{repo}/git/trees/{oid}?recursive=1");
        let mut api = Refused {
            path: &path,
            observed,
            calls: 0,
        };
        let waits = RefCell::new(vec![]);
        assert!(read_created_tree(&mut api, repo, "main", |_| unreachable!()).is_err());
        assert_eq!(api.calls, 0);
        assert!(matches!(
            read_created_tree(&mut api, repo, &oid, |d| waits.borrow_mut().push(d)),
            Err(Error::Http { status: 422, .. })
        ));
        assert_eq!(api.calls, calls);
        assert_eq!(
            waits.into_inner(),
            GIT_OBJECT_RETRY_DELAYS.map(Duration::from_secs)[..calls - 1]
        );
    }
}

#[cfg(feature = "pipeline")]
#[test]
fn paper_control_pin_uses_original_inline_bytes_and_requires_exact_tree_readback() {
    const PAPER: &str =
        "10.5281-zenodo.24577685-proof-of-hardin-s-recurrence-for-two-defect-strips";
    const LOCK: &str = crate::control_pin::LOCK;
    struct PinGit {
        bytes: Vec<u8>,
        entries: BTreeMap<String, Value>,
        corrupt: bool,
        reads: usize,
        delayed: bool,
        commits: usize,
        refs: usize,
    }
    impl Api for PinGit {
        fn call(
            &mut self,
            method: &str,
            path: &str,
            data: Option<&Value>,
            _: bool,
        ) -> Result<Option<Value>> {
            let prefix = format!("/repos/{ORG}/{PAPER}/git/");
            let result = match (method, path.strip_prefix(&prefix).unwrap()) {
                ("POST", "trees") => {
                    let body = data.unwrap();
                    assert_eq!(body["base_tree"], "b".repeat(40));
                    let rows = body["tree"].as_array().unwrap();
                    assert_eq!(rows.len(), 1);
                    let row = &rows[0];
                    assert_eq!(row["path"], LOCK);
                    assert_eq!(row["mode"], "100644");
                    assert_eq!(row["type"], "blob");
                    assert!(row.get("sha").is_none());
                    assert_eq!(row["content"].as_str().unwrap().as_bytes(), self.bytes);
                    self.entries.insert(
                        LOCK.into(),
                        json!({"path":LOCK,"mode":"100644","type":"blob",
                            "sha":blob_sha(&self.bytes)}),
                    );
                    json!({"sha":"c".repeat(40)})
                }
                ("GET", suffix) if suffix == format!("trees/{}?recursive=1", "c".repeat(40)) => {
                    self.reads += 1;
                    if self.delayed && self.reads == 1 {
                        return Err(tree_observation_refusal(path));
                    }
                    let mut rows: Vec<_> = self.entries.values().cloned().collect();
                    if self.corrupt {
                        rows.iter_mut().find(|row| row["path"] == LOCK).unwrap()["sha"] =
                            json!("f".repeat(40));
                    }
                    json!({"sha":"c".repeat(40),"truncated":false,"tree":rows})
                }
                ("POST", "commits") => {
                    assert_eq!(self.reads, 1 + usize::from(self.delayed));
                    let body = data.unwrap();
                    assert_eq!(body["tree"], "c".repeat(40));
                    assert_eq!(body["parents"], json!(["a".repeat(40)]));
                    self.commits += 1;
                    json!({"sha":"e".repeat(40)})
                }
                ("PATCH", "refs/heads/main") => {
                    assert_eq!(self.commits, 1);
                    assert_eq!(data.unwrap(), &json!({"sha":"e".repeat(40),"force":false}));
                    self.refs += 1;
                    json!({})
                }
                _ => panic!("unexpected control-pin operation {method} {path}"),
            };
            Ok(Some(result))
        }
    }
    // Preserve whitespace and a saved revision that differs from this build.
    let bytes = format!(
        " {{\n  \"schema\":\"mathesis.catalog-control-pin.v1\",\n  \"repository\":\"mathesis-papers/catalog\",\n  \"revision\":\"bc9c38ecb2e5760806d28a219c4305a2662e556f\"\n }}\n"
    ).into_bytes();
    let untouched = json!({"path":"Target.lean","mode":"100644","type":"blob",
        "sha":blob_sha(b"original target bytes")});
    for (corrupt, delayed) in [(false, true), (true, true), (false, false), (true, false)] {
        let entries = BTreeMap::from([("Target.lean".into(), untouched.clone())]);
        let baseline = State {
            branch: "main".into(),
            parent: "a".repeat(40),
            tree: "b".repeat(40),
            entries: entries.clone(),
        };
        let mut api = PinGit {
            bytes: bytes.clone(),
            entries,
            corrupt,
            delayed,
            reads: 0,
            commits: 0,
            refs: 0,
        };
        let result = api.sync(
            PAPER,
            &BTreeMap::from([(LOCK.into(), bytes.clone())]),
            &|path| path == LOCK,
            "retain the original paper control pin",
            Some(baseline),
            &BTreeMap::new(),
        );
        assert_eq!(api.reads, 1 + usize::from(delayed));
        assert_eq!(api.entries["Target.lean"], untouched);
        if corrupt {
            assert!(result.is_err());
            assert_eq!((api.commits, api.refs), (0, 0));
        } else {
            assert_eq!(result.unwrap()["changed_paths"], 1);
            assert_eq!((api.commits, api.refs), (1, 1));
        }
    }

    assert_eq!(
        inline_tree_text(PAPER, LOCK, "100644", &bytes)
            .unwrap()
            .as_bytes(),
        bytes
    );
    for repo in ["catalog", "production-state", PAGES, "unrelated-paper"] {
        assert!(inline_tree_text(repo, LOCK, "100644", &bytes).is_none());
    }
    for mode in ["100755", "120000"] {
        assert!(inline_tree_text(PAPER, LOCK, mode, &bytes).is_none());
    }
    assert!(inline_tree_text(PAPER, "another-lock.json", "100644", &bytes).is_none());
    for bad in [
        b"{}".to_vec(),
        vec![b' '; 4097],
        vec![0xff],
        packed(
            &json!({"schema":"mathesis.catalog-control-pin.v1", "repository":"other/catalog", "revision":"a".repeat(40)}),
        ),
        packed(
            &json!({"schema":"mathesis.catalog-control-pin.v1", "repository":"mathesis-papers/catalog", "revision":"not-a-commit"}),
        ),
        packed(
            &json!({"schema":"mathesis.catalog-control-pin.v1", "repository":"mathesis-papers/catalog", "revision":"a".repeat(40), "extra":true}),
        ),
    ] {
        assert!(inline_tree_text(PAPER, LOCK, "100644", &bad).is_none());
    }
}

fn http(status: u16, method: &str) -> Error {
    http_at(status, method, PATH)
}

fn http_at(status: u16, method: &str, path: &str) -> Error {
    Error::Http {
        service: "GitHub".into(),
        method: method.into(),
        path: path.into(),
        status,
        code: None,
        field: None,
        diagnostic: String::new(),
    }
}

struct Git {
    request: Value,
    trees: VecDeque<Result<Value>>,
    blobs: VecDeque<Result<Vec<u8>>>,
    reads: usize,
    posts: usize,
    waits: Vec<Duration>,
}

impl Git {
    fn new(trees: Vec<Result<Value>>, blobs: Vec<Result<Vec<u8>>>) -> Self {
        Self {
            request: json!({"base_tree":"a".repeat(40),"tree":[{"path":"paper.json","mode":"100644","type":"blob","sha":blob_sha(CONTENT)}]}),
            trees: trees.into(),
            blobs: blobs.into(),
            reads: 0,
            posts: 0,
            waits: vec![],
        }
    }

    fn create(&mut self) -> Result<Value> {
        let request = self.request.clone();
        let waits = RefCell::new(vec![]);
        let result = create_tree(
            self,
            REPO,
            &request,
            &BTreeMap::from([(blob_sha(CONTENT), (CONTENT.len(), sha(CONTENT)))]),
            |delay| waits.borrow_mut().push(delay),
        );
        self.waits = waits.into_inner();
        result
    }
}

impl Api for Git {
    fn call(
        &mut self,
        method: &str,
        path: &str,
        body: Option<&Value>,
        _: bool,
    ) -> Result<Option<Value>> {
        assert_eq!((method, path), ("POST", PATH));
        assert_eq!(
            legacy_json(body.unwrap(), false, true),
            legacy_json(&self.request, false, true)
        );
        self.posts += 1;
        self.trees.pop_front().unwrap().map(Some)
    }

    fn blob(&mut self, repo: &str, entry: &Value) -> Result<Vec<u8>> {
        assert_eq!(repo, REPO);
        assert_eq!(entry["sha"], blob_sha(CONTENT));
        self.reads += 1;
        self.blobs.pop_front().unwrap()
    }
}

#[test]
fn retries_only_same_tree_after_the_uploaded_blob_is_read_back() {
    let tree = json!({"sha":"b".repeat(40)});
    let mut git = Git::new(
        vec![Err(unavailable(blob_sha(CONTENT))), Ok(tree.clone())],
        vec![Err(http(404, "GET")), Ok(CONTENT.to_vec())],
    );
    assert_eq!(git.create().unwrap(), tree);
    assert_eq!((git.posts, git.reads), (2, 2));
}

#[test]
fn unavailable_unrelated_or_corrupt_object_cannot_advance_the_tree() {
    for (refusal, reads, expected_reads) in [
        (http(422, "POST"), vec![], 0),
        (unavailable("f".repeat(40)), vec![], 0),
        (
            unavailable(blob_sha(CONTENT)),
            vec![Ok(vec![b'x'; CONTENT.len()])],
            1,
        ),
        (
            unavailable(blob_sha(CONTENT)),
            (0..4).map(|_| Err(http(404, "GET"))).collect(),
            4,
        ),
    ] {
        let mut git = Git::new(vec![Err(refusal)], reads);
        assert!(git.create().is_err());
        assert_eq!((git.posts, git.reads), (1, expected_reads));
    }
}

#[test]
fn retries_the_exact_tree_body_after_github_server_errors_without_reading_blobs() {
    let tree = json!({"sha":"b".repeat(40)});
    for status in [500, 502, 503, 504] {
        let mut git = Git::new(vec![Err(http(status, "POST")), Ok(tree.clone())], vec![]);
        assert_eq!(git.create().unwrap(), tree);
        assert_eq!((git.posts, git.reads), (2, 0));
        assert_eq!(git.waits, [Duration::from_secs(1)]);
    }
}

#[test]
fn tree_gateway_retries_have_one_budget_across_blob_visibility_recovery() {
    let mut git = Git::new(
        vec![
            Err(http(503, "POST")),
            Err(unavailable(blob_sha(CONTENT))),
            Err(http(500, "POST")),
            Err(http(504, "POST")),
            Err(http(502, "POST")),
        ],
        vec![Ok(CONTENT.to_vec())],
    );
    assert!(matches!(git.create(), Err(Error::Http { status: 502, .. })));
    assert_eq!((git.posts, git.reads), (5, 1));
    assert_eq!(git.waits, [1, 1, 2, 4].map(Duration::from_secs));
}

#[test]
fn tree_gateway_retry_excludes_other_statuses_and_transport_errors() {
    let errors = [401, 403, 422, 429, 501]
        .map(|status| http(status, "POST"))
        .into_iter()
        .chain([
            http(502, "GET"),
            Error::Http {
                service: "GitHub".into(),
                method: "POST".into(),
                path: "/app/installations/1/access_tokens".into(),
                status: 502,
                code: None,
                field: None,
                diagnostic: String::new(),
            },
            Error::Uncertain("GitHub POST transport failed".into()),
        ]);
    for error in errors {
        let expected = error.to_string();
        let mut git = Git::new(vec![Err(error)], vec![]);
        assert_eq!(git.create().unwrap_err().to_string(), expected);
        assert_eq!((git.posts, git.reads), (1, 0));
        assert!(git.waits.is_empty());
    }
}

#[test]
fn sync_writes_no_commit_or_ref_when_a_tree_retry_is_refused() {
    struct TreeRefused {
        calls: usize,
        tree_body: Option<Value>,
    }
    impl Api for TreeRefused {
        fn call(
            &mut self,
            method: &str,
            path: &str,
            body: Option<&Value>,
            _: bool,
        ) -> Result<Option<Value>> {
            self.calls += 1;
            match self.calls {
                1 => {
                    assert_eq!(
                        (method, path),
                        ("POST", "/repos/mathesis-papers/fixture/git/blobs")
                    );
                    Ok(Some(json!({"sha":blob_sha(CONTENT)})))
                }
                2 => {
                    assert_eq!((method, path), ("POST", PATH));
                    self.tree_body = body.cloned();
                    Err(http(502, "POST"))
                }
                3 => {
                    assert_eq!((method, path), ("POST", PATH));
                    assert_eq!(body, self.tree_body.as_ref());
                    Err(http(403, "POST"))
                }
                _ => panic!("unexpected write {method} {path}"),
            }
        }
    }
    let mut git = TreeRefused {
        calls: 0,
        tree_body: None,
    };
    let state = State {
        branch: "main".into(),
        parent: "a".repeat(40),
        tree: "b".repeat(40),
        entries: BTreeMap::new(),
    };
    let error = git
        .sync(
            REPO,
            &BTreeMap::from([("paper.json".into(), CONTENT.to_vec())]),
            &|_| true,
            "fixture",
            Some(state),
            &BTreeMap::new(),
        )
        .unwrap_err();
    assert!(matches!(error, Error::Http { status: 403, .. }));
    assert_eq!(git.calls, 3);
}

#[test]
fn matches_only_the_observed_github_tree_rejection() {
    let oid = "1293e3c6da7949692ac4d001d9490bb86b2ad672";
    let message = format!("tree.sha {oid} is not a valid blob");
    assert_eq!(
        sha(message.as_bytes()),
        "e489faa867aa7e09f5cf8b3f54fdaac9c0fd9b059d64667d3cf5195f818957a1"
    );
    assert_eq!(
        missing_tree_blob(422, "POST", PATH, &message).as_deref(),
        Some(oid)
    );
    assert!(missing_tree_blob(422, "POST", "/git/refs", &message).is_none());
    assert!(missing_tree_blob(403, "POST", PATH, &message).is_none());
    assert!(missing_tree_blob(422, "POST", PATH, &format!("{message}. extra")).is_none());
    assert!(missing_tree_blob(422, "POST", PATH, "tree.sha token is not a valid blob").is_none());
}

#[test]
fn wrong_upload_receipt_stops_before_tree_creation() {
    struct InvalidUpload;
    impl Api for InvalidUpload {
        fn call(
            &mut self,
            method: &str,
            path: &str,
            _: Option<&Value>,
            _: bool,
        ) -> Result<Option<Value>> {
            assert_eq!(
                (method, path),
                ("POST", "/repos/mathesis-papers/fixture/git/blobs")
            );
            Ok(Some(json!({"sha":"f".repeat(40)})))
        }
    }
    let state = State {
        branch: "main".into(),
        parent: "a".repeat(40),
        tree: "b".repeat(40),
        entries: BTreeMap::new(),
    };
    let error = InvalidUpload
        .sync(
            REPO,
            &BTreeMap::from([("paper.json".into(), CONTENT.to_vec())]),
            &|_| true,
            "fixture",
            Some(state),
            &BTreeMap::new(),
        )
        .unwrap_err();
    assert!(error
        .to_string()
        .contains("did not confirm the exact uploaded Git blob"));
}

#[test]
fn blob_retry_repeats_the_exact_body_with_a_fixed_budget() {
    struct BlobPosts(VecDeque<Result<Value>>);

    impl Api for BlobPosts {
        fn call(
            &mut self,
            method: &str,
            path: &str,
            body: Option<&Value>,
            _: bool,
        ) -> Result<Option<Value>> {
            assert_eq!((method, path), ("POST", BLOB_PATH));
            assert_eq!(
                legacy_json(body.unwrap(), false, true),
                legacy_json(
                    &json!({"content":b64(CONTENT),"encoding":"base64"}),
                    false,
                    true
                ),
            );
            self.0.pop_front().unwrap().map(Some)
        }
    }

    let cases = [
        (vec![500], true, vec![1]),
        (vec![500, 502, 503, 504], false, vec![1, 2, 4]),
        (vec![500, 422], false, vec![1]),
        (vec![403], false, vec![]),
    ];
    let expected_sha = blob_sha(CONTENT);
    for (statuses, accepted, delays) in cases {
        let errors = statuses
            .into_iter()
            .map(|status| Err(http_at(status, "POST", BLOB_PATH)));
        let success = accepted.then(|| Ok(json!({"sha":expected_sha})));
        let mut posts = BlobPosts(errors.chain(success).collect());
        let waits = RefCell::new(vec![]);
        let result = post_git_object(
            &mut posts,
            BLOB_PATH,
            &json!({"content":b64(CONTENT),"encoding":"base64"}),
            &mut GIT_OBJECT_RETRY_DELAYS.into_iter(),
            &|delay| waits.borrow_mut().push(delay),
        );
        assert_eq!(result.is_ok(), accepted);
        assert!(posts.0.is_empty());
        assert_eq!(
            waits.into_inner(),
            delays
                .into_iter()
                .map(Duration::from_secs)
                .collect::<Vec<_>>(),
        );
    }
}

const COMMIT_PATH: &str = "/repos/mathesis-papers/fixture/git/commits";

fn commit_refusal(message: &str) -> Error {
    Error::Http {
        service: "GitHub".into(),
        method: "POST".into(),
        path: COMMIT_PATH.into(),
        status: 422,
        code: None,
        field: None,
        diagnostic: format!("; github={}", json!({"message":message})),
    }
}

struct CommitGit {
    request: Value,
    commits: VecDeque<Result<Value>>,
    trees: VecDeque<Result<Option<Value>>>,
    posts: usize,
    reads: usize,
}

impl CommitGit {
    fn new(commits: Vec<Result<Value>>, trees: Vec<Result<Option<Value>>>) -> Self {
        Self {
            request: json!({"message":"fixture","tree":"c".repeat(40),"parents":["a".repeat(40)]}),
            commits: commits.into(),
            trees: trees.into(),
            posts: 0,
            reads: 0,
        }
    }

    fn create(&mut self) -> (Result<Value>, Vec<Duration>) {
        let request = self.request.clone();
        let waits = RefCell::new(vec![]);
        let result = create_commit(self, REPO, &request, |delay| waits.borrow_mut().push(delay));
        (result, waits.into_inner())
    }
}

impl Api for CommitGit {
    fn call(
        &mut self,
        method: &str,
        path: &str,
        body: Option<&Value>,
        missing: bool,
    ) -> Result<Option<Value>> {
        if method == "POST" {
            assert_eq!(path, COMMIT_PATH);
            assert_eq!(body, Some(&self.request));
            self.posts += 1;
            return self.commits.pop_front().unwrap().map(Some);
        }
        assert_eq!(
            (method, path, missing),
            ("GET", format!("{PATH}/{}", "c".repeat(40)).as_str(), true)
        );
        self.reads += 1;
        self.trees.pop_front().unwrap()
    }
}

#[test]
fn retries_the_same_commit_only_after_the_created_tree_is_read_back() {
    let tree = || Ok(Some(json!({"sha":"c".repeat(40)})));
    let mut git = CommitGit::new(
        vec![
            Err(commit_refusal(COMMIT_TREE_MISSING)),
            Err(commit_refusal(COMMIT_TREE_MISSING)),
            Ok(json!({"sha":"d".repeat(40)})),
        ],
        vec![Ok(None), tree(), tree()],
    );
    let (commit, waits) = git.create();
    assert_eq!(commit.unwrap()["sha"], "d".repeat(40));
    // The 404 observation waits again without sending the commit.
    assert_eq!((git.posts, git.reads), (3, 3));
    assert_eq!(waits, [1, 2, 4].map(Duration::from_secs));
}

#[test]
fn commit_retry_has_a_fixed_budget_and_excludes_other_refusals() {
    let tree = || Ok(Some(json!({"sha":"c".repeat(40)})));
    let mut git = CommitGit::new(
        (0..5)
            .map(|_| Err(commit_refusal(COMMIT_TREE_MISSING)))
            .collect(),
        (0..4).map(|_| tree()).collect(),
    );
    let (commit, waits) = git.create();
    assert!(commit_tree_missing(&commit.unwrap_err()));
    assert_eq!((git.posts, git.reads), (5, 4));
    assert_eq!(waits, [1, 2, 4, 8].map(Duration::from_secs));

    for refusal in [
        commit_refusal("Parent SHA does not exist or is not a commit object"),
        http_at(422, "POST", COMMIT_PATH),
        http_at(500, "POST", COMMIT_PATH),
        Error::Uncertain("GitHub POST transport failed".into()),
    ] {
        let mut git = CommitGit::new(vec![Err(refusal)], vec![]);
        let (commit, waits) = git.create();
        assert!(commit.is_err());
        assert_eq!((git.posts, git.reads), (1, 0));
        assert!(waits.is_empty());
    }

    // A read that returns another tree cannot authorize a second commit.
    let mut git = CommitGit::new(
        vec![Err(commit_refusal(COMMIT_TREE_MISSING))],
        vec![Ok(Some(json!({"sha":"e".repeat(40)})))],
    );
    let (commit, _) = git.create();
    assert!(matches!(commit, Err(Error::Invalid(_))));
    assert_eq!((git.posts, git.reads), (1, 1));
}
