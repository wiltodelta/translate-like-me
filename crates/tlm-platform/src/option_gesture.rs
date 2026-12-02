use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};

#[cfg(target_os = "macos")]
type TlmOptionEventFn = extern "C" fn(usize, u32, u16, u64, u64);
#[cfg(target_os = "macos")]
type TlmOptionReleaseFn = extern "C" fn(usize);

#[cfg(target_os = "macos")]
unsafe extern "C" {
    fn tlm_current_modifier_flags() -> u64;
    fn tlm_option_monitor_start(
        ctx: usize,
        cb: Option<TlmOptionEventFn>,
        release_ctx: Option<TlmOptionReleaseFn>,
        out_has_global: *mut bool,
        out_count: *mut i32,
    ) -> *mut std::ffi::c_void;
    fn tlm_option_monitor_stop(ptr: *mut std::ffi::c_void);
}

// NSEventModifierFlags masks on macOS:
pub const NSEVENT_FLAG_SHIFT: u64 = 1 << 17;
pub const NSEVENT_FLAG_CONTROL: u64 = 1 << 18;
pub const NSEVENT_FLAG_OPTION: u64 = 1 << 19;
pub const NSEVENT_FLAG_COMMAND: u64 = 1 << 20;
pub const NSEVENT_FLAG_FUNCTION: u64 = 1 << 23;
pub const NSEVENT_RELEVANT_MODIFIERS: u64 = NSEVENT_FLAG_SHIFT
    | NSEVENT_FLAG_CONTROL
    | NSEVENT_FLAG_OPTION
    | NSEVENT_FLAG_COMMAND
    | NSEVENT_FLAG_FUNCTION;

pub const NSEVENT_TYPE_FLAGS_CHANGED: u32 = 12;
pub const NSEVENT_TYPE_SCROLL_WHEEL: u32 = 22;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OptionAction {
    Press,
    Release,
    Cancel,
}

/// Pure state machine tracking a single Option hold (`Left Option` 58 or `Right Option` 61).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OptionKeyGesture {
    pub key_code: u16,
    pub held: bool,
    pub blocked: bool,
}

impl OptionKeyGesture {
    pub fn new(key_code: u16, initial_flags: u64) -> Self {
        Self {
            key_code,
            held: false,
            blocked: (initial_flags & NSEVENT_RELEVANT_MODIFIERS) != 0,
        }
    }

    pub fn handle_event(
        &mut self,
        event_type: u32,
        key_code: u16,
        flags: u64,
        momentum_phase: u64,
    ) -> Option<OptionAction> {
        if event_type == NSEVENT_TYPE_FLAGS_CHANGED {
            return self.flags_changed(key_code, flags);
        }
        if event_type == NSEVENT_TYPE_SCROLL_WHEEL && momentum_phase != 0 {
            return None;
        }
        self.cancel()
    }

    pub fn flags_changed(&mut self, key_code: u16, flags: u64) -> Option<OptionAction> {
        let active = flags & NSEVENT_RELEVANT_MODIFIERS;
        if (active & NSEVENT_FLAG_OPTION) == 0 {
            let fire = self.held && !self.blocked && key_code == self.key_code && active == 0;
            self.held = false;
            self.blocked = active != 0;
            return if fire { Some(OptionAction::Release) } else { None };
        }
        if key_code == self.key_code && !self.blocked && active == NSEVENT_FLAG_OPTION {
            if self.held {
                return None;
            }
            self.held = true;
            Some(OptionAction::Press)
        } else {
            let action = self.cancel();
            self.blocked = true;
            action
        }
    }

    pub fn cancel(&mut self) -> Option<OptionAction> {
        let active = self.held && !self.blocked;
        if self.held {
            self.blocked = true;
        }
        if active { Some(OptionAction::Cancel) } else { None }
    }
}

pub type OptionCancelEventFn = Box<dyn Fn(u32, u64, u64) + Send + Sync>;

struct MonitorContext {
    gesture: Arc<Mutex<OptionKeyGesture>>,
    on_cancel_event: Option<OptionCancelEventFn>,
    on_action: Box<dyn Fn(OptionAction) + Send + Sync>,
}

#[cfg(target_os = "macos")]
extern "C" fn option_event_trampoline(ctx: usize, ev_type: u32, key_code: u16, flags: u64, momentum: u64) {
    if ctx == 0 {
        return;
    }
    let ptr = ctx as *const MonitorContext;
    let mc = unsafe {
        Arc::increment_strong_count(ptr);
        Arc::from_raw(ptr)
    };
    let action = mc
        .gesture
        .lock()
        .unwrap()
        .handle_event(ev_type, key_code, flags, momentum);
    if action == Some(OptionAction::Cancel)
        && let Some(ref on_cancel) = mc.on_cancel_event
    {
        on_cancel(ev_type, flags, momentum);
    }
    if let Some(act) = action {
        (mc.on_action)(act);
    }
}

#[cfg(target_os = "macos")]
extern "C" fn option_release_trampoline(ctx: usize) {
    if ctx != 0 {
        unsafe { drop(Arc::from_raw(ctx as *const MonitorContext)) };
    }
}

pub struct OptionHoldMonitor {
    #[cfg(target_os = "macos")]
    ptr: *mut std::ffi::c_void,
    gesture: Option<Arc<Mutex<OptionKeyGesture>>>,
}

unsafe impl Send for OptionHoldMonitor {}

impl Default for OptionHoldMonitor {
    fn default() -> Self {
        Self::new()
    }
}

impl OptionHoldMonitor {
    pub const fn new() -> Self {
        Self {
            #[cfg(target_os = "macos")]
            ptr: std::ptr::null_mut(),
            gesture: None,
        }
    }

    pub fn start(
        &mut self,
        key_code: u16,
        on_cancel_event: Option<OptionCancelEventFn>,
        on_action: Box<dyn Fn(OptionAction) + Send + Sync>,
    ) -> (bool, i32) {
        let _ = self.stop();
        #[cfg(target_os = "macos")]
        let init_flags = unsafe { tlm_current_modifier_flags() };
        #[cfg(not(target_os = "macos"))]
        let init_flags = 0u64;

        let gesture = Arc::new(Mutex::new(OptionKeyGesture::new(key_code, init_flags)));
        self.gesture = Some(Arc::clone(&gesture));

        #[cfg(target_os = "macos")]
        {
            let ctx = Arc::into_raw(Arc::new(MonitorContext {
                gesture,
                on_cancel_event,
                on_action,
            }));
            let mut has_global = false;
            let mut count = 0i32;
            let ptr = unsafe {
                tlm_option_monitor_start(
                    ctx as usize,
                    Some(option_event_trampoline),
                    Some(option_release_trampoline),
                    &raw mut has_global,
                    &raw mut count,
                )
            };
            if ptr.is_null() {
                unsafe { drop(Arc::from_raw(ctx)) };
            }
            self.ptr = ptr;
            (has_global, count)
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (on_cancel_event, on_action);
            (false, 0)
        }
    }

    pub fn cancel_current_hold(&self) -> Option<OptionAction> {
        let gesture = self.gesture.as_ref()?;
        gesture.lock().unwrap().cancel()
    }

    pub fn stop(&mut self) -> Option<OptionAction> {
        let cancelled = self.cancel_current_hold();
        self.gesture = None;
        #[cfg(target_os = "macos")]
        if !self.ptr.is_null() {
            unsafe { tlm_option_monitor_stop(self.ptr) };
            self.ptr = std::ptr::null_mut();
        }
        cancelled
    }
}

impl Drop for OptionHoldMonitor {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}
