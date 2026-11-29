use std::sync::Arc;

use crate::audio_devices::{AudioInputRoute, audio_device_by_uid, audio_device_uid, default_output_device};
use crate::log::Logger;
use crate::prefs::PreferencesStore;

#[cfg(target_os = "macos")]
type TlmAudioChangedFn = extern "C" fn(usize);

#[cfg(target_os = "macos")]
unsafe extern "C" {
    fn tlm_audio_output_is_muted(dev: u32) -> i32;
    fn tlm_audio_output_set_muted(dev: u32, muted: bool) -> bool;
    fn tlm_audio_observer_create(ctx: usize, cb: Option<TlmAudioChangedFn>) -> *mut std::ffi::c_void;
    fn tlm_audio_observer_watch_device(ptr: *mut std::ffi::c_void, dev: u32);
    fn tlm_audio_observer_free(ptr: *mut std::ffi::c_void);
}

pub trait DictationOutputControl: Send + Sync {
    fn default_output(&self) -> Option<u32>;
    fn is_muted(&self, device: u32) -> Option<bool>;
    fn set_muted(&self, device: u32, muted: bool) -> bool;
    fn uid_of(&self, device: u32) -> Option<String>;
    fn device_by_uid(&self, uid: &str) -> Option<u32>;
}

pub struct CoreAudioOutputControl;

impl DictationOutputControl for CoreAudioOutputControl {
    fn default_output(&self) -> Option<u32> {
        default_output_device()
    }

    fn is_muted(&self, device: u32) -> Option<bool> {
        #[cfg(target_os = "macos")]
        {
            let v = unsafe { tlm_audio_output_is_muted(device) };
            if v < 0 { None } else { Some(v != 0) }
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = device;
            None
        }
    }

    fn set_muted(&self, device: u32, muted: bool) -> bool {
        #[cfg(target_os = "macos")]
        {
            unsafe { tlm_audio_output_set_muted(device, muted) }
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (device, muted);
            false
        }
    }

    fn uid_of(&self, device: u32) -> Option<String> {
        audio_device_uid(device)
    }

    fn device_by_uid(&self, uid: &str) -> Option<u32> {
        audio_device_by_uid(uid)
    }
}

pub trait DictationMuting: Send {
    fn engage(&mut self);
    fn release(&mut self);
    fn recover_interrupted(&mut self);
}

pub struct DictationOutputMute {
    control: Box<dyn DictationOutputControl>,
    store: Arc<dyn PreferencesStore>,
    holding: bool,
}

impl DictationOutputMute {
    pub const KEY: &'static str = "dictationMutedOutputDevice";

    pub fn new(control: Box<dyn DictationOutputControl>, store: Arc<dyn PreferencesStore>) -> Self {
        Self {
            control,
            store,
            holding: false,
        }
    }

    pub fn live() -> Self {
        Self::new(
            Box::new(CoreAudioOutputControl),
            crate::prefs::standard_preferences(),
        )
    }
}

impl DictationMuting for DictationOutputMute {
    fn engage(&mut self) {
        if self.holding {
            return;
        }
        self.recover_interrupted();
        if self.store.get_string(Self::KEY).is_some() {
            return;
        }
        let Some(device) = self.control.default_output() else {
            return;
        };
        if self.control.is_muted(device) != Some(false) {
            return;
        }
        let Some(uid) = self.control.uid_of(device) else {
            return;
        };
        self.store.set_string(Self::KEY, Some(&uid));
        if !self.control.set_muted(device, true) {
            self.store.remove_key(Self::KEY);
            Logger::new("dictation").notice("Dictation could not mute the output device");
            return;
        }
        self.holding = true;
    }

    fn release(&mut self) {
        if !self.holding {
            return;
        }
        self.holding = false;
        self.recover_interrupted();
    }

    fn recover_interrupted(&mut self) {
        if self.holding {
            return;
        }
        let Some(uid) = self.store.get_string(Self::KEY) else {
            return;
        };
        let Some(device) = self.control.device_by_uid(&uid) else {
            return;
        };
        let Some(muted) = self.control.is_muted(device) else {
            return;
        };
        if muted {
            if !self.control.set_muted(device, false) || self.control.is_muted(device) != Some(false) {
                Logger::new("dictation").error("Dictation output restoration remains pending");
                return;
            }
            Logger::new("dictation").notice("Dictation restored output muted by a hold");
        }
        self.store.remove_key(Self::KEY);
    }
}

pub trait AudioInputWatching: Send {
    fn watch(&mut self, route: Option<&AudioInputRoute>);
    fn stop(&mut self);
}

pub struct SystemAudioInputObserver {
    #[cfg(target_os = "macos")]
    ptr: *mut std::ffi::c_void,
    #[cfg(target_os = "macos")]
    cb_box: *mut Box<dyn Fn() + Send + Sync>,
    watched_hw: Option<AudioInputRoute>,
}

unsafe impl Send for SystemAudioInputObserver {}

#[cfg(target_os = "macos")]
extern "C" fn observer_trampoline(ctx: usize) {
    if ctx == 0 {
        return;
    }
    let cb = unsafe { &*(ctx as *const Box<dyn Fn() + Send + Sync>) };
    cb();
}

impl SystemAudioInputObserver {
    pub fn new(changed: Box<dyn Fn() + Send + Sync>) -> Self {
        #[cfg(target_os = "macos")]
        {
            let boxed = Box::into_raw(Box::new(changed));
            let ptr = unsafe { tlm_audio_observer_create(boxed as usize, Some(observer_trampoline)) };
            Self {
                ptr,
                cb_box: boxed,
                watched_hw: None,
            }
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = changed;
            Self { watched_hw: None }
        }
    }
}

impl AudioInputWatching for SystemAudioInputObserver {
    fn watch(&mut self, route: Option<&AudioInputRoute>) {
        let next_hw = route.map(AudioInputRoute::hardware_identity);
        if next_hw == self.watched_hw {
            return;
        }
        self.watched_hw = next_hw;
        #[cfg(target_os = "macos")]
        if !self.ptr.is_null() {
            let dev = route.map_or(0, |r| r.device);
            unsafe { tlm_audio_observer_watch_device(self.ptr, dev) };
        }
    }

    fn stop(&mut self) {
        self.watched_hw = None;
        #[cfg(target_os = "macos")]
        {
            if !self.ptr.is_null() {
                unsafe { tlm_audio_observer_free(self.ptr) };
                self.ptr = std::ptr::null_mut();
            }
            if !self.cb_box.is_null() {
                unsafe { drop(Box::from_raw(self.cb_box)) };
                self.cb_box = std::ptr::null_mut();
            }
        }
    }
}

impl Drop for SystemAudioInputObserver {
    fn drop(&mut self) {
        self.stop();
    }
}
