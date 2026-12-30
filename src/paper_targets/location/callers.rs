//! Current intake and owner-operation navigation through the existing authority.
use super::*;
use std::time::Duration;

const METADATA_HEADERS: usize = 64 * 1024;
const METADATA_ATTEMPTS: u64 = 3;

/// Shared discovery/publication pre-write boundary. Ordinary repositories never
/// invoke the location adapter; a migrated repository must authenticate afresh
/// at this exact provider revision, even when a sealed feed already has a packet.
pub(crate) fn authenticate_repository_origin(
    requested: &str,
    manifest: &Value,
    provider: &Value,
    revision: &str,
    installed: Option<&[u8]>,
) -> Result<RepositoryOrigin> {
    authenticate_repository_origin_using(
        &Http::new()?,
        requested,
        manifest,
        provider,
        revision,
        installed,
    )
}

pub(crate) fn authenticate_repository_origin_using(
    http: &Http,
    requested: &str,
    manifest: &Value,
    provider: &Value,
    revision: &str,
    installed: Option<&[u8]>,
) -> Result<RepositoryOrigin> {
    full_sha(revision)?;
    RepositoryOrigin::resolve_with(
        requested,
        manifest,
        provider,
        revision,
        installed,
        |repo, head| {
            let token = http
                .paper_source_reader()?
                .required_paper_source_credential()?;
            read_location(&harness()?, &token, repo, head)
        },
    )
}

/// Only navigation metadata uses gh's existing GitHub redirect handling. Its
/// returned name is a hint until paper-location checks the immutable provider
/// ID and protected continuity. No authenticated write uses this hint alone.
pub(crate) fn source_repository(http: &Http, requested: &str) -> Result<Value> {
    source_repository_using(http, requested, |_| {}, std::thread::sleep)
}

fn source_repository_using(
    http: &Http,
    requested: &str,
    configure: impl Fn(&mut Command),
    wait: impl Fn(Duration),
) -> Result<Value> {
    ensure(repository(requested), "invalid paper repository lookup")?;
    for attempt in 1..=METADATA_ATTEMPTS {
        // Renew only the existing source installation when needed. Never fall
        // back to a publisher/login credential after a failed source read.
        let token = http.required_paper_source_credential()?;
        let mut command = Command::new("gh");
        command
            .args([
                "api",
                "--method",
                "GET",
                "--include",
                &format!("repos/{requested}"),
            ])
            .env("GH_TOKEN", token)
            .env("GH_HOST", "github.com")
            .env_remove("GITHUB_TOKEN")
            .env_remove("GH_ENTERPRISE_TOKEN")
            .env_remove("GITHUB_ENTERPRISE_TOKEN")
            .env_remove("GH_DEBUG");
        configure(&mut command);
        let context = format!("authenticated paper repository lookup {requested}");
        let output = crate::metadata_process::capture(
            &mut command,
            &context,
            Duration::from_secs(60),
            CAP + METADATA_HEADERS,
            METADATA_HEADERS,
        )?;
        // gh includes the final response after its existing redirect handling.
        // Parse that frame, never infer HTTP status from arbitrary stderr/body.
        let response = metadata_response(&output.stdout);
        let status = response.map(|(status, _)| status);
        let diagnostic = json!({
            "repository":requested,"attempt":attempt,"http_status":status,
            "exit_code":output.status.code(),
            "stdout_bytes":output.stdout.len(),"stdout_sha256":sha(&output.stdout),
            "stderr_bytes":output.stderr.len(),"stderr_sha256":sha(&output.stderr)
        });
        if output.status.success() && status == Some(200) {
            let bytes = response.unwrap().1;
            ensure(
                bytes.len() <= CAP,
                "paper repository metadata exceeds bound",
            )?;
            return serde_json::from_slice(bytes).map_err(|_| {
                Error::Invalid(format!(
                    "invalid paper repository metadata JSON: {diagnostic}"
                ))
            });
        }
        // Retry only explicit transient GET responses. Auth/refusal/throttle
        // and opaque CLI failures remain closed, with safe evidence to diagnose.
        if matches!(status, Some(502 | 503 | 504)) && attempt < METADATA_ATTEMPTS {
            eprintln!("paper repository metadata read retry: {diagnostic}");
            wait(Duration::from_secs(attempt));
            continue;
        }
        return Err(Error::Retryable(format!(
            "authenticated paper repository lookup failed: {diagnostic}"
        )));
    }
    unreachable!("the final attempt returns its failure")
}

fn metadata_response(bytes: &[u8]) -> Option<(u16, &[u8])> {
    let mut lines = bytes.split_inclusive(|b| *b == b'\n');
    let first = lines.next()?;
    let mut status = std::str::from_utf8(first).ok()?.split_whitespace();
    if !matches!(
        status.next()?,
        "HTTP/1.0" | "HTTP/1.1" | "HTTP/2.0" | "HTTP/3.0"
    ) {
        return None;
    }
    let code = status.next()?;
    if code.len() != 3 || !code.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let code = code
        .parse::<u16>()
        .ok()
        .filter(|n| (100..600).contains(n))?;
    let mut offset = first.len();
    for line in lines {
        offset += line.len();
        if offset > METADATA_HEADERS {
            return None;
        }
        if matches!(line, b"\n" | b"\r\n") {
            return Some((code, &bytes[offset..]));
        }
    }
    None
}

/// New local intakes use the immutable registry origin. Installed continuity is
/// only a navigation hint; the existing owning adapter must authenticate it.
pub(crate) fn intake_origin(
    requested: &str,
    manifest: &Value,
    revision: &str,
    installed: Option<&[u8]>,
) -> Result<RepositoryOrigin> {
    if installed.is_none() {
        validate_repository_origin(requested, manifest)?;
        return Ok(RepositoryOrigin::strict(requested));
    }
    let http = Http::new()?.paper_source_reader()?;
    // Enrollment precedes physical rename. Resolve an actual address rather
    // than assuming that the admitted destination already exists. The registry
    // origin is the only fallback; neither address grants authority by itself.
    let provider = source_repository(&http, requested).or_else(|error| {
        let original = s(&manifest["repository"]);
        if requested == original {
            Err(error)
        } else {
            source_repository(&http, original)
        }
    })?;
    authenticate_repository_origin_using(&http, requested, manifest, &provider, revision, installed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::os::unix::fs::PermissionsExt;

    fn lookup_fixture(first: &str, next: &str) -> (Result<Value>, usize, Vec<Duration>) {
        let temp = tempfile::tempdir().unwrap();
        let gh = temp.path().join("gh");
        atomic(&temp.path().join("first"), first.as_bytes()).unwrap();
        atomic(&temp.path().join("next"), next.as_bytes()).unwrap();
        atomic(
            &gh,
            br#"#!/bin/sh
set -eu
[ "$*" = 'api --method GET --include repos/fixture/original' ]
[ "$GH_TOKEN" = fixture-source ]
[ "$GH_HOST" = github.com ]
[ -z "${GITHUB_TOKEN+x}" ]
[ -z "${GH_ENTERPRISE_TOKEN+x}" ]
[ -z "${GITHUB_ENTERPRISE_TOKEN+x}" ]
[ -z "${GH_DEBUG+x}" ]
n=0
if [ -e "$FIXTURE/count" ]; then read n < "$FIXTURE/count"; fi
printf '%s\n' "$((n+1))" > "$FIXTURE/count"
file=next
if [ "$n" = 0 ]; then file=first; fi
/bin/cat "$FIXTURE/$file"
printf '%s' 'private-stderr fixture-source fixture-unused-publisher' >&2
case "$(/usr/bin/head -n 1 "$FIXTURE/$file")" in
*' 200 '*) exit 0 ;;
*) exit 1 ;;
esac
"#,
        )
        .unwrap();
        fs::set_permissions(&gh, fs::Permissions::from_mode(0o700)).unwrap();
        let reader = Http::new()
            .unwrap()
            .with_paper_source_token(Some("fixture-source".into()))
            .unwrap();
        let waits = RefCell::new(Vec::new());
        let result = source_repository_using(
            &reader,
            "fixture/original",
            |command| {
                command
                    .env("PATH", temp.path())
                    .env("FIXTURE", temp.path())
                    .env("PUBLISHER_TOKEN", "fixture-unused-publisher");
            },
            |duration| waits.borrow_mut().push(duration),
        );
        let count = fs::read_to_string(temp.path().join("count"))
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        (result, count, waits.into_inner())
    }

    #[test]
    fn transient_metadata_get_recovers_with_same_scoped_source_read() {
        for status in [502, 503, 504] {
            let failure = format!(
                "HTTP/2.0 {status} Unavailable\nX-Private: fixture-source\r\n\r\nprivate-body"
            );
            let (result, attempts, waits) = lookup_fixture(
                &failure,
                "HTTP/2.0 200 OK\nContent-Type: application/json\r\n\r\n{\"id\":123,\"full_name\":\"fixture/current\"}",
            );
            assert_eq!(result.unwrap()["full_name"], "fixture/current");
            assert_eq!(attempts, 2);
            assert_eq!(waits, [Duration::from_secs(1)]);
        }
    }

    #[test]
    fn metadata_refusals_and_opaque_failures_do_not_retry_or_disclose_raw_output() {
        for first in [401, 403, 404, 429, 500]
            .map(|status| {
                format!(
                    "HTTP/1.1 {status} Refused\r\nX-Private: fixture-source\r\n\r\nprivate-body"
                )
            })
            .into_iter()
            .chain(["opaque private-body HTTP 503 fixture-source".into()])
        {
            let (result, attempts, waits) = lookup_fixture(&first, "unused");
            let error = result.unwrap_err().to_string();
            assert_eq!(attempts, 1);
            assert!(waits.is_empty());
            assert!(error.contains("fixture/original") && error.contains("stderr_sha256"));
            for private in [
                "fixture-source",
                "fixture-unused-publisher",
                "private-body",
                "private-stderr",
                "X-Private",
            ] {
                assert!(!error.contains(private), "{error}");
            }
        }
    }

    #[test]
    fn exhausted_metadata_retry_and_invalid_json_remain_closed() {
        let unavailable = "HTTP/2.0 503 Unavailable\n\nprivate-body";
        let (result, attempts, waits) = lookup_fixture(unavailable, unavailable);
        let error = result.unwrap_err().to_string();
        assert_eq!(attempts, 3);
        assert_eq!(waits, [Duration::from_secs(1), Duration::from_secs(2)]);
        assert!(error.contains("\"http_status\":503") && error.contains("\"attempt\":3"));
        assert!(!error.contains("private-body"));
        let (result, attempts, waits) = lookup_fixture("HTTP/2.0 200 OK\n\nprivate-body", "unused");
        assert!(result
            .unwrap_err()
            .to_string()
            .contains("invalid paper repository metadata JSON"));
        assert_eq!(attempts, 1);
        assert!(waits.is_empty());
    }

    #[test]
    fn metadata_status_requires_bounded_complete_header_frame() {
        assert_eq!(
            metadata_response(b"HTTP/2.0 200 OK\nContent-Type: application/json\r\n\r\n{}"),
            Some((200, b"{}".as_slice()))
        );
        assert_eq!(
            metadata_response(b"HTTP/1.1 503 Unavailable\r\n\r\n{}"),
            Some((503, b"{}".as_slice()))
        );
        for bytes in [
            b"503".as_slice(),
            b"HTTP/2.0 503 Unavailable\n",
            b"HTTP/2.0 2000 OK\n\n{}",
            b"private-body HTTP/2.0 503\n\n",
        ] {
            assert!(metadata_response(bytes).is_none());
        }
        let overflow = format!(
            "HTTP/2.0 503 Unavailable\nX: {}\n\n",
            "x".repeat(METADATA_HEADERS)
        );
        assert!(metadata_response(overflow.as_bytes()).is_none());
    }

    #[test]
    fn original_name_lookup_uses_only_source_credential_and_rejects_expired_or_missing_authentication(
    ) {
        let temp = tempfile::tempdir().unwrap();
        let gh = temp.path().join("gh");
        atomic(
            &gh,
            br#"#!/bin/sh
set -eu
[ "$*" = 'api --method GET --include repos/fixture/original' ]
[ "$GH_HOST" = github.com ]
[ -z "${GITHUB_TOKEN+x}" ]
[ -z "${GH_ENTERPRISE_TOKEN+x}" ]
[ -z "${GITHUB_ENTERPRISE_TOKEN+x}" ]
case "$GH_TOKEN" in
fixture-source) printf 'HTTP/2.0 200 OK\nContent-Type: application/json\r\n\r\n%s' '{"id":123,"full_name":"fixture/current","default_branch":"main"}' ;;
fixture-expired) exit 71 ;;
*) exit 91 ;;
esac
"#,
        )
        .unwrap();
        fs::set_permissions(&gh, fs::Permissions::from_mode(0o700)).unwrap();
        let path = temp.path();
        let configure = |command: &mut Command| {
            command
                .env("PATH", path)
                .env("PUBLISHER_TOKEN", "fixture-unused-publisher");
        };
        let http = Http::new().unwrap();
        let reader = http
            .with_paper_source_token(Some("fixture-source".into()))
            .unwrap();
        for _ in 0..2 {
            assert_eq!(
                source_repository_using(&reader, "fixture/original", configure, |_| panic!(
                    "no retry"
                ))
                .unwrap()["id"],
                123
            );
        }
        let expired = http
            .with_paper_source_token(Some("fixture-expired".into()))
            .unwrap();
        assert!(
            source_repository_using(&expired, "fixture/original", configure, |_| panic!(
                "no retry"
            ))
            .is_err()
        );
        assert!(source_repository_using(
            &http,
            "fixture/original",
            |_| panic!("missing source credential must fail before spawning gh"),
            |_| panic!("no retry")
        )
        .is_err());
        // Provider navigation alone never admits this new name for an intake.
        let registry =
            json!({"schema":"mathesis.paper-targets.v1","repository":"fixture/original"});
        assert!(intake_origin("fixture/current", &registry, &"a".repeat(40), None).is_err());
    }
}
