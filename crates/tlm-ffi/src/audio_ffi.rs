use std::collections::HashSet;
use std::ffi::{c_char, c_void};
use std::path::Path;
use std::sync::Arc;

use tlm_core::audio::{DictationAudioFile, DictationAudioGain, DictationAudioLoader};
use tlm_core::dictation::{DictationPipeline, DictationQwenDecoding, QwenDecodeFailure, SpeechSpan};
use tlm_core::models::DictationError;
use tlm_platform::PcmStreamFormat;

pub type TlmQwenStepFn = Option<extern "C" fn(usize, bool, i32, *mut bool, *mut bool) -> i32>;

const fn dictation_err_code(err: DictationError) -> i32 {
    match err {
        DictationError::NotReady => 1,
        DictationError::Microphone => 2,
        DictationError::InsufficientStorage => 3,
        DictationError::RecognitionLimit => 4,
        DictationError::Cancelled => 5,
    }
}

unsafe fn write_f32_vec(samples: Vec<f32>, out_samples: *mut *mut f32, out_len: *mut usize) {
    let len = samples.len();
    if !out_len.is_null() {
        unsafe { *out_len = len };
    }
    if out_samples.is_null() {
        return;
    }
    if len == 0 {
        unsafe { *out_samples = std::ptr::null_mut() };
        return;
    }
    let ptr = Box::into_raw(samples.into_boxed_slice()) as *mut f32;
    unsafe { *out_samples = ptr };
}

unsafe fn f32_slice_from_raw<'a>(ptr: *const f32, len: usize) -> &'a [f32] {
    if ptr.is_null() || len == 0 {
        &[]
    } else {
        unsafe { std::slice::from_raw_parts(ptr, len) }
    }
}

pub(crate) unsafe fn f32_free_impl(ptr: *mut f32, len: usize) {
    if !ptr.is_null() && len > 0 {
        let slice_ptr = std::ptr::slice_from_raw_parts_mut(ptr, len);
        unsafe { drop(Box::from_raw(slice_ptr)) };
    }
}

pub(crate) unsafe fn i32_free_impl(ptr: *mut i32, len: usize) {
    if !ptr.is_null() && len > 0 {
        let slice_ptr = std::ptr::slice_from_raw_parts_mut(ptr, len);
        unsafe { drop(Box::from_raw(slice_ptr)) };
    }
}

pub(crate) unsafe fn audio_load_16k_impl(
    path_ptr: *const c_char,
    out_samples: *mut *mut f32,
    out_len: *mut usize,
) -> i32 {
    let Some(path) = crate::handles_ffi::opt_cstr(path_ptr) else {
        return dictation_err_code(DictationError::Microphone);
    };
    match DictationAudioLoader::load(Path::new(&path)) {
        Ok(samples) => {
            unsafe { write_f32_vec(samples, out_samples, out_len) };
            0
        }
        Err(err) => dictation_err_code(err),
    }
}

pub(crate) unsafe fn audio_validate_and_normalize_impl(
    samples_ptr: *const f32,
    samples_len: usize,
    out_samples: *mut *mut f32,
    out_len: *mut usize,
    out_gain: *mut f32,
    out_silent: *mut bool,
) -> i32 {
    let slice = unsafe { f32_slice_from_raw(samples_ptr, samples_len) };
    match DictationPipeline::validate_and_normalize(slice) {
        Ok(None) => {
            if !out_silent.is_null() {
                unsafe { *out_silent = true };
            }
            unsafe { write_f32_vec(Vec::new(), out_samples, out_len) };
            if !out_gain.is_null() {
                unsafe { *out_gain = 1.0 };
            }
            0
        }
        Ok(Some(res)) => {
            if !out_silent.is_null() {
                unsafe { *out_silent = false };
            }
            if !out_gain.is_null() {
                unsafe { *out_gain = res.gain };
            }
            unsafe { write_f32_vec(res.samples, out_samples, out_len) };
            0
        }
        Err(err) => dictation_err_code(err),
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) unsafe fn audio_trim_and_pad_impl(
    samples_ptr: *const f32,
    samples_len: usize,
    start: usize,
    end: usize,
    active_samples: usize,
    is_qwen: bool,
    out_samples: *mut *mut f32,
    out_len: *mut usize,
    out_is_short: *mut bool,
) {
    let slice = unsafe { f32_slice_from_raw(samples_ptr, samples_len) };
    let span = SpeechSpan {
        start,
        end,
        active_samples,
    };
    let prepared = DictationPipeline::trim_and_pad_speech(slice, span, is_qwen);
    if !out_is_short.is_null() {
        unsafe { *out_is_short = prepared.is_short_utterance };
    }
    unsafe { write_f32_vec(prepared.samples, out_samples, out_len) };
}

pub(crate) unsafe fn audio_normalize_gain_impl(
    samples_ptr: *const f32,
    samples_len: usize,
    out_samples: *mut *mut f32,
    out_len: *mut usize,
    out_gain: *mut f32,
) {
    let slice = unsafe { f32_slice_from_raw(samples_ptr, samples_len) };
    let (scaled, gain) = DictationAudioGain::normalize(slice, None);
    if !out_gain.is_null() {
        unsafe { *out_gain = gain };
    }
    unsafe { write_f32_vec(scaled, out_samples, out_len) };
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn qwen_greedy_decode_impl(
    end_tokens_ptr: *const i32,
    end_tokens_len: usize,
    max_tokens: usize,
    step_ctx: usize,
    step_fn: TlmQwenStepFn,
    out_tokens: *mut *mut i32,
    out_len: *mut usize,
    out_limit_count: *mut usize,
) -> i32 {
    let Some(step_cb) = step_fn else {
        return 4;
    };
    let end_slice = if end_tokens_ptr.is_null() || end_tokens_len == 0 {
        &[][..]
    } else {
        unsafe { std::slice::from_raw_parts(end_tokens_ptr, end_tokens_len) }
    };
    let end_set: HashSet<i32> = end_slice.iter().copied().collect();
    let mut callback_failed = false;

    let res = DictationQwenDecoding::decode(
        &end_set,
        max_tokens,
        || false,
        |prev| {
            let mut cancelled = false;
            let mut failed = false;
            let tok = step_cb(
                step_ctx,
                prev.is_some(),
                prev.unwrap_or(0),
                &raw mut cancelled,
                &raw mut failed,
            );
            if cancelled {
                return Err(QwenDecodeFailure::Cancelled);
            }
            if failed {
                callback_failed = true;
                return Err(QwenDecodeFailure::Cancelled);
            }
            Ok(tok)
        },
    );

    match res {
        Ok(tokens) => {
            let len = tokens.len();
            if !out_len.is_null() {
                unsafe { *out_len = len };
            }
            if !out_tokens.is_null() {
                if len == 0 {
                    unsafe { *out_tokens = std::ptr::null_mut() };
                } else {
                    let ptr = Box::into_raw(tokens.into_boxed_slice()) as *mut i32;
                    unsafe { *out_tokens = ptr };
                }
            }
            0
        }
        Err(QwenDecodeFailure::TokenLimit(n)) => {
            if !out_limit_count.is_null() {
                unsafe { *out_limit_count = n };
            }
            1
        }
        Err(QwenDecodeFailure::Repetition(n)) => {
            if !out_limit_count.is_null() {
                unsafe { *out_limit_count = n };
            }
            2
        }
        Err(QwenDecodeFailure::Cancelled) => {
            if callback_failed {
                4
            } else {
                3
            }
        }
    }
}

pub(crate) unsafe fn write_audio_sink_status(
    sink: Option<&DictationAudioFile>,
    out_level: *mut f64,
    out_listening: *mut bool,
    out_trailing_quiet: *mut f64,
) {
    if !out_level.is_null() {
        unsafe { *out_level = sink.map_or(0.0, DictationAudioFile::level) };
    }
    if !out_listening.is_null() {
        unsafe { *out_listening = sink.is_some_and(DictationAudioFile::is_listening) };
    }
    if !out_trailing_quiet.is_null() {
        unsafe { *out_trailing_quiet = sink.map_or(0.0, DictationAudioFile::trailing_quiet) };
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn tlm_audio_sink_create(
    path_ptr: *const c_char,
    sample_rate: f64,
    channels: u32,
    max_duration_secs: f64,
) -> *mut c_void {
    let Some(path) = crate::handles_ffi::opt_cstr(path_ptr) else {
        return std::ptr::null_mut();
    };
    let fmt = PcmStreamFormat {
        sample_rate,
        channels,
    };
    match DictationAudioFile::create(Path::new(&path), fmt, max_duration_secs) {
        Ok(sink) => Arc::into_raw(sink).cast_mut().cast::<c_void>(),
        Err(_) => std::ptr::null_mut(),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn tlm_audio_sink_append(
    sink_ptr: *mut c_void,
    sample_rate: f64,
    channels: u32,
    channel_ptrs: *const *const f32,
    frames: usize,
) -> i32 {
    if sink_ptr.is_null() {
        return -1;
    }
    let sink = unsafe { &*(sink_ptr.cast::<DictationAudioFile>()) };
    if channel_ptrs.is_null() || channels == 0 {
        return if sink.fail_format() { -1 } else { 0 };
    }
    if frames == 0 {
        return 0;
    }
    let ch_count = channels as usize;
    let raw_ptrs = unsafe { std::slice::from_raw_parts(channel_ptrs, ch_count) };
    let fmt = PcmStreamFormat {
        sample_rate,
        channels,
    };
    let outcome = if ch_count <= 2 {
        let mut stack_slices: [&[f32]; 2] = [&[], &[]];
        for (slot, &ptr) in stack_slices.iter_mut().zip(raw_ptrs) {
            if ptr.is_null() {
                return if sink.fail_format() { -1 } else { 0 };
            }
            *slot = unsafe { std::slice::from_raw_parts(ptr, frames) };
        }
        sink.append(fmt, &stack_slices[..ch_count], frames, None)
    } else {
        let mut slices = Vec::with_capacity(ch_count);
        for &ptr in raw_ptrs {
            if ptr.is_null() {
                return if sink.fail_format() { -1 } else { 0 };
            }
            slices.push(unsafe { std::slice::from_raw_parts(ptr, frames) });
        }
        sink.append(fmt, &slices, frames, None)
    };
    match outcome {
        None => 0,
        Some(true) => 1,
        Some(false) => -1,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn tlm_audio_sink_status(
    sink_ptr: *mut c_void,
    out_level: *mut f64,
    out_listening: *mut bool,
    out_trailing_quiet: *mut f64,
) {
    let sink = if sink_ptr.is_null() {
        None
    } else {
        Some(unsafe { &*(sink_ptr.cast::<DictationAudioFile>()) })
    };
    unsafe { write_audio_sink_status(sink, out_level, out_listening, out_trailing_quiet) };
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn tlm_audio_sink_finish(sink_ptr: *mut c_void) -> i32 {
    if sink_ptr.is_null() {
        return dictation_err_code(DictationError::Microphone);
    }
    let sink = unsafe { &*(sink_ptr.cast::<DictationAudioFile>()) };
    match sink.finish() {
        Ok(()) => 0,
        Err(err) => dictation_err_code(err),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn tlm_audio_sink_free(sink_ptr: *mut c_void) {
    if !sink_ptr.is_null() {
        unsafe { drop(Arc::from_raw(sink_ptr.cast::<DictationAudioFile>())) };
    }
}
