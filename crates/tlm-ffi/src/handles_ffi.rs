use std::ffi::{CStr, CString, c_char, c_void};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use serde_json::json;
use tlm_core::audio::{DictationCaptureRequest, DictationCaptureWorker};
use tlm_core::dictation::DictationVocabulary;
use tlm_core::selection::{
    BridgeClientController, BridgeDictationMute, BridgeHostCoordinator, BridgeHostDependencies,
    BridgeRequest, BridgeResponse, LiveSelectionAccess, PreparedSelection, RunningBridgeServer,
    SelectionTarget,
};
use tlm_platform::{
    HotKeyEvent, Logger, OptionAction, PeerSecurityPolicy, SelectionActivityHandle, app_bundle_id_for_pid,
    app_bundle_identifier, set_hotkey_dispatcher, spawn_thread,
};
use uuid::Uuid;

use crate::async_ffi::{TlmCompletionFn, finish_task_and_reply, register_task, spawn_guarded_reply};

pub type TlmReleaseCtxFn = Option<extern "C" fn(usize)>;
pub type TlmCaptureEndedFn = Option<extern "C" fn(usize, bool)>;
pub type TlmBridgeStateFn = Option<extern "C" fn(usize, bool, bool, *const c_char)>;
pub type TlmBridgeOptionFn = Option<extern "C" fn(usize, i32)>;
pub type TlmBridgeClientCountFn = Option<extern "C" fn(usize, usize)>;
pub type TlmHotkeyEventFn = Option<extern "C" fn(usize, i32, *const c_char)>;

struct CallbackCtxGuard {
    ctx: usize,
    release: TlmReleaseCtxFn,
}

impl Drop for CallbackCtxGuard {
    fn drop(&mut self) {
        if self.ctx != 0
            && let Some(rel) = self.release
        {
            rel(self.ctx);
        }
    }
}

pub(crate) fn dup_c_string(s: &str) -> *mut c_char {
    CString::new(s)
        .unwrap_or_else(|_| CString::new("").unwrap())
        .into_raw()
}

pub(crate) fn opt_cstr(ptr: *const c_char) -> Option<String> {
    if ptr.is_null() {
        None
    } else {
        Some(unsafe { CStr::from_ptr(ptr) }.to_string_lossy().into_owned())
    }
}

pub(crate) fn install_hotkeys_cb(ctx: usize, cb: TlmHotkeyEventFn) {
    let Some(cb) = cb else {
        return;
    };
    set_hotkey_dispatcher(Box::new(move |evt| match evt {
        HotKeyEvent::PairPressed(id) => {
            if let Ok(cs) = CString::new(id) {
                cb(ctx, 0, cs.as_ptr());
            }
        }
        HotKeyEvent::PresetPressed(id) => {
            if let Ok(cs) = CString::new(id) {
                cb(ctx, 1, cs.as_ptr());
            }
        }
        HotKeyEvent::Dictation(OptionAction::Press) => cb(ctx, 2, std::ptr::null()),
        HotKeyEvent::Dictation(OptionAction::Release) => cb(ctx, 3, std::ptr::null()),
        HotKeyEvent::Dictation(OptionAction::Cancel) => cb(ctx, 4, std::ptr::null()),
    }));
}

pub(crate) struct SelectionSessionBox {
    prepared: Option<PreparedSelection<LiveSelectionAccess>>,
}

impl Drop for SelectionSessionBox {
    fn drop(&mut self) {
        if let Some(ref prepared) = self.prepared {
            prepared.access.activity.stop_monitoring();
        }
    }
}

pub(crate) fn selection_begin_impl(
    copy_key: u16,
    paste_key: u16,
    out_pid: *mut i32,
    out_text: *mut *mut c_char,
) -> *mut c_void {
    let activity = Arc::new(SelectionActivityHandle::new());
    activity.start_monitoring();
    let pid = SelectionTarget::live_focused_pid().unwrap_or(0);
    if !out_pid.is_null() {
        unsafe { *out_pid = pid };
    }
    let bundle = app_bundle_id_for_pid(pid).unwrap_or_else(|| "unknown".into());
    Logger::new("translation").notice(&format!("Selection focused app: {bundle}"));

    let access = LiveSelectionAccess {
        pid,
        activity: Arc::clone(&activity),
        copy_key,
        paste_key,
    };
    let Some(prepared) = PreparedSelection::capture(access) else {
        activity.stop_monitoring();
        return std::ptr::null_mut();
    };
    if !out_text.is_null() {
        unsafe { *out_text = dup_c_string(&prepared.text) };
    }
    Box::into_raw(Box::new(SelectionSessionBox {
        prepared: Some(prepared),
    }))
    .cast()
}

pub(crate) fn selection_finish_async_impl(
    session_ptr: *mut c_void,
    replacement_ptr: *const c_char,
    ctx: usize,
    done_cb: TlmCompletionFn,
) -> u64 {
    let (task_id, cancel) = register_task();
    if session_ptr.is_null() {
        finish_task_and_reply(task_id, ctx, done_cb, Ok(json!({ "delivered": false })));
        return task_id;
    }
    let mut boxed = unsafe { Box::from_raw(session_ptr.cast::<SelectionSessionBox>()) };
    let replacement = opt_cstr(replacement_ptr);
    spawn_guarded_reply(task_id, ctx, done_cb, move || {
        let Some(prepared) = boxed.prepared.take() else {
            return Ok(json!({ "delivered": false }));
        };
        let res = if let Some(rep) = replacement {
            match prepared.deliver(&rep, std::thread::sleep, Some(&cancel)) {
                Ok(delivered) => Ok(json!({ "delivered": delivered })),
                Err(_) => Ok(json!({ "cancelled": true })),
            }
        } else {
            prepared.restore();
            Ok(json!({ "delivered": false }))
        };
        prepared.access.activity.stop_monitoring();
        res
    });
    task_id
}

pub(crate) fn selection_abort_impl(session_ptr: *mut c_void) {
    if session_ptr.is_null() {
        return;
    }
    let mut boxed = unsafe { Box::from_raw(session_ptr.cast::<SelectionSessionBox>()) };
    if let Some(prepared) = boxed.prepared.take() {
        spawn_thread(move || {
            prepared.restore();
            prepared.access.activity.stop_monitoring();
        });
    }
}

pub(crate) fn capture_worker_create_impl(bridge_client_ptr: *mut c_void) -> *mut c_void {
    let worker = if bridge_client_ptr.is_null() {
        DictationCaptureWorker::live_direct()
    } else {
        let client_arc = unsafe { &*(bridge_client_ptr.cast::<Arc<BridgeClientController>>()) };
        DictationCaptureWorker::live(Box::new(BridgeDictationMute::new(Arc::clone(client_arc))))
    };
    Box::into_raw(Box::new(Arc::new(worker))).cast()
}

pub(crate) fn capture_worker_start_impl(
    worker_ptr: *mut c_void,
    ctx: usize,
    ended_cb: TlmCaptureEndedFn,
    release_cb: TlmReleaseCtxFn,
) -> *mut c_void {
    let guard = Arc::new(CallbackCtxGuard {
        ctx,
        release: release_cb,
    });
    if worker_ptr.is_null() {
        return std::ptr::null_mut();
    }
    let worker = unsafe { &*(worker_ptr.cast::<Arc<DictationCaptureWorker>>()) };
    let req = Arc::new(DictationCaptureRequest::new());
    let req_for_worker = Arc::clone(&req);
    worker.start(
        req_for_worker,
        Arc::new(move |ok| {
            if let Some(cb) = ended_cb {
                cb(guard.ctx, ok);
            }
        }),
    );
    Box::into_raw(Box::new(req)).cast()
}

pub(crate) fn capture_request_status_impl(
    req_ptr: *mut c_void,
    out_level: *mut f64,
    out_listening: *mut bool,
    out_quiet: *mut f64,
) {
    if req_ptr.is_null() {
        return;
    }
    let req = unsafe { &*(req_ptr.cast::<Arc<DictationCaptureRequest>>()) };
    let sink = req.sink();
    unsafe {
        crate::audio_ffi::write_audio_sink_status(sink.as_deref(), out_level, out_listening, out_quiet)
    };
}

pub(crate) fn capture_worker_stop_async_impl(
    worker_ptr: *mut c_void,
    req_ptr: *mut c_void,
    ctx: usize,
    done_cb: TlmCompletionFn,
) {
    let (task_id, _) = register_task();
    if worker_ptr.is_null() || req_ptr.is_null() {
        finish_task_and_reply(
            task_id,
            ctx,
            done_cb,
            Ok(json!({ "dictationError": "microphone" })),
        );
        return;
    }
    let worker = Arc::clone(unsafe { &*(worker_ptr.cast::<Arc<DictationCaptureWorker>>()) });
    let req = Arc::clone(unsafe { &*(req_ptr.cast::<Arc<DictationCaptureRequest>>()) });
    spawn_guarded_reply(task_id, ctx, done_cb, move || match worker.stop(req) {
        Ok(path) => Ok(json!({ "path": path.to_string_lossy() })),
        Err(err) => Ok(json!({ "dictationError": err })),
    });
}

fn bridge_endpoint(socket_ptr: *const c_char, same_user_only: bool) -> (PathBuf, PeerSecurityPolicy) {
    let path = PathBuf::from(opt_cstr(socket_ptr).unwrap_or_default());
    let policy = if same_user_only {
        PeerSecurityPolicy::SameUserOnly
    } else {
        PeerSecurityPolicy::production(app_bundle_identifier().as_deref())
    };
    (path, policy)
}

pub(crate) fn bridge_client_create_impl(
    socket_ptr: *const c_char,
    same_user_only: bool,
    ctx: usize,
    state_cb: TlmBridgeStateFn,
    opt_cb: TlmBridgeOptionFn,
    release_cb: TlmReleaseCtxFn,
) -> *mut c_void {
    let guard = Arc::new(CallbackCtxGuard {
        ctx,
        release: release_cb,
    });
    let state_guard = Arc::clone(&guard);
    let opt_guard = guard;
    let (path, policy) = bridge_endpoint(socket_ptr, same_user_only);
    let ctrl = Arc::new(BridgeClientController::new(
        path,
        policy,
        Box::new(tlm_platform::pasteboard_get_string),
        Arc::new(move |connected, trusted, version| {
            if let Some(cb) = state_cb {
                let cver = version.and_then(|v| CString::new(v).ok());
                cb(
                    state_guard.ctx,
                    connected,
                    trusted,
                    cver.as_ref().map_or(std::ptr::null(), |c| c.as_ptr()),
                );
            }
        }),
        Arc::new(move |act| {
            if let Some(cb) = opt_cb {
                let code = match act {
                    OptionAction::Press => 0,
                    OptionAction::Release => 1,
                    OptionAction::Cancel => 2,
                };
                cb(opt_guard.ctx, code);
            }
        }),
    ));
    Box::into_raw(Box::new(ctrl)).cast()
}

pub(crate) fn bridge_client_begin_selection_impl(
    client_ptr: *mut c_void,
    out_id: *mut *mut c_char,
    out_text: *mut *mut c_char,
) -> bool {
    if client_ptr.is_null() {
        return false;
    }
    let ctrl = unsafe { &*(client_ptr.cast::<Arc<BridgeClientController>>()) };
    let Some(BridgeResponse::SelectionStarted { id, text: Some(sel) }) =
        ctrl.call(&BridgeRequest::BeginSelection, Duration::from_secs(2))
    else {
        return false;
    };
    if sel.trim().is_empty() {
        return false;
    }
    if !out_id.is_null() {
        unsafe { *out_id = dup_c_string(&id.to_string()) };
    }
    if !out_text.is_null() {
        unsafe { *out_text = dup_c_string(&sel) };
    }
    true
}

pub(crate) fn bridge_client_finish_selection_async_impl(
    client_ptr: *mut c_void,
    id_ptr: *const c_char,
    rep_ptr: *const c_char,
    ctx: usize,
    done_cb: TlmCompletionFn,
) -> u64 {
    let (task_id, cancel) = register_task();
    let Some(id_str) = opt_cstr(id_ptr) else {
        finish_task_and_reply(task_id, ctx, done_cb, Ok(json!({ "delivered": false })));
        return task_id;
    };
    let Ok(id) = Uuid::parse_str(&id_str) else {
        finish_task_and_reply(task_id, ctx, done_cb, Ok(json!({ "delivered": false })));
        return task_id;
    };
    if client_ptr.is_null() {
        finish_task_and_reply(task_id, ctx, done_cb, Ok(json!({ "delivered": false })));
        return task_id;
    }
    let ctrl = Arc::clone(unsafe { &*(client_ptr.cast::<Arc<BridgeClientController>>()) });
    let replacement = opt_cstr(rep_ptr);
    let timeout = if replacement.is_some() {
        Duration::from_secs(5)
    } else {
        Duration::from_secs(1)
    };
    spawn_guarded_reply(task_id, ctx, done_cb, move || {
        let resp = ctrl.call_cancellable(
            &BridgeRequest::FinishSelection { id, replacement },
            timeout,
            Some(&cancel),
        );
        if cancel.load(Ordering::Acquire) {
            return Ok(json!({ "cancelled": true }));
        }
        let delivered = matches!(resp, Some(BridgeResponse::Delivered { delivered: true }));
        Ok(json!({ "delivered": delivered }))
    });
    task_id
}

pub(crate) fn bridge_client_abort_selection_impl(client_ptr: *mut c_void, id_ptr: *const c_char) {
    if client_ptr.is_null() {
        return;
    }
    let Some(id) = opt_cstr(id_ptr).and_then(|s| Uuid::parse_str(&s).ok()) else {
        return;
    };
    let ctrl = Arc::clone(unsafe { &*(client_ptr.cast::<Arc<BridgeClientController>>()) });
    spawn_thread(move || {
        let _ = ctrl.call(
            &BridgeRequest::FinishSelection {
                id,
                replacement: None,
            },
            Duration::from_secs(1),
        );
    });
}

pub(crate) fn bridge_client_deliver_dictation_async_impl(
    client_ptr: *mut c_void,
    text_ptr: *const c_char,
    vocab_ptr: *const c_char,
    langs_ptr: *const c_char,
    ctx: usize,
    done_cb: TlmCompletionFn,
) -> u64 {
    let (task_id, cancel) = register_task();
    if client_ptr.is_null() {
        finish_task_and_reply(task_id, ctx, done_cb, Ok(json!({ "delivered": false })));
        return task_id;
    }
    let ctrl = Arc::clone(unsafe { &*(client_ptr.cast::<Arc<BridgeClientController>>()) });
    let text = opt_cstr(text_ptr).unwrap_or_default();
    let vocab_raw = opt_cstr(vocab_ptr).unwrap_or_default();
    let langs: Vec<String> = opt_cstr(langs_ptr)
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    spawn_guarded_reply(task_id, ctx, done_cb, move || {
        let vocab = DictationVocabulary::cached(&vocab_raw);
        match ctrl.deliver_dictation(&text, &vocab, &langs, Some(&cancel)) {
            Ok(delivered) => Ok(json!({ "delivered": delivered })),
            Err(_) => Ok(json!({ "cancelled": true })),
        }
    });
    task_id
}

pub(crate) fn bridge_server_start_impl(
    socket_ptr: *const c_char,
    same_user_only: bool,
    ctx: usize,
    count_cb: TlmBridgeClientCountFn,
    release_cb: TlmReleaseCtxFn,
) -> *mut c_void {
    let guard = Arc::new(CallbackCtxGuard {
        ctx,
        release: release_cb,
    });
    let (path, policy) = bridge_endpoint(socket_ptr, same_user_only);
    let coord = Arc::new(BridgeHostCoordinator::new(BridgeHostDependencies::live()));
    let Ok(running) = RunningBridgeServer::start(
        path,
        policy,
        coord,
        Arc::new(move |count| {
            if let Some(cb) = count_cb {
                cb(guard.ctx, count);
            }
        }),
    ) else {
        return std::ptr::null_mut();
    };
    Box::into_raw(Box::new(running)).cast()
}
