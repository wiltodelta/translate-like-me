use std::ffi::c_char;
use std::path::{Path, PathBuf};

use crate::cstr_util::{take_malloc_cstring, to_cstring};

#[cfg(target_os = "macos")]
unsafe extern "C" {
    fn tlm_open_url(url_str: *const c_char);
    fn tlm_open_app_bundle_id(bundle_id: *const c_char) -> bool;
    fn tlm_launch_at_login_status() -> i32;
    fn tlm_set_launch_at_login(enabled: bool, out_requires_approval: *mut bool) -> *mut c_char;
    fn tlm_physical_memory() -> u64;
    fn tlm_available_storage_important(path: *const c_char) -> i64;
    fn tlm_system_free_size(path: *const c_char) -> i64;
    fn tlm_group_container_path(group_id: *const c_char) -> *mut c_char;
    fn tlm_home_directory() -> *mut c_char;
    fn tlm_application_support_directory() -> *mut c_char;
}

pub fn home_dir() -> PathBuf {
    #[cfg(target_os = "macos")]
    if let Some(p) = unsafe { take_malloc_cstring(tlm_home_directory()) }
        && !p.is_empty()
    {
        return PathBuf::from(p);
    }
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp"))
}

pub fn enclosing_app_bundle() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let canonical = std::fs::canonicalize(&exe).unwrap_or(exe);
    let mut cursor = canonical.as_path();
    while let Some(parent) = cursor.parent() {
        if parent.extension().and_then(|e| e.to_str()) == Some("app") {
            return Some(parent.to_path_buf());
        }
        cursor = parent;
    }
    None
}

pub fn app_bundle_identifier() -> Option<String> {
    #[cfg(target_os = "macos")]
    {
        use objc2_foundation::{NSBundle, NSString};
        if let Some(id) = NSBundle::mainBundle().bundleIdentifier() {
            let s = id.to_string();
            if !s.is_empty() {
                return Some(s);
            }
        }
        if let Some(app) = enclosing_app_bundle() {
            let ns_path = NSString::from_str(&app.to_string_lossy());
            if let Some(bundle) = NSBundle::bundleWithPath(&ns_path)
                && let Some(id) = bundle.bundleIdentifier()
            {
                let s = id.to_string();
                if !s.is_empty() {
                    return Some(s);
                }
            }
        }
    }
    None
}

pub fn bundle_short_version() -> String {
    #[cfg(target_os = "macos")]
    {
        use objc2::rc::Retained;
        use objc2_foundation::{NSBundle, NSString};
        let bundle = enclosing_app_bundle()
            .and_then(|app| NSBundle::bundleWithPath(&NSString::from_str(&app.to_string_lossy())))
            .unwrap_or_else(NSBundle::mainBundle);
        if let Some(info) = bundle.infoDictionary() {
            let key = NSString::from_str("CFBundleShortVersionString");
            if let Some(val) = info.objectForKey(&key)
                && let Ok(ver) = Retained::downcast::<NSString>(val)
            {
                let text = ver.to_string();
                if !text.is_empty() {
                    return text;
                }
            }
        }
    }
    "dev".to_string()
}

pub fn application_support_dir(bundle_id_fallback: &str) -> PathBuf {
    let bid = app_bundle_identifier().unwrap_or_else(|| bundle_id_fallback.to_string());
    #[cfg(target_os = "macos")]
    {
        if let Some(base) = unsafe { take_malloc_cstring(tlm_application_support_directory()) }
            && !base.is_empty()
        {
            return PathBuf::from(base).join(bid);
        }
        home_dir().join("Library/Application Support").join(bid)
    }
    #[cfg(not(target_os = "macos"))]
    {
        home_dir().join(".local/share").join(bid)
    }
}

pub fn group_container_dir(group_id: &str) -> PathBuf {
    #[cfg(target_os = "macos")]
    if let Some(cg) = to_cstring(group_id)
        && let Some(path) = unsafe { take_malloc_cstring(tlm_group_container_path(cg.as_ptr())) }
    {
        return PathBuf::from(path);
    }
    home_dir().join("Library/Group Containers").join(group_id)
}

pub fn open_url(url: &str) {
    #[cfg(target_os = "macos")]
    if let Some(cu) = to_cstring(url) {
        unsafe { tlm_open_url(cu.as_ptr()) };
    }
    #[cfg(not(target_os = "macos"))]
    let _ = url;
}

pub fn open_privacy_settings(pane: &str) {
    open_url(&format!(
        "x-apple.systempreferences:com.apple.preference.security?Privacy_{pane}"
    ));
}

pub fn open_app_by_bundle_id(bundle_id: &str) -> bool {
    #[cfg(target_os = "macos")]
    if let Some(cb) = to_cstring(bundle_id) {
        return unsafe { tlm_open_app_bundle_id(cb.as_ptr()) };
    }
    #[cfg(not(target_os = "macos"))]
    let _ = bundle_id;
    false
}

pub fn launch_at_login_enabled() -> bool {
    #[cfg(target_os = "macos")]
    {
        // SMAppServiceStatusEnabled == 1
        unsafe { tlm_launch_at_login_status() == 1 }
    }
    #[cfg(not(target_os = "macos"))]
    {
        false
    }
}

/// Updates `SMAppService.mainApp`. Returns `Ok(true)` when manual approval in System Settings is required.
pub fn set_launch_at_login(enabled: bool) -> Result<bool, String> {
    #[cfg(target_os = "macos")]
    {
        let mut requires_approval = false;
        let err_ptr = unsafe { tlm_set_launch_at_login(enabled, &raw mut requires_approval) };
        if let Some(err) = unsafe { take_malloc_cstring(err_ptr) } {
            return Err(err);
        }
        Ok(requires_approval)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = enabled;
        Err("Launch at login is only supported on macOS.".to_string())
    }
}

pub fn physical_memory_bytes() -> u64 {
    #[cfg(target_os = "macos")]
    {
        unsafe { tlm_physical_memory() }
    }
    #[cfg(not(target_os = "macos"))]
    {
        16 << 30
    }
}

fn query_path_bytes(path: &Path, query: unsafe extern "C" fn(*const c_char) -> i64) -> Option<i64> {
    let mut probe = path.to_path_buf();
    while !probe.exists() {
        if !probe.pop() {
            probe = PathBuf::from("/");
            break;
        }
    }
    #[cfg(target_os = "macos")]
    {
        let cp = to_cstring(&probe.to_string_lossy())?;
        let bytes = unsafe { query(cp.as_ptr()) };
        if bytes >= 0 { Some(bytes) } else { None }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (probe, query);
        Some(100_000_000_000)
    }
}

pub fn available_storage_important(path: &Path) -> Option<i64> {
    #[cfg(target_os = "macos")]
    {
        query_path_bytes(path, tlm_available_storage_important)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = path;
        Some(100_000_000_000)
    }
}

pub fn system_free_size(path: &Path) -> Option<i64> {
    #[cfg(target_os = "macos")]
    {
        query_path_bytes(path, tlm_system_free_size)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = path;
        Some(100_000_000_000)
    }
}
