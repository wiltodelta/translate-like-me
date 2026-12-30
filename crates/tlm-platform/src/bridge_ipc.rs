use std::collections::HashMap;
use std::ffi::c_char;
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use uuid::Uuid;

use crate::cstr_util::to_cstring;
use crate::log::Logger;

pub(crate) const MAX_FRAME_BYTES: usize = 8 * 1024 * 1024;

#[cfg(target_os = "macos")]
unsafe extern "C" {
    fn tlm_verify_socket_peer(
        fd: i32,
        same_user_only: bool,
        team_id: *const c_char,
        allowed_dev_ids_json: *const c_char,
        is_server_verifying_client: bool,
    ) -> bool;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PeerSecurityPolicy {
    SameUserOnly,
    TeamId {
        team_id: String,
        allowed_dev_identifiers: Vec<String>,
    },
}

impl PeerSecurityPolicy {
    pub fn production(bundle_id: Option<&str>) -> Self {
        let is_dev = bundle_id.is_some_and(|b| b.ends_with(".dev"));
        let dev_ids = if is_dev {
            vec![
                "com.wiltodelta.translatelikeme.dev".into(),
                "com.wiltodelta.translatelikeme.mas.dev".into(),
                "com.wiltodelta.translatelikeme.bridge.dev".into(),
            ]
        } else {
            Vec::new()
        };
        Self::TeamId {
            team_id: "K2GT9Q4S6U".into(),
            allowed_dev_identifiers: dev_ids,
        }
    }
}

pub fn verify_unix_peer(fd: i32, policy: &PeerSecurityPolicy, is_server: bool) -> bool {
    #[cfg(target_os = "macos")]
    {
        match policy {
            PeerSecurityPolicy::SameUserOnly => unsafe {
                tlm_verify_socket_peer(fd, true, std::ptr::null(), std::ptr::null(), is_server)
            },
            PeerSecurityPolicy::TeamId {
                team_id,
                allowed_dev_identifiers,
            } => {
                let Some(ct) = to_cstring(team_id) else {
                    return false;
                };
                let json = serde_json::to_string(allowed_dev_identifiers).unwrap_or_default();
                let cj = to_cstring(&json);
                let ok = unsafe {
                    tlm_verify_socket_peer(
                        fd,
                        false,
                        ct.as_ptr(),
                        cj.as_ref().map_or(std::ptr::null(), |c| c.as_ptr()),
                        is_server,
                    )
                };
                if !ok {
                    Logger::new("bridge").error("Rejected bridge peer");
                }
                ok
            }
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (fd, policy, is_server);
        true
    }
}

pub(crate) fn configure_nosigpipe(fd: i32) {
    #[cfg(target_os = "macos")]
    unsafe {
        let one: i32 = 1;
        let _ = libc::setsockopt(
            fd,
            libc::SOL_SOCKET,
            libc::SO_NOSIGPIPE,
            (&raw const one).cast(),
            std::mem::size_of::<i32>() as libc::socklen_t,
        );
    }
    #[cfg(not(target_os = "macos"))]
    let _ = fd;
}

pub(crate) fn write_line_all(stream: &mut UnixStream, line_json: &str) -> bool {
    let mut bytes = Vec::with_capacity(line_json.len() + 1);
    bytes.extend_from_slice(line_json.as_bytes());
    bytes.push(b'\n');
    stream.write_all(&bytes).is_ok()
}

pub(crate) fn read_framed_lines(
    reader: &mut UnixStream,
    running: &AtomicBool,
    mut on_line: impl FnMut(String),
) {
    let _ = reader.set_read_timeout(Some(Duration::from_millis(250)));
    let mut buffer = Vec::new();
    let mut chunk = [0u8; 4096];
    while running.load(Ordering::Acquire) {
        match reader.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                buffer.extend_from_slice(&chunk[..n]);
                if buffer.len() > MAX_FRAME_BYTES {
                    break;
                }
                // Only the new bytes can hold a newline; rescanning a large frame is quadratic.
                let mut scan_from = buffer.len() - n;
                while let Some(offset) = buffer[scan_from..].iter().position(|&b| b == b'\n') {
                    let pos = scan_from + offset;
                    scan_from = 0;
                    let line_bytes: Vec<u8> = buffer.drain(..=pos).collect();
                    let line = String::from_utf8_lossy(&line_bytes[..line_bytes.len() - 1])
                        .trim()
                        .to_string();
                    if !line.is_empty() {
                        on_line(line);
                    }
                }
            }
            Err(ref e)
                if e.kind() == std::io::ErrorKind::WouldBlock
                    || e.kind() == std::io::ErrorKind::TimedOut
                    || e.kind() == std::io::ErrorKind::Interrupted =>
            {
                continue;
            }
            Err(_) => break,
        }
    }
}

fn make_wake_pipe() -> Result<(OwnedFd, OwnedFd), String> {
    let mut fds = [0i32; 2];
    if unsafe { libc::pipe(fds.as_mut_ptr()) } != 0 {
        return Err(std::io::Error::last_os_error().to_string());
    }
    for fd in fds {
        unsafe {
            let flags = libc::fcntl(fd, libc::F_GETFL);
            if flags >= 0 {
                let _ = libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK);
            }
            let _ = libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC);
        }
    }
    Ok(unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) })
}

pub struct UnixBridgeServer {
    socket_path: PathBuf,
    running: Arc<AtomicBool>,
    wake_write: OwnedFd,
    writers: Arc<Mutex<HashMap<Uuid, UnixStream>>>,
    accept_thread: Mutex<Option<JoinHandle<()>>>,
    reader_threads: Arc<Mutex<Vec<JoinHandle<()>>>>,
    on_client_count: Arc<dyn Fn(usize) + Send + Sync>,
    on_client_disconnected: Arc<dyn Fn(Uuid) + Send + Sync>,
}

impl UnixBridgeServer {
    pub fn start(
        socket_path: PathBuf,
        policy: PeerSecurityPolicy,
        on_client_count: Arc<dyn Fn(usize) + Send + Sync>,
        on_client_connected: Arc<dyn Fn(Uuid) + Send + Sync>,
        on_client_disconnected: Arc<dyn Fn(Uuid) + Send + Sync>,
        on_request_line: Arc<dyn Fn(Uuid, String) -> Option<String> + Send + Sync>,
    ) -> Result<Self, String> {
        if let Some(dir) = socket_path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
            let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
        }
        let _ = std::fs::remove_file(&socket_path);
        let listener = UnixListener::bind(&socket_path).map_err(|e| e.to_string())?;
        let _ = std::fs::set_permissions(&socket_path, std::fs::Permissions::from_mode(0o600));
        configure_nosigpipe(listener.as_raw_fd());
        let _ = listener.set_nonblocking(true);
        let (wake_read, wake_write) = make_wake_pipe()?;

        let running = Arc::new(AtomicBool::new(true));
        let writers: Arc<Mutex<HashMap<Uuid, UnixStream>>> = Arc::new(Mutex::new(HashMap::new()));
        let reader_threads: Arc<Mutex<Vec<JoinHandle<()>>>> = Arc::new(Mutex::new(Vec::new()));

        let run_flag = Arc::clone(&running);
        let writers_accept = Arc::clone(&writers);
        let readers_accept = Arc::clone(&reader_threads);
        let count_cb = Arc::clone(&on_client_count);
        let disc_cb = Arc::clone(&on_client_disconnected);

        let accept_handle = crate::process::spawn_thread(move || {
            let _wake_guard = wake_read;
            while run_flag.load(Ordering::Acquire) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        let fd = stream.as_raw_fd();
                        configure_nosigpipe(fd);
                        let _ = stream.set_nonblocking(false);
                        if !verify_unix_peer(fd, &policy, true) {
                            continue;
                        }
                        let Ok(writer) = stream.try_clone() else {
                            continue;
                        };
                        let client_id = Uuid::new_v4();
                        let count = {
                            let mut map = writers_accept.lock().unwrap();
                            if !run_flag.load(Ordering::Acquire) {
                                let _ = writer.shutdown(std::net::Shutdown::Both);
                                break;
                            }
                            map.insert(client_id, writer);
                            map.len()
                        };
                        on_client_connected(client_id);
                        count_cb(count);
                        let reader_handle = spawn_server_client_reader(
                            client_id,
                            stream,
                            Arc::clone(&run_flag),
                            Arc::clone(&writers_accept),
                            Arc::clone(&count_cb),
                            Arc::clone(&disc_cb),
                            Arc::clone(&on_request_line),
                        );
                        let mut threads = readers_accept.lock().unwrap();
                        threads.retain(|h| !h.is_finished());
                        threads.push(reader_handle);
                    }
                    Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        let mut pfds = [
                            libc::pollfd {
                                fd: listener.as_raw_fd(),
                                events: libc::POLLIN,
                                revents: 0,
                            },
                            libc::pollfd {
                                fd: _wake_guard.as_raw_fd(),
                                events: libc::POLLIN,
                                revents: 0,
                            },
                        ];
                        unsafe {
                            let _ = libc::poll(pfds.as_mut_ptr(), pfds.len() as libc::nfds_t, -1);
                        }
                    }
                    Err(_) => std::thread::sleep(Duration::from_millis(25)),
                }
            }
        });

        Ok(Self {
            socket_path,
            running,
            wake_write,
            writers,
            accept_thread: Mutex::new(Some(accept_handle)),
            reader_threads,
            on_client_count,
            on_client_disconnected,
        })
    }

    pub fn broadcast_line(&self, event_json: &str) {
        let mut map = self.writers.lock().unwrap();
        for stream in map.values_mut() {
            if !write_line_all(stream, event_json) {
                let _ = stream.shutdown(std::net::Shutdown::Both);
            }
        }
    }

    pub fn stop(&self) {
        if !self.running.swap(false, Ordering::AcqRel) {
            return;
        }
        let wake_byte: u8 = 1;
        unsafe {
            let _ = libc::write(self.wake_write.as_raw_fd(), (&raw const wake_byte).cast(), 1);
        }
        let ids: Vec<Uuid> = {
            let mut map = self.writers.lock().unwrap();
            let keys: Vec<Uuid> = map.keys().copied().collect();
            for (_, stream) in map.drain() {
                let _ = stream.shutdown(std::net::Shutdown::Both);
            }
            keys
        };
        let _ = std::fs::remove_file(&self.socket_path);
        if let Some(handle) = self.accept_thread.lock().unwrap().take() {
            let _ = handle.join();
        }
        let readers: Vec<JoinHandle<()>> = std::mem::take(&mut *self.reader_threads.lock().unwrap());
        for handle in readers {
            let _ = handle.join();
        }
        for id in &ids {
            (self.on_client_disconnected)(*id);
        }
        if !ids.is_empty() {
            (self.on_client_count)(0);
        }
    }
}

impl Drop for UnixBridgeServer {
    fn drop(&mut self) {
        self.stop();
    }
}

fn spawn_server_client_reader(
    client_id: Uuid,
    mut reader: UnixStream,
    running: Arc<AtomicBool>,
    writers: Arc<Mutex<HashMap<Uuid, UnixStream>>>,
    count_cb: Arc<dyn Fn(usize) + Send + Sync>,
    disc_cb: Arc<dyn Fn(Uuid) + Send + Sync>,
    on_request_line: Arc<dyn Fn(Uuid, String) -> Option<String> + Send + Sync>,
) -> JoinHandle<()> {
    crate::process::spawn_thread(move || {
        read_framed_lines(&mut reader, &running, |line| {
            let writers_reply = Arc::clone(&writers);
            let req_cb = Arc::clone(&on_request_line);
            crate::process::spawn_thread(move || {
                if let Some(reply_line) = req_cb(client_id, line) {
                    let mut map = writers_reply.lock().unwrap();
                    if let Some(w) = map.get_mut(&client_id)
                        && !write_line_all(w, &reply_line)
                    {
                        let _ = w.shutdown(std::net::Shutdown::Both);
                    }
                }
            });
        });
        let removed = {
            let mut map = writers.lock().unwrap();
            map.remove(&client_id).map(|s| {
                let _ = s.shutdown(std::net::Shutdown::Both);
                map.len()
            })
        };
        if let Some(new_count) = removed {
            disc_cb(client_id);
            count_cb(new_count);
        }
    })
}
