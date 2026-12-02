use std::ffi::c_char;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::cstr_util::{take_malloc_cstring, to_cstring};

#[cfg(target_os = "macos")]
type TlmHttpProgressFn = extern "C" fn(usize, i64, i64);

#[cfg(target_os = "macos")]
unsafe extern "C" {
    fn tlm_http_download_file(
        url_str: *const c_char,
        dest_incomplete_path: *const c_char,
        resume_from: i64,
        cancel_flag: *const AtomicBool,
        progress_ctx: usize,
        progress_fn: Option<TlmHttpProgressFn>,
        out_etag: *mut *mut c_char,
        out_linked_etag: *mut *mut c_char,
        out_commit: *mut *mut c_char,
        out_cross_origin: *mut bool,
        out_transient: *mut bool,
        out_error: *mut *mut c_char,
    ) -> i32;

    fn tlm_wait_for_network(cancel_flag: *const AtomicBool, max_wait_secs: f64) -> bool;
}

#[derive(Debug, Clone)]
pub struct DownloadResponseMeta {
    pub status_code: i32,
    pub etag: Option<String>,
    pub linked_etag: Option<String>,
    pub commit_hash: Option<String>,
    pub redirected_cross_origin: bool,
}

#[derive(Debug, Clone)]
pub struct DownloadFailure {
    pub message: String,
    pub status_code: Option<i32>,
    pub transient: bool,
    pub cancelled: bool,
}

pub trait HttpDownloader: Send + Sync {
    fn download_to_file(
        &self,
        url: &str,
        incomplete_dest: &Path,
        resume_from: u64,
        cancel: Option<&AtomicBool>,
        on_progress: &mut dyn FnMut(u64, Option<u64>),
    ) -> Result<DownloadResponseMeta, DownloadFailure>;

    fn wait_for_network(&self, cancel: Option<&AtomicBool>, backoff_secs: u64) -> bool;
}

pub struct SystemHttpDownloader;

#[cfg(target_os = "macos")]
extern "C" fn trampoline_progress(ctx: usize, written: i64, expected: i64) {
    if ctx == 0 || written < 0 {
        return;
    }
    let cb = unsafe { &mut *(ctx as *mut &mut dyn FnMut(u64, Option<u64>)) };
    let exp = if expected > 0 { Some(expected as u64) } else { None };
    cb(written as u64, exp);
}

impl HttpDownloader for SystemHttpDownloader {
    fn download_to_file(
        &self,
        url: &str,
        incomplete_dest: &Path,
        resume_from: u64,
        cancel: Option<&AtomicBool>,
        on_progress: &mut dyn FnMut(u64, Option<u64>),
    ) -> Result<DownloadResponseMeta, DownloadFailure> {
        if cancel.is_some_and(|c| c.load(Ordering::Acquire)) {
            return Err(DownloadFailure {
                message: "Cancelled".into(),
                status_code: None,
                transient: false,
                cancelled: true,
            });
        }
        #[cfg(target_os = "macos")]
        {
            let Some(c_url) = to_cstring(url) else {
                return Err(DownloadFailure {
                    message: "Invalid URL".into(),
                    status_code: None,
                    transient: false,
                    cancelled: false,
                });
            };
            let Some(c_dest) = to_cstring(&incomplete_dest.to_string_lossy()) else {
                return Err(DownloadFailure {
                    message: "Invalid destination path".into(),
                    status_code: None,
                    transient: false,
                    cancelled: false,
                });
            };
            let mut cb_ref: &mut dyn FnMut(u64, Option<u64>) = on_progress;
            let ctx_ptr = (&raw mut cb_ref) as usize;
            let cancel_ptr = cancel.map_or(std::ptr::null(), |c| c as *const AtomicBool);
            let mut out_etag: *mut c_char = std::ptr::null_mut();
            let mut out_linked_etag: *mut c_char = std::ptr::null_mut();
            let mut out_commit: *mut c_char = std::ptr::null_mut();
            let mut out_cross_origin = false;
            let mut out_transient = false;
            let mut out_err: *mut c_char = std::ptr::null_mut();

            let code = unsafe {
                tlm_http_download_file(
                    c_url.as_ptr(),
                    c_dest.as_ptr(),
                    resume_from as i64,
                    cancel_ptr,
                    ctx_ptr,
                    Some(trampoline_progress),
                    &raw mut out_etag,
                    &raw mut out_linked_etag,
                    &raw mut out_commit,
                    &raw mut out_cross_origin,
                    &raw mut out_transient,
                    &raw mut out_err,
                )
            };
            let etag = unsafe { take_malloc_cstring(out_etag) };
            let linked_etag = unsafe { take_malloc_cstring(out_linked_etag) };
            let commit_hash = unsafe { take_malloc_cstring(out_commit) };
            let err_msg = unsafe { take_malloc_cstring(out_err) };

            if cancel.is_some_and(|c| c.load(Ordering::Acquire)) {
                return Err(DownloadFailure {
                    message: "Cancelled".into(),
                    status_code: None,
                    transient: false,
                    cancelled: true,
                });
            }
            if !(200..300).contains(&code) {
                return Err(DownloadFailure {
                    message: err_msg.unwrap_or_else(|| format!("Download failed (HTTP {code})")),
                    status_code: (code > 0).then_some(code),
                    transient: out_transient,
                    cancelled: false,
                });
            }
            Ok(DownloadResponseMeta {
                status_code: code,
                etag,
                linked_etag,
                commit_hash,
                redirected_cross_origin: out_cross_origin,
            })
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (url, incomplete_dest, resume_from, on_progress);
            Err(DownloadFailure {
                message: "HTTP downloader not configured on this platform".into(),
                status_code: None,
                transient: false,
                cancelled: false,
            })
        }
    }

    fn wait_for_network(&self, cancel: Option<&AtomicBool>, backoff_secs: u64) -> bool {
        if cancel.is_some_and(|c| c.load(Ordering::Acquire)) {
            return false;
        }
        #[cfg(target_os = "macos")]
        {
            let cancel_ptr = cancel.map_or(std::ptr::null(), |c| c as *const AtomicBool);
            if !unsafe { tlm_wait_for_network(cancel_ptr, 60.0) } {
                return false;
            }
        }
        let steps = backoff_secs.saturating_mul(10);
        for _ in 0..steps {
            if cancel.is_some_and(|c| c.load(Ordering::Acquire)) {
                return false;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        true
    }
}
