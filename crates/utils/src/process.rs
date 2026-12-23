use command_group::AsyncGroupChild;
#[cfg(unix)]
use tokio::time::Duration;

pub async fn kill_process_group(child: &mut AsyncGroupChild) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        // Use command_group's UnixChildExt::signal() which calls killpg()
        // with the pgid captured at spawn time. This works even after the
        // group leader has exited, unlike getpgid() which would fail.
        use command_group::{Signal, UnixChildExt};

        for sig in [Signal::SIGINT, Signal::SIGTERM, Signal::SIGKILL] {
            tracing::info!("Sending {:?} to process group", sig);
            if let Err(e) = child.signal(sig) {
                // break if the group does not exist anymore
                if e.raw_os_error() == Some(nix::libc::ESRCH) {
                    break;
                }
                tracing::warn!("Failed to send signal {:?} to process group: {}", sig, e);
            }
            if sig != Signal::SIGKILL {
                tokio::time::sleep(Duration::from_secs(2)).await;
            }
        }
    }

    let _ = child.kill().await;
    let _ = child.wait().await;
    Ok(())
}

#[cfg(all(test, unix))]
mod tests {
    use std::{
        path::Path,
        process::Stdio,
        time::{Duration, Instant},
    };

    use nix::{
        sys::signal::{Signal, kill, killpg},
        unistd::Pid,
    };

    use super::*;
    use crate::command_ext::GroupSpawnNoWindowExt;

    struct KillGroupOnDrop(u32);

    impl Drop for KillGroupOnDrop {
        fn drop(&mut self) {
            let pgid = Pid::from_raw(self.0 as i32);
            let _ = killpg(pgid, Signal::SIGKILL);
        }
    }

    struct KillPidOnDrop(u32);

    impl Drop for KillPidOnDrop {
        fn drop(&mut self) {
            let _ = kill(Pid::from_raw(self.0 as i32), Signal::SIGKILL);
        }
    }

    fn process_exists(pid: u32) -> bool {
        kill(Pid::from_raw(pid as i32), None).is_ok()
    }

    async fn wait_until_gone(pid: u32) {
        let deadline = Instant::now() + Duration::from_secs(2);
        while process_exists(pid) {
            if Instant::now() >= deadline {
                panic!("process {pid} was still alive");
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    async fn spawn_group(program: &str, args: &[&str]) -> (AsyncGroupChild, u32, KillGroupOnDrop) {
        let mut command = tokio::process::Command::new(program);
        command
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let child = command
            .group_spawn_no_window()
            .unwrap_or_else(|err| panic!("failed to spawn {program}: {err}"));
        let pid = child.id().expect("spawned group has a pid");
        (child, pid, KillGroupOnDrop(pid))
    }

    async fn kill_with_timeout(child: &mut AsyncGroupChild) {
        tokio::time::timeout(Duration::from_secs(12), kill_process_group(child))
            .await
            .expect("kill_process_group hung")
            .expect("kill_process_group failed");
    }

    async fn read_pid_file(path: &Path) -> u32 {
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            if let Ok(text) = std::fs::read_to_string(path)
                && let Ok(pid) = text.trim().parse()
            {
                return pid;
            }
            if Instant::now() >= deadline {
                panic!("pid file {} was not written", path.display());
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    #[tokio::test]
    async fn kill_stops_a_running_group_leader() {
        let (mut child, pid, _guard) = spawn_group("sleep", &["60"]).await;
        assert!(process_exists(pid));

        kill_with_timeout(&mut child).await;

        wait_until_gone(pid).await;
        assert!(child.id().is_none());
    }

    #[tokio::test]
    async fn kill_stops_a_grandchild_in_the_same_group() {
        let dir = tempfile::tempdir().unwrap();
        let pid_path = dir.path().join("grandchild.pid");
        let script = format!("sleep 60 & echo $! > '{}'; wait", pid_path.display());
        let (mut child, leader, _guard) = spawn_group("sh", &["-c", &script]).await;
        let grandchild = read_pid_file(&pid_path).await;
        assert_ne!(leader, grandchild);
        assert!(process_exists(grandchild));

        kill_with_timeout(&mut child).await;

        wait_until_gone(leader).await;
        wait_until_gone(grandchild).await;
    }

    #[tokio::test]
    async fn kill_escalates_when_the_group_ignores_interrupt_and_terminate() {
        let (mut child, pid, _guard) =
            spawn_group("sh", &["-c", "trap '' INT TERM; while :; do sleep 1; done"]).await;
        assert!(process_exists(pid));

        kill_with_timeout(&mut child).await;

        wait_until_gone(pid).await;
    }

    #[tokio::test]
    async fn kill_leaves_an_unrelated_process_running() {
        let (mut child, pid, _guard) = spawn_group("sleep", &["60"]).await;
        let mut unrelated = tokio::process::Command::new("sleep")
            .arg("60")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let unrelated_pid = unrelated.id().expect("unrelated sleep has a pid");
        let _unrelated_guard = KillPidOnDrop(unrelated_pid);

        kill_with_timeout(&mut child).await;

        wait_until_gone(pid).await;
        assert!(
            process_exists(unrelated_pid),
            "kill_process_group signaled a process outside the group"
        );

        let _ = unrelated.kill().await;
        let _ = unrelated.wait().await;
    }

    #[tokio::test]
    async fn kill_returns_ok_after_the_group_has_already_exited() {
        let (mut child, pid, _guard) = spawn_group("sh", &["-c", "exit 0"]).await;
        child.wait().await.unwrap();
        wait_until_gone(pid).await;

        kill_with_timeout(&mut child).await;
    }
}
