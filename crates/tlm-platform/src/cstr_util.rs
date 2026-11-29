use std::ffi::{CStr, CString, c_char};

/// Takes ownership of a `malloc`/`strdup`-allocated C string and frees it via `libc::free`.
///
/// # Safety
/// `ptr` must be either null or a valid NUL-terminated buffer allocated by the system allocator.
pub unsafe fn take_malloc_cstring(ptr: *mut c_char) -> Option<String> {
    if ptr.is_null() {
        return None;
    }
    let text = unsafe { CStr::from_ptr(ptr) }.to_string_lossy().into_owned();
    unsafe { libc::free(ptr.cast()) };
    Some(text)
}

pub fn to_cstring(s: &str) -> Option<CString> {
    CString::new(s).ok()
}
