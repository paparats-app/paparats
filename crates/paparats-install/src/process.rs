//! Running installer processes: an explicit program path and argument vector through
//! `std::process::Command` (never a shell), no console window, no inherited stdio, a timeout;
//! or, for an explicit machine-wide install, the same vector elevated through UAC.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use crate::{Gate, InstallError, args, sys};

/// `ERROR_ELEVATION_REQUIRED`: the program's manifest demands administrator rights.
const ERROR_ELEVATION_REQUIRED: i32 = 740;
/// `CREATE_NO_WINDOW`: console installers get no console window.
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// One installer run.
#[derive(Debug, Clone)]
pub struct Run {
    pub program: PathBuf,
    pub args: Vec<OsString>,
    /// Working directory (the package's folder for EXE installers).
    pub dir: Option<PathBuf>,
    pub timeout: Duration,
    /// Run through the UAC prompt (explicit machine-wide installs only).
    pub elevate: bool,
}

/// Builds the command without running it (the vector is exactly `run.args`).
pub fn command(run: &Run) -> Command {
    let mut cmd = Command::new(&run.program);
    cmd.args(&run.args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if let Some(dir) = &run.dir {
        cmd.current_dir(dir);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

/// Runs the installer to completion and returns its exit code. A timed-out non-elevated installer
/// has its entire process tree terminated via a Windows Job Object.
pub async fn run(run: Run) -> Result<i32, InstallError> {
    run_inner(run, None).await
}

/// Runs the installer like [`run`], additionally terminating the process tree promptly if `gate`
/// is cancelled while the installer is executing.
pub async fn run_cancellable(run: Run, gate: &mut Gate) -> Result<i32, InstallError> {
    run_inner(run, Some(gate)).await
}

async fn wait_gate_cancelled(gate: Option<&mut Gate>) {
    let Some(gate) = gate else {
        std::future::pending::<()>().await;
        return;
    };
    if gate.is_cancelled() {
        return;
    }
    while !gate.changed().await.cancelled {}
}

async fn run_inner(run: Run, gate: Option<&mut Gate>) -> Result<i32, InstallError> {
    if gate.as_deref().is_some_and(Gate::is_cancelled) {
        return Err(InstallError::Cancelled);
    }
    if run.elevate {
        let params = args::join_windows_args(&run.args)?;
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&cancel);
        let mut task = tokio::task::spawn_blocking(move || {
            sys::run_elevated(
                &run.program,
                &params,
                run.dir.as_deref(),
                run.timeout,
                Some(&flag),
            )
        });
        let joined = tokio::select! {
            biased;
            () = wait_gate_cancelled(gate) => {
                cancel.store(true, Ordering::Relaxed);
                task.await
            }
            joined = &mut task => joined,
        };
        return joined?;
    }
    let job = sys::ProcessJob::create();
    let mut child = tokio::process::Command::from(command(&run))
        .kill_on_drop(false)
        .spawn()
        .map_err(|e| match e.raw_os_error() {
            Some(ERROR_ELEVATION_REQUIRED) => InstallError::NeedsMachineWide,
            _ => InstallError::Io(e),
        })?;
    if let (Some(job), Some(pid)) = (&job, child.id()) {
        job.assign(pid);
    }
    let outcome = tokio::select! {
        biased;
        () = wait_gate_cancelled(gate) => Err(InstallError::Cancelled),
        waited = tokio::time::timeout(run.timeout, child.wait()) => match waited {
            Ok(status) => Ok(status?.code().unwrap_or(-1)),
            Err(_) => Err(InstallError::TimedOut),
        }
    };
    if outcome.is_err() {
        if let Some(job) = &job {
            job.terminate();
        }
        let _ = child.start_kill();
        let _ = tokio::time::timeout(Duration::from_secs(2), child.wait()).await;
    } else if let Some(job) = &job {
        // A self-removing uninstaller may hand cleanup off to a temporary child that
        // cannot proceed until this parent exits. Do not kill it when dropping the job
        // after observing a real exit code. Keep the kill-on-close guard armed on errors
        // and if the running future is dropped.
        job.allow_children_to_finish()?;
    }
    outcome
}

/// The folder a file lives in (installers run there).
pub fn parent_dir(file: &Path) -> Option<PathBuf> {
    file.parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(Path::to_path_buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_command_is_the_vector() {
        let run = Run {
            program: PathBuf::from(r"C:\dl\setup.exe"),
            args: vec!["/VERYSILENT".into(), "/DIR=C:\\A & B".into()],
            dir: Some(PathBuf::from(r"C:\dl")),
            timeout: Duration::from_secs(1),
            elevate: false,
        };
        let cmd = command(&run);
        assert_eq!(cmd.get_program(), r"C:\dl\setup.exe");
        let args: Vec<_> = cmd.get_args().collect();
        assert_eq!(args, ["/VERYSILENT", "/DIR=C:\\A & B"]);
        assert_eq!(cmd.get_current_dir(), Some(Path::new(r"C:\dl")));
        assert_eq!(parent_dir(Path::new("setup.exe")), None);
    }

    #[cfg(windows)]
    fn system32(exe: &str) -> PathBuf {
        crate::sys::known_folder(crate::sys::KnownFolder::System)
            .unwrap()
            .join(exe)
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn exit_codes_come_back() {
        // `where /q <missing>` exits with 1, `where /q where` with 0: harmless system programs.
        let base = Run {
            program: system32("where.exe"),
            args: vec!["/q".into(), "paparats-no-such-program".into()],
            dir: None,
            timeout: Duration::from_secs(30),
            elevate: false,
        };
        assert_eq!(run(base.clone()).await.unwrap(), 1);
        let found = Run {
            args: vec!["/q".into(), "where".into()],
            ..base
        };
        assert_eq!(run(found).await.unwrap(), 0);
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn a_hung_installer_times_out() {
        let slow = Run {
            program: system32("PING.EXE"),
            args: vec!["-n".into(), "30".into(), "127.0.0.1".into()],
            dir: None,
            timeout: Duration::from_millis(300),
            elevate: false,
        };
        let started = std::time::Instant::now();
        assert!(matches!(run(slow).await, Err(InstallError::TimedOut)));
        assert!(started.elapsed() < Duration::from_secs(10));
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn cancelling_gate_terminates_running_installer() {
        let (ctrl, mut gate) = crate::gate(crate::GateState::OPEN);
        let slow = Run {
            program: system32("PING.EXE"),
            args: vec!["-n".into(), "30".into(), "127.0.0.1".into()],
            dir: None,
            timeout: Duration::from_secs(30),
            elevate: false,
        };
        let started = std::time::Instant::now();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(120)).await;
            ctrl.cancel();
        });
        assert!(matches!(
            run_cancellable(slow, &mut gate).await,
            Err(InstallError::Cancelled)
        ));
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    // Launch the test binary itself as a harmless stand-in for an installer and its
    // detached cleanup helper. The files are synchronization points, not timing guesses.
    #[cfg(windows)]
    fn fixture_run(dir: &Path, test: &str) -> Run {
        Run {
            program: std::env::current_exe().unwrap(),
            args: vec!["--ignored".into(), "--exact".into(), test.into()],
            dir: Some(dir.to_path_buf()),
            timeout: Duration::from_secs(30),
            elevate: false,
        }
    }

    #[cfg(windows)]
    fn fixture_wait(path: &Path) {
        let deadline = std::time::Instant::now() + Duration::from_secs(20);
        while !path.exists() {
            assert!(
                std::time::Instant::now() < deadline,
                "fixture signal missing"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[cfg(windows)]
    async fn fixture_wait_async(path: &Path) {
        tokio::time::timeout(Duration::from_secs(15), async {
            while !path.exists() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "subprocess fixture, launched by process runner tests"]
    #[allow(clippy::zombie_processes)] // The helper intentionally outlives this parent.
    fn process_job_parent_fixture() {
        let dir = std::env::current_dir().unwrap();
        if !dir.join("paparats-job-fixture").exists() {
            return;
        }
        // The driver signals start only after run_inner has spawned and assigned us.
        fixture_wait(&dir.join("start"));
        let helper = fixture_run(&dir, "process::tests::process_job_child_fixture");
        let child = command(&helper).spawn().unwrap();
        drop(child);
        fixture_wait(&dir.join("finish-parent"));
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "subprocess fixture, launched by the parent fixture"]
    fn process_job_child_fixture() {
        let dir = std::env::current_dir().unwrap();
        if !dir.join("paparats-job-fixture").exists() {
            return;
        }
        std::fs::write(dir.join("child-pid"), std::process::id().to_string()).unwrap();
        std::fs::write(dir.join("child-ready"), b"").unwrap();
        fixture_wait(&dir.join("finish-child"));
        std::fs::write(dir.join("cleanup-complete"), b"").unwrap();
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn normal_exit_preserves_detached_cleanup() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path();
        std::fs::write(path.join("paparats-job-fixture"), b"").unwrap();
        let parent = fixture_run(path, "process::tests::process_job_parent_fixture");
        let (result, probe) = tokio::join!(
            biased;
            run(parent),
            async {
                std::fs::write(path.join("start"), b"").unwrap();
                fixture_wait_async(&path.join("child-ready")).await;
                let probe = fixture_exit_probe(path);
                std::fs::write(path.join("finish-parent"), b"").unwrap();
                probe
            }
        );
        assert_eq!(result.unwrap(), 0);
        // Only now may the helper finish, like FastMD's temporary uninstaller.
        std::fs::write(path.join("finish-child"), b"").unwrap();
        fixture_wait_async(&path.join("cleanup-complete")).await;
        assert!(probe());
    }

    #[cfg(windows)]
    fn fixture_exit_probe(path: &Path) -> impl FnOnce() -> bool {
        let pid: u32 = std::fs::read_to_string(path.join("child-pid"))
            .unwrap()
            .parse()
            .unwrap();
        sys::test_process_exit_probe(pid).unwrap()
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn cancellation_still_terminates_detached_cleanup() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path();
        std::fs::write(path.join("paparats-job-fixture"), b"").unwrap();
        let parent = fixture_run(path, "process::tests::process_job_parent_fixture");
        let (ctrl, mut gate) = crate::gate(crate::GateState::OPEN);
        let (result, probe) = tokio::join!(
            biased;
            run_cancellable(parent, &mut gate),
            async {
                std::fs::write(path.join("start"), b"").unwrap();
                fixture_wait_async(&path.join("child-ready")).await;
                let probe = fixture_exit_probe(path);
                ctrl.cancel();
                probe
            }
        );
        assert!(matches!(result, Err(InstallError::Cancelled)));
        // Observe the actual child exiting before allowing its hypothetical cleanup.
        // If a regression merely kills the direct parent, this test fails.
        assert!(probe());
        std::fs::write(path.join("finish-child"), b"").unwrap();
        assert!(!path.join("cleanup-complete").exists());
    }

    #[tokio::test]
    async fn a_missing_program_is_an_io_error() {
        let run_missing = Run {
            program: PathBuf::from("paparats-no-such-installer.exe"),
            args: vec![],
            dir: None,
            timeout: Duration::from_secs(5),
            elevate: false,
        };
        assert!(matches!(run(run_missing).await, Err(InstallError::Io(_))));
    }
}
