//! One short-lived Job per public source, connected through the member CLI.
//! Neither the image nor the pod receives a credential or service account.
use super::*;
use flate2::{write::GzEncoder, Compression};
use std::io::{Seek, SeekFrom};

const IMAGE:&str="docker.m.daocloud.io/busybox@sha256:5b0da975d434fb4475a57a353c505122dffbe8b066b7414a3a4391e20bc41028";
const LABEL: &str = "mathesis-source";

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
        let mut gzip = GzEncoder::new(Vec::new(), Compression::fast());
        gzip.write_all(&binary)?;
        let upload = gzip.finish()?;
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
        self.kubectl(
            &[
                "exec",
                "-i",
                &pod,
                "-c",
                "prepare",
                "--",
                "sh",
                "-ec",
                "gzip -dc > worker && chmod 500 worker",
            ],
            &upload,
        )?;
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
