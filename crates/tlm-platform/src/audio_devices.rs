use std::ffi::c_char;

use serde::{Deserialize, Serialize};

use crate::cstr_util::{take_malloc_cstring, to_cstring};

#[cfg(target_os = "macos")]
unsafe extern "C" {
    fn tlm_mic_auth_status() -> i32;
    fn tlm_mic_request_access_blocking() -> bool;
    fn tlm_default_audio_device(is_input: bool) -> u32;
    fn tlm_visible_audio_devices(out_ids: *mut u32, max_len: usize) -> usize;
    fn tlm_audio_device_name(dev: u32) -> *mut c_char;
    fn tlm_audio_device_uid(dev: u32) -> *mut c_char;
    fn tlm_audio_device_by_uid(uid_str: *const c_char) -> u32;
    fn tlm_audio_device_transport_raw(dev: u32) -> u32;
    fn tlm_audio_device_is_alive(dev: u32) -> bool;
    fn tlm_audio_device_nominal_rate(dev: u32) -> f64;
    fn tlm_audio_device_data_source(dev: u32, out_src: *mut u32) -> bool;
    fn tlm_audio_device_input_channels(dev: u32) -> u32;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AudioInputTransport {
    #[serde(rename = "built-in")]
    BuiltIn,
    #[serde(rename = "bluetooth")]
    Bluetooth,
    #[serde(rename = "usb")]
    Usb,
    #[serde(rename = "thunderbolt")]
    Thunderbolt,
    #[serde(rename = "pci")]
    Pci,
    #[serde(rename = "firewire")]
    FireWire,
    #[serde(rename = "virtual")]
    Virtual,
    #[serde(rename = "aggregate")]
    Aggregate,
    #[serde(rename = "continuity")]
    Continuity,
    #[serde(rename = "other")]
    Other,
    #[serde(rename = "unknown")]
    Unknown,
}

impl AudioInputTransport {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::BuiltIn => "built-in",
            Self::Bluetooth => "bluetooth",
            Self::Usb => "usb",
            Self::Thunderbolt => "thunderbolt",
            Self::Pci => "pci",
            Self::FireWire => "firewire",
            Self::Virtual => "virtual",
            Self::Aggregate => "aggregate",
            Self::Continuity => "continuity",
            Self::Other => "other",
            Self::Unknown => "unknown",
        }
    }

    pub const fn from_fourcc(raw: u32) -> Self {
        match &raw.to_be_bytes() {
            b"bltn" => Self::BuiltIn,
            b"blue" | b"blea" => Self::Bluetooth,
            b"usb " => Self::Usb,
            b"thun" => Self::Thunderbolt,
            b"pci " => Self::Pci,
            b"1394" => Self::FireWire,
            b"virt" => Self::Virtual,
            b"grup" | b"fgrp" => Self::Aggregate,
            b"ccwd" | b"ccwl" => Self::Continuity,
            [0, 0, 0, 0] => Self::Unknown,
            _ => Self::Other,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AudioInputRoute {
    pub device: u32,
    pub uid: String,
    pub channels: u32,
    pub sample_rate: Option<f64>,
    pub data_source: Option<u32>,
    pub transport: AudioInputTransport,
    pub follows_system: bool,
}

impl AudioInputRoute {
    pub fn hardware_identity(&self) -> Self {
        let mut copy = self.clone();
        copy.follows_system = true;
        copy
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct MicrophoneDevice {
    pub uid: String,
    pub name: String,
}

pub fn mic_authorization_status() -> i32 {
    #[cfg(target_os = "macos")]
    {
        unsafe { tlm_mic_auth_status() }
    }
    #[cfg(not(target_os = "macos"))]
    {
        3
    }
}

pub fn mic_is_authorized() -> bool {
    mic_authorization_status() == 3
}

pub fn request_mic_permission() -> bool {
    #[cfg(target_os = "macos")]
    {
        unsafe { tlm_mic_request_access_blocking() }
    }
    #[cfg(not(target_os = "macos"))]
    {
        true
    }
}

pub fn default_input_device() -> Option<u32> {
    #[cfg(target_os = "macos")]
    {
        let id = unsafe { tlm_default_audio_device(true) };
        if id != 0 { Some(id) } else { None }
    }
    #[cfg(not(target_os = "macos"))]
    {
        None
    }
}

pub fn default_output_device() -> Option<u32> {
    #[cfg(target_os = "macos")]
    {
        let id = unsafe { tlm_default_audio_device(false) };
        if id != 0 { Some(id) } else { None }
    }
    #[cfg(not(target_os = "macos"))]
    {
        None
    }
}

pub fn visible_audio_devices() -> Vec<u32> {
    #[cfg(target_os = "macos")]
    {
        let mut ids = vec![0u32; 128];
        let count = unsafe { tlm_visible_audio_devices(ids.as_mut_ptr(), ids.len()) };
        ids.truncate(count);
        ids
    }
    #[cfg(not(target_os = "macos"))]
    {
        Vec::new()
    }
}

pub fn audio_device_name(device: u32) -> Option<String> {
    #[cfg(target_os = "macos")]
    {
        unsafe { take_malloc_cstring(tlm_audio_device_name(device)) }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = device;
        None
    }
}

pub fn audio_device_uid(device: u32) -> Option<String> {
    #[cfg(target_os = "macos")]
    {
        unsafe { take_malloc_cstring(tlm_audio_device_uid(device)) }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = device;
        None
    }
}

pub fn audio_device_by_uid(uid: &str) -> Option<u32> {
    #[cfg(target_os = "macos")]
    {
        let cu = to_cstring(uid)?;
        let id = unsafe { tlm_audio_device_by_uid(cu.as_ptr()) };
        if id != 0 { Some(id) } else { None }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = uid;
        None
    }
}

pub fn read_audio_input_route(device: u32) -> Option<AudioInputRoute> {
    #[cfg(target_os = "macos")]
    unsafe {
        if !tlm_audio_device_is_alive(device) {
            return None;
        }
        let channels = tlm_audio_device_input_channels(device);
        if channels == 0 {
            return None;
        }
        let uid = audio_device_uid(device)?;
        let transport = AudioInputTransport::from_fourcc(tlm_audio_device_transport_raw(device));
        let rate = tlm_audio_device_nominal_rate(device);
        let mut src = 0u32;
        let data_source = if tlm_audio_device_data_source(device, &raw mut src) {
            Some(src)
        } else {
            None
        };
        Some(AudioInputRoute {
            device,
            uid,
            channels,
            sample_rate: if rate > 0.0 { Some(rate) } else { None },
            data_source,
            transport,
            follows_system: true,
        })
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = device;
        None
    }
}

pub fn resolve_input_route_with(
    preferred: Option<&str>,
    device_by_uid: &dyn Fn(&str) -> Option<u32>,
    system_default: &dyn Fn() -> Option<u32>,
    candidates: &dyn Fn() -> Vec<u32>,
    snapshot: &dyn Fn(u32) -> Option<AudioInputRoute>,
) -> Option<AudioInputRoute> {
    if let Some(pref) = preferred
        && let Some(id) = device_by_uid(pref)
        && let Some(mut route) = snapshot(id)
        && route.uid == pref
    {
        route.follows_system = false;
        return Some(route);
    }
    let sys_id = system_default();
    let sys_route = sys_id.and_then(snapshot);
    if let Some(ref sr) = sys_route
        && sr.transport != AudioInputTransport::Bluetooth
    {
        return sys_route;
    }
    let mut wired_fallback: Option<AudioInputRoute> = None;
    for cand in candidates() {
        if Some(cand) == sys_id {
            continue;
        }
        let Some(mut route) = snapshot(cand) else {
            continue;
        };
        match route.transport {
            AudioInputTransport::BuiltIn => {
                route.follows_system = false;
                return Some(route);
            }
            AudioInputTransport::Usb
            | AudioInputTransport::Thunderbolt
            | AudioInputTransport::Pci
            | AudioInputTransport::FireWire
                if wired_fallback.is_none() =>
            {
                route.follows_system = false;
                wired_fallback = Some(route);
            }
            _ => {}
        }
    }
    wired_fallback.or(sys_route)
}

pub fn resolve_live_input_route(preferred: Option<&str>) -> Option<AudioInputRoute> {
    resolve_input_route_with(
        preferred,
        &audio_device_by_uid,
        &default_input_device,
        &visible_audio_devices,
        &read_audio_input_route,
    )
}

pub fn list_available_microphones() -> (Vec<MicrophoneDevice>, Option<String>) {
    let devices = visible_audio_devices();
    let mut routes = std::collections::HashMap::new();
    let mut names = std::collections::HashMap::new();
    let mut available = Vec::new();
    for dev in &devices {
        if let (Some(route), Some(name)) = (read_audio_input_route(*dev), audio_device_name(*dev)) {
            available.push(MicrophoneDevice {
                uid: route.uid.clone(),
                name: name.clone(),
            });
            routes.insert(*dev, route);
            names.insert(*dev, name);
        }
    }
    let resolved = resolve_input_route_with(
        None,
        &audio_device_by_uid,
        &default_input_device,
        &|| devices.clone(),
        &|id| routes.get(&id).cloned().or_else(|| read_audio_input_route(id)),
    );
    let auto_name = resolved.and_then(|r| {
        names
            .get(&r.device)
            .cloned()
            .or_else(|| audio_device_name(r.device))
    });
    (available, auto_name)
}
