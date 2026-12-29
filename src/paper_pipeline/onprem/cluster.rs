//! One short-lived Job per public source, connected through the member CLI.
//! Neither the image nor the pod receives a credential or service account.
use super::*;
use flate2::{write::GzEncoder, Compression};
use std::io::{Seek, SeekFrom};

const IMAGE:&str="docker.m.daocloud.io/busybox@sha256:5b0da975d434fb4475a57a353c505122dffbe8b066b7414a3a4391e20bc41028";
const LABEL: &str = "mathesis-source";
// Bound each interactive upload independently of the size of a Linux build.
// This protocol has no access to Job creation, source packets or model calls.
const CHUNK: usize = 1024 * 1024;

fn upload_worker(
    binary: &[u8],
    mut transfer: impl FnMut(&str, &[u8]) -> Result<Vec<u8>>,
) -> Result<()> {
    let mut gzip = GzEncoder::new(Vec::new(), Compression::fast());
    gzip.write_all(binary)?;
    let upload = gzip.finish()?;
    let mut parts = Vec::new();
    for (index, part) in upload.chunks(CHUNK).enumerate() {
        let name = format!("part-{index}");
        let receipt = format!("{}  {name}\n", sha(part));
        let write = format!("cat > {name} && sha256sum {name}");
        let observed = match transfer(&write, part) {
            Ok(bytes) => bytes,
            // The connection can close after the last byte. Only query the
            // staged part in this pod. Never append, re-upload or issue ready.
            Err(Error::Dependency(_) | Error::Retryable(_)) => {
                transfer(&format!("sha256sum {name}"), &[])?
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
    let response = transfer(&install, &[])?;
    ensure(
        response == format!("{}  worker\n", sha(binary)).as_bytes(),
        "installed worker digest differs",
    )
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
    fn kubectl(&self, args: &[&str], bytes: &[u8]) -> Result<Vec<u8>> {
        // File descriptors avoid blocking on a large stdin or the result pipe.
        let mut input = tempfile::tempfile()?;
        input.write_all(bytes)?;
        input.rewind()?;
        let mut output = tempfile::tempfile()?;
        let mut command = Command::new(self.cli);
        command.env_clear();
        for key in ["HOME", "USER", "PATH", "TMPDIR", "LANG"] {
            if let Some(v) = std::env::var_os(key) {
                command.env(key, v);
            }
        }
        let mut child = command
            .args(["kubectl", "-n", "default", "--request-timeout=80s"])
            .args(args)
            .stdin(input)
            .stdout(output.try_clone()?)
            .spawn()?;
        let Some(status) = child.wait_timeout(Duration::from_secs(100))? else {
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

    pub(super) fn submit(&self, packet: &[u8]) -> Result<(String, Value)> {
        ensure(
            packet.len() as u64 <= LIMIT,
            "public task packet exceeds limit",
        )?;
        let binary = read_cap(self.worker, 48 << 20)?;
        ensure(
            binary.starts_with(b"\x7fELF\x02\x01") && binary.get(18..20) == Some(&[62, 0]),
            "expected Linux amd64 worker",
        )?;
        let spec = serde_json::to_vec(&manifest(&sha(&binary)))?;
        self.kubectl(
            &["create", "--dry-run=server", "-f", "-", "-o", "name"],
            &spec,
        )?;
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
        upload_worker(&binary, |script, bytes| {
            self.kubectl(
                &[
                    "exec", "-i", &pod, "-c", "prepare", "--", "sh", "-ec", script,
                ],
                bytes,
            )
        })?;
        let response=self.kubectl(&["exec","-i",&pod,"-c","prepare","--","sh","-ec",
            "cat > packet; touch ready; until test -f result; do sleep 1; done; cat result; touch received"],packet)?;
        for _ in 0..8 {
            let observed: Value =
                serde_json::from_slice(&self.kubectl(&["get", "job", id, "-o", "json"], &[])?)?;
            ensure(observed["metadata"]["uid"] == uid, "job identity changed")?;
            if observed["status"]["succeeded"] == 1 {
                return Ok((id.to_owned(), serde_json::from_slice(&response)?));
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
            } else if script == "sha256sum part-1" {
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
                            shell(root.path(), script, &data[..4])?;
                            return Err(Error::Retryable("lost connection".into()));
                        }
                        "missing" => return Err(Error::Dependency("missing".into())),
                        "bad-part" => return Ok(b"invalid".to_vec()),
                        _ => (),
                    }
                } else if case == "bad-worker" {
                    return Ok(b"wrong worker".to_vec());
                } else {
                    assert_eq!(script, "sha256sum part-0");
                }
                shell(root.path(), script, data)
            });
            assert!(result.is_err(), "{case}");
            assert_eq!(calls, if case == "bad-part" { 1 } else { 2 });
            assert!(!root.path().join("worker").exists());
        }
    }
}
