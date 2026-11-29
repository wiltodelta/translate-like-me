use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use tlm_platform::{ProcessFailure, ProcessRunSpec, run_process};

fn sh(
    script: &str,
    input: Option<&str>,
    timeout: Duration,
    limit: usize,
    cancel: Option<&AtomicBool>,
    is_answered: Option<tlm_platform::OutputAnsweredPredicate<'_>>,
) -> Result<tlm_platform::ProcessOutput, ProcessFailure> {
    let mut env = HashMap::new();
    env.insert("PATH".to_string(), "/usr/bin:/bin".to_string());
    let args = vec!["-c".to_string(), script.to_string()];
    run_process(ProcessRunSpec {
        binary: "/bin/sh",
        arguments: &args,
        input,
        environment: &env,
        directory: None,
        timeout,
        output_limit: limit,
        cancel,
        is_answered,
    })
}

#[test]
fn process_runner_drains_both_full_pipes_while_writing_large_input() {
    let input = "input".repeat(250_000);
    let out = sh(
        "head -c 1048576 /dev/zero; head -c 1048576 /dev/zero >&2; cat",
        Some(&input),
        Duration::from_secs(15),
        8 * 1024 * 1024,
        None,
        None,
    )
    .expect("run_process should succeed");
    assert_eq!(out.status, 0);
    assert_eq!(out.stderr.len(), 1_048_576);
    assert_eq!(out.stdout.len(), 1_048_576 + input.len());
    assert!(out.stdout.ends_with(&input));
}

#[test]
fn process_runner_preserves_failure_status_streams_cwd_eof_and_early_exit() {
    let out = sh(
        "printf out; printf err >&2; exit 7",
        None,
        Duration::from_secs(5),
        1024 * 1024,
        None,
        None,
    )
    .unwrap();
    assert_eq!(out.status, 7);
    assert_eq!(out.stdout, "out");
    assert_eq!(out.stderr, "err");

    let eof = sh("exec cat", None, Duration::from_secs(5), 1024 * 1024, None, None).unwrap();
    assert_eq!(eof.status, 0);
    assert_eq!(eof.stdout, "");

    let large_in = "x".repeat(1_000_000);
    let early = sh(
        "printf done",
        Some(&large_in),
        Duration::from_secs(5),
        1024 * 1024,
        None,
        None,
    )
    .unwrap();
    assert_eq!(early.status, 0);
    assert_eq!(early.stdout, "done");

    let dir = std::env::temp_dir().join(format!("tlm-cwd-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let args = vec!["-P".to_string()];
    let env = HashMap::new();
    let pwd = run_process(ProcessRunSpec {
        binary: "/bin/pwd",
        arguments: &args,
        input: None,
        environment: &env,
        directory: Some(&dir),
        timeout: Duration::from_secs(5),
        output_limit: 4096,
        cancel: None,
        is_answered: None,
    })
    .unwrap();
    let canon = std::fs::canonicalize(&dir).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(pwd.stdout.trim(), canon.to_str().unwrap());
}

#[test]
fn process_runner_enforces_missing_binary_timeout_cancellation_descendants_and_output_limit() {
    let env = HashMap::new();
    let missing = run_process(ProcessRunSpec {
        binary: "/nonexistent/tlm-missing-bin",
        arguments: &[],
        input: None,
        environment: &env,
        directory: None,
        timeout: Duration::from_secs(5),
        output_limit: 4096,
        cancel: None,
        is_answered: None,
    });
    assert!(matches!(missing, Err(ProcessFailure::LaunchFailed(_))));

    let timed_out = sh(
        "exec sleep 60",
        None,
        Duration::from_millis(120),
        4096,
        None,
        None,
    );
    assert_eq!(timed_out, Err(ProcessFailure::TimedOut));

    let cancel = Arc::new(AtomicBool::new(false));
    let cancel_bg = Arc::clone(&cancel);
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(80));
        cancel_bg.store(true, Ordering::Release);
    });
    let large_in = "x".repeat(1_000_000);
    let cancelled = sh(
        "exec sleep 60",
        Some(&large_in),
        Duration::from_secs(10),
        4096,
        Some(&cancel),
        None,
    );
    assert_eq!(cancelled, Err(ProcessFailure::Cancelled));

    let unbounded = sh("exec yes", None, Duration::from_secs(5), 4096, None, None);
    assert_eq!(unbounded, Err(ProcessFailure::OutputTooLarge));

    let dir = std::env::temp_dir().join(format!("tlm-pgid-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut sh_env = HashMap::new();
    sh_env.insert("PATH".to_string(), "/usr/bin:/bin".to_string());
    let script = "sleep 60 &\nprintf '%s %s' \"$$\" \"$!\" > pids\nexit 0".to_string();
    let args = vec!["-c".to_string(), script];
    let res = run_process(ProcessRunSpec {
        binary: "/bin/sh",
        arguments: &args,
        input: None,
        environment: &sh_env,
        directory: Some(&dir),
        timeout: Duration::from_millis(200),
        output_limit: 4096,
        cancel: None,
        is_answered: None,
    });
    assert_eq!(res, Err(ProcessFailure::TimedOut));
    let pids_raw = std::fs::read_to_string(dir.join("pids")).unwrap_or_default();
    let _ = std::fs::remove_dir_all(&dir);
    let pids: Vec<i32> = pids_raw
        .split_whitespace()
        .filter_map(|s| s.parse::<i32>().ok())
        .collect();
    assert_eq!(pids.len(), 2);
    let child_pid = pids[1];
    let deadline = Instant::now() + Duration::from_secs(2);
    while unsafe { libc::kill(child_pid, 0) } == 0 && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(unsafe { libc::kill(child_pid, 0) }, -1);
}

#[test]
fn process_runner_answered_returns_before_exit_and_reaps_lingering_child() {
    let pred = |bytes: &[u8]| bytes.last() == Some(&b'\n');
    let out = sh(
        "echo $$; exec sleep 60",
        None,
        Duration::from_millis(250),
        4096,
        None,
        Some(&pred),
    )
    .expect("answered should return early");
    let pid: i32 = out.stdout.trim().parse().unwrap();
    assert_eq!(
        unsafe { libc::kill(pid, 0) },
        0,
        "Child still alive immediately at early return"
    );
    let deadline = Instant::now() + Duration::from_secs(2);
    while unsafe { libc::kill(pid, 0) } == 0 && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(
        unsafe { libc::kill(pid, 0) },
        -1,
        "Background reaper killed lingering child"
    );
}

#[cfg(unix)]
#[test]
fn process_runner_clears_inherited_blocked_signal_mask_in_child() {
    let handle = std::thread::spawn(|| {
        unsafe {
            let mut full: libc::sigset_t = std::mem::zeroed();
            libc::sigfillset(&mut full);
            libc::pthread_sigmask(libc::SIG_SETMASK, &full, std::ptr::null_mut());
        }
        let out = sh(
            "python3 -c 'import signal; print(len(signal.pthread_sigmask(signal.SIG_BLOCK, [])))'",
            None,
            Duration::from_secs(5),
            4096,
            None,
            None,
        )
        .expect("child should run");
        assert_eq!(out.status, 0);
        assert_eq!(
            out.stdout.trim(),
            "0",
            "Child inherited blocked signal mask from caller thread: {}",
            out.stdout
        );
    });
    handle.join().unwrap();
}
