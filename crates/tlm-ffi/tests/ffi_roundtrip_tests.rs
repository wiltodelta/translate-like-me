use std::ffi::{CStr, CString, c_char};
use std::sync::{Arc, Condvar, Mutex};

use serde_json::{Value, json};
use tlm_ffi::{tlm_async_call, tlm_core_call, tlm_string_free};

fn call_sync(method: &str, params: &Value) -> Value {
    let c_method = CString::new(method).unwrap();
    let c_params = CString::new(params.to_string()).unwrap();
    let raw = unsafe { tlm_core_call(c_method.as_ptr(), c_params.as_ptr()) };
    assert!(!raw.is_null());
    let json_str = unsafe { CStr::from_ptr(raw) }.to_str().unwrap().to_owned();
    unsafe { tlm_string_free(raw) };
    serde_json::from_str(&json_str).unwrap()
}

extern "C" fn on_async_done(ctx: usize, raw: *const c_char) {
    let slot = unsafe { &*(ctx as *const (Mutex<Option<String>>, Condvar)) };
    let text = if raw.is_null() {
        String::new()
    } else {
        unsafe { CStr::from_ptr(raw) }.to_str().unwrap().to_owned()
    };
    *slot.0.lock().unwrap() = Some(text);
    slot.1.notify_all();
}

#[test]
fn ffi_sync_and_async_json_envelopes_round_trip() {
    let ping = call_sync("shortcut.info", &json!({ "keyCode": 3, "modifiers": 2304 }));
    assert_eq!(ping["ok"]["modifierPrefix"], "⌥⌘");

    let gesture_init = call_sync(
        "shortcut.optionGesture",
        &json!({ "op": "init", "keyCode": 61, "initialFlags": 0 }),
    );
    let state = gesture_init["ok"]["state"].clone();
    let pressed = call_sync(
        "shortcut.optionGesture",
        &json!({ "op": "flagsChanged", "state": state, "keyCode": 61, "flags": 1u64 << 19 }),
    );
    assert_eq!(pressed["ok"]["action"], "press");

    let unknown = call_sync("nonexistent.method", &json!({}));
    assert!(unknown["error"].as_str().unwrap().contains("Unknown method"));

    // Async call round-trip:
    let slot: Arc<(Mutex<Option<String>>, Condvar)> = Arc::new((Mutex::new(None), Condvar::new()));
    let c_method = CString::new("engine.checkStatus").unwrap();
    let c_params = CString::new(json!({ "provider": "local" }).to_string()).unwrap();
    let task_id = unsafe {
        tlm_async_call(
            c_method.as_ptr(),
            c_params.as_ptr(),
            Arc::as_ptr(&slot) as usize,
            None,
            Some(on_async_done),
        )
    };
    assert!(task_id > 0);
    let mut guard = slot.0.lock().unwrap();
    while guard.is_none() {
        guard = slot.1.wait(guard).unwrap();
    }
    let reply: Value = serde_json::from_str(guard.as_ref().unwrap()).unwrap();
    assert!(reply.get("ok").is_some());
}
