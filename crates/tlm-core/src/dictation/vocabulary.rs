use std::collections::HashSet;
use std::sync::{Mutex, OnceLock};

use serde::{Deserialize, Serialize};
use tlm_platform::{anchored_match_utf8_len, uchar_props};

use crate::dictation::context::{DictationInsertionContext, DictationTextSpacing, TextCaretSlices};
use crate::dictation::fuzzy::{DictationVocabularyFuzzy, VocabularyFuzzyTerm};
use crate::dictation::insertion::DictationInsertion;
use crate::dictation::phonetics::VocabularyPhonetics;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Replacement {
    pub spoken: String,
    pub written: String,
    requires_leading_boundary: bool,
    requires_trailing_boundary: bool,
    has_turkic_dot: bool,
}

impl Replacement {
    pub fn new(spoken: String, written: String) -> Self {
        let requires_leading_boundary = spoken.chars().next().is_some_and(requires_word_boundary);
        let requires_trailing_boundary = base_last_char(&spoken).is_some_and(requires_word_boundary);
        let has_turkic_dot = contains_turkic_dot(&spoken);
        Self {
            spoken,
            written,
            requires_leading_boundary,
            requires_trailing_boundary,
            has_turkic_dot,
        }
    }
}

pub(crate) fn base_last_char(s: &str) -> Option<char> {
    s.chars()
        .rev()
        .find(|&c| !uchar_props(c).is_combining_mark())
        .or_else(|| s.chars().next_back())
}

pub(crate) fn first_cluster_end_index(text: &str) -> usize {
    let mut iter = text.char_indices();
    let Some((_, first)) = iter.next() else {
        return 0;
    };
    let mut end = first.len_utf8();
    for (idx, ch) in iter {
        if uchar_props(ch).is_combining_mark() {
            end = idx + ch.len_utf8();
        } else {
            break;
        }
    }
    end
}

const TERM_SEPARATORS: [char; 7] = [',', '，', '、', '،', ';', '；', '؛'];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DictationVocabulary {
    pub terms: Vec<String>,
    pub replacements: Vec<Replacement>,
    pub fuzzy_terms: Vec<VocabularyFuzzyTerm>,
    pub summary: String,
}

static VOCAB_CACHE: OnceLock<Mutex<(String, DictationVocabulary)>> = OnceLock::new();

impl Default for DictationVocabulary {
    fn default() -> Self {
        Self::empty()
    }
}

impl DictationVocabulary {
    pub const MAX_TERMS: usize = 64;
    pub const MAX_TERM_LENGTH: usize = 80;
    pub const MAX_PROMPT_CHARACTERS: usize = 200;
    pub const MAX_WHISPER_TOKENS: usize = 64;

    pub fn empty() -> Self {
        Self {
            terms: Vec::new(),
            replacements: Vec::new(),
            fuzzy_terms: Vec::new(),
            summary: String::new(),
        }
    }

    pub fn cached(raw: &str) -> Self {
        if raw.is_empty() {
            return Self::empty();
        }
        let cache = VOCAB_CACHE.get_or_init(|| Mutex::new((String::new(), Self::empty())));
        if let Ok(guard) = cache.lock()
            && guard.0 == raw
        {
            return guard.1.clone();
        }
        let parsed = Self::parse(raw);
        if let Ok(mut guard) = cache.lock() {
            *guard = (raw.to_string(), parsed.clone());
        }
        parsed
    }

    pub fn parse(raw: &str) -> Self {
        let mut parsed_terms: Vec<String> = Vec::new();
        let mut seen_terms: HashSet<String> = HashSet::new();
        let mut parsed_replacements: Vec<Replacement> = Vec::new();
        let mut seen_spoken: HashSet<String> = HashSet::new();
        let mut summary_entries: Vec<String> = Vec::new();

        let mut add_term = |candidate: &str| -> Option<String> {
            let clean = TextCaretSlices::sanitized(candidate);
            let len = VocabularyPhonetics::char_len_grapheme_approx(&clean);
            if clean.is_empty() || len > Self::MAX_TERM_LENGTH {
                return None;
            }
            let key = case_key(&clean);
            if !seen_terms.insert(key) || parsed_terms.len() >= Self::MAX_TERMS {
                return None;
            }
            parsed_terms.push(clean.clone());
            Some(clean)
        };

        for raw_line in raw.split(['\n', '\r']) {
            let line = raw_line.trim();
            if line.is_empty() {
                continue;
            }
            if let Some(pair) = Self::parse_replacement(line) {
                let spoken_key = case_key(&pair.spoken);
                let written = pair.written.clone();
                if seen_spoken.insert(spoken_key) {
                    summary_entries.push(format!("{} → {}", pair.spoken, pair.written));
                    parsed_replacements.push(pair);
                }
                let _ = add_term(&written);
            } else {
                for fragment in line.split(|c| TERM_SEPARATORS.contains(&c)) {
                    if let Some(clean) = add_term(fragment) {
                        summary_entries.push(clean);
                    }
                }
            }
        }

        let fuzzy_candidates: Vec<VocabularyFuzzyTerm> = parsed_terms
            .iter()
            .filter_map(|t| VocabularyFuzzyTerm::parse(t))
            .collect();
        let fuzzy_terms = sorted_longest_first(fuzzy_candidates, |t| {
            VocabularyPhonetics::char_len_grapheme_approx(&t.collapsed_key)
        });
        let replacements = sorted_longest_first(parsed_replacements, |r| {
            VocabularyPhonetics::char_len_grapheme_approx(&r.spoken)
        });

        Self {
            terms: parsed_terms,
            replacements,
            fuzzy_terms,
            summary: summary_entries.join(", "),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.terms.is_empty() && self.replacements.is_empty()
    }

    pub fn glossary_prompt(&self) -> String {
        let mut selected: Vec<&str> = Vec::new();
        let mut length = 0usize;
        for term in &self.terms {
            let term_len = VocabularyPhonetics::char_len_grapheme_approx(term);
            let addition = if selected.is_empty() {
                term_len
            } else {
                term_len + 2
            };
            if length + addition > Self::MAX_PROMPT_CHARACTERS {
                break;
            }
            selected.push(term.as_str());
            length += addition;
        }
        selected.join(", ")
    }

    pub fn filter_whisper_prompt_tokens(encoded: &[i32], special_token_begin: i32) -> Option<Vec<i32>> {
        let bounded: Vec<i32> = encoded
            .iter()
            .copied()
            .filter(|&id| id < special_token_begin)
            .take(Self::MAX_WHISPER_TOKENS)
            .collect();
        if bounded.is_empty() { None } else { Some(bounded) }
    }

    pub fn apply_replacements(&self, text: &str) -> String {
        if self.is_empty() || text.is_empty() {
            return text.to_string();
        }
        if self.replacements.is_empty() {
            return DictationVocabularyFuzzy::apply(&self.fuzzy_terms, text, false);
        }
        let all_require_leading = self.replacements.iter().all(|r| r.requires_leading_boundary);
        let mut output = String::with_capacity(text.len());
        let mut unlocked_start = 0usize;
        let mut cursor = 0usize;

        let flush_unlocked = |out: &mut String, start: usize, end: usize| {
            if start >= end {
                return;
            }
            let segment = &text[start..end];
            if self.fuzzy_terms.is_empty() {
                out.push_str(segment);
            } else {
                let mid = DictationInsertion::continues_sentence(&DictationInsertionContext::new(
                    Some(out.clone()),
                    None,
                    true,
                ));
                out.push_str(&DictationVocabularyFuzzy::apply(&self.fuzzy_terms, segment, mid));
            }
        };

        while cursor < text.len() {
            let prev_was_word = cursor > 0 && base_last_char(&text[..cursor]).is_some_and(is_word_scalar);
            if !(prev_was_word && all_require_leading)
                && let Some((written, next_cursor)) = self.match_at(text, cursor, prev_was_word)
            {
                flush_unlocked(&mut output, unlocked_start, cursor);
                output.push_str(written);
                cursor = next_cursor;
                unlocked_start = cursor;
            } else {
                let ch = text[cursor..].chars().next().unwrap();
                cursor += ch.len_utf8();
                while cursor < text.len() {
                    let next = text[cursor..].chars().next().unwrap();
                    if uchar_props(next).is_combining_mark() {
                        cursor += next.len_utf8();
                    } else {
                        break;
                    }
                }
            }
        }

        if unlocked_start == 0 {
            if self.fuzzy_terms.is_empty() {
                text.to_string()
            } else {
                DictationVocabularyFuzzy::apply(&self.fuzzy_terms, text, false)
            }
        } else {
            flush_unlocked(&mut output, unlocked_start, text.len());
            output
        }
    }

    fn match_at<'a>(&'a self, text: &str, cursor: usize, prev_was_word: bool) -> Option<(&'a str, usize)> {
        let tail = &text[cursor..];
        let current = tail.chars().next()?;
        let current_is_turkic = matches!(current, 'İ' | 'ı');
        for rule in &self.replacements {
            if rule.requires_leading_boundary && prev_was_word {
                continue;
            }
            let mut matched_len = anchored_match_utf8_len(tail, &rule.spoken, false, false);
            if matched_len.is_none() && (rule.has_turkic_dot || current_is_turkic) {
                matched_len = anchored_match_utf8_len(tail, &rule.spoken, false, true);
            }
            let Some(byte_len) = matched_len.filter(|&l| l > 0) else {
                continue;
            };
            let upper = cursor + byte_len;
            if rule.requires_trailing_boundary
                && upper < text.len()
                && text[upper..].chars().next().is_some_and(is_word_scalar)
            {
                continue;
            }
            return Some((rule.written.as_str(), upper));
        }
        None
    }

    fn parse_replacement(line: &str) -> Option<Replacement> {
        for arrow in ["->", "→"] {
            let Some(pos) = line.find(arrow) else {
                continue;
            };
            let left = TextCaretSlices::sanitized(&line[..pos]);
            let right = TextCaretSlices::sanitized(&line[pos + arrow.len()..]);
            let left_len = VocabularyPhonetics::char_len_grapheme_approx(&left);
            let right_len = VocabularyPhonetics::char_len_grapheme_approx(&right);
            if left.is_empty()
                || right.is_empty()
                || left_len > Self::MAX_TERM_LENGTH
                || right_len > Self::MAX_TERM_LENGTH
            {
                return None;
            }
            return Some(Replacement::new(left, right));
        }
        None
    }
}

fn sorted_longest_first<T>(mut items: Vec<T>, length: impl Fn(&T) -> usize) -> Vec<T> {
    items.sort_by_key(|item| std::cmp::Reverse(length(item)));
    items
}

pub fn is_word_scalar(ch: char) -> bool {
    ch.is_alphabetic() || ch.is_numeric()
}

pub fn requires_word_boundary(ch: char) -> bool {
    is_word_scalar(ch) && !DictationTextSpacing::is_script_without_word_spaces(ch)
}

pub fn contains_turkic_dot(value: &str) -> bool {
    value.contains('İ') || value.contains('ı')
}

pub fn turkic_lowercase(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            'İ' => out.push('i'),
            'I' => out.push('ı'),
            _ => {
                for lc in ch.to_lowercase() {
                    out.push(lc);
                }
            }
        }
    }
    out
}

pub fn turkic_uppercase_char(ch: char) -> String {
    match ch {
        'i' => "İ".to_string(),
        'ı' => "I".to_string(),
        _ => ch.to_uppercase().collect(),
    }
}

pub fn case_key(value: &str) -> String {
    if contains_turkic_dot(value) {
        turkic_lowercase(value)
    } else {
        value.to_lowercase()
    }
}
