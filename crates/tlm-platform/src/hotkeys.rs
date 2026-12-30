use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use crate::log::Logger;
use crate::option_gesture::{OptionAction, OptionHoldMonitor};

#[cfg(target_os = "macos")]
type TlmHotKeyCallbackFn = extern "C" fn(usize, u32, bool);

#[cfg(target_os = "macos")]
unsafe extern "C" {
    fn tlm_hotkey_set_callback(ctx: usize, cb: Option<TlmHotKeyCallbackFn>);
    fn tlm_hotkey_register(
        id: u32,
        key_code: u32,
        modifiers: u32,
        out_status: *mut i32,
    ) -> *mut std::ffi::c_void;
    fn tlm_hotkey_unregister(ref_ptr: *mut std::ffi::c_void);
}

#[derive(Debug, Clone)]
pub enum HotKeyEvent {
    PairPressed(String),
    PresetPressed(String),
    Dictation(OptionAction),
}

struct RegisteredBinding {
    press: HotKeyEvent,
    release: Option<HotKeyEvent>,
}

pub struct GlobalHotKeyEngine {
    next_id: u32,
    paused: bool,
    refs: Vec<usize>,
    bindings: HashMap<u32, RegisteredBinding>,
    option_monitor: OptionHoldMonitor,
    bridge_option_active: bool,
    /// A dictation press was dispatched and neither its release nor its cancellation has been yet.
    dictation_held: bool,
    dispatcher: Option<Box<dyn Fn(HotKeyEvent) + Send + Sync>>,
}

impl GlobalHotKeyEngine {
    fn dispatch(&mut self, event: HotKeyEvent) {
        if let HotKeyEvent::Dictation(action) = &event {
            self.dictation_held = *action == OptionAction::Press;
        }
        if let Some(ref cb) = self.dispatcher {
            cb(event);
        }
    }
}

static GLOBAL_HOTKEYS: OnceLock<Mutex<GlobalHotKeyEngine>> = OnceLock::new();

fn global_engine() -> &'static Mutex<GlobalHotKeyEngine> {
    GLOBAL_HOTKEYS.get_or_init(|| {
        #[cfg(target_os = "macos")]
        unsafe {
            tlm_hotkey_set_callback(0, Some(carbon_hotkey_trampoline));
        }
        Mutex::new(GlobalHotKeyEngine {
            next_id: 1,
            paused: false,
            refs: Vec::new(),
            bindings: HashMap::new(),
            option_monitor: OptionHoldMonitor::new(),
            bridge_option_active: false,
            dictation_held: false,
            dispatcher: None,
        })
    })
}

#[cfg(target_os = "macos")]
extern "C" fn carbon_hotkey_trampoline(_ctx: usize, hotkey_id: u32, is_release: bool) {
    let mut events_to_fire = Vec::new();
    {
        let mut eng = global_engine().lock().unwrap();
        if !is_release {
            if eng.option_monitor.cancel_current_hold() == Some(OptionAction::Cancel) {
                Logger::new("hotkey").notice("Dictation hold cancelled by another registered shortcut");
                events_to_fire.push(HotKeyEvent::Dictation(OptionAction::Cancel));
            }
            if let Some(b) = eng.bindings.get(&hotkey_id) {
                events_to_fire.push(b.press.clone());
            }
        } else if let Some(b) = eng.bindings.get(&hotkey_id)
            && let Some(ref rel) = b.release
        {
            events_to_fire.push(rel.clone());
        }
        for ev in events_to_fire {
            eng.dispatch(ev);
        }
    }
}

#[derive(Debug, Clone)]
pub struct HotKeyRegistrationSpec {
    pub key_code: u32,
    pub modifiers: u32,
    pub is_option_only: bool,
    pub event: HotKeyTargetKind,
}

#[derive(Debug, Clone)]
pub enum HotKeyTargetKind {
    Pair(String),
    Preset(String),
    Dictation { use_bridge_option: bool },
}

pub fn set_hotkey_dispatcher(cb: Box<dyn Fn(HotKeyEvent) + Send + Sync>) {
    global_engine().lock().unwrap().dispatcher = Some(cb);
}

/// Reloads all global shortcuts. Returns `Some(Some(key_code))` or `Some(None)` when the Bridge
/// option-hold key should be updated by the caller in App Store mode.
pub fn reload_hotkeys(specs: &[HotKeyRegistrationSpec]) -> Option<Option<i32>> {
    let mut cancelled_hold = false;
    let mut bridge_update: Option<Option<i32>> = None;
    {
        let mut eng = global_engine().lock().unwrap();
        if eng.option_monitor.stop() == Some(OptionAction::Cancel) {
            cancelled_hold = true;
        }
        if eng.bridge_option_active {
            eng.bridge_option_active = false;
            bridge_update = Some(None);
        }
        #[cfg(target_os = "macos")]
        for raw_ref in eng.refs.drain(..) {
            unsafe { tlm_hotkey_unregister(raw_ref as *mut std::ffi::c_void) };
        }
        #[cfg(not(target_os = "macos"))]
        eng.refs.clear();
        eng.bindings.clear();

        if !eng.paused {
            let mut seen: Vec<(u32, u32)> = Vec::new();
            for spec in specs {
                let key = (spec.key_code, spec.modifiers);
                if seen.contains(&key) {
                    continue;
                }
                seen.push(key);
                match &spec.event {
                    HotKeyTargetKind::Dictation { use_bridge_option } if spec.is_option_only => {
                        if *use_bridge_option {
                            eng.bridge_option_active = true;
                            bridge_update = Some(Some(spec.key_code as i32));
                        } else {
                            let (has_global, count) = eng.option_monitor.start(
                                spec.key_code as u16,
                                Some(Box::new(|ev_type, flags, momentum| {
                                    Logger::new("hotkey").notice(&format!(
                                        "Dictation input cancellation: event type {ev_type}, modifiers {flags}, momentum {momentum}"
                                    ));
                                })),
                                Box::new(|act| {
                                    global_engine()
                                        .lock()
                                        .unwrap()
                                        .dispatch(HotKeyEvent::Dictation(act));
                                }),
                            );
                            Logger::new("hotkey").notice(&format!(
                                "Dictation hold monitor: key {}, global {}, monitors {}",
                                spec.key_code, has_global, count
                            ));
                        }
                    }
                    HotKeyTargetKind::Dictation { .. } => {
                        register_carbon_one(
                            &mut eng,
                            spec.key_code,
                            spec.modifiers,
                            HotKeyEvent::Dictation(OptionAction::Press),
                            Some(HotKeyEvent::Dictation(OptionAction::Release)),
                        );
                    }
                    HotKeyTargetKind::Pair(id) => {
                        register_carbon_one(
                            &mut eng,
                            spec.key_code,
                            spec.modifiers,
                            HotKeyEvent::PairPressed(id.clone()),
                            None,
                        );
                    }
                    HotKeyTargetKind::Preset(id) => {
                        register_carbon_one(
                            &mut eng,
                            spec.key_code,
                            spec.modifiers,
                            HotKeyEvent::PresetPressed(id.clone()),
                            None,
                        );
                    }
                }
            }
            Logger::new("hotkey").notice(&format!(
                "Shortcuts registered: {}, Accessibility {}",
                eng.refs.len(),
                crate::ax_selection::ax_is_trusted()
            ));
        }
        if cancelled_hold {
            Logger::new("hotkey").notice("Dictation hold cancelled by shortcut reload");
            eng.dispatch(HotKeyEvent::Dictation(OptionAction::Cancel));
        } else if eng.dictation_held {
            // The Bridge monitor or Carbon binding that would report this release is gone
            // (Bridge quit or connected mid-hold): finish the hold and keep its speech.
            Logger::new("hotkey").notice("Dictation hold released by shortcut reload");
            eng.dispatch(HotKeyEvent::Dictation(OptionAction::Release));
        }
    }
    bridge_update
}

fn register_carbon_one(
    eng: &mut GlobalHotKeyEngine,
    key_code: u32,
    modifiers: u32,
    press: HotKeyEvent,
    release: Option<HotKeyEvent>,
) {
    let id = eng.next_id;
    eng.next_id = eng.next_id.wrapping_add(1).max(1);
    #[cfg(target_os = "macos")]
    {
        let mut status = 0i32;
        let ptr = unsafe { tlm_hotkey_register(id, key_code, modifiers, &raw mut status) };
        if !ptr.is_null() {
            eng.refs.push(ptr as usize);
            eng.bindings.insert(id, RegisteredBinding { press, release });
        } else {
            Logger::new("hotkey").error(&format!(
                "Failed to register hotkey {key_code} {modifiers}: status {status}"
            ));
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (key_code, modifiers, press, release, id);
    }
}

pub fn pause_hotkeys() -> Option<Option<i32>> {
    {
        let mut eng = global_engine().lock().unwrap();
        eng.paused = true;
    }
    reload_hotkeys(&[])
}

pub fn set_hotkeys_paused(paused: bool) {
    global_engine().lock().unwrap().paused = paused;
}

pub fn forward_bridge_option_action(action: OptionAction) {
    let mut eng = global_engine().lock().unwrap();
    if eng.bridge_option_active && !eng.paused {
        eng.dispatch(HotKeyEvent::Dictation(action));
    }
}
