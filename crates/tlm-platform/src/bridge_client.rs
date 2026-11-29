use std::collections::HashMap;
use std::os::unix::io::AsRawFd;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use crate::bridge_ipc::{
    PeerSecurityPolicy, configure_nosigpipe, read_framed_lines, verify_unix_peer, write_line_all,
};

#[cfg(target_os = "macos")]
type TlmBridgeLaunchFn = extern "C" fn(usize);

#[cfg(target_os = "macos")]
unsafe extern "C" {
    fn tlm_bridge_launch_observer_start(ctx: usize, cb: Option<TlmBridgeLaunchFn>) -> *mut std::ffi::c_void;
    fn tlm_bridge_launch_observer_stop(ptr: *mut std::ffi::c_void);
}

type PendingSlot<R> = Arc<(Mutex<Option<Option<R>>>, Condvar)>;

pub struct UnixBridgeClient<R: Send + 'static = String> {
    socket_path: PathBuf,
    policy: PeerSecurityPolicy,
    running: Arc<AtomicBool>,
    writer: Arc<Mutex<Option<UnixStream>>>,
    next_id: AtomicU64,
    pending: Arc<Mutex<HashMap<u64, PendingSlot<R>>>>,
    wake: Arc<(Mutex<bool>, Condvar)>,
    #[cfg(target_os = "macos")]
    launch_obs: Mutex<usize>,
    #[cfg(target_os = "macos")]
    launch_cb: Mutex<usize>,
}

#[cfg(target_os = "macos")]
extern "C" fn bridge_launch_trampoline(ctx: usize) {
    if ctx == 0 {
        return;
    }
    let wake = unsafe { &*(ctx as *const Arc<(Mutex<bool>, Condvar)>) };
    let mut flag = wake.0.lock().unwrap();
    *flag = true;
    wake.1.notify_all();
}

impl<R: Send + 'static> UnixBridgeClient<R> {
    pub fn new(socket_path: PathBuf, policy: PeerSecurityPolicy) -> Arc<Self> {
        Arc::new(Self {
            socket_path,
            policy,
            running: Arc::new(AtomicBool::new(false)),
            writer: Arc::new(Mutex::new(None)),
            next_id: AtomicU64::new(1),
            pending: Arc::new(Mutex::new(HashMap::new())),
            wake: Arc::new((Mutex::new(false), Condvar::new())),
            #[cfg(target_os = "macos")]
            launch_obs: Mutex::new(0),
            #[cfg(target_os = "macos")]
            launch_cb: Mutex::new(0),
        })
    }

    pub fn start(
        self: &Arc<Self>,
        on_connected: Arc<dyn Fn() + Send + Sync>,
        on_disconnected: Arc<dyn Fn() + Send + Sync>,
        on_frame_line: Arc<dyn Fn(String) + Send + Sync>,
    ) {
        if self.running.swap(true, Ordering::AcqRel) {
            return;
        }
        #[cfg(target_os = "macos")]
        {
            let boxed = Box::into_raw(Box::new(Arc::clone(&self.wake)));
            let obs =
                unsafe { tlm_bridge_launch_observer_start(boxed as usize, Some(bridge_launch_trampoline)) };
            *self.launch_obs.lock().unwrap() = obs as usize;
            *self.launch_cb.lock().unwrap() = boxed as usize;
        }

        let me = Arc::clone(self);
        std::thread::spawn(move || {
            while me.running.load(Ordering::Acquire) {
                if me.writer.lock().unwrap().is_none()
                    && me.socket_path.exists()
                    && let Some(reader) = me.try_connect_once()
                {
                    on_connected();
                    me.read_server_loop(reader, &on_frame_line);
                    me.fail_all_pending();
                    on_disconnected();
                    continue;
                }
                let wait_dur = if me.socket_path.parent().is_some_and(Path::exists) {
                    Duration::from_millis(100)
                } else {
                    Duration::from_secs(5)
                };
                let guard = me.wake.0.lock().unwrap();
                let (mut guard, _) = me.wake.1.wait_timeout(guard, wait_dur).unwrap();
                *guard = false;
            }
        });
    }

    fn try_connect_once(&self) -> Option<UnixStream> {
        let stream = UnixStream::connect(&self.socket_path).ok()?;
        let fd = stream.as_raw_fd();
        configure_nosigpipe(fd);
        if !verify_unix_peer(fd, &self.policy, false) {
            return None;
        }
        let writer = stream.try_clone().ok()?;
        *self.writer.lock().unwrap() = Some(writer);
        Some(stream)
    }

    fn read_server_loop(&self, mut reader: UnixStream, on_frame_line: &Arc<dyn Fn(String) + Send + Sync>) {
        read_framed_lines(&mut reader, &self.running, |line| on_frame_line(line));
        if let Some(w) = self.writer.lock().unwrap().take() {
            let _ = w.shutdown(std::net::Shutdown::Both);
        }
    }

    pub fn resolve_pending(&self, req_id: u64, response: R) {
        if let Some(slot) = self.pending.lock().unwrap().remove(&req_id) {
            *slot.0.lock().unwrap() = Some(Some(response));
            slot.1.notify_all();
        }
    }

    fn fail_all_pending(&self) {
        let entries: Vec<_> = self.pending.lock().unwrap().drain().collect();
        for (_, slot) in entries {
            *slot.0.lock().unwrap() = Some(None);
            slot.1.notify_all();
        }
    }

    pub fn next_request_id(&self) -> u64 {
        self.next_id.fetch_add(1, Ordering::Relaxed)
    }

    pub fn send_request_wait(&self, req_id: u64, wire_json: &str, timeout: Duration) -> Option<R> {
        if self.writer.lock().unwrap().is_none()
            && self.running.load(Ordering::Acquire)
            && self.socket_path.exists()
        {
            self.wake.1.notify_all();
            std::thread::sleep(Duration::from_millis(25));
        }
        let slot = Arc::new((Mutex::new(None), Condvar::new()));
        self.pending.lock().unwrap().insert(req_id, Arc::clone(&slot));
        let sent = {
            let mut w_guard = self.writer.lock().unwrap();
            if let Some(ref mut w) = *w_guard {
                if write_line_all(w, wire_json) {
                    true
                } else {
                    let _ = w.shutdown(std::net::Shutdown::Both);
                    *w_guard = None;
                    false
                }
            } else {
                false
            }
        };
        if !sent {
            self.pending.lock().unwrap().remove(&req_id);
            return None;
        }
        let guard = slot.0.lock().unwrap();
        let (mut guard, _) = slot
            .1
            .wait_timeout_while(guard, timeout, |opt| opt.is_none())
            .unwrap();
        self.pending.lock().unwrap().remove(&req_id);
        guard.take().flatten()
    }

    pub fn stop(&self) {
        if !self.running.swap(false, Ordering::AcqRel) {
            return;
        }
        #[cfg(target_os = "macos")]
        {
            let obs = std::mem::replace(&mut *self.launch_obs.lock().unwrap(), 0);
            if obs != 0 {
                unsafe { tlm_bridge_launch_observer_stop(obs as *mut std::ffi::c_void) };
            }
            let cb = std::mem::replace(&mut *self.launch_cb.lock().unwrap(), 0);
            if cb != 0 {
                unsafe { drop(Box::from_raw(cb as *mut Arc<(Mutex<bool>, Condvar)>)) };
            }
        }
        if let Some(w) = self.writer.lock().unwrap().take() {
            let _ = w.shutdown(std::net::Shutdown::Both);
        }
        self.fail_all_pending();
        self.wake.1.notify_all();
    }
}

impl<R: Send + 'static> Drop for UnixBridgeClient<R> {
    fn drop(&mut self) {
        self.stop();
    }
}
