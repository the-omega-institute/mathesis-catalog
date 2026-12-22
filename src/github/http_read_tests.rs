use super::*;
use std::{io::Write, net::TcpListener, thread, time::Instant};

fn server(replies: Vec<(u16, Vec<u8>, usize)>) -> (String, thread::JoinHandle<Vec<String>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let worker = thread::spawn(move || {
        let mut requests = Vec::new();
        for (status, bytes, length) in replies {
            let deadline = Instant::now() + Duration::from_secs(10);
            let mut stream = loop {
                assert!(Instant::now() < deadline, "bounded HTTP fixture timed out");
                if let Ok((mut stream, _)) = listener.accept() {
                    crate::test_loopback::blocking_reader(&stream, Duration::from_secs(5)).unwrap();
                    let mut request = Vec::new();
                    let mut byte = [0];
                    while !request.ends_with(b"\r\n\r\n") && request.len() < 8192 {
                        if stream.read(&mut byte).unwrap() == 0 {
                            break;
                        }
                        request.push(byte[0]);
                    }
                    // An eagerly opened/cancelled connection is not an HTTP
                    // request and must not consume a scripted response.
                    if request.is_empty() {
                        continue;
                    }
                    assert!(request.ends_with(b"\r\n\r\n"), "incomplete fixture request");
                    requests.push(
                        String::from_utf8(request)
                            .unwrap()
                            .lines()
                            .next()
                            .unwrap()
                            .to_owned(),
                    );
                    break stream;
                }
                thread::sleep(Duration::from_millis(5));
            };
            write!(stream,"HTTP/1.1 {status} Fixture\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n").unwrap();
            stream.write_all(&bytes).unwrap();
            stream.flush().unwrap();
        }
        requests
    });
    (address, worker)
}

#[test]
fn interrupted_get_body_retries_without_accepting_its_prefix() {
    let body = b"complete".to_vec();
    let (url, worker) = server(vec![
        (200, b"partial".to_vec(), 64),
        (200, body.clone(), body.len()),
    ]);
    let got = Http::new()
        .unwrap()
        .request("fixture", "GET", &url, None, None, None, 64, false)
        .unwrap()
        .unwrap();
    assert_eq!(got, body);
    assert_eq!(worker.join().unwrap().len(), 2);
}

#[test]
fn only_original_paper_repository_gets_qualify_for_metadata_recovery() {
    let root = "https://api.github.com/repos/mathesis-papers";
    let url = format!("{root}/10.5281-zenodo.24497439-fixture");
    assert!(doi_metadata_read("GitHub", "GET", &url));
    for other in [
        format!("{root}/catalog"),
        format!("{root}/production-state"),
        format!("{url}/git/ref/heads/main"),
        format!("{url}?other"),
        url.replace("mathesis-papers", "external"),
    ] {
        assert!(!doi_metadata_read("GitHub", "GET", &other));
    }
    assert!(!doi_metadata_read(PAPER_SOURCE, "GET", &url));
    assert!(!doi_metadata_read("GitHub", "PATCH", &url));
}

#[test]
fn doi_repository_metadata_can_recover_after_three_503s_without_inferring_absence() {
    let repo = "10.5281-zenodo.24497439-fixture";
    let name = format!("{ORG}/{repo}");
    let metadata = json!({"full_name":name,"default_branch":"main","private":false});
    for status in [200, 404, 503] {
        let mut replies = vec![(503, Vec::new(), 0); 3];
        let bytes = if status == 200 {
            packed(&metadata)
        } else {
            Vec::new()
        };
        replies.push((status, bytes.clone(), bytes.len()));
        let (url, worker) = server(replies);
        let mut api = Github::new("fixture".into(), &url).unwrap();
        let result = api.repo(repo, true);
        if status == 200 {
            assert_eq!(result.unwrap(), Some(metadata.clone()));
        } else {
            assert!(
                matches!(result, Err(Error::Http {status: actual, ..}) if actual == status),
                "expected terminal HTTP {status}, got {result:?}"
            );
        }
        assert_eq!(
            worker.join().unwrap(),
            vec![format!("GET /repos/{name} HTTP/1.1"); 4]
        );
    }
}

#[test]
fn doi_blob_empty_repository_409_retries_the_same_wire_get_and_verifies_bytes() {
    let repo = "10.5281-zenodo.23919065-fixture";
    let bytes = b"original fixed blob\n";
    let oid = blob_sha(bytes);
    let refusal = packed(&json!({"message":"Git Repository is empty."}));
    let receipt = packed(&json!({"encoding":"base64","content":b64(bytes)}));
    let (url, worker) = server(vec![
        (409, refusal.clone(), refusal.len()),
        (200, receipt.clone(), receipt.len()),
    ]);
    let mut api = Github::new("fixture".into(), &url).unwrap();
    assert_eq!(api.blob(repo, &json!({"sha":oid})).unwrap(), bytes);
    let requests = worker.join().unwrap();
    assert_eq!(requests.len(), 2);
    assert!(requests
        .iter()
        .all(|r| r == &format!("GET /repos/{ORG}/{repo}/git/blobs/{oid} HTTP/1.1")));
}

#[test]
fn doi_blob_empty_500_retries_the_same_wire_get_and_verifies_bytes() {
    let repo = "10.5281-zenodo.23884884-fixture";
    let bytes = b"original fixed blob after empty server response\n";
    let oid = blob_sha(bytes);
    let receipt = packed(&json!({"encoding":"base64","content":b64(bytes)}));
    let (url, worker) = server(vec![
        (500, vec![], 0),
        (200, receipt.clone(), receipt.len()),
    ]);
    let mut api = Github::new("fixture".into(), &url).unwrap();
    assert_eq!(api.blob(repo, &json!({"sha":oid})).unwrap(), bytes);
    let requests = worker.join().unwrap();
    assert_eq!(requests.len(), 2);
    assert!(requests
        .iter()
        .all(|r| r == &format!("GET /repos/{ORG}/{repo}/git/blobs/{oid} HTTP/1.1")));
}

#[test]
fn repeated_interrupted_reads_exhaust_the_existing_budget() {
    let (url, worker) = server(vec![(200, b"partial".to_vec(), 64); 3]);
    let error = Http::new()
        .unwrap()
        .request("fixture", "GET", &url, None, None, None, 64, false)
        .unwrap_err();
    assert!(matches!(error, Error::Retryable(_)));
    assert_eq!(worker.join().unwrap().len(), 3);
}

#[test]
fn interrupted_mutation_response_remains_uncertain_without_replay() {
    let (url, worker) = server(vec![(200, b"partial".to_vec(), 64)]);
    let error = Http::new()
        .unwrap()
        .request("fixture", "POST", &url, None, None, None, 64, false)
        .unwrap_err();
    assert!(matches!(error, Error::Uncertain(_)));
    assert_eq!(worker.join().unwrap().len(), 1);
}

#[test]
fn direct_file_reads_check_path_size_and_git_identity_without_tree_reads() {
    let path = format!("prepared-checks/{}.json", "a".repeat(64));
    let bytes = packed(&json!({"key":"a".repeat(64),"state":"passed"}));
    let valid = json!({"type":"file","encoding":"base64","path":path,
        "sha":blob_sha(&bytes),"size":bytes.len(),"content":b64(&bytes)});
    let mut wrong_sha = valid.clone();
    wrong_sha["sha"] = json!("0".repeat(40));
    let mut wrong_path = valid.clone();
    wrong_path["path"] = json!("other.json");
    let replies = [valid, wrong_sha, wrong_path]
        .into_iter()
        .map(|v| {
            let b = packed(&v);
            (200, b.clone(), b.len())
        })
        .chain(std::iter::once((404, b"{}".to_vec(), 2)))
        .collect();
    let (url, worker) = server(replies);
    let identity = tempfile::tempdir().unwrap();
    let mut api = Github::new(sha(identity.path().to_string_lossy().as_bytes()), &url).unwrap();
    assert_eq!(
        api.file_blob("fixture", &path).unwrap(),
        Some((blob_sha(&bytes), bytes))
    );
    assert!(api.file_blob("fixture", &path).is_err());
    assert!(api.file_blob("fixture", &path).is_err());
    assert!(api.file_blob("fixture", &path).unwrap().is_none());
    let requests = worker.join().unwrap();
    assert_eq!(requests.len(), 4);
    assert!(requests
        .iter()
        .all(|r| r.starts_with("GET /repos/mathesis-papers/fixture/contents/prepared-checks/")));
}
