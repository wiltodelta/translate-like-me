use serde::{Deserialize, Serialize};
use tlm_platform::uchar_props;

use crate::dictation::phonetics::VocabularyPhonetics;
use crate::dictation::vocabulary::{DictationVocabulary, base_last_char};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DictationInsertionContext {
    pub before_slice: Option<String>,
    pub after_slice: Option<String>,
    #[serde(default = "default_true")]
    pub has_complete_line_prefix: bool,
}

const fn default_true() -> bool {
    true
}

impl DictationInsertionContext {
    pub const SLICE_LIMIT: usize = 24;

    pub fn new(
        before_slice: Option<String>,
        after_slice: Option<String>,
        has_complete_line_prefix: bool,
    ) -> Self {
        Self {
            before_slice,
            after_slice,
            has_complete_line_prefix,
        }
    }

    pub fn from_before_caret(before_caret: Option<char>) -> Self {
        Self {
            before_slice: before_caret.map(|c| c.to_string()),
            after_slice: None,
            has_complete_line_prefix: false,
        }
    }

    pub fn before_caret(&self) -> Option<char> {
        base_last_char(self.before_slice.as_deref()?)
    }

    pub fn after_caret(&self) -> Option<char> {
        self.after_slice.as_deref()?.chars().next()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DictationInsertionTarget {
    pub pid: i32,
    pub context: DictationInsertionContext,
}

impl DictationInsertionTarget {
    pub fn new(pid: i32, context: DictationInsertionContext) -> Self {
        Self { pid, context }
    }

    pub fn before_caret(&self) -> Option<char> {
        self.context.before_caret()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DictationDestinationSnapshot {
    pub app_name: Option<String>,
    pub window_title: Option<String>,
    pub surrounding_text: Option<String>,
}

pub struct TextCaretSlices;

impl TextCaretSlices {
    pub const BEFORE_CARET_LIMIT: usize = 180;
    pub const AFTER_CARET_LIMIT: usize = 60;

    pub fn sanitized(text: &str) -> String {
        let filtered: String = text.chars().filter(|&c| c != '<' && c != '>').collect();
        filtered
            .split_whitespace()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" ")
    }

    pub fn insertion_context(
        value: &str,
        sel_location_utf16: usize,
        sel_length_utf16: usize,
        limit: usize,
    ) -> DictationInsertionContext {
        if sel_length_utf16 != 0 {
            return DictationInsertionContext::default();
        }
        let Some(caret_byte) = Self::scalar_boundary_at_utf16(value, sel_location_utf16) else {
            return DictationInsertionContext::default();
        };
        let before_prefix = &value[..caret_byte];
        let before_start = Self::suffix_grapheme_start(before_prefix, limit);
        let before_slice = before_prefix[before_start..].to_string();
        let after_suffix = &value[caret_byte..];
        let after_end = Self::prefix_grapheme_end(after_suffix, limit);
        let after_slice = after_suffix[..after_end].to_string();
        let complete_line = before_start == 0 || before_slice.chars().any(|c| matches!(c, '\n' | '\r'));
        DictationInsertionContext::new(Some(before_slice), Some(after_slice), complete_line)
    }

    pub fn surrounding_text(
        value: &str,
        sel_location_utf16: usize,
        sel_length_utf16: usize,
    ) -> Option<String> {
        let end_utf16 = sel_location_utf16.checked_add(sel_length_utf16)?;
        let start_byte = Self::scalar_boundary_at_utf16(value, sel_location_utf16)?;
        let end_byte = Self::scalar_boundary_at_utf16(value, end_utf16)?;
        let before_prefix = &value[..start_byte];
        let prefix_start = Self::suffix_grapheme_start(before_prefix, Self::BEFORE_CARET_LIMIT);
        let prefix = &before_prefix[prefix_start..];
        let after_suffix = &value[end_byte..];
        let suffix_end = Self::prefix_grapheme_end(after_suffix, Self::AFTER_CARET_LIMIT);
        let suffix = &after_suffix[..suffix_end];
        let joined: Vec<String> = [prefix, suffix]
            .into_iter()
            .map(|s| Self::cleaned(Some(s), 240, true))
            .filter(|s| !s.is_empty())
            .collect();
        if joined.is_empty() {
            None
        } else {
            Some(joined.join(" "))
        }
    }

    pub fn cleaned(text: Option<&str>, limit: usize, keep_tail: bool) -> String {
        let Some(text) = text else {
            return String::new();
        };
        let compact = Self::sanitized(text);
        if VocabularyPhonetics::char_len_grapheme_approx(&compact) <= limit {
            return compact;
        }
        if keep_tail {
            let start = Self::suffix_grapheme_start(&compact, limit);
            compact[start..].to_string()
        } else {
            let end = Self::prefix_grapheme_end(&compact, limit);
            compact[..end].to_string()
        }
    }

    pub fn scalar_boundary_at_utf16(value: &str, target_utf16: usize) -> Option<usize> {
        if target_utf16 == 0 {
            return Some(0);
        }
        let mut units = 0usize;
        for (byte_idx, ch) in value.char_indices() {
            units += ch.len_utf16();
            if units == target_utf16 {
                return Some(byte_idx + ch.len_utf8());
            }
            if units > target_utf16 {
                return None;
            }
        }
        None
    }

    pub fn prefix_grapheme_end(text: &str, max_clusters: usize) -> usize {
        if max_clusters == 0 {
            return 0;
        }
        let mut clusters = 0usize;
        for (idx, ch) in text.char_indices() {
            if !uchar_props(ch).is_combining_mark() {
                if clusters == max_clusters {
                    return idx;
                }
                clusters += 1;
            }
        }
        text.len()
    }

    pub fn suffix_grapheme_start(text: &str, max_clusters: usize) -> usize {
        if max_clusters == 0 {
            return text.len();
        }
        let mut clusters = 0usize;
        for (idx, ch) in text.char_indices().rev() {
            if !uchar_props(ch).is_combining_mark() {
                clusters += 1;
                if clusters == max_clusters {
                    return idx;
                }
            }
        }
        0
    }
}

pub struct DictationContext;

impl DictationContext {
    pub const VOCABULARY_PREFIX: &'static str = "Vocabulary: ";

    pub fn combined(vocabulary: &DictationVocabulary, destination: &str, limit: usize) -> String {
        let glossary = vocabulary.glossary_prompt();
        let safe_dest: String = destination
            .chars()
            .filter(|&c| c != '<' && c != '>')
            .collect::<String>()
            .trim()
            .to_string();
        if glossary.is_empty() {
            return Self::capped(&safe_dest, limit);
        }
        let header = format!("{}{glossary}", Self::VOCABULARY_PREFIX);
        let header_len = VocabularyPhonetics::char_len_grapheme_approx(&header);
        if safe_dest.is_empty() {
            let end = TextCaretSlices::prefix_grapheme_end(&header, limit);
            return header[..end].to_string();
        }
        let Some(remaining) = limit.checked_sub(header_len + 1).filter(|&r| r > 0) else {
            let end = TextCaretSlices::prefix_grapheme_end(&header, limit);
            return header[..end].to_string();
        };
        format!("{header}\n{}", Self::capped(&safe_dest, remaining))
    }

    pub fn summary(destination: &DictationDestinationSnapshot) -> String {
        let mut sections: Vec<String> = Vec::new();
        let app = TextCaretSlices::cleaned(destination.app_name.as_deref(), 48, false);
        let window = TextCaretSlices::cleaned(destination.window_title.as_deref(), 100, false);
        if !app.is_empty() && !window.is_empty() && window.to_lowercase() != app.to_lowercase() {
            sections.push(format!("{app} - {window}"));
        } else if !window.is_empty() {
            sections.push(window);
        } else if !app.is_empty() {
            sections.push(app);
        }
        let surrounding = TextCaretSlices::cleaned(destination.surrounding_text.as_deref(), 200, true);
        if !surrounding.is_empty() {
            sections.push(surrounding);
        }
        Self::capped(&sections.join("\n"), 360)
    }

    pub fn chunk_context(base: &str, vocabulary: &DictationVocabulary, previous_chunks: &[String]) -> String {
        let body = if previous_chunks.is_empty() {
            base.to_string()
        } else {
            let mut recent: Vec<String> = Vec::new();
            let mut count = 0usize;
            for chunk in previous_chunks.iter().rev().filter(|c| !c.is_empty()) {
                recent.push(chunk.clone());
                count += chunk.chars().count() + 1;
                if count >= 160 {
                    break;
                }
            }
            recent.reverse();
            let joined = DictationTextSpacing::join_chunks(&recent);
            let tail = TextCaretSlices::cleaned(Some(&joined), 140, true);
            if tail.is_empty() || base.ends_with(&tail) {
                base.to_string()
            } else if base.is_empty() {
                tail
            } else {
                format!("{base}\n{tail}")
            }
        };
        Self::combined(vocabulary, &body, 360)
    }

    pub fn editor_body(context: &str) -> Option<String> {
        if context.is_empty() {
            return None;
        }
        let lines: Vec<&str> = context
            .split(['\n', '\r'])
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.starts_with(Self::VOCABULARY_PREFIX))
            .collect();
        if lines.len() < 2 {
            None
        } else {
            Some(lines[1..].join(" "))
        }
    }

    fn capped(text: &str, limit: usize) -> String {
        if VocabularyPhonetics::char_len_grapheme_approx(text) > limit {
            let start = TextCaretSlices::suffix_grapheme_start(text, limit);
            text[start..].to_string()
        } else {
            text.to_string()
        }
    }
}

pub struct DictationTextSpacing;

impl DictationTextSpacing {
    pub fn join_chunks(chunks: &[String]) -> String {
        let mut combined = String::new();
        for raw in chunks {
            let chunk = raw.trim();
            if chunk.is_empty() {
                continue;
            }
            if let (Some(previous), Some(next)) = (combined.chars().next_back(), chunk.chars().next())
                && (!Self::is_script_without_word_spaces(previous)
                    || !Self::is_script_without_word_spaces(next))
            {
                combined.push(' ');
            }
            combined.push_str(chunk);
        }
        combined
    }

    pub const fn is_script_without_word_spaces(ch: char) -> bool {
        matches!(
            ch as u32,
            0x3000..=0x30FF
                | 0x31F0..=0x31FF
                | 0x3400..=0x4DBF
                | 0x4E00..=0x9FFF
                | 0xF900..=0xFAFF
                | 0xFF01..=0xFF60
                | 0xFF61..=0xFF9F
                | 0x20000..=0x2CEAF
                | 0x30000..=0x323AF
                | 0x0E00..=0x0EFF
                | 0x0F00..=0x0FFF
                | 0x1000..=0x109F
                | 0x1780..=0x17FF
                | 0x19E0..=0x19FF
        )
    }
}
