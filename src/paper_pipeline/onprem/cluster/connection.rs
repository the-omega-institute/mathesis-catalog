//! A short-lived foreground connection for the Mac member CLI. A new SSH
//! handshake for every exec can consume most of a four-minute Job.
use super::*;
use std::{os::unix::process::CommandExt, process::Child, time::Instant};

pub(super) struct Connection(Child);

impl Drop for Connection {
    fn drop(&mut self) {
        // Keep the group leader unreaped while signalling. Never signal by
        // name, by port or by a PID obtained from a listener query.
        if !matches!(self.0.try_wait(), Ok(None)) {
            return;
        }
        let group = -(self.0.id() as i32);
        unsafe { libc::kill(group, libc::SIGINT) };
        if let Ok(None) = self.0.wait_timeout(Duration::from_secs(2)) {
            unsafe { libc::kill(group, libc::SIGKILL) };
            let _ = self.0.wait();
        }
    }
}

#[cfg(target_os = "macos")]
pub(super) fn open(command: Command) -> Result<Option<Connection>> {
    // Other runtime adapters only implement the kubectl subcommand.
    if Path::new(command.get_program()).file_name() != Some("agent-runtime-k8s".as_ref()) {
        return Ok(None);
    }
    start(command, CLI_TIMEOUT, |group| {
        // The CLI's initial message precedes SSH authentication. Observe the
        // listener only to sequence startup. The member CLI still authenticates
        // every kubectl invocation and selects its own endpoint and context.
        let listener = crate::metadata_process::capture(
            Command::new("/usr/sbin/lsof").env_clear().args([
                "-nP",
                "-a",
                "-g",
                &group.to_string(),
                "-iTCP@127.0.0.1",
                "-sTCP:LISTEN",
                "-Fpc",
            ]),
            "member connection readiness",
            Duration::from_secs(2),
            4096,
            4096,
        )?;
        Ok(listener.status.success()
            && listener.stdout.split(|b| *b == b'\n').any(|s| s == b"cssh"))
    })
}

fn start(
    mut command: Command,
    budget: Duration,
    mut ready: impl FnMut(u32) -> Result<bool>,
) -> Result<Option<Connection>> {
    let mut owner = Connection(
        command
            .arg("connect")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .process_group(0)
            .spawn()?,
    );
    let until = Instant::now() + budget;
    while Instant::now() < until {
        // A listener may already belong to another member CLI invocation.
        // If our helper exits, leave routing to the usual authenticated CLI.
        if owner.0.wait_timeout(Duration::from_millis(300))?.is_some() {
            return Ok(None);
        }
        if ready(owner.0.id())? {
            return Ok(Some(owner));
        }
    }
    Err(Error::Retryable(
        "runtime CLI deadline while connecting before Job creation".into(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(script: &str) -> Command {
        let mut cmd = Command::new("/bin/sh");
        cmd.args(["-ec", script, "fixture"]);
        cmd
    }

    #[cfg(target_os = "macos")]
    #[test]
    #[ignore = "requires an idle Mac member CLI, reads only Mathesis Job names"]
    fn member_queries_share_one_foreground_connection() {
        let cli =
            Path::new(&std::env::var_os("HOME").unwrap()).join(".local/bin/agent-runtime-k8s");
        let runtime = Runtime {
            cli: &cli,
            worker: Path::new("unused"),
        };
        let mut owner = open(runtime.member()).unwrap().unwrap();
        for _ in 0..2 {
            runtime
                .kubectl(
                    &[
                        "get",
                        "jobs",
                        "-l",
                        "app.kubernetes.io/name=mathesis-source",
                        "-o",
                        "name",
                    ],
                    &[],
                )
                .unwrap();
            assert!(owner.0.try_wait().unwrap().is_none());
        }
    }

    #[test]
    fn one_foreground_owner_is_closed_after_use_and_readiness_errors() {
        for fail in [false, true] {
            let mut pid = 0;
            let mut probes = 0;
            let result = start(
                fixture("test \"$1\" = connect; exec sleep 30"),
                Duration::from_secs(5),
                |id| {
                    if probes == 0 {
                        pid = id;
                    }
                    assert_eq!(id, pid);
                    probes += 1;
                    if fail {
                        return Err(Error::Dependency("fixture probe".into()));
                    }
                    Ok(probes == 2)
                },
            );
            if fail {
                assert!(result.is_err());
            } else {
                let mut owner = result.unwrap().unwrap();
                assert_eq!(probes, 2);
                assert!(owner.0.try_wait().unwrap().is_none());
            }
            assert!(pid > 1);
            assert_eq!(unsafe { libc::kill(-(pid as i32), 0) }, -1);
            assert_eq!(
                std::io::Error::last_os_error().raw_os_error(),
                Some(libc::ESRCH)
            );
        }
    }

    #[test]
    fn exited_owner_and_unsupported_startup_do_not_claim_a_connection() {
        assert!(
            start(fixture("exit 1"), Duration::from_secs(3), |_| Ok(false))
                .unwrap()
                .is_none()
        );
        assert!(start(fixture("exec sleep 30"), Duration::ZERO, |_| Ok(false)).is_err());
    }
}
