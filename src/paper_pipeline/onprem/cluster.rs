//! One short-lived Job per public source, connected through the member CLI.
//! Neither the image nor the pod receives a credential or service account.
use super::*;
use flate2::{write::GzEncoder, Compression};
use std::io::{Seek, SeekFrom};

const IMAGE:&str="docker.m.daocloud.io/busybox@sha256:5b0da975d434fb4475a57a353c505122dffbe8b066b7414a3a4391e20bc41028";
const LABEL: &str = "mathesis-source";
const CLI_TIMEOUT: Duration = Duration::from_secs(100);
// Bound each interactive upload independently of the size of a Linux build.
// This protocol has no access to Job creation, source packets or model calls.
const CHUNK: usize = 1024 * 1024;

// Only the Mac member CLI provides a foreground connection that its own
// kubectl commands can reuse. It stays local to one public preparation.
#[cfg(any(target_os = "macos", test))]
mod connection;

// Resume only a known, nonempty worker prefix. Never append to a file that
// could still have an open writer. The complete joined part must verify.
fn recover_part(
    name: &str,
    part: &[u8],
    mut transfer: impl FnMut(&str, &[u8]) -> Result<Vec<u8>>,
) -> Result<Vec<u8>> {
    let read = format!("wc -c < {name} && sha256sum {name}");
    let response = transfer(&read, &[])?;
    let invalid = || Error::Invalid("unverified worker prefix".into());
    let (length, digest) = std::str::from_utf8(&response)
        .ok()
        .and_then(|s| s.split_once('\n'))
        .ok_or_else(invalid)?;
    let n: usize = length.trim().parse().map_err(|_| invalid())?;
    ensure(n > 0 && n <= part.len(), "invalid staged part length")?;
    ensure(
        digest == format!("{}  {name}\n", sha(&part[..n])),
        "worker prefix digest differs",
    )?;
    if n == part.len() {
        return Ok(digest.as_bytes().to_vec());
    }
    let join = format!(
        "cat > tail.tmp; cat {name} tail.tmp > joined.tmp; mv joined.tmp {name}; rm tail.tmp; sha256sum {name}"
    );
    transfer(&join, &part[n..])
}

fn upload_worker(
    binary: &[u8],
    mut transfer: impl FnMut(&str, &[u8]) -> Result<Vec<u8>>,
) -> Result<()> {
    let mut gzip = GzEncoder::new(Vec::new(), Compression::default());
    gzip.write_all(binary)?;
    let upload = gzip.finish()?;
    let mut parts = Vec::new();
    for (index, part) in upload.chunks(CHUNK).enumerate() {
        let name = format!("part-{index}");
        let receipt = format!("{}  {name}\n", sha(part));
        let write = format!("cat > {name} && sha256sum {name}");
        let observed = match transfer(&write, part) {
            Ok(bytes) => bytes,
            // Recover in the original pod only. No Job or source submission.
            Err(Error::Dependency(_) | Error::Retryable(_)) => {
                recover_part(&name, part, &mut transfer)?
            }
            Err(err) => return Err(err),
        };
        ensure(observed == receipt.as_bytes(), "incomplete worker upload")?;
        parts.push(name);
    }
    // Explicit numeric order, no glob. Verify the executable before sending
    // the source. The Job independently verifies it again before executing.
    let files = parts.join(" ");
    let install = format!(
        "cat {files} | gzip -dc > worker && chmod 500 worker && rm {files} && sha256sum worker"
    );
    let response = match transfer(&install, &[]) {
        // A dropped reply need not mean gzip failed. Never run the installer
        // twice, and do not accept an unsealed (non-executable) file.
        Err(Error::Dependency(_) | Error::Retryable(_)) => {
            transfer("test -x worker && sha256sum worker", &[])?
        }
        result => result?,
    };
    ensure(
        response == format!("{}  worker\n", sha(binary)).as_bytes(),
        "installed worker digest differs",
    )
}

// Only one command can release the source to the worker. Keep the completed
// result in the pod until the host has received the exact expected bytes.
fn exchange(
    packet: &[u8],
    expected: &[u8],
    mut transfer: impl FnMut(&str, &[u8]) -> Result<Vec<u8>>,
) -> Result<()> {
    const READ: &str = "test -f ready; until test -f result; do sleep 1; done; cat result";
    let send = format!(
        "cat > packet.tmp; echo '{}  packet.tmp' | sha256sum -c - >/dev/null; mv packet.tmp packet; touch ready; {READ}",
        sha(packet)
    );
    let response = match transfer(&send, packet) {
        // A severed stream can also report successful EOF with a short body.
        // The second call may only read the original pod, never signal ready.
        Err(Error::Dependency(_) | Error::Retryable(_)) => transfer(READ, &[])?,
        Ok(bytes) if bytes.len() < expected.len() && expected.starts_with(&bytes) => {
            transfer(READ, &[])?
        }
        result => result?,
    };
    verify(expected, &response)?;
    // If the acknowledgement response was lost, only a successful Job with
    // the original UID can prove receipt. The caller checks that next.
    match transfer("touch received", &[]) {
        Ok(_) | Err(Error::Dependency(_) | Error::Retryable(_)) => Ok(()),
        Err(err) => Err(err),
    }
}

fn manifest(digest: &str) -> Value {
    let labels = json!({"app.kubernetes.io/name":LABEL});
    json!({
        "apiVersion":"batch/v1","kind":"Job",
        "metadata":{"namespace":"default","generateName":"mathesis-source-","labels":labels},
        "spec":{"backoffLimit":0,"activeDeadlineSeconds":240,"ttlSecondsAfterFinished":120,
        "template":{"metadata":{"labels":labels},"spec":{
            "restartPolicy":"Never","automountServiceAccountToken":false,"enableServiceLinks":false,
            "nodeSelector":{"kubernetes.io/os":"linux","kubernetes.io/arch":"amd64"},
            "securityContext":{"runAsNonRoot":true,"runAsUser":1000,"runAsGroup":1000,
                "seccompProfile":{"type":"RuntimeDefault"}},
            "volumes":[{"name":"work","emptyDir":{"sizeLimit":"128Mi"}}],
            "containers":[{"name":"prepare","image":IMAGE,"imagePullPolicy":"IfNotPresent",
                "workingDir":"/work","volumeMounts":[{"name":"work","mountPath":"/work"}],
                "securityContext":{"allowPrivilegeEscalation":false,"readOnlyRootFilesystem":true,
                    "capabilities":{"drop":["ALL"]}},
                "resources":{"requests":{"cpu":"100m","memory":"64Mi","ephemeral-storage":"32Mi"},
                    "limits":{"cpu":"1","memory":"512Mi","ephemeral-storage":"160Mi"}},
                "command":["/bin/sh","-ec"],
                "args":[format!("until test -f ready; do sleep 1; done\necho '{}  worker' | sha256sum -c -\n./worker < packet > result.tmp\nmv result.tmp result\nuntil test -f received; do sleep 1; done",digest)]
            }]
        }}}
    })
}

pub(super) struct Runtime<'a> {
    pub cli: &'a Path,
    pub worker: &'a Path,
}

impl Runtime<'_> {
    fn member(&self) -> Command {
        let mut command = Command::new(self.cli);
        command.env_clear();
        for key in ["HOME", "USER", "PATH", "TMPDIR", "LANG"] {
            if let Some(v) = std::env::var_os(key) {
                command.env(key, v);
            }
        }
        command
    }

    fn kubectl(&self, args: &[&str], bytes: &[u8]) -> Result<Vec<u8>> {
        // File descriptors avoid blocking on a large stdin or the result pipe.
        let mut input = tempfile::tempfile()?;
        input.write_all(bytes)?;
        input.rewind()?;
        let mut output = tempfile::tempfile()?;
        let mut child = self
            .member()
            .args(["kubectl", "-n", "default", "--request-timeout=80s"])
            .args(args)
            .stdin(input)
            .stdout(output.try_clone()?)
            .spawn()?;
        let Some(status) = child.wait_timeout(CLI_TIMEOUT)? else {
            let _ = child.kill();
            let _ = child.wait();
            return Err(Error::Retryable(
                "runtime CLI deadline; any created Job expires automatically".into(),
            ));
        };
        if !status.success() {
            return Err(Error::Dependency(format!(
                "cluster {} failed; no provider submission",
                args[0]
            )));
        }
        output.seek(SeekFrom::Start(0))?;
        let mut result = Vec::new();
        output.take(LIMIT + 1).read_to_end(&mut result)?;
        ensure(result.len() as u64 <= LIMIT, "oversize runtime response")?;
        Ok(result)
    }

    pub(super) fn submit(&self, packet: &[u8], expected: &[u8]) -> Result<String> {
        eprintln!("Mathesis public source stage=worker");
        ensure(
            packet.len() as u64 <= LIMIT && expected.len() as u64 <= LIMIT,
            "public task packet or result exceeds limit",
        )?;
        let binary = read_cap(self.worker, 48 << 20)?;
        ensure(
            binary.starts_with(b"\x7fELF\x02\x01") && binary.get(18..20) == Some(&[62, 0]),
            "expected Linux amd64 worker",
        )?;
        let spec = serde_json::to_vec(&manifest(&sha(&binary)))?;
        #[cfg(target_os = "macos")]
        let _connection = {
            eprintln!("Mathesis public source stage=connection");
            connection::open(self.member())?
        };
        eprintln!("Mathesis public source stage=preflight");
        self.kubectl(
            &["create", "--dry-run=server", "-f", "-", "-o", "name"],
            &spec,
        )?;
        eprintln!("Mathesis public source stage=create");
        let job: Value =
            serde_json::from_slice(&self.kubectl(&["create", "-f", "-", "-o", "json"], &spec)?)?;
        let id = s(&job["metadata"]["name"]);
        let uid = s(&job["metadata"]["uid"]);
        ensure(
            matches(r"^mathesis-source-[a-z0-9]+$", id) && matches(r"^[0-9a-f-]{36}$", uid),
            "unexpected runtime job",
        )?;
        eprintln!("Mathesis public source Job {id}");
        let selector = format!("batch.kubernetes.io/controller-uid={uid}");
        let mut pod = String::new();
        for _ in 0..12 {
            let pods: Value = serde_json::from_slice(
                &self.kubectl(&["get", "pods", "-l", &selector, "-o", "json"], &[])?,
            )?;
            if let [p] = arr(&pods["items"]) {
                ensure(
                    arr(&p["metadata"]["ownerReferences"]).iter().any(|owner| {
                        owner["kind"] == "Job"
                            && owner["uid"] == uid
                            && owner["name"] == id
                            && owner["controller"] == true
                    }) && p["spec"]["containers"][0]["image"] == IMAGE
                        && p["spec"]["automountServiceAccountToken"] == false,
                    "unexpected task pod",
                )?;
                if arr(&p["status"]["conditions"])
                    .iter()
                    .any(|c| c["type"] == "Ready" && c["status"] == "True")
                {
                    pod = s(&p["metadata"]["name"]).to_owned();
                    ensure(pod.starts_with(&format!("{id}-")), "pod identity differs")?;
                    break;
                }
            }
            std::thread::sleep(Duration::from_secs(1));
        }
        ensure(!pod.is_empty(), "cluster Job has no unique ready pod")?;
        let exec = |script: &str, bytes: &[u8]| {
            self.kubectl(
                &[
                    "exec", "-i", &pod, "-c", "prepare", "--", "sh", "-ec", script,
                ],
                bytes,
            )
        };
        upload_worker(&binary, exec)?;
        exchange(packet, expected, exec)?;
        let mut retried_read = false;
        for _ in 0..8 {
            let observed: Value = match self.kubectl(&["get", "job", id, "-o", "json"], &[]) {
                Err(Error::Dependency(_) | Error::Retryable(_)) if !retried_read => {
                    retried_read = true;
                    std::thread::sleep(Duration::from_secs(1));
                    continue;
                }
                result => serde_json::from_slice(&result?)?,
            };
            ensure(observed["metadata"]["uid"] == uid, "job identity changed")?;
            if observed["status"]["succeeded"] == 1 {
                return Ok(id.to_owned());
            }
            std::thread::sleep(Duration::from_secs(1));
        }
        Err(Error::Retryable("no successful source Job readback".into()))
    }
}

#[test]
fn credential_free_bounded_job() {
    let spec = manifest(&"a".repeat(64));
    let pod = &spec["spec"]["template"]["spec"];
    assert_eq!(pod["automountServiceAccountToken"], false);
    assert_eq!(pod["restartPolicy"], "Never");
    assert_eq!(spec["spec"]["backoffLimit"], 0);
    assert_eq!(spec["spec"]["ttlSecondsAfterFinished"], 120);
    assert!(pod["containers"][0]["env"].is_null());
    assert!(pod["volumes"][0]["emptyDir"].is_object());
    assert_eq!(pod["securityContext"]["runAsNonRoot"], true);
}

#[cfg(test)]
mod tests {
    use super::*;

    // Run only the transfer commands, in an empty local directory. No
    // Kubernetes access and no execution of the uploaded bytes.
    fn shell(root: &Path, script: &str, bytes: &[u8]) -> Result<Vec<u8>> {
        let mut input = tempfile::tempfile()?;
        input.write_all(bytes)?;
        input.rewind()?;
        let output = Command::new("sh")
            .args(["-ec", script])
            .current_dir(root)
            .stdin(input)
            .output()?;
        ensure(output.status.success(), "fixture transfer failed")?;
        Ok(output.stdout)
    }

    #[test]
    fn one_worker_is_reassembled_after_a_lost_part_receipt() {
        let root = tempfile::tempdir().unwrap();
        let mut bytes = vec![0; 2 * CHUNK + 31];
        use ring::rand::{SecureRandom, SystemRandom};
        SystemRandom::new().fill(&mut bytes).unwrap();
        let mut writes = 0;
        let mut reads = 0;
        let mut installs = 0;
        upload_worker(&bytes, |script, data| {
            assert!(data.len() <= CHUNK);
            let reply = shell(root.path(), script, data)?;
            if !data.is_empty() {
                writes += 1;
                if writes == 2 {
                    return Err(Error::Dependency("lost upload response".into()));
                }
            } else if script == "wc -c < part-1 && sha256sum part-1" {
                reads += 1;
            } else {
                assert!(script.contains("gzip -dc"));
                installs += 1;
            }
            Ok(reply)
        })
        .unwrap();
        assert_eq!((writes, reads, installs), (3, 1, 1));
        assert_eq!(fs::read(root.path().join("worker")).unwrap(), bytes);
        assert_eq!(root.path().read_dir().unwrap().count(), 1);
    }

    #[test]
    fn lost_install_reply_checks_the_same_executable_without_reinstalling() {
        for installed in [true, false] {
            let root = tempfile::tempdir().unwrap();
            let mut installs = 0;
            let mut checks = 0;
            let result = upload_worker(b"fixture binary", |script, data| {
                if script.contains("gzip -dc") {
                    installs += 1;
                    if installed {
                        shell(root.path(), script, data)?;
                    } else {
                        // Bytes alone do not establish a completed install.
                        fs::write(root.path().join("worker"), b"fixture binary")?;
                    }
                    return Err(Error::Retryable("lost install response".into()));
                }
                if data.is_empty() {
                    checks += 1;
                    assert_eq!(script, "test -x worker && sha256sum worker");
                }
                shell(root.path(), script, data)
            });
            assert_eq!(result.is_ok(), installed);
            assert_eq!((installs, checks), (1, 1));
        }
    }

    #[test]
    fn exchange_recovers_only_from_the_original_result_and_never_resends() {
        for case in [
            "success",
            "disconnect",
            "short",
            "lost-ack",
            "missing",
            "changed",
            "cut-input",
        ] {
            let root = tempfile::tempdir().unwrap();
            let dir = root.path();
            let expected = b"verified result";
            fs::write(dir.join("result"), expected).unwrap();
            let mut sends = 0;
            let mut reads = 0;
            let mut acks = 0;
            let outcome = exchange(b"one packet", expected, |script, data| {
                if !data.is_empty() {
                    sends += 1;
                    assert!(script.contains("touch ready"));
                    assert!(!script.contains("touch received"));
                    assert_eq!(data, b"one packet");
                    if case == "cut-input" {
                        return shell(dir, script, &data[..2]);
                    }
                    let reply = shell(dir, script, data)?;
                    return match case {
                        "disconnect" | "missing" => Err(Error::Dependency("lost reply".into())),
                        "short" => Ok(reply[..3].to_vec()),
                        "changed" => Ok(b"invalid result".to_vec()),
                        _ => Ok(reply),
                    };
                }
                if script == "touch received" {
                    acks += 1;
                    let reply = shell(dir, script, data)?;
                    if case == "lost-ack" {
                        return Err(Error::Retryable("lost ack".into()));
                    }
                    return Ok(reply);
                }
                reads += 1;
                assert!(script.contains("cat result") && !script.contains("touch"));
                assert!(!dir.join("received").exists());
                if case == "missing" {
                    return Err(Error::Retryable("not available".into()));
                }
                shell(dir, script, data)
            });
            let accepted = matches!(case, "success" | "disconnect" | "short" | "lost-ack");
            assert_eq!(outcome.is_ok(), accepted, "{case}");
            assert_eq!(sends, 1);
            assert_eq!(
                reads,
                usize::from(matches!(case, "disconnect" | "short" | "missing"))
            );
            assert_eq!(acks, usize::from(accepted));
            assert_eq!(dir.join("ready").exists(), case != "cut-input");
            assert_eq!(dir.join("received").exists(), accepted);
        }
    }

    #[test]
    fn interrupted_worker_sends_only_the_verified_missing_suffix_once() {
        for case in ["complete", "cut-again", "corrupt", "empty"] {
            let root = tempfile::tempdir().unwrap();
            let mut first = Vec::new();
            let mut suffixes = 0;
            let binary = b"fixture binary";
            let outcome = upload_worker(binary, |script, data| {
                assert!(!script.contains("ready"));
                if script.starts_with("cat > part-") {
                    assert!(first.is_empty());
                    first.extend_from_slice(data);
                    let prefix = match case {
                        "corrupt" => &b"oops"[..],
                        "empty" => &data[..0],
                        _ => &data[..4],
                    };
                    shell(root.path(), script, prefix)?;
                    return Err(Error::Retryable("lost connection".into()));
                }
                if !data.is_empty() {
                    suffixes += 1;
                    assert_eq!(data, &first[4..]);
                    if case == "cut-again" {
                        return shell(root.path(), script, &data[..1]);
                    }
                }
                shell(root.path(), script, data)
            });
            assert_eq!(
                suffixes,
                usize::from(matches!(case, "complete" | "cut-again"))
            );
            assert_eq!(outcome.is_ok(), case == "complete");
            let worker = root.path().join("worker");
            if outcome.is_ok() {
                assert_eq!(fs::read(worker).unwrap(), binary);
            } else {
                assert!(!worker.exists());
            }
        }
    }

    #[test]
    fn incomplete_or_changed_upload_never_authorizes_source_transfer() {
        for case in ["truncated", "missing", "bad-part", "bad-worker"] {
            let root = tempfile::tempdir().unwrap();
            let mut calls = 0;
            let result = upload_worker(b"fixture binary", |script, data| {
                calls += 1;
                assert!(calls <= 2 && !script.contains("ready"));
                if !data.is_empty() {
                    match case {
                        "truncated" => {
                            return shell(root.path(), script, &data[..4]);
                        }
                        "missing" => return Err(Error::Dependency("missing".into())),
                        "bad-part" => return Ok(b"invalid".to_vec()),
                        _ => (),
                    }
                } else if case == "bad-worker" {
                    return Ok(b"wrong worker".to_vec());
                } else {
                    assert_eq!(script, "wc -c < part-0 && sha256sum part-0");
                }
                shell(root.path(), script, data)
            });
            assert!(result.is_err(), "{case}");
            assert_eq!(
                calls,
                if matches!(case, "bad-part" | "truncated") {
                    1
                } else {
                    2
                }
            );
            assert!(!root.path().join("worker").exists());
        }
    }
}
