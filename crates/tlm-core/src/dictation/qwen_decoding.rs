use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::dictation::context::DictationContext;
use crate::dictation::phonetics::VocabularyPhonetics;
use crate::dictation::vocabulary::{
    first_cluster_end_index, is_word_scalar, turkic_lowercase, turkic_uppercase_char,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "count", rename_all = "camelCase")]
pub enum QwenDecodeFailure {
    TokenLimit(usize),
    Repetition(usize),
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "language", rename_all = "camelCase")]
pub enum QwenHeaderOutcome {
    Language(String),
    NoSpeech,
    Fallback,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QwenShortCandidate {
    pub language: String,
    pub text: String,
    pub confidence: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum ScriptFamily {
    Latin,
    Cyrillic,
    Greek,
    Arabic,
    Hebrew,
    Han,
    Kana,
    Hangul,
    Devanagari,
    Thai,
}

const SCRIPT_RANGES: [((u32, u32), ScriptFamily); 27] = [
    ((0x0041, 0x024F), ScriptFamily::Latin),
    ((0x1E00, 0x1EFF), ScriptFamily::Latin),
    ((0x2C60, 0x2C7F), ScriptFamily::Latin),
    ((0xA720, 0xA7FF), ScriptFamily::Latin),
    ((0xAB30, 0xAB6F), ScriptFamily::Latin),
    ((0x0400, 0x052F), ScriptFamily::Cyrillic),
    ((0x2DE0, 0x2DFF), ScriptFamily::Cyrillic),
    ((0xA640, 0xA69F), ScriptFamily::Cyrillic),
    ((0x0370, 0x03FF), ScriptFamily::Greek),
    ((0x1F00, 0x1FFF), ScriptFamily::Greek),
    ((0x0590, 0x05FF), ScriptFamily::Hebrew),
    ((0x0600, 0x06FF), ScriptFamily::Arabic),
    ((0x0750, 0x077F), ScriptFamily::Arabic),
    ((0x08A0, 0x08FF), ScriptFamily::Arabic),
    ((0xFB50, 0xFDFF), ScriptFamily::Arabic),
    ((0xFE70, 0xFEFF), ScriptFamily::Arabic),
    ((0x0900, 0x097F), ScriptFamily::Devanagari),
    ((0x0E00, 0x0E7F), ScriptFamily::Thai),
    ((0x3040, 0x30FF), ScriptFamily::Kana),
    ((0x31F0, 0x31FF), ScriptFamily::Kana),
    ((0xFF66, 0xFF9F), ScriptFamily::Kana),
    ((0x1100, 0x11FF), ScriptFamily::Hangul),
    ((0x3130, 0x318F), ScriptFamily::Hangul),
    ((0xAC00, 0xD7AF), ScriptFamily::Hangul),
    ((0x3400, 0x4DBF), ScriptFamily::Han),
    ((0x4E00, 0x9FFF), ScriptFamily::Han),
    ((0xF900, 0xFAFF), ScriptFamily::Han),
];

pub struct DictationQwenDecoding;

impl DictationQwenDecoding {
    pub const RESCORE_MARGIN_LIMIT: f32 = 8.0;
    pub const CONFIDENT_WORD_LOG_PROB: f32 = -0.12;
    pub const MINIMUM_CHALLENGER_LOG_PROB: f32 = -0.90;
    pub const CHALLENGER_SWITCH_MARGIN: f32 = 0.05;
    pub const CONTEXT_SCRIPT_TIE_BONUS: f32 = 0.04;

    pub fn decode(
        end_tokens: &HashSet<i32>,
        maximum_tokens: usize,
        mut is_cancelled: impl FnMut() -> bool,
        mut next: impl FnMut(Option<i32>) -> Result<i32, QwenDecodeFailure>,
    ) -> Result<Vec<i32>, QwenDecodeFailure> {
        let mut tokens: Vec<i32> = Vec::new();
        for _ in 0..maximum_tokens {
            if is_cancelled() {
                return Err(QwenDecodeFailure::Cancelled);
            }
            let token = next(tokens.last().copied())?;
            if end_tokens.contains(&token) {
                return Ok(tokens);
            }
            tokens.push(token);
            if tokens.len() >= 24 {
                let unique: HashSet<i32> = tokens[tokens.len() - 24..].iter().copied().collect();
                if unique.len() <= 3 {
                    return Err(QwenDecodeFailure::Repetition(tokens.len()));
                }
            }
        }
        Err(QwenDecodeFailure::TokenLimit(tokens.len()))
    }

    pub fn transcript(source: &str) -> String {
        if let Some((_, body)) = Self::split_header(source) {
            body.to_string()
        } else {
            source.trim().to_string()
        }
    }

    pub fn header_outcome(source: &str, supported: &[String]) -> QwenHeaderOutcome {
        let Some((language, _)) = Self::split_header(source) else {
            return QwenHeaderOutcome::Fallback;
        };
        if language.is_empty() {
            return QwenHeaderOutcome::Fallback;
        }
        if language.eq_ignore_ascii_case("None") {
            return QwenHeaderOutcome::NoSpeech;
        }
        if let Some(matched) = supported.iter().find(|s| s.eq_ignore_ascii_case(language)) {
            return QwenHeaderOutcome::Language(matched.clone());
        }
        QwenHeaderOutcome::Fallback
    }

    fn split_header(source: &str) -> Option<(&str, &str)> {
        let text = source.trim();
        let rest = text.strip_prefix("language ")?;
        let marker = rest.find("<asr_text>")?;
        let language = rest[..marker].trim();
        let body = rest[marker + "<asr_text>".len()..].trim();
        Some((language, body))
    }

    pub fn needs_challenger_rescore(primary: &QwenShortCandidate) -> bool {
        !Self::has_alphanumeric(&primary.text) || primary.confidence < Self::CONFIDENT_WORD_LOG_PROB
    }

    pub fn select_short_candidate(
        primary: &QwenShortCandidate,
        challenger: &QwenShortCandidate,
        context: &str,
    ) -> QwenShortCandidate {
        if !Self::has_alphanumeric(&challenger.text)
            || challenger.confidence < Self::MINIMUM_CHALLENGER_LOG_PROB
        {
            return primary.clone();
        }
        if !Self::has_alphanumeric(&primary.text) {
            return challenger.clone();
        }
        if (challenger.confidence + Self::CONTEXT_SCRIPT_TIE_BONUS) - primary.confidence
            <= Self::CHALLENGER_SWITCH_MARGIN
            || Self::are_phonetic_cognates(&primary.text, &challenger.text)
        {
            return primary.clone();
        }
        let bonus = Self::context_script_adjustment(&primary.text, &challenger.text, context);
        let gain = (challenger.confidence + bonus) - primary.confidence;
        if gain > Self::CHALLENGER_SWITCH_MARGIN {
            challenger.clone()
        } else {
            primary.clone()
        }
    }

    pub fn case_variant_surfaces(text: &str, language: &str) -> Vec<String> {
        let trimmed = text.trim();
        let Some(first) = trimmed.chars().next() else {
            return Vec::new();
        };
        let cluster_end = first_cluster_end_index(trimmed);
        let first_cluster = &trimmed[..cluster_end];
        let rest = &trimmed[cluster_end..];
        let use_turkic = language.eq_ignore_ascii_case("Turkish") || matches!(first, 'İ' | 'ı');
        let (lower_first, upper_first, lower_all) = if use_turkic {
            (
                turkic_lowercase(first_cluster),
                first_cluster.chars().map(turkic_uppercase_char).collect(),
                turkic_lowercase(trimmed),
            )
        } else {
            (
                first_cluster.to_lowercase(),
                first_cluster.to_uppercase(),
                trimmed.to_lowercase(),
            )
        };
        let mut set: HashSet<String> = HashSet::new();
        set.insert(format!("{lower_first}{rest}"));
        set.insert(format!("{upper_first}{rest}"));
        set.insert(lower_all);
        let mut out: Vec<String> = set.into_iter().collect();
        out.sort();
        out
    }

    pub fn case_variant_start_tokens(
        text: &str,
        language: &str,
        greedy_first_token: i32,
        mut encode: impl FnMut(&str) -> Vec<i32>,
    ) -> HashSet<i32> {
        let mut ids: HashSet<i32> = HashSet::new();
        ids.insert(greedy_first_token);
        for variant in Self::case_variant_surfaces(text, language) {
            if let Some(&first_tok) = encode(&variant).first() {
                ids.insert(first_tok);
            }
        }
        ids
    }

    pub fn are_phonetic_cognates(lhs: &str, rhs: &str) -> bool {
        let left_key = Self::phonetic_skeleton(lhs);
        let right_key = Self::phonetic_skeleton(rhs);
        if left_key.is_empty() || right_key.is_empty() {
            return false;
        }
        if left_key == right_key {
            return true;
        }
        let ll = left_key.chars().count();
        let rl = right_key.chars().count();
        if ll.min(rl) < 3 || ll.abs_diff(rl) > 1 {
            return false;
        }
        VocabularyPhonetics::edit_distance(&left_key, &right_key, 1).is_some()
    }

    fn phonetic_skeleton(source: &str) -> String {
        let latin = VocabularyPhonetics::ascii_latin_lowercased(source);
        let mut mapped = String::with_capacity(latin.len());
        for ch in latin.chars().filter(|c| c.is_ascii_lowercase()) {
            match ch {
                'c' | 'q' => mapped.push('k'),
                'w' => mapped.push('v'),
                _ => mapped.push(ch),
            }
        }
        let normalized = mapped.replace("sh", "s").replace("kh", "h").replace("ph", "f");
        let mut collapsed: Vec<char> = Vec::with_capacity(normalized.len());
        for ch in normalized.chars() {
            if collapsed.last().copied() != Some(ch) {
                collapsed.push(ch);
            }
        }
        collapsed.into_iter().collect()
    }

    pub fn has_alphanumeric(text: &str) -> bool {
        text.chars().any(is_word_scalar)
    }

    fn context_script_adjustment(primary_text: &str, challenger_text: &str, context: &str) -> f32 {
        if context.is_empty() {
            return 0.0;
        }
        let Some(primary_script) = Self::dominant_script(primary_text, 1) else {
            return 0.0;
        };
        let Some(challenger_script) = Self::dominant_script(challenger_text, 1) else {
            return 0.0;
        };
        if primary_script == challenger_script {
            return 0.0;
        }
        let Some(editor_body) = DictationContext::editor_body(context) else {
            return 0.0;
        };
        let Some(editor_script) = Self::dominant_script(&editor_body, 3) else {
            return 0.0;
        };
        if editor_script == challenger_script {
            Self::CONTEXT_SCRIPT_TIE_BONUS
        } else if editor_script == primary_script {
            -Self::CONTEXT_SCRIPT_TIE_BONUS
        } else {
            0.0
        }
    }

    fn dominant_script(text: &str, minimum_letters: usize) -> Option<ScriptFamily> {
        let mut counts: HashMap<ScriptFamily, usize> = HashMap::new();
        let mut total = 0usize;
        for ch in text.chars().filter(|c| c.is_alphabetic()) {
            if let Some(family) = Self::script_family(ch as u32) {
                *counts.entry(family).or_insert(0) += 1;
                total += 1;
            }
        }
        if total < minimum_letters {
            return None;
        }
        let (best_family, best_count) = counts.into_iter().max_by_key(|(_, c)| *c)?;
        if best_count * 3 > total * 2 {
            Some(best_family)
        } else {
            None
        }
    }

    fn script_family(value: u32) -> Option<ScriptFamily> {
        if (0x20000..=0x323AF).contains(&value) {
            return Some(ScriptFamily::Han);
        }
        SCRIPT_RANGES
            .iter()
            .find(|((lo, hi), _)| (*lo..=*hi).contains(&value))
            .map(|(_, f)| *f)
    }
}
