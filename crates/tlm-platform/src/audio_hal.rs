use std::ffi::c_char;
use std::path::Path;

use crate::cstr_util::to_cstring;
use crate::log::Logger;

#[cfg(target_os = "macos")]
type TlmAuhalRenderFn = extern "C" fn(usize, bool, f64, u32, u32, *const *const f32);
#[cfg(target_os = "macos")]
type TlmAudioChangedFn = extern "C" fn(usize);

#[cfg(target_os = "macos")]
unsafe extern "C" {
    fn tlm_auhal_create(
        device_id: u32,
        cb_ctx: usize,
        render_cb: Option<TlmAuhalRenderFn>,
        changed_cb: Option<TlmAudioChangedFn>,
        out_rate: *mut f64,
        out_channels: *mut u32,
    ) -> *mut std::ffi::c_void;
    fn tlm_auhal_prepare(ptr: *mut std::ffi::c_void) -> i32;
    fn tlm_auhal_start(ptr: *mut std::ffi::c_void) -> i32;
    fn tlm_auhal_stop(ptr: *mut std::ffi::c_void);
    fn tlm_auhal_is_running(ptr: *mut std::ffi::c_void) -> bool;
    fn tlm_auhal_current_shape(
        ptr: *mut std::ffi::c_void,
        out_rate: *mut f64,
        out_channels: *mut u32,
    ) -> bool;
    fn tlm_auhal_free(ptr: *mut std::ffi::c_void);

    fn tlm_load_and_resample_16k(
        path: *const c_char,
        out_samples: *mut *mut f32,
        out_len: *mut usize,
        out_channels: *mut u32,
        out_selected_channel: *mut u32,
        out_source_rate: *mut f64,
        out_source_frames: *mut i64,
    ) -> bool;
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PcmStreamFormat {
    pub sample_rate: f64,
    pub channels: u32,
}

impl PcmStreamFormat {
    pub fn new(sample_rate: f64, channels: u32) -> Option<Self> {
        if sample_rate.is_finite() && sample_rate > 0.0 && channels > 0 {
            Some(Self {
                sample_rate,
                channels,
            })
        } else {
            None
        }
    }
}

pub trait InputAudioGraph: Send {
    fn format(&self) -> Option<PcmStreamFormat>;
    fn is_running(&self) -> bool;
    fn prepare(&mut self) -> Result<(), String>;
    fn start(&mut self) -> Result<(), String>;
    fn stop(&mut self);
    fn shutdown(&mut self);
}

pub type AuhalRenderFn = Box<dyn Fn(Option<i64>, &[&[f32]]) + Send + Sync>;

#[cfg(target_os = "macos")]
struct AuhalCallbacks {
    on_render: AuhalRenderFn,
    on_changed: Box<dyn Fn() + Send + Sync>,
}

#[cfg(target_os = "macos")]
extern "C" fn auhal_render_trampoline(
    ctx: usize,
    sample_time_valid: bool,
    sample_time: f64,
    frames: u32,
    channels: u32,
    channel_ptrs: *const *const f32,
) {
    if ctx == 0 || frames == 0 || channels == 0 || channel_ptrs.is_null() {
        return;
    }
    let cbs = unsafe { &*(ctx as *const AuhalCallbacks) };
    let stime = if sample_time_valid && sample_time.is_finite() {
        Some(sample_time.round() as i64)
    } else {
        None
    };
    let mut stack_slices: [&[f32]; 16] = [&[]; 16];
    let ch_usize = (channels as usize).min(stack_slices.len());
    for (idx, slot) in stack_slices.iter_mut().enumerate().take(ch_usize) {
        let ptr = unsafe { *channel_ptrs.add(idx) };
        if ptr.is_null() {
            return;
        }
        *slot = unsafe { std::slice::from_raw_parts(ptr, frames as usize) };
    }
    (cbs.on_render)(stime, &stack_slices[..ch_usize]);
}

#[cfg(target_os = "macos")]
extern "C" fn auhal_changed_trampoline(ctx: usize) {
    if ctx == 0 {
        return;
    }
    let cbs = unsafe { &*(ctx as *const AuhalCallbacks) };
    (cbs.on_changed)();
}

pub struct AuhalInputGraph {
    #[cfg(target_os = "macos")]
    ptr: *mut std::ffi::c_void,
    #[cfg(target_os = "macos")]
    cbs: *mut AuhalCallbacks,
    configured: PcmStreamFormat,
}

// SAFETY: Confined to the serial capture worker thread; teardown detaches callbacks before freeing.
unsafe impl Send for AuhalInputGraph {}

impl AuhalInputGraph {
    pub fn create(
        device: u32,
        on_render: AuhalRenderFn,
        on_changed: Box<dyn Fn() + Send + Sync>,
    ) -> Result<Self, String> {
        #[cfg(target_os = "macos")]
        {
            let cbs = Box::into_raw(Box::new(AuhalCallbacks {
                on_render,
                on_changed,
            }));
            let mut rate = 0.0f64;
            let mut channels = 0u32;
            let ptr = unsafe {
                tlm_auhal_create(
                    device,
                    cbs as usize,
                    Some(auhal_render_trampoline),
                    Some(auhal_changed_trampoline),
                    &raw mut rate,
                    &raw mut channels,
                )
            };
            if ptr.is_null() {
                unsafe { drop(Box::from_raw(cbs)) };
                Logger::new("dictation").error("Dictation could not initialize AUHAL input unit");
                return Err("microphone".to_string());
            }
            let Some(configured) = PcmStreamFormat::new(rate, channels) else {
                unsafe {
                    tlm_auhal_free(ptr);
                    drop(Box::from_raw(cbs));
                }
                return Err("microphone".to_string());
            };
            Logger::new("dictation").notice("Dictation input bound to the selected microphone");
            Ok(Self { ptr, cbs, configured })
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (device, on_render, on_changed);
            let _ = PcmStreamFormat {
                sample_rate: 16_000.0,
                channels: 1,
            };
            Err("AUHAL is only available on macOS".to_string())
        }
    }
}

impl InputAudioGraph for AuhalInputGraph {
    fn format(&self) -> Option<PcmStreamFormat> {
        #[cfg(target_os = "macos")]
        {
            if self.ptr.is_null() {
                return None;
            }
            let mut r = 0.0f64;
            let mut ch = 0u32;
            if unsafe { tlm_auhal_current_shape(self.ptr, &raw mut r, &raw mut ch) } {
                if r == self.configured.sample_rate && ch == self.configured.channels {
                    return Some(self.configured);
                }
                return PcmStreamFormat::new(r, ch);
            }
            None
        }
        #[cfg(not(target_os = "macos"))]
        {
            Some(self.configured)
        }
    }

    fn is_running(&self) -> bool {
        #[cfg(target_os = "macos")]
        {
            !self.ptr.is_null() && unsafe { tlm_auhal_is_running(self.ptr) }
        }
        #[cfg(not(target_os = "macos"))]
        {
            false
        }
    }

    fn prepare(&mut self) -> Result<(), String> {
        #[cfg(target_os = "macos")]
        {
            if self.ptr.is_null() {
                return Err("microphone".into());
            }
            let st = unsafe { tlm_auhal_prepare(self.ptr) };
            if st == 0 {
                Ok(())
            } else {
                Err(format!("AUHAL prepare failed ({st})"))
            }
        }
        #[cfg(not(target_os = "macos"))]
        {
            Err("unsupported".into())
        }
    }

    fn start(&mut self) -> Result<(), String> {
        #[cfg(target_os = "macos")]
        {
            if self.ptr.is_null() {
                return Err("microphone".into());
            }
            let st = unsafe { tlm_auhal_start(self.ptr) };
            if st == 0 {
                Ok(())
            } else {
                Err(format!("AUHAL start failed ({st})"))
            }
        }
        #[cfg(not(target_os = "macos"))]
        {
            Err("unsupported".into())
        }
    }

    fn stop(&mut self) {
        #[cfg(target_os = "macos")]
        if !self.ptr.is_null() {
            unsafe { tlm_auhal_stop(self.ptr) };
        }
    }

    fn shutdown(&mut self) {
        #[cfg(target_os = "macos")]
        {
            if !self.ptr.is_null() {
                unsafe { tlm_auhal_free(self.ptr) };
                self.ptr = std::ptr::null_mut();
            }
            if !self.cbs.is_null() {
                unsafe { drop(Box::from_raw(self.cbs)) };
                self.cbs = std::ptr::null_mut();
            }
        }
    }
}

impl Drop for AuhalInputGraph {
    fn drop(&mut self) {
        self.shutdown();
    }
}

#[derive(Debug, Clone)]
pub struct LoadedResampledAudio {
    pub samples: Vec<f32>,
    pub channels: u32,
    pub selected_channel: u32,
    pub source_rate: f64,
    pub source_frames: i64,
}

pub fn load_and_resample_16k(path: &Path) -> Result<LoadedResampledAudio, String> {
    #[cfg(target_os = "macos")]
    {
        let cp = to_cstring(&path.to_string_lossy()).ok_or_else(|| "Invalid audio path".to_string())?;
        let mut ptr: *mut f32 = std::ptr::null_mut();
        let mut len: usize = 0;
        let mut channels = 0u32;
        let mut selected = 0u32;
        let mut rate = 0.0f64;
        let mut frames = 0i64;
        let ok = unsafe {
            tlm_load_and_resample_16k(
                cp.as_ptr(),
                &raw mut ptr,
                &raw mut len,
                &raw mut channels,
                &raw mut selected,
                &raw mut rate,
                &raw mut frames,
            )
        };
        if !ok || ptr.is_null() {
            return Err("microphone".to_string());
        }
        let samples = unsafe { std::slice::from_raw_parts(ptr, len) }.to_vec();
        unsafe { libc::free(ptr.cast()) };
        if frames > 0 {
            Logger::new("dictation").notice(&format!(
                "Dictation channel conversion: channels={channels} selectedChannel={selected} sourceRate={rate} sourceFrames={frames}"
            ));
        }
        Ok(LoadedResampledAudio {
            samples,
            channels,
            selected_channel: selected,
            source_rate: rate,
            source_frames: frames,
        })
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = path;
        Err("Audio resampling requires macOS AVAudioConverter".to_string())
    }
}
