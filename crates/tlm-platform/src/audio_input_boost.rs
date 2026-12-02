use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::audio_devices::{AudioInputRoute, AudioInputTransport, audio_device_by_uid};
use crate::log::Logger;
use crate::prefs::PreferencesStore;

#[cfg(target_os = "macos")]
unsafe extern "C" {
    fn tlm_audio_input_volume(dev: u32) -> f32;
    fn tlm_audio_input_set_volume(dev: u32, volume: f32) -> bool;
}

/// Core Audio FourCC `'emic'`: analog 3.5 mm headset mic sharing the built-in transport.
pub const EXTERNAL_MIC_DATA_SOURCE: u32 = u32::from_be_bytes(*b"emic");

pub trait DictationInputVolumeControl: Send + Sync {
    fn input_volume(&self, device: u32) -> Option<f32>;
    fn set_input_volume(&self, device: u32, volume: f32) -> bool;
    fn device_by_uid(&self, uid: &str) -> Option<u32>;
}

pub struct CoreAudioInputVolumeControl;

impl DictationInputVolumeControl for CoreAudioInputVolumeControl {
    fn input_volume(&self, device: u32) -> Option<f32> {
        #[cfg(target_os = "macos")]
        {
            let v = unsafe { tlm_audio_input_volume(device) };
            (v.is_finite() && (0.0..=1.0).contains(&v)).then_some(v)
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = device;
            None
        }
    }

    fn set_input_volume(&self, device: u32, volume: f32) -> bool {
        #[cfg(target_os = "macos")]
        {
            unsafe { tlm_audio_input_set_volume(device, volume) }
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (device, volume);
            false
        }
    }

    fn device_by_uid(&self, uid: &str) -> Option<u32> {
        audio_device_by_uid(uid)
    }
}

pub trait DictationInputBoosting: Send {
    fn engage(&mut self, route: &AudioInputRoute);
    fn release(&mut self);
    fn recover_interrupted(&mut self);
}

#[derive(Debug, Serialize, Deserialize)]
struct SavedInputVolume {
    uid: String,
    volume: f32,
}

/// Temporarily raises a quiet internal Mac microphone to `TARGET_VOLUME` during a
/// dictation hold and restores the user's original level on release or relaunch.
pub struct DictationInputBoost {
    control: Box<dyn DictationInputVolumeControl>,
    store: Arc<dyn PreferencesStore>,
    active: Option<(u32, f32)>,
}

impl DictationInputBoost {
    pub const KEY: &'static str = "dictationBoostedInputVolume";
    pub const TARGET_VOLUME: f32 = 0.55;
    const MIN_ACTIVE_VOLUME: f32 = 0.001;
    const ENGAGE_EPSILON: f32 = 0.01;
    const USER_CHANGE_TOLERANCE: f32 = 0.03;

    pub fn new(control: Box<dyn DictationInputVolumeControl>, store: Arc<dyn PreferencesStore>) -> Self {
        Self {
            control,
            store,
            active: None,
        }
    }

    pub fn live() -> Self {
        Self::new(
            Box::new(CoreAudioInputVolumeControl),
            crate::prefs::standard_preferences(),
        )
    }

    fn is_internal_microphone(route: &AudioInputRoute) -> bool {
        route.transport == AudioInputTransport::BuiltIn && route.data_source != Some(EXTERNAL_MIC_DATA_SOURCE)
    }

    fn restore_device(&self, device: u32, saved_volume: f32) -> bool {
        let Some(current) = self.control.input_volume(device) else {
            return false;
        };
        if (current - Self::TARGET_VOLUME).abs() <= Self::USER_CHANGE_TOLERANCE {
            if !self.control.set_input_volume(device, saved_volume) {
                Logger::new("dictation").error("Dictation built-in input volume restoration remains pending");
                return false;
            }
            Logger::new("dictation").notice(&format!(
                "Dictation restored built-in input volume to {:.0}%",
                saved_volume * 100.0
            ));
        }
        true
    }

    /// Returns `true` when no pending crash-recovery entry remains in preferences.
    fn recover_pending(&mut self) -> bool {
        if self.active.is_some() {
            return false;
        }
        let Some(raw) = self.store.get_string(Self::KEY) else {
            return true;
        };
        let Ok(saved) = serde_json::from_str::<SavedInputVolume>(&raw) else {
            self.store.remove_key(Self::KEY);
            return true;
        };
        if !saved.volume.is_finite() || !(0.0..=1.0).contains(&saved.volume) {
            self.store.remove_key(Self::KEY);
            return true;
        }
        let Some(device) = self.control.device_by_uid(&saved.uid) else {
            return false;
        };
        if !self.restore_device(device, saved.volume) {
            return false;
        }
        self.store.remove_key(Self::KEY);
        true
    }
}

impl DictationInputBoosting for DictationInputBoost {
    fn engage(&mut self, route: &AudioInputRoute) {
        if self.active.is_some() || !Self::is_internal_microphone(route) {
            return;
        }
        if !self.recover_pending() {
            return;
        }
        let Some(current) = self.control.input_volume(route.device) else {
            return;
        };
        if current <= Self::MIN_ACTIVE_VOLUME || current >= Self::TARGET_VOLUME - Self::ENGAGE_EPSILON {
            return;
        }
        let Ok(encoded) = serde_json::to_string(&SavedInputVolume {
            uid: route.uid.clone(),
            volume: current,
        }) else {
            return;
        };
        self.store.set_string(Self::KEY, Some(&encoded));
        if !self.control.set_input_volume(route.device, Self::TARGET_VOLUME) {
            self.store.remove_key(Self::KEY);
            Logger::new("dictation").notice("Dictation could not raise built-in input volume");
            return;
        }
        self.active = Some((route.device, current));
        Logger::new("dictation").notice(&format!(
            "Dictation raised built-in input volume from {:.0}% to {:.0}%",
            current * 100.0,
            Self::TARGET_VOLUME * 100.0
        ));
    }

    fn release(&mut self) {
        let Some((device, saved_volume)) = self.active.take() else {
            return;
        };
        if self.restore_device(device, saved_volume) {
            self.store.remove_key(Self::KEY);
        }
    }

    fn recover_interrupted(&mut self) {
        let _ = self.recover_pending();
    }
}
