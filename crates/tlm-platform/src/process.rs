use std::collections::HashMap;
use std::io::{Read, Write};
use std::os::unix::io::AsRawFd;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcessOutput {
    pub stdout: String,
    pub stderr: String,
    pub status: i32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProcessFailure {
    TimedOut,
    OutputTooLarge,
    Io(i32),
    LaunchFailed(String),
    Cancelled,
}

impl std::fmt::Display for ProcessFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::TimedOut => write!(f, "The engine took too long to respond. Try again."),
            Self::OutputTooLarge => {
                write!(f, "The engine returned too much output. Try a smaller selection.")
            }
            Self::Io(code) => write!(f, "Couldn't communicate with the engine ({code}). Try again."),
            Self::LaunchFailed(msg) => write!(f, "{msg}"),
            Self::Cancelled => write!(f, "Cancelled"),
        }
    }
}

pub type OutputAnsweredPredicate<'a> = &'a (dyn Fn(&[u8]) -> bool + Send + Sync);

pub struct ProcessRunSpec<'a> {
    pub binary: &'a str,
    pub arguments: &'a [String],
    pub input: Option<&'a str>,
    pub environment: &'a HashMap<String, String>,
    pub directory: Option<&'a Path>,
    pub timeout: Duration,
    pub output_limit: usize,
    pub cancel: Option<&'a AtomicBool>,
    pub is_answered: Option<OutputAnsweredPredicate<'a>>,
}

fn set_nonblocking_nosigpipe(fd: i32) {
    unsafe {
        let flags = libc::fcntl(fd, libc::F_GETFL);
        if flags >= 0 {
            let _ = libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK);
        }
        #[cfg(target_os = "macos")]
        {
            let _ = libc::fcntl(fd, libc::F_SETNOSIGPIPE, 1);
        }
    }
}

fn kill_child_group(pid: u32, own_group: bool) {
    let pid_i = pid as i32;
    if pid_i <= 0 {
        return;
    }
    unsafe {
        if own_group {
            let _ = libc::kill(-pid_i, libc::SIGKILL);
        } else {
            let _ = libc::kill(pid_i, libc::SIGKILL);
        }
    }
}

fn kill_and_reap(child: &mut std::process::Child, pid: u32) {
    kill_child_group(pid, true);
    let _ = child.wait();
}

/// Unblocks all POSIX signals on the current thread (used only on threads owned by Rust, never
/// on caller `libdispatch` worker threads).
pub fn clear_thread_signal_mask() {
    #[cfg(unix)]
    unsafe {
        let mut empty: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&raw mut empty);
        libc::pthread_sigmask(libc::SIG_SETMASK, &raw const empty, std::ptr::null_mut());
    }
}

/// Spawns a Rust-owned background thread with an unblocked POSIX signal mask so callers entering
/// from `libdispatch` / Swift Concurrency worker threads do not propagate blocked `SIGCHLD` /
/// `SIGTERM` masks into Rust workers or child subprocesses.
pub fn spawn_thread<F, T>(f: F) -> std::thread::JoinHandle<T>
where
    F: FnOnce() -> T + Send + 'static,
    T: Send + 'static,
{
    std::thread::spawn(move || {
        clear_thread_signal_mask();
        f()
    })
}

/// Spawns `cmd` via `posix_spawn` with an unblocked POSIX signal mask, without mutating a
/// caller (`libdispatch` / Swift Concurrency) thread's mask or falling back to `fork()` in
/// large Metal-mapped processes.
fn spawn_with_clean_sigmask(cmd: &mut Command) -> std::io::Result<std::process::Child> {
    #[cfg(unix)]
    {
        let has_blocked = unsafe {
            let mut cur: libc::sigset_t = std::mem::zeroed();
            if libc::pthread_sigmask(libc::SIG_BLOCK, std::ptr::null(), &raw mut cur) == 0 {
                (1..65).any(|sig| libc::sigismember(&raw const cur, sig) == 1)
            } else {
                true
            }
        };
        if has_blocked {
            return std::thread::scope(|s| {
                s.spawn(|| {
                    clear_thread_signal_mask();
                    cmd.spawn()
                })
                .join()
                .unwrap_or_else(|_| Err(std::io::Error::other("signal-mask spawn thread panicked")))
            });
        }
    }
    cmd.spawn()
}

/// Runs a subprocess draining stdout/stderr concurrently with stdin writes, enforcing
/// `output_limit`, `timeout`, `cancel`, and optional early return via `is_answered`.
pub fn run_process(spec: ProcessRunSpec<'_>) -> Result<ProcessOutput, ProcessFailure> {
    if spec.cancel.is_some_and(|c| c.load(Ordering::Acquire)) {
        return Err(ProcessFailure::Cancelled);
    }

    let mut cmd = Command::new(spec.binary);
    if let Some(dir) = spec.directory {
        cmd.current_dir(dir);
    } else {
        cmd.current_dir(std::env::temp_dir());
    }
    cmd.args(spec.arguments)
        .env_clear()
        .envs(spec.environment)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .stdin(if spec.input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .process_group(0);

    let mut child =
        spawn_with_clean_sigmask(&mut cmd).map_err(|e| ProcessFailure::LaunchFailed(e.to_string()))?;
    let pid = child.id();

    let mut stdin_pipe = child.stdin.take();
    let mut stdout_pipe = child.stdout.take().unwrap();
    let mut stderr_pipe = child.stderr.take().unwrap();

    if let Some(ref s) = stdin_pipe {
        set_nonblocking_nosigpipe(s.as_raw_fd());
    }
    set_nonblocking_nosigpipe(stdout_pipe.as_raw_fd());
    set_nonblocking_nosigpipe(stderr_pipe.as_raw_fd());

    let input_bytes = spec.input.map(|s| s.as_bytes()).unwrap_or(&[]);
    let mut input_offset = 0usize;
    if spec.input.is_none_or(str::is_empty) {
        drop(stdin_pipe.take());
    }

    let mut stdout_buf = Vec::new();
    let mut stderr_buf = Vec::new();
    let mut out_eof = false;
    let mut err_eof = false;
    let mut child_status: Option<i32> = None;
    let start = Instant::now();
    let mut scratch = [0u8; 8192];

    loop {
        if spec.cancel.is_some_and(|c| c.load(Ordering::Acquire)) {
            kill_and_reap(&mut child, pid);
            return Err(ProcessFailure::Cancelled);
        }
        if start.elapsed() >= spec.timeout {
            kill_and_reap(&mut child, pid);
            return Err(ProcessFailure::TimedOut);
        }

        // Write pending stdin non-blockingly.
        if let Some(ref mut sin) = stdin_pipe {
            while input_offset < input_bytes.len() {
                match sin.write(&input_bytes[input_offset..]) {
                    Ok(0) => {
                        stdin_pipe = None;
                        break;
                    }
                    Ok(n) => {
                        input_offset += n;
                    }
                    Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
                    Err(ref e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(_) => {
                        // A CLI may exit without consuming stdin; its exit status and output decide.
                        stdin_pipe = None;
                        break;
                    }
                }
            }
            if input_offset >= input_bytes.len() {
                drop(stdin_pipe.take());
            }
        }

        // Drain stdout.
        if !out_eof {
            loop {
                match stdout_pipe.read(&mut scratch) {
                    Ok(0) => {
                        out_eof = true;
                        break;
                    }
                    Ok(n) => {
                        stdout_buf.extend_from_slice(&scratch[..n]);
                        if stdout_buf.len() + stderr_buf.len() > spec.output_limit {
                            kill_and_reap(&mut child, pid);
                            return Err(ProcessFailure::OutputTooLarge);
                        }
                        if let Some(pred) = spec.is_answered
                            && pred(&stdout_buf)
                        {
                            // Answer stream completed early: close pipes and let a reaper wait/kill at deadline.
                            drop(stdin_pipe.take());
                            drop(stdout_pipe);
                            drop(stderr_pipe);
                            let remaining = spec.timeout.saturating_sub(start.elapsed());
                            spawn_reaper(child, pid, remaining);
                            return Ok(ProcessOutput {
                                stdout: String::from_utf8_lossy(&stdout_buf).into_owned(),
                                stderr: String::from_utf8_lossy(&stderr_buf).into_owned(),
                                status: 0,
                            });
                        }
                    }
                    Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
                    Err(ref e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(e) => {
                        kill_and_reap(&mut child, pid);
                        return Err(ProcessFailure::Io(e.raw_os_error().unwrap_or(libc::EIO)));
                    }
                }
            }
        }

        // Drain stderr.
        if !err_eof {
            loop {
                match stderr_pipe.read(&mut scratch) {
                    Ok(0) => {
                        err_eof = true;
                        break;
                    }
                    Ok(n) => {
                        stderr_buf.extend_from_slice(&scratch[..n]);
                        if stdout_buf.len() + stderr_buf.len() > spec.output_limit {
                            kill_and_reap(&mut child, pid);
                            return Err(ProcessFailure::OutputTooLarge);
                        }
                    }
                    Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
                    Err(ref e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(e) => {
                        kill_and_reap(&mut child, pid);
                        return Err(ProcessFailure::Io(e.raw_os_error().unwrap_or(libc::EIO)));
                    }
                }
            }
        }

        if child_status.is_none()
            && let Ok(Some(st)) = child.try_wait()
        {
            child_status = Some(st.code().unwrap_or(-1));
        }

        if let Some(code) = child_status
            && out_eof
            && err_eof
        {
            return Ok(ProcessOutput {
                stdout: String::from_utf8_lossy(&stdout_buf).into_owned(),
                stderr: String::from_utf8_lossy(&stderr_buf).into_owned(),
                status: code,
            });
        }

        // Poll file descriptors briefly instead of busy-spinning.
        let mut pfds = Vec::with_capacity(3);
        if !out_eof {
            pfds.push(libc::pollfd {
                fd: stdout_pipe.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            });
        }
        if !err_eof {
            pfds.push(libc::pollfd {
                fd: stderr_pipe.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            });
        }
        if let Some(ref sin) = stdin_pipe {
            pfds.push(libc::pollfd {
                fd: sin.as_raw_fd(),
                events: libc::POLLOUT,
                revents: 0,
            });
        }
        if pfds.is_empty() {
            std::thread::sleep(Duration::from_millis(5));
        } else {
            unsafe {
                let _ = libc::poll(pfds.as_mut_ptr(), pfds.len() as libc::nfds_t, 20);
            }
        }
    }
}

fn spawn_reaper(mut child: std::process::Child, pid: u32, grace: Duration) {
    spawn_thread(move || {
        let deadline = Instant::now() + grace.min(Duration::from_secs(15));
        while Instant::now() < deadline {
            if let Ok(Some(_)) = child.try_wait() {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        kill_and_reap(&mut child, pid);
    });
}

pub fn is_executable_file(path: &Path) -> bool {
    let Ok(meta) = path.metadata() else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::ffi::CString;
        use std::os::unix::ffi::OsStrExt;
        let Ok(cpath) = CString::new(path.as_os_str().as_bytes()) else {
            return false;
        };
        unsafe { libc::access(cpath.as_ptr(), libc::X_OK) == 0 }
    }
    #[cfg(not(unix))]
    {
        true
    }
}
