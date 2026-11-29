use std::collections::{HashMap, HashSet};
use std::ffi::c_char;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use crate::cstr_util::{take_malloc_cstring, to_cstring};

#[cfg(target_os = "macos")]
unsafe extern "C" {
    fn tlm_remove_legacy_keychain_keys(service: *const c_char);
    fn tlm_argument_domain_keys_json(defs_or_null: *const std::ffi::c_void) -> *mut c_char;
    fn tlm_argument_domain_string(defs_or_null: *const std::ffi::c_void, key: *const c_char) -> *mut c_char;
}

/// Cross-platform key-value preference store backed by `NSUserDefaults` on macOS
/// (preserving every Translate Like Me plist key and launch argument domain) or memory in tests.
pub trait PreferencesStore: Send + Sync {
    fn has_key(&self, key: &str) -> bool;
    fn remove_key(&self, key: &str);
    fn get_bool(&self, key: &str) -> Option<bool>;
    fn set_bool(&self, key: &str, value: bool);
    fn get_i64(&self, key: &str) -> Option<i64>;
    fn set_i64(&self, key: &str, value: i64);
    fn get_string(&self, key: &str) -> Option<String>;
    fn set_string(&self, key: &str, value: Option<&str>);
    fn get_bytes(&self, key: &str) -> Option<Vec<u8>>;
    fn set_bytes(&self, key: &str, bytes: Option<&[u8]>);
    fn argument_domain_keys(&self) -> HashSet<String> {
        HashSet::new()
    }
    fn argument_domain_string(&self, _key: &str) -> Option<String> {
        None
    }
}

#[derive(Default)]
pub struct MemoryPreferences {
    values: Mutex<HashMap<String, serde_json::Value>>,
    arg_domain: Mutex<HashMap<String, serde_json::Value>>,
    backing_file: Option<PathBuf>,
}

impl MemoryPreferences {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    pub fn set_argument(&self, key: &str, val: serde_json::Value) {
        self.arg_domain.lock().unwrap().insert(key.to_string(), val);
    }

    pub fn backed_by(path: PathBuf) -> Arc<Self> {
        let initial = std::fs::read(&path)
            .ok()
            .and_then(|b| serde_json::from_slice::<HashMap<String, serde_json::Value>>(&b).ok())
            .unwrap_or_default();
        Arc::new(Self {
            values: Mutex::new(initial),
            arg_domain: Mutex::new(HashMap::new()),
            backing_file: Some(path),
        })
    }

    fn lookup(&self, key: &str) -> Option<serde_json::Value> {
        if let Some(v) = self.arg_domain.lock().unwrap().get(key) {
            return Some(v.clone());
        }
        self.values.lock().unwrap().get(key).cloned()
    }

    fn flush(&self, map: &HashMap<String, serde_json::Value>) {
        if let Some(path) = &self.backing_file {
            if let Some(parent) = path.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            if let Ok(bytes) = serde_json::to_vec_pretty(map) {
                let _ = std::fs::write(path, bytes);
            }
        }
    }
}

impl PreferencesStore for MemoryPreferences {
    fn has_key(&self, key: &str) -> bool {
        self.lookup(key).is_some()
    }

    fn remove_key(&self, key: &str) {
        let mut map = self.values.lock().unwrap();
        map.remove(key);
        self.flush(&map);
    }

    fn get_bool(&self, key: &str) -> Option<bool> {
        self.lookup(key)?.as_bool()
    }

    fn set_bool(&self, key: &str, value: bool) {
        let mut map = self.values.lock().unwrap();
        map.insert(key.to_string(), serde_json::Value::Bool(value));
        self.flush(&map);
    }

    fn get_i64(&self, key: &str) -> Option<i64> {
        self.lookup(key)?.as_i64()
    }

    fn set_i64(&self, key: &str, value: i64) {
        let mut map = self.values.lock().unwrap();
        map.insert(key.to_string(), serde_json::Value::from(value));
        self.flush(&map);
    }

    fn get_string(&self, key: &str) -> Option<String> {
        self.lookup(key)?.as_str().map(ToOwned::to_owned)
    }

    fn set_string(&self, key: &str, value: Option<&str>) {
        let mut map = self.values.lock().unwrap();
        if let Some(text) = value {
            map.insert(key.to_string(), serde_json::Value::String(text.to_string()));
        } else {
            map.remove(key);
        }
        self.flush(&map);
    }

    fn get_bytes(&self, key: &str) -> Option<Vec<u8>> {
        let val = self.lookup(key)?;
        let arr = val.as_array()?;
        arr.iter()
            .map(|v| v.as_u64().and_then(|n| u8::try_from(n).ok()))
            .collect()
    }

    fn set_bytes(&self, key: &str, bytes: Option<&[u8]>) {
        let mut map = self.values.lock().unwrap();
        if let Some(raw) = bytes {
            map.insert(
                key.to_string(),
                serde_json::Value::Array(raw.iter().map(|&b| serde_json::Value::from(b)).collect()),
            );
        } else {
            map.remove(key);
        }
        self.flush(&map);
    }

    fn argument_domain_keys(&self) -> HashSet<String> {
        self.arg_domain.lock().unwrap().keys().cloned().collect()
    }

    fn argument_domain_string(&self, key: &str) -> Option<String> {
        self.arg_domain
            .lock()
            .unwrap()
            .get(key)?
            .as_str()
            .map(ToOwned::to_owned)
    }
}

#[cfg(target_os = "macos")]
struct RetainedDefaults(objc2::rc::Retained<objc2_foundation::NSUserDefaults>);

#[cfg(target_os = "macos")]
unsafe impl Send for RetainedDefaults {}

#[cfg(target_os = "macos")]
unsafe impl Sync for RetainedDefaults {}

#[cfg(target_os = "macos")]
enum DefaultsSource {
    Standard,
    Suite(String),
    Instance(RetainedDefaults),
}

#[cfg(target_os = "macos")]
pub struct MacUserDefaults {
    source: DefaultsSource,
}

#[cfg(target_os = "macos")]
impl MacUserDefaults {
    pub fn standard() -> Self {
        Self {
            source: DefaultsSource::Standard,
        }
    }

    pub fn with_suite(suite: impl Into<String>) -> Self {
        Self {
            source: DefaultsSource::Suite(suite.into()),
        }
    }

    /// Retains an Objective-C `NSUserDefaults *` pointer passed across FFI.
    ///
    /// # Safety
    /// `ptr` must be either `0` or a valid live `NSUserDefaults *` object pointer.
    pub unsafe fn from_raw_defaults(ptr: usize) -> Self {
        if ptr != 0
            && let Some(retained) =
                unsafe { objc2::rc::Retained::retain(ptr as *mut objc2_foundation::NSUserDefaults) }
        {
            return Self {
                source: DefaultsSource::Instance(RetainedDefaults(retained)),
            };
        }
        Self::standard()
    }

    fn defaults(&self) -> objc2::rc::Retained<objc2_foundation::NSUserDefaults> {
        use objc2::AnyThread;
        use objc2_foundation::{NSString, NSUserDefaults};
        match &self.source {
            DefaultsSource::Standard => NSUserDefaults::standardUserDefaults(),
            DefaultsSource::Suite(suite) => {
                let ns = NSString::from_str(suite);
                NSUserDefaults::initWithSuiteName(NSUserDefaults::alloc(), Some(&ns))
                    .unwrap_or_else(NSUserDefaults::standardUserDefaults)
            }
            DefaultsSource::Instance(inst) => inst.0.clone(),
        }
    }
}

#[cfg(target_os = "macos")]
impl PreferencesStore for MacUserDefaults {
    fn has_key(&self, key: &str) -> bool {
        use objc2_foundation::NSString;
        self.defaults().objectForKey(&NSString::from_str(key)).is_some()
    }

    fn remove_key(&self, key: &str) {
        use objc2_foundation::NSString;
        self.defaults().removeObjectForKey(&NSString::from_str(key));
    }

    fn get_bool(&self, key: &str) -> Option<bool> {
        use objc2_foundation::NSString;
        let defs = self.defaults();
        let ns_key = NSString::from_str(key);
        defs.objectForKey(&ns_key)?;
        Some(defs.boolForKey(&ns_key))
    }

    fn set_bool(&self, key: &str, value: bool) {
        use objc2_foundation::NSString;
        self.defaults().setBool_forKey(value, &NSString::from_str(key));
    }

    fn get_i64(&self, key: &str) -> Option<i64> {
        use objc2::rc::Retained;
        use objc2_foundation::{NSNumber, NSString};
        let defs = self.defaults();
        let obj = defs.objectForKey(&NSString::from_str(key))?;
        let num = Retained::downcast::<NSNumber>(obj).ok()?;
        Some(num.longLongValue())
    }

    fn set_i64(&self, key: &str, value: i64) {
        use objc2_foundation::NSString;
        self.defaults()
            .setInteger_forKey(value as isize, &NSString::from_str(key));
    }

    fn get_string(&self, key: &str) -> Option<String> {
        use objc2_foundation::NSString;
        self.defaults()
            .stringForKey(&NSString::from_str(key))
            .map(|s| s.to_string())
    }

    fn set_string(&self, key: &str, value: Option<&str>) {
        use objc2_foundation::NSString;
        let defs = self.defaults();
        let ns_key = NSString::from_str(key);
        if let Some(text) = value {
            let ns_val = NSString::from_str(text);
            unsafe { defs.setObject_forKey(Some(&ns_val), &ns_key) };
        } else {
            defs.removeObjectForKey(&ns_key);
        }
    }

    fn get_bytes(&self, key: &str) -> Option<Vec<u8>> {
        use objc2_foundation::NSString;
        let data = self.defaults().dataForKey(&NSString::from_str(key))?;
        Some(data.to_vec())
    }

    fn set_bytes(&self, key: &str, bytes: Option<&[u8]>) {
        use objc2_foundation::{NSData, NSString};
        let defs = self.defaults();
        let ns_key = NSString::from_str(key);
        if let Some(raw) = bytes {
            let data = NSData::with_bytes(raw);
            unsafe { defs.setObject_forKey(Some(&data), &ns_key) };
        } else {
            defs.removeObjectForKey(&ns_key);
        }
    }

    fn argument_domain_keys(&self) -> HashSet<String> {
        let defs = self.defaults();
        let raw_ptr = objc2::rc::Retained::as_ptr(&defs).cast::<std::ffi::c_void>();
        let Some(json) = (unsafe { take_malloc_cstring(tlm_argument_domain_keys_json(raw_ptr)) }) else {
            return HashSet::new();
        };
        serde_json::from_str::<Vec<String>>(&json)
            .unwrap_or_default()
            .into_iter()
            .collect()
    }

    fn argument_domain_string(&self, key: &str) -> Option<String> {
        let ck = to_cstring(key)?;
        let defs = self.defaults();
        let raw_ptr = objc2::rc::Retained::as_ptr(&defs).cast::<std::ffi::c_void>();
        unsafe { take_malloc_cstring(tlm_argument_domain_string(raw_ptr, ck.as_ptr())) }
    }
}

pub fn standard_preferences() -> Arc<dyn PreferencesStore> {
    #[cfg(target_os = "macos")]
    {
        Arc::new(MacUserDefaults::standard())
    }
    #[cfg(not(target_os = "macos"))]
    {
        let fallback = crate::desktop::home_dir().join(".config/translatelikeme/preferences.json");
        MemoryPreferences::backed_by(fallback)
    }
}

pub fn remove_legacy_keychain_keys(service: &str) {
    #[cfg(target_os = "macos")]
    if let Some(cs) = to_cstring(service) {
        unsafe { tlm_remove_legacy_keychain_keys(cs.as_ptr()) };
    }
    #[cfg(not(target_os = "macos"))]
    let _ = service;
}
