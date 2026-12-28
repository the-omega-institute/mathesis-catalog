//! A transient raw-host outage must not change which publication we read.
use super::*;
use crate::doi::Fetch;

/// Only the publisher's historical PDFs and archive indexes use this path.
/// The normal public reader already exhausts its own GET retries. On a final
/// 503, read the same file and ref via Contents and verify the Git receipt.
/// A failed second read cannot turn a 503 into an absent archive index.
pub(crate) fn read(fetch: &dyn Fetch, raw: &str, cap: usize) -> Result<Vec<u8>> {
    let (primary, path) = match fetch.fetch(raw, cap) {
        Err(error) => match &error {
            Error::Http {
                service,
                method,
                path,
                status: 503,
                ..
            } if service == "public"
                && method == "GET"
                && routing::public_url(raw)?
                    == format!("https://raw.githubusercontent.com{path}") =>
            {
                let path = path.clone();
                (error, path)
            }
            _ => return Err(error),
        },
        other => return other,
    };
    let parts: Vec<_> = path.split('/').collect();
    let ["", owner, repo, revision, file] = parts.as_slice() else {
        return Err(primary);
    };
    let paper =
        *owner == ORG && doi_paper(repo) && full_sha(revision).is_ok() && *file == "paper.pdf";
    let index = format!("{owner}/{repo}") == routing::navigation("mathesis-papers/catalog")
        && *revision == "main"
        && matches!(
            *file,
            "archive-discovery-index.json" | "preprint-archive-index.json"
        );
    if !paper && !index {
        return Err(primary);
    }
    eprintln!("Public GET {path} returned 503; verifying the same ref via GitHub Contents");
    let api = format!("https://api.github.com/repos/{owner}/{repo}/contents/{file}?ref={revision}");
    // Contents includes base64 only for files up to 1 MiB. No download URLs,
    // symlinks, redirects, alternate branches or partial responses are used.
    let receipt = fetch.fetch(&api, 2 * 1024 * 1024).map_err(|e| {
        Error::Retryable(format!("{primary}; GitHub Contents read also failed: {e}"))
    })?;
    let bytes = checked_contents(&serde_json::from_slice(&receipt)?, file)?;
    ensure(bytes.len() <= cap, "staged file exceeds limit")?;
    Ok(bytes)
}

pub(crate) fn index(fetch: &dyn Fetch, name: &str) -> Result<Value> {
    let url = format!("https://raw.githubusercontent.com/{ORG}/catalog/main/{name}");
    Ok(serde_json::from_slice(&read(
        fetch,
        &url,
        8 * 1024 * 1024,
    )?)?)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::collections::VecDeque;

    const REPO: &str = "10.5281-zenodo.100-a-useful-theorem";
    const REV: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const RAW: &str = "https://raw.githubusercontent.com";
    const API: &str = "https://api.github.com/repos";
    struct Script(RefCell<VecDeque<(String, usize, Result<Vec<u8>>)>>);
    impl Fetch for Script {
        fn fetch(&self, url: &str, cap: usize) -> Result<Vec<u8>> {
            let (expected, limit, reply) =
                self.0.borrow_mut().pop_front().expect("unexpected read");
            assert_eq!(url, expected);
            assert_eq!(cap, limit);
            reply
        }
    }
    fn failure(path: &str, status: u16) -> Error {
        Error::Http {
            service: "public".into(),
            method: "GET".into(),
            path: path.into(),
            status,
            code: None,
            field: None,
            diagnostic: String::new(),
        }
    }
    fn receipt(file: &str, bytes: &[u8]) -> Value {
        json!({"type":"file","encoding":"base64","path":file,"sha":blob_sha(bytes),"size":bytes.len(),"content":b64(bytes)})
    }
    fn paper(rev: &str, cap: usize, value: Value) -> Script {
        let path = format!("/{ORG}/{REPO}/{rev}/paper.pdf");
        Script(RefCell::new(VecDeque::from([
            (format!("{RAW}{path}"), cap, Err(failure(&path, 503))),
            (
                format!("{API}/{ORG}/{REPO}/contents/paper.pdf?ref={rev}"),
                2 * 1024 * 1024,
                Ok(packed(&value)),
            ),
        ])))
    }
    pub(crate) fn alternate_pdf(rev: &str, cap: usize, bytes: &[u8]) -> impl Fetch {
        paper(rev, cap, receipt("paper.pdf", bytes))
    }

    #[test]
    fn pinned_paper_requires_exact_receipt_and_original_limit() {
        let raw = format!("{RAW}/{ORG}/{REPO}/{REV}/paper.pdf");
        let good = receipt("paper.pdf", b"pdf");
        assert_eq!(read(&paper(REV, 3, good.clone()), &raw, 3).unwrap(), b"pdf");
        assert!(read(&paper(REV, 2, good.clone()), &raw, 2).is_err());
        for (field, bad) in [
            ("size", json!(4)),
            ("type", json!("symlink")),
            ("encoding", json!("none")),
            ("path", json!("other.pdf")),
            ("content", json!(b64(b"bad"))),
            ("sha", json!(blob_sha(b"bad"))),
        ] {
            let mut value = good.clone();
            value[field] = bad;
            assert!(read(&paper(REV, 3, value), &raw, 3).is_err(), "{field}");
        }
    }
    #[test]
    fn transferred_indexes_never_convert_an_outage_to_absence() {
        for name in [
            "archive-discovery-index.json",
            "preprint-archive-index.json",
        ] {
            let raw = format!("{RAW}/{ORG}/catalog/main/{name}");
            let repo = "the-omega-institute/mathesis-catalog";
            let path = format!("/{repo}/main/{name}");
            let api = format!("{API}/{repo}/contents/{name}?ref=main");
            let script = Script(RefCell::new(VecDeque::from([
                (raw.clone(), 8 << 20, Err(failure(&path, 503))),
                (
                    api.clone(),
                    2 << 20,
                    Ok(packed(&receipt(name, br#"{"entries":[1]}"#))),
                ),
                (raw.clone(), 8 << 20, Err(failure(&path, 503))),
                (api, 2 << 20, Err(failure(&path, 404))),
                (raw, 8 << 20, Err(failure(&path, 404))),
            ])));
            assert_eq!(index(&script, name).unwrap(), json!({"entries":[1]}));
            assert!(matches!(index(&script, name), Err(Error::Retryable(_))));
            assert!(matches!(
                index(&script, name),
                Err(Error::Http { status: 404, .. })
            ));
            assert!(script.0.borrow().is_empty());
        }
    }
    #[test]
    fn normal_reads_and_unrelated_failures_never_use_another_route() {
        let path = format!("/{ORG}/{REPO}/{REV}/paper.pdf");
        let url = format!("{RAW}{path}");
        let success = Script(RefCell::new(VecDeque::from([(
            url.clone(),
            4,
            Ok(b"data".to_vec()),
        )])));
        assert_eq!(read(&success, &url, 4).unwrap(), b"data");
        for (raw, status) in [
            (url.clone(), 403),
            (url.clone(), 404),
            (url.clone(), 500),
            (url.replace(REV, "main"), 503),
            (url.replace(REPO, "different"), 503),
            (url.replace(RAW, "https://example.org"), 503),
            (url.replace("paper.pdf", "other.pdf"), 503),
            (format!("{url}?different"), 503),
        ] {
            let parsed = url::Url::parse(&raw).unwrap();
            let script = Script(RefCell::new(VecDeque::from([(
                raw.clone(),
                4,
                Err(failure(parsed.path(), status)),
            )])));
            assert!(matches!(read(&script,&raw,4),Err(Error::Http{status:s,..}) if s==status));
        }
    }
}
