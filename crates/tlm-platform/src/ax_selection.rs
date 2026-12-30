use std::ffi::c_char;
use std::time::{Duration, Instant};

use serde::Deserialize;

use crate::cstr_util::{take_malloc_cstring, to_cstring};
use crate::desktop::open_privacy_settings;
use crate::log::Logger;

#[cfg(target_os = "macos")]
unsafe extern "C" {
    fn tlm_ax_is_trusted() -> bool;
    fn tlm_ax_prompt_trusted();
    fn tlm_ax_focused_pid(out_ax_err: *mut i32) -> i32;
    fn tlm_app_bundle_id_for_pid(pid: i32) -> *mut c_char;
    fn tlm_frontmost_app_localized_name() -> *mut c_char;
    fn tlm_ax_resolve_destination(pid: i32, out_is_secure: *mut bool) -> bool;
    fn tlm_ax_query_focused_context_json(
        pid: i32,
        budget_secs: f64,
        include_window_meta: bool,
    ) -> *mut c_char;

    fn tlm_selection_activity_create() -> *mut std::ffi::c_void;
    fn tlm_selection_activity_start_monitors(ptr: *mut std::ffi::c_void);
    fn tlm_selection_activity_stop_monitors(ptr: *mut std::ffi::c_void);
    fn tlm_selection_activity_invalidate(ptr: *mut std::ffi::c_void, reason: i32);
    fn tlm_selection_activity_reason(ptr: *mut std::ffi::c_void) -> i32;
    fn tlm_selection_activity_free(ptr: *mut std::ffi::c_void);

    fn tlm_pasteboard_change_count() -> i64;
    fn tlm_pasteboard_get_string() -> *mut c_char;
    fn tlm_pasteboard_set_string(text: *const c_char);
    fn tlm_pasteboard_snapshot_create() -> *mut std::ffi::c_void;
    fn tlm_pasteboard_snapshot_restore(snap_ptr: *mut std::ffi::c_void, expected_change_count: i64);
    fn tlm_pasteboard_snapshot_free(snap_ptr: *mut std::ffi::c_void);
    fn tlm_post_cmd_key(key_code: u16, pid: i32);
    fn tlm_promised_paste_start(
        text: *const c_char,
        pid: i32,
        key_code: u16,
        expected_change_count: i64,
        out_new_change_count: *mut i64,
    ) -> *mut std::ffi::c_void;
    fn tlm_promised_paste_was_read(receipt_ptr: *mut std::ffi::c_void) -> bool;
    fn tlm_promised_paste_free(receipt_ptr: *mut std::ffi::c_void);
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct RawFocusedAxQuery {
    #[serde(default)]
    pub rejected: bool,
    #[serde(default)]
    pub pid: i32,
    #[serde(default, rename = "hasVerifiedFocused")]
    pub has_verified_focused: bool,
    #[serde(default, rename = "appName")]
    pub app_name: Option<String>,
    #[serde(default, rename = "windowTitle")]
    pub window_title: Option<String>,
    #[serde(default, rename = "knownCount")]
    pub known_count: Option<usize>,
    #[serde(default, rename = "selLocation")]
    pub sel_location: Option<usize>,
    #[serde(default, rename = "selLength")]
    pub sel_length: Option<usize>,
    #[serde(default, rename = "rangedBefore")]
    pub ranged_before: Option<String>,
    #[serde(default, rename = "beforeStatus")]
    pub before_status: Option<String>,
    #[serde(default, rename = "rangedAfter")]
    pub ranged_after: Option<String>,
    #[serde(default, rename = "afterStatus")]
    pub after_status: Option<String>,
    #[serde(default, rename = "boundedValue")]
    pub bounded_value: Option<String>,
}

pub fn ax_is_trusted() -> bool {
    #[cfg(target_os = "macos")]
    {
        unsafe { tlm_ax_is_trusted() }
    }
    #[cfg(not(target_os = "macos"))]
    {
        true
    }
}

pub fn prompt_for_accessibility() {
    #[cfg(target_os = "macos")]
    unsafe {
        tlm_ax_prompt_trusted();
    }
}

pub fn open_accessibility_settings() {
    prompt_for_accessibility();
    open_privacy_settings("Accessibility");
}

pub fn focused_pid() -> Option<i32> {
    #[cfg(target_os = "macos")]
    {
        let mut ax_err = 0i32;
        let pid = unsafe { tlm_ax_focused_pid(&raw mut ax_err) };
        if ax_err != 0 {
            Logger::new("selection").notice(&format!(
                "Accessibility named no focused application, error {ax_err}"
            ));
        }
        if pid > 0 { Some(pid) } else { None }
    }
    #[cfg(not(target_os = "macos"))]
    {
        None
    }
}

pub fn app_bundle_id_for_pid(pid: i32) -> Option<String> {
    #[cfg(target_os = "macos")]
    {
        unsafe { take_malloc_cstring(tlm_app_bundle_id_for_pid(pid)) }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = pid;
        None
    }
}

pub fn frontmost_app_localized_name() -> Option<String> {
    #[cfg(target_os = "macos")]
    {
        unsafe { take_malloc_cstring(tlm_frontmost_app_localized_name()) }
    }
    #[cfg(not(target_os = "macos"))]
    {
        None
    }
}

pub fn resolve_paste_destination(pid: Option<i32>) -> Option<i32> {
    let Some(pid) = pid.filter(|&p| p > 0) else {
        Logger::new("selection").notice("Paste destination unavailable: no focused process");
        return None;
    };
    let bundle = app_bundle_id_for_pid(pid).unwrap_or_else(|| "unknown".to_string());
    #[cfg(target_os = "macos")]
    {
        let mut is_secure = false;
        let ok = unsafe { tlm_ax_resolve_destination(pid, &raw mut is_secure) };
        if !ok {
            if is_secure {
                Logger::new("selection").notice(&format!("Paste destination is a secure field in {bundle}"));
            }
            return None;
        }
    }
    Logger::new("selection").notice(&format!("Paste destination {bundle}, pid {pid}"));
    Some(pid)
}

pub fn query_focused_ax(pid: i32, budget: Duration, include_window_meta: bool) -> Option<RawFocusedAxQuery> {
    if pid <= 0 {
        return None;
    }
    #[cfg(target_os = "macos")]
    {
        let json = unsafe {
            take_malloc_cstring(tlm_ax_query_focused_context_json(
                pid,
                budget.as_secs_f64(),
                include_window_meta,
            ))
        }?;
        serde_json::from_str::<RawFocusedAxQuery>(&json)
            .inspect_err(|err| {
                Logger::new("selection").error(&format!("Malformed focused AX payload: {err}"));
            })
            .ok()
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (budget, include_window_meta);
        None
    }
}

pub struct SelectionActivityHandle {
    #[cfg(target_os = "macos")]
    ptr: *mut std::ffi::c_void,
}

unsafe impl Send for SelectionActivityHandle {}
unsafe impl Sync for SelectionActivityHandle {}

impl Default for SelectionActivityHandle {
    fn default() -> Self {
        Self::new()
    }
}

impl SelectionActivityHandle {
    pub fn new() -> Self {
        #[cfg(target_os = "macos")]
        {
            Self {
                ptr: unsafe { tlm_selection_activity_create() },
            }
        }
        #[cfg(not(target_os = "macos"))]
        {
            Self {}
        }
    }

    pub fn start_monitoring(&self) {
        #[cfg(target_os = "macos")]
        if !self.ptr.is_null() {
            unsafe { tlm_selection_activity_start_monitors(self.ptr) };
        }
    }

    pub fn stop_monitoring(&self) {
        #[cfg(target_os = "macos")]
        if !self.ptr.is_null() {
            unsafe { tlm_selection_activity_stop_monitors(self.ptr) };
        }
    }

    pub fn invalidate(&self, reason_code: i32) {
        #[cfg(target_os = "macos")]
        if !self.ptr.is_null() {
            unsafe { tlm_selection_activity_invalidate(self.ptr, reason_code) };
        }
        #[cfg(not(target_os = "macos"))]
        let _ = reason_code;
    }

    pub fn is_unchanged(&self) -> bool {
        self.reason_code() == 0
    }

    pub fn reason_code(&self) -> i32 {
        #[cfg(target_os = "macos")]
        {
            if self.ptr.is_null() {
                0
            } else {
                unsafe { tlm_selection_activity_reason(self.ptr) }
            }
        }
        #[cfg(not(target_os = "macos"))]
        {
            0
        }
    }

    pub fn invalidation_reason(&self) -> &'static str {
        match self.reason_code() {
            0 => "none",
            1 => "keyboard",
            2 => "pointer",
            3 => "application",
            _ => "unspecified",
        }
    }
}

impl Drop for SelectionActivityHandle {
    fn drop(&mut self) {
        #[cfg(target_os = "macos")]
        if !self.ptr.is_null() {
            unsafe { tlm_selection_activity_free(self.ptr) };
            self.ptr = std::ptr::null_mut();
        }
    }
}

pub struct PasteboardSnapshotHandle {
    #[cfg(target_os = "macos")]
    ptr: *mut std::ffi::c_void,
}

unsafe impl Send for PasteboardSnapshotHandle {}
unsafe impl Sync for PasteboardSnapshotHandle {}

impl PasteboardSnapshotHandle {
    pub fn capture() -> Self {
        #[cfg(target_os = "macos")]
        {
            Self {
                ptr: unsafe { tlm_pasteboard_snapshot_create() },
            }
        }
        #[cfg(not(target_os = "macos"))]
        {
            Self {}
        }
    }

    pub fn restore_if_unchanged(&self, expected_change_count: i64) {
        #[cfg(target_os = "macos")]
        if !self.ptr.is_null() {
            unsafe { tlm_pasteboard_snapshot_restore(self.ptr, expected_change_count) };
        }
        #[cfg(not(target_os = "macos"))]
        let _ = expected_change_count;
    }
}

impl Drop for PasteboardSnapshotHandle {
    fn drop(&mut self) {
        #[cfg(target_os = "macos")]
        if !self.ptr.is_null() {
            unsafe { tlm_pasteboard_snapshot_free(self.ptr) };
            self.ptr = std::ptr::null_mut();
        }
    }
}

pub struct PromisedPasteReceiptHandle {
    #[cfg(target_os = "macos")]
    ptr: *mut std::ffi::c_void,
    pub change_count: i64,
}

unsafe impl Send for PromisedPasteReceiptHandle {}
unsafe impl Sync for PromisedPasteReceiptHandle {}

impl PromisedPasteReceiptHandle {
    pub fn start(text: &str, pid: i32, key_code: u16, expected_change_count: i64) -> Option<Self> {
        #[cfg(target_os = "macos")]
        {
            let ct = to_cstring(text)?;
            let mut new_mark = 0i64;
            let ptr = unsafe {
                tlm_promised_paste_start(
                    ct.as_ptr(),
                    pid,
                    key_code,
                    expected_change_count,
                    &raw mut new_mark,
                )
            };
            if ptr.is_null() {
                None
            } else {
                Some(Self {
                    ptr,
                    change_count: new_mark,
                })
            }
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (text, pid, key_code, expected_change_count);
            None
        }
    }

    pub fn was_read(&self) -> bool {
        #[cfg(target_os = "macos")]
        {
            !self.ptr.is_null() && unsafe { tlm_promised_paste_was_read(self.ptr) }
        }
        #[cfg(not(target_os = "macos"))]
        {
            false
        }
    }
}

impl Drop for PromisedPasteReceiptHandle {
    fn drop(&mut self) {
        #[cfg(target_os = "macos")]
        if !self.ptr.is_null() {
            unsafe { tlm_promised_paste_free(self.ptr) };
            self.ptr = std::ptr::null_mut();
        }
    }
}

pub fn pasteboard_change_count() -> i64 {
    #[cfg(target_os = "macos")]
    {
        unsafe { tlm_pasteboard_change_count() }
    }
    #[cfg(not(target_os = "macos"))]
    {
        0
    }
}

pub fn pasteboard_get_string() -> Option<String> {
    #[cfg(target_os = "macos")]
    {
        unsafe { take_malloc_cstring(tlm_pasteboard_get_string()) }
    }
    #[cfg(not(target_os = "macos"))]
    {
        None
    }
}

pub fn pasteboard_set_string(text: &str) {
    #[cfg(target_os = "macos")]
    if let Some(ct) = to_cstring(text) {
        unsafe { tlm_pasteboard_set_string(ct.as_ptr()) };
    }
    #[cfg(not(target_os = "macos"))]
    let _ = text;
}

/// The change count an interrupted copy may be undone at, so the user's clipboard comes back.
/// After typing, the change could be the user's own Copy, which must stay.
pub fn interrupted_copy_mark(reason: &str, copied: i64, after_read: i64) -> Option<i64> {
    (after_read == copied && reason != "keyboard").then_some(copied)
}

/// An app clears the clipboard before writing to it, so blank text right after the change may still
/// be on its way.
pub fn copy_has_settled(text: Option<&str>, since_change: Duration) -> bool {
    text.is_some_and(|t| !t.trim().is_empty()) || since_change >= Duration::from_millis(100)
}

pub fn copy_selection_live(
    pid: i32,
    key_code: u16,
    activity: &SelectionActivityHandle,
) -> (Option<String>, Option<i64>) {
    let before = pasteboard_change_count();
    let focused = focused_pid();
    if !activity.is_unchanged() || focused != Some(pid) {
        Logger::new("selection").notice(&format!(
            "Copy skipped: target pid {pid}, focused pid {}, activity {}, Accessibility {}",
            focused.unwrap_or(-1),
            activity.invalidation_reason(),
            ax_is_trusted()
        ));
        return (None, None);
    }
    #[cfg(target_os = "macos")]
    unsafe {
        tlm_post_cmd_key(key_code, pid);
    }
    #[cfg(not(target_os = "macos"))]
    let _ = key_code;

    let deadline = Instant::now() + Duration::from_millis(700);
    let mut changed_at: Option<Instant> = None;
    loop {
        let now_count = pasteboard_change_count();
        if now_count != before {
            let since_change = changed_at.get_or_insert_with(Instant::now).elapsed();
            let text = pasteboard_get_string();
            let after_read = pasteboard_change_count();
            if !activity.is_unchanged() || after_read != now_count {
                Logger::new("selection").notice(&format!(
                    "Copy interrupted: activity {}, clipboard changed again {}",
                    activity.invalidation_reason(),
                    after_read != now_count
                ));
                let mark = interrupted_copy_mark(activity.invalidation_reason(), now_count, after_read);
                return (None, mark);
            }
            if copy_has_settled(text.as_deref(), since_change) {
                if text.as_deref().is_none_or(|s| s.trim().is_empty()) {
                    Logger::new("selection").notice("Copy returned no nonblank plain text");
                }
                return (text, Some(now_count));
            }
        } else if Instant::now() >= deadline {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    Logger::new("selection").notice(&format!(
        "Copy timed out without a clipboard change, target pid {pid}"
    ));
    (None, None)
}
