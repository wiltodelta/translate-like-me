//! C ABI bridge exposing `tlm-core` and `tlm-platform` to the thin Swift AppKit/SwiftUI/MLX shells.
#![allow(clippy::missing_safety_doc)]

mod async_ffi;
mod audio_ffi;
mod core_dictation;
mod core_harness;
mod core_models;
mod core_settings;
mod handles_ffi;

use std::ffi::{CStr, CString, c_char, c_void};
use std::sync::Arc;

use serde_json::{Value, json};
use tlm_core::audio::{DictationCaptureRequest, DictationCaptureWorker};
use tlm_core::selection::{BridgeClientController, RunningBridgeServer};

pub use async_ffi::{TlmCompletionFn, TlmProgressFn};
pub use audio_ffi::TlmQwenStepFn;
pub use handles_ffi::{
    TlmBridgeClientCountFn, TlmBridgeOptionFn, TlmBridgeStateFn, TlmCaptureEndedFn, TlmHotkeyEventFn,
    TlmReleaseCtxFn,
};

#[unsafe(no_mangle)]
pub unsafe extern "C" fn tlm_string_free(ptr: *mut c_char) {
    if !ptr.is_null() {
        unsafe { drop(CString::from_raw(ptr)) };
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn tlm_core_call(method_ptr: *const c_char, params_ptr: *const c_char) -> *mut c_char {
    let result = std::panic::catch_unwind(|| {
        if method_ptr.is_null() {
            return Err("Null method pointer".to_string());
        }
        let method = unsafe { CStr::from_ptr(method_ptr) }.to_string_lossy();
        let params: Value = if params_ptr.is_null() {
            json!({})
        } else {
            let raw = unsafe { CStr::from_ptr(params_ptr) }.to_string_lossy();
            if raw.trim().is_empty() {
                json!({})
            } else {
                serde_json::from_str(&raw).map_err(|e| format!("Invalid params JSON: {e}"))?
            }
        };

        if let Some(r) = core_settings::dispatch(&method, &params) {
            return r;
        }
        if let Some(r) = core_harness::dispatch(&method, &params) {
            return r;
        }
        if let Some(r) = core_models::dispatch(&method, &params) {
            return r;
        }
        if let Some(r) = core_dictation::dispatch(&method, &params) {
            return r;
        }
        Err(format!("Unknown method: {method}"))
    });

    let envelope = match result {
        Ok(Ok(val)) => json!({ "ok": val }),
        Ok(Err(err)) => json!({ "error": err }),
        Err(_) => json!({ "error": "Rust FFI panic" }),
    };
    let s = serde_json::to_string(&envelope)
        .unwrap_or_else(|_| r#"{"error":"serialization failed"}"#.to_string());
    handles_ffi::dup_c_string(&s)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn tlm_async_call(
    method: *const c_char,
    params_json: *const c_char,
    ctx: usize,
    progress_cb: TlmProgressFn,
    done_cb: TlmCompletionFn,
) -> u64 {
    async_ffi::start_async_call(method, params_json, ctx, progress_cb, done_cb)
}

#[unsafe(no_mangle)]
pub extern "C" fn tlm_task_cancel(task_id: u64) {
    async_ffi::cancel_task_by_id(task_id);
}

#[unsafe(no_mangle)]
pub extern "C" fn tlm_hotkeys_set_callback(ctx: usize, cb: TlmHotkeyEventFn) {
    handles_ffi::install_hotkeys_cb(ctx, cb);
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn tlm_qwen_greedy_decode(
    end_tokens: *const i32,
    end_tokens_len: usize,
    max_tokens: usize,
    step_ctx: usize,
    step_fn: TlmQwenStepFn,
    out_tokens: *mut *mut i32,
    out_len: *mut usize,
    out_limit_count: *mut usize,
) -> i32 {
    audio_ffi::qwen_greedy_decode_impl(
        end_tokens,
        end_tokens_len,
        max_tokens,
        step_ctx,
        step_fn,
        out_tokens,
        out_len,
        out_limit_count,
    )
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn tlm_i32_free(ptr: *mut i32, len: usize) {
    unsafe { audio_ffi::i32_free_impl(ptr, len) };
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn tlm_f32_free(ptr: *mut f32, len: usize) {
    unsafe { audio_ffi::f32_free_impl(ptr, len) };
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn tlm_audio_load_16k(
    path: *const c_char,
    out_samples: *mut *mut f32,
    out_len: *mut usize,
) -> i32 {
    unsafe { audio_ffi::audio_load_16k_impl(path, out_samples, out_len) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn tlm_audio_validate_and_normalize(
    samples: *const f32,
    samples_len: usize,
    out_samples: *mut *mut f32,
    out_len: *mut usize,
    out_gain: *mut f32,
    out_silent: *mut bool,
) -> i32 {
    unsafe {
        audio_ffi::audio_validate_and_normalize_impl(
            samples,
            samples_len,
            out_samples,
            out_len,
            out_gain,
            out_silent,
        )
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn tlm_audio_trim_and_pad(
    samples: *const f32,
    samples_len: usize,
    start: usize,
    end: usize,
    active_samples: usize,
    is_qwen: bool,
    out_samples: *mut *mut f32,
    out_len: *mut usize,
    out_is_short: *mut bool,
) {
    unsafe {
        audio_ffi::audio_trim_and_pad_impl(
            samples,
            samples_len,
            start,
            end,
            active_samples,
            is_qwen,
            out_samples,
            out_len,
            out_is_short,
        );
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn tlm_audio_normalize_gain(
    samples: *const f32,
    samples_len: usize,
    out_samples: *mut *mut f32,
    out_len: *mut usize,
    out_gain: *mut f32,
) {
    unsafe { audio_ffi::audio_normalize_gain_impl(samples, samples_len, out_samples, out_len, out_gain) };
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn tlm_selection_begin(
    copy_key: u16,
    paste_key: u16,
    out_pid: *mut i32,
    out_text: *mut *mut c_char,
) -> *mut c_void {
    handles_ffi::selection_begin_impl(copy_key, paste_key, out_pid, out_text)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn tlm_selection_finish_async(
    session_ptr: *mut c_void,
    replacement_or_null: *const c_char,
    ctx: usize,
    done_cb: TlmCompletionFn,
) -> u64 {
    handles_ffi::selection_finish_async_impl(session_ptr, replacement_or_null, ctx, done_cb)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn tlm_selection_abort(session_ptr: *mut c_void) {
    handles_ffi::selection_abort_impl(session_ptr);
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn tlm_capture_worker_create(bridge_client_or_null: *mut c_void) -> *mut c_void {
    handles_ffi::capture_worker_create_impl(bridge_client_or_null)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn tlm_capture_worker_use_input(worker_ptr: *mut c_void, uid_or_null: *const c_char) {
    if !worker_ptr.is_null() {
        let w = unsafe { &*(worker_ptr.cast::<Arc<DictationCaptureWorker>>()) };
        w.use_input(handles_ffi::opt_cstr(uid_or_null));
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn tlm_capture_worker_prepare(worker_ptr: *mut c_void, rebuild: bool) {
    if !worker_ptr.is_null() {
        let w = unsafe { &*(worker_ptr.cast::<Arc<DictationCaptureWorker>>()) };
        w.prepare(rebuild);
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn tlm_capture_worker_release(worker_ptr: *mut c_void) {
    if !worker_ptr.is_null() {
        let w = unsafe { &*(worker_ptr.cast::<Arc<DictationCaptureWorker>>()) };
        w.release();
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn tlm_capture_worker_start(
    worker_ptr: *mut c_void,
    ctx: usize,
    ended_cb: TlmCaptureEndedFn,
    release_cb: TlmReleaseCtxFn,
) -> *mut c_void {
    handles_ffi::capture_worker_start_impl(worker_ptr, ctx, ended_cb, release_cb)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn tlm_capture_request_status(
    req_ptr: *mut c_void,
    out_level: *mut f64,
    out_listening: *mut bool,
    out_trailing_quiet: *mut f64,
) {
    handles_ffi::capture_request_status_impl(req_ptr, out_level, out_listening, out_trailing_quiet);
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn tlm_capture_request_end(req_ptr: *mut c_void) {
    if !req_ptr.is_null() {
        let req = unsafe { &*(req_ptr.cast::<Arc<DictationCaptureRequest>>()) };
        req.end();
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn tlm_capture_worker_stop_async(
    worker_ptr: *mut c_void,
    req_ptr: *mut c_void,
    ctx: usize,
    done_cb: TlmCompletionFn,
) {
    handles_ffi::capture_worker_stop_async_impl(worker_ptr, req_ptr, ctx, done_cb);
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn tlm_capture_worker_discard(worker_ptr: *mut c_void, req_ptr: *mut c_void) {
    if !worker_ptr.is_null() && !req_ptr.is_null() {
        let w = unsafe { &*(worker_ptr.cast::<Arc<DictationCaptureWorker>>()) };
        let req = Arc::clone(unsafe { &*(req_ptr.cast::<Arc<DictationCaptureRequest>>()) });
        w.discard(req);
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn tlm_capture_request_free(req_ptr: *mut c_void) {
    if !req_ptr.is_null() {
        unsafe { drop(Box::from_raw(req_ptr.cast::<Arc<DictationCaptureRequest>>())) };
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn tlm_capture_worker_shutdown_and_free(worker_ptr: *mut c_void) {
    if !worker_ptr.is_null() {
        let w = unsafe { Box::from_raw(worker_ptr.cast::<Arc<DictationCaptureWorker>>()) };
        w.shutdown();
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn tlm_bridge_client_create(
    socket_path: *const c_char,
    same_user_only: bool,
    ctx: usize,
    state_cb: TlmBridgeStateFn,
    opt_cb: TlmBridgeOptionFn,
    release_cb: TlmReleaseCtxFn,
) -> *mut c_void {
    handles_ffi::bridge_client_create_impl(socket_path, same_user_only, ctx, state_cb, opt_cb, release_cb)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn tlm_bridge_client_start(client_ptr: *mut c_void) {
    if !client_ptr.is_null() {
        let c = unsafe { &*(client_ptr.cast::<Arc<BridgeClientController>>()) };
        c.start();
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn tlm_bridge_client_stop(client_ptr: *mut c_void) {
    if !client_ptr.is_null() {
        let c = unsafe { &*(client_ptr.cast::<Arc<BridgeClientController>>()) };
        c.stop();
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn tlm_bridge_client_set_option_key(
    client_ptr: *mut c_void,
    has_key: bool,
    key_code: i32,
) {
    if !client_ptr.is_null() {
        let c = unsafe { &*(client_ptr.cast::<Arc<BridgeClientController>>()) };
        c.set_option_hold_key(has_key.then_some(key_code));
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn tlm_bridge_client_set_muted(client_ptr: *mut c_void, muted: bool) {
    if !client_ptr.is_null() {
        let c = unsafe { &*(client_ptr.cast::<Arc<BridgeClientController>>()) };
        c.set_output_muted(muted);
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn tlm_bridge_client_snapshot_json(client_ptr: *mut c_void) -> *mut c_char {
    if client_ptr.is_null() {
        return handles_ffi::dup_c_string("{}");
    }
    let c = unsafe { &*(client_ptr.cast::<Arc<BridgeClientController>>()) };
    let snap = c.fetch_dictation_snapshot();
    let json = serde_json::to_string(&snap).unwrap_or_else(|_| "{}".into());
    handles_ffi::dup_c_string(&json)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn tlm_bridge_client_begin_selection(
    client_ptr: *mut c_void,
    out_id: *mut *mut c_char,
    out_text: *mut *mut c_char,
) -> bool {
    handles_ffi::bridge_client_begin_selection_impl(client_ptr, out_id, out_text)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn tlm_bridge_client_finish_selection_async(
    client_ptr: *mut c_void,
    id_str: *const c_char,
    replacement_or_null: *const c_char,
    ctx: usize,
    done_cb: TlmCompletionFn,
) -> u64 {
    handles_ffi::bridge_client_finish_selection_async_impl(
        client_ptr,
        id_str,
        replacement_or_null,
        ctx,
        done_cb,
    )
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn tlm_bridge_client_abort_selection(client_ptr: *mut c_void, id_str: *const c_char) {
    handles_ffi::bridge_client_abort_selection_impl(client_ptr, id_str);
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn tlm_bridge_client_deliver_dictation_async(
    client_ptr: *mut c_void,
    text: *const c_char,
    vocab_raw: *const c_char,
    langs_json: *const c_char,
    ctx: usize,
    done_cb: TlmCompletionFn,
) -> u64 {
    handles_ffi::bridge_client_deliver_dictation_async_impl(
        client_ptr, text, vocab_raw, langs_json, ctx, done_cb,
    )
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn tlm_bridge_client_free(client_ptr: *mut c_void) {
    if !client_ptr.is_null() {
        let c = unsafe { Box::from_raw(client_ptr.cast::<Arc<BridgeClientController>>()) };
        c.stop();
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn tlm_bridge_server_start(
    socket_path: *const c_char,
    same_user_only: bool,
    ctx: usize,
    count_cb: TlmBridgeClientCountFn,
    release_cb: TlmReleaseCtxFn,
) -> *mut c_void {
    handles_ffi::bridge_server_start_impl(socket_path, same_user_only, ctx, count_cb, release_cb)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn tlm_bridge_server_broadcast_trust(server_ptr: *mut c_void, trusted: bool) {
    if !server_ptr.is_null() {
        let srv = unsafe { &*(server_ptr.cast::<RunningBridgeServer>()) };
        srv.coordinator.broadcast_trust_if_changed(trusted);
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn tlm_bridge_server_stop_and_free(server_ptr: *mut c_void) {
    if !server_ptr.is_null() {
        let srv = unsafe { Box::from_raw(server_ptr.cast::<RunningBridgeServer>()) };
        srv.stop();
    }
}
