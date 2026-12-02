use std::ffi::c_char;

use serde::{Deserialize, Serialize};

use crate::cstr_util::{take_malloc_cstring, to_cstring};

#[cfg(target_os = "macos")]
unsafe extern "C" {
    fn tlm_interface_locale_identifier() -> *mut c_char;
    fn tlm_available_languages_json(interface_locale_id: *const c_char) -> *mut c_char;
    fn tlm_localized_language_display_name(code: *const c_char, locale_id: *const c_char) -> *mut c_char;
    fn tlm_english_language_name_for_code(lang_code: *const c_char) -> *mut c_char;
    fn tlm_canonical_and_maximal_tag_json(identifier: *const c_char) -> *mut c_char;
    fn tlm_preferred_languages_json() -> *mut c_char;
    fn tlm_keyboard_languages_json() -> *mut c_char;
    fn tlm_key_code_typing(scalar: u32, fallback: u16) -> u16;
    fn tlm_ascii_latin_lowercased(text: *const c_char) -> *mut c_char;
    fn tlm_strings_case_insensitive_equal(a: *const c_char, b: *const c_char) -> bool;
    fn tlm_nl_dominant_language(text: *const c_char, hints_json: *const c_char) -> *mut c_char;
    fn tlm_nl_leading_lexical_tag(text: *const c_char, lang_code: *const c_char) -> *mut c_char;
    fn tlm_anchored_match_utf8_len(
        text: *const c_char,
        pattern: *const c_char,
        diacritic_insensitive: bool,
        turkic_locale: bool,
    ) -> i64;
    fn tlm_uchar_props(scalar: u32) -> u32;
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PlatformLanguageEntry {
    pub code: String,
    pub name: String,
    #[serde(rename = "displayName")]
    pub display_name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct CanonicalTagInfo {
    pub canonical: String,
    pub maximal: String,
    #[serde(rename = "languageCode")]
    pub language_code: String,
}

pub fn interface_locale_identifier() -> String {
    #[cfg(target_os = "macos")]
    if let Some(s) = unsafe { take_malloc_cstring(tlm_interface_locale_identifier()) } {
        return s;
    }
    "en".to_string()
}

pub fn available_system_languages(interface_locale: &str) -> Vec<PlatformLanguageEntry> {
    #[cfg(target_os = "macos")]
    if let Some(cl) = to_cstring(interface_locale)
        && let Some(json) = unsafe { take_malloc_cstring(tlm_available_languages_json(cl.as_ptr())) }
        && let Ok(list) = serde_json::from_str::<Vec<PlatformLanguageEntry>>(&json)
    {
        return list;
    }
    let _ = interface_locale;
    vec![
        PlatformLanguageEntry {
            code: "en".into(),
            name: "English".into(),
            display_name: "English".into(),
        },
        PlatformLanguageEntry {
            code: "ru".into(),
            name: "Russian".into(),
            display_name: "Russian".into(),
        },
    ]
}

pub fn localized_language_display_name(code: &str, locale_id: &str) -> String {
    #[cfg(target_os = "macos")]
    if let (Some(cc), Some(cl)) = (to_cstring(code), to_cstring(locale_id))
        && let Some(s) =
            unsafe { take_malloc_cstring(tlm_localized_language_display_name(cc.as_ptr(), cl.as_ptr())) }
    {
        return s;
    }
    let _ = locale_id;
    code.to_string()
}

pub fn english_language_name_for_code(lang_code: &str) -> Option<String> {
    #[cfg(target_os = "macos")]
    if let Some(cc) = to_cstring(lang_code) {
        return unsafe { take_malloc_cstring(tlm_english_language_name_for_code(cc.as_ptr())) };
    }
    let _ = lang_code;
    None
}

pub fn canonical_and_maximal_tag(identifier: &str) -> CanonicalTagInfo {
    #[cfg(target_os = "macos")]
    if let Some(ci) = to_cstring(identifier)
        && let Some(json) = unsafe { take_malloc_cstring(tlm_canonical_and_maximal_tag_json(ci.as_ptr())) }
        && let Ok(parsed) = serde_json::from_str::<CanonicalTagInfo>(&json)
    {
        return parsed;
    }
    let tag = identifier.replace('_', "-");
    let code = tag.split('-').next().unwrap_or("").to_lowercase();
    CanonicalTagInfo {
        canonical: tag.clone(),
        maximal: tag,
        language_code: code,
    }
}

pub fn preferred_languages() -> Vec<String> {
    #[cfg(target_os = "macos")]
    if let Some(json) = unsafe { take_malloc_cstring(tlm_preferred_languages_json()) }
        && let Ok(list) = serde_json::from_str::<Vec<String>>(&json)
    {
        return list;
    }
    vec!["en".to_string()]
}

pub fn keyboard_languages() -> Vec<String> {
    #[cfg(target_os = "macos")]
    if let Some(json) = unsafe { take_malloc_cstring(tlm_keyboard_languages_json()) }
        && let Ok(list) = serde_json::from_str::<Vec<String>>(&json)
    {
        return list;
    }
    Vec::new()
}

pub const KVK_ANSI_C: u16 = 8;
pub const KVK_ANSI_V: u16 = 9;

/// Must be called on the main thread when querying TIS on macOS.
pub fn key_code_typing(character: char, fallback: u16) -> u16 {
    #[cfg(target_os = "macos")]
    {
        unsafe { tlm_key_code_typing(character as u32, fallback) }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = character;
        fallback
    }
}

pub fn copy_key_code() -> u16 {
    key_code_typing('c', KVK_ANSI_C)
}

pub fn paste_key_code() -> u16 {
    key_code_typing('v', KVK_ANSI_V)
}

pub fn ascii_latin_lowercased(text: &str) -> String {
    if text.is_ascii() {
        return text.to_ascii_lowercase();
    }
    #[cfg(target_os = "macos")]
    if let Some(ct) = to_cstring(text)
        && let Some(out) = unsafe { take_malloc_cstring(tlm_ascii_latin_lowercased(ct.as_ptr())) }
    {
        return out;
    }
    text.to_lowercase()
}

pub fn strings_case_insensitive_equal(a: &str, b: &str) -> bool {
    if a.is_ascii() && b.is_ascii() {
        return a.eq_ignore_ascii_case(b);
    }
    #[cfg(target_os = "macos")]
    if let (Some(ca), Some(cb)) = (to_cstring(a), to_cstring(b)) {
        return unsafe { tlm_strings_case_insensitive_equal(ca.as_ptr(), cb.as_ptr()) };
    }
    a.to_lowercase() == b.to_lowercase()
}

pub fn nl_dominant_language(text: &str, configured_codes: &[String]) -> Option<String> {
    #[cfg(target_os = "macos")]
    {
        let ct = to_cstring(text)?;
        let hints = serde_json::to_string(configured_codes).ok()?;
        let ch = to_cstring(&hints)?;
        let out = unsafe { take_malloc_cstring(tlm_nl_dominant_language(ct.as_ptr(), ch.as_ptr())) }?;
        if out.is_empty() || out == "und" {
            None
        } else {
            Some(out)
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (text, configured_codes);
        None
    }
}

pub fn nl_leading_lexical_tag(text: &str, lang_code: &str) -> Option<String> {
    #[cfg(target_os = "macos")]
    {
        let ct = to_cstring(text)?;
        let cl = to_cstring(lang_code)?;
        let out = unsafe { take_malloc_cstring(tlm_nl_leading_lexical_tag(ct.as_ptr(), cl.as_ptr())) }?;
        if out.is_empty() { None } else { Some(out) }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (text, lang_code);
        None
    }
}

pub fn anchored_match_utf8_len(
    text: &str,
    pattern: &str,
    diacritic_insensitive: bool,
    turkic_locale: bool,
) -> Option<usize> {
    if pattern.is_empty() || text.is_empty() {
        return None;
    }
    #[cfg(target_os = "macos")]
    if let (Some(ct), Some(cp)) = (to_cstring(text), to_cstring(pattern)) {
        let len = unsafe {
            tlm_anchored_match_utf8_len(ct.as_ptr(), cp.as_ptr(), diacritic_insensitive, turkic_locale)
        };
        return usize::try_from(len).ok();
    }
    let _ = (diacritic_insensitive, turkic_locale);
    let prefix = text.get(..pattern.len())?;
    if prefix.eq_ignore_ascii_case(pattern) {
        Some(pattern.len())
    } else {
        None
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct ScalarProps(u32);

impl ScalarProps {
    pub const fn is_dash(self) -> bool {
        (self.0 & (1 << 0)) != 0
    }
    pub const fn is_quotation_mark(self) -> bool {
        (self.0 & (1 << 1)) != 0
    }
    pub const fn is_sentence_terminal(self) -> bool {
        (self.0 & (1 << 2)) != 0
    }
    pub const fn is_open_punctuation(self) -> bool {
        (self.0 & (1 << 3)) != 0
    }
    pub const fn is_close_punctuation(self) -> bool {
        (self.0 & (1 << 4)) != 0
    }
    pub const fn is_initial_punctuation(self) -> bool {
        (self.0 & (1 << 5)) != 0
    }
    pub const fn is_combining_mark(self) -> bool {
        (self.0 & (1 << 6)) != 0
    }
}

pub fn uchar_props(ch: char) -> ScalarProps {
    #[cfg(target_os = "macos")]
    {
        ScalarProps(unsafe { tlm_uchar_props(ch as u32) })
    }
    #[cfg(not(target_os = "macos"))]
    {
        let mut bits = 0u32;
        if matches!(ch, '-' | '–' | '—' | '‑') {
            bits |= 1 << 0;
        }
        if matches!(ch, '"' | '\'' | '“' | '”' | '‘' | '’' | '«' | '»') {
            bits |= 1 << 1;
        }
        if matches!(ch, '.' | '!' | '?' | '。' | '！' | '？' | '۔' | '।') {
            bits |= 1 << 2;
        }
        if matches!(ch, '(' | '[' | '{' | '（' | '【' | '「' | '『') {
            bits |= 1 << 3;
        }
        if matches!(ch, ')' | ']' | '}' | '）' | '】' | '」' | '』') {
            bits |= 1 << 4;
        }
        if matches!(ch, '«' | '“' | '‘') {
            bits |= 1 << 5;
        }
        ScalarProps(bits)
    }
}
