use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use tlm_platform::{ascii_latin_lowercased, uchar_props};

use crate::dictation::vocabulary::{case_key, is_word_scalar};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum VocabularyScript {
    Latin,
    Cyrillic,
    Greek,
    Arabic,
    Hebrew,
    Devanagari,
    Katakana,
    Hangul,
    Other,
}

impl VocabularyScript {
    pub const fn is_syllabic_or_abjad(self) -> bool {
        matches!(
            self,
            Self::Katakana | Self::Hangul | Self::Arabic | Self::Hebrew | Self::Devanagari
        )
    }
}

const KATAKANA_LABIALS: [(&str, &str); 6] = [
    ("ウィ", "vi"),
    ("ウェ", "ve"),
    ("ウォ", "vo"),
    ("ヴァ", "va"),
    ("ヴィ", "vi"),
    ("ヴ", "v"),
];

const PHONETIC_CLUSTERS: [(&str, &str); 25] = [
    ("tch", "9"),
    ("ch", "9"),
    ("sh", "s"),
    ("kh", "h"),
    ("ph", "f"),
    ("gh", "g"),
    ("wh", "v"),
    ("qu", "kv"),
    ("ck", "k"),
    ("ce", "se"),
    ("ci", "si"),
    ("cy", "si"),
    ("au", "o"),
    ("aw", "o"),
    ("ou", "o"),
    ("ow", "o"),
    ("ee", "i"),
    ("ea", "i"),
    ("ie", "i"),
    ("ei", "i"),
    ("ey", "i"),
    ("ej", "i"),
    ("yi", "i"),
    ("oo", "u"),
    ("oj", "oi"),
];

const SCRIPT_RANGES: [((u32, u32), VocabularyScript); 22] = [
    ((0x0041, 0x024F), VocabularyScript::Latin),
    ((0x1E00, 0x1EFF), VocabularyScript::Latin),
    ((0x2C60, 0x2C7F), VocabularyScript::Latin),
    ((0xA720, 0xA7FF), VocabularyScript::Latin),
    ((0xAB30, 0xAB6F), VocabularyScript::Latin),
    ((0x0400, 0x052F), VocabularyScript::Cyrillic),
    ((0x2DE0, 0x2DFF), VocabularyScript::Cyrillic),
    ((0xA640, 0xA69F), VocabularyScript::Cyrillic),
    ((0x0370, 0x03FF), VocabularyScript::Greek),
    ((0x1F00, 0x1FFF), VocabularyScript::Greek),
    ((0x0590, 0x05FF), VocabularyScript::Hebrew),
    ((0x0600, 0x06FF), VocabularyScript::Arabic),
    ((0x0750, 0x077F), VocabularyScript::Arabic),
    ((0x08A0, 0x08FF), VocabularyScript::Arabic),
    ((0xFB50, 0xFDFF), VocabularyScript::Arabic),
    ((0xFE70, 0xFEFF), VocabularyScript::Arabic),
    ((0x0900, 0x097F), VocabularyScript::Devanagari),
    ((0x30A1, 0x30FA), VocabularyScript::Katakana),
    ((0x30FC, 0x30FE), VocabularyScript::Katakana),
    ((0xFF66, 0xFF9F), VocabularyScript::Katakana),
    ((0x1100, 0x11FF), VocabularyScript::Hangul),
    ((0x3130, 0x318F), VocabularyScript::Hangul),
];

pub struct VocabularyPhonetics;

impl VocabularyPhonetics {
    pub fn collapsed_key(text: &str) -> String {
        let mut out = String::new();
        let mut prev_word = false;
        for ch in case_key(text).chars() {
            if is_word_scalar(ch) || (prev_word && uchar_props(ch).is_combining_mark()) {
                out.push(ch);
                prev_word = true;
            } else {
                prev_word = false;
            }
        }
        out
    }

    pub fn char_len_grapheme_approx(text: &str) -> usize {
        text.chars()
            .filter(|&c| !uchar_props(c).is_combining_mark())
            .count()
    }

    pub fn ascii_latin_lowercased(text: &str) -> String {
        ascii_latin_lowercased(text)
    }

    pub fn word_phonetic(raw: &str, script: VocabularyScript, fold_east_asian: bool) -> String {
        let mut prepared = raw.to_string();
        if fold_east_asian && script == VocabularyScript::Katakana {
            for (kana, romaji) in KATAKANA_LABIALS {
                prepared = prepared.replace(kana, romaji);
            }
        }
        let latin = Self::ascii_latin_lowercased(&prepared);
        let mut clean: String = latin
            .chars()
            .filter(|&c| c.is_ascii_lowercase() || c.is_ascii_digit())
            .collect();
        for (from, to) in PHONETIC_CLUSTERS {
            clean = clean.replace(from, to);
        }
        let mut mapped: Vec<char> = Vec::with_capacity(clean.len());
        for ch in clean.chars() {
            let norm = Self::map_phonetic_char(ch, fold_east_asian);
            if mapped.last().copied() != Some(norm) {
                mapped.push(norm);
            }
        }
        if script == VocabularyScript::Latin
            && mapped.len() >= 4
            && mapped.last() == Some(&'e')
            && !Self::is_vowel(mapped[mapped.len() - 2])
        {
            mapped.pop();
        }
        mapped.into_iter().collect()
    }

    const fn is_vowel(ch: char) -> bool {
        matches!(ch, 'a' | 'e' | 'i' | 'o' | 'u')
    }

    const fn map_phonetic_char(ch: char, fold_east_asian: bool) -> char {
        match ch {
            '9' => {
                if fold_east_asian {
                    't'
                } else {
                    'c'
                }
            }
            'c' | 'q' => 'k',
            'w' => 'v',
            'y' => 'i',
            'z' => 's',
            'r' if fold_east_asian => 'l',
            'b' if fold_east_asian => 'v',
            _ => ch,
        }
    }

    pub fn consonants(phonetic: &str) -> String {
        let mut out: Vec<char> = Vec::new();
        for ch in phonetic.chars().filter(|&c| !Self::is_vowel(c)) {
            if out.last().copied() != Some(ch) {
                out.push(ch);
            }
        }
        out.into_iter().collect()
    }

    pub fn stem(phonetic: &str) -> String {
        let chars: Vec<char> = phonetic.chars().collect();
        if chars.len() >= 5 && chars.last().is_some_and(|&c| Self::is_vowel(c)) {
            chars[..chars.len() - 1].iter().collect()
        } else {
            phonetic.to_string()
        }
    }

    pub fn has_structured_spelling(term: &str) -> bool {
        term.chars().any(|c| c.is_numeric() || c == '-' || c == '_')
            || term.chars().skip(1).any(char::is_uppercase)
    }

    pub fn is_katakana_word_char(ch: char) -> bool {
        let v = ch as u32;
        (0x30A1..=0x30FA).contains(&v) || (0x30FC..=0x30FE).contains(&v) || (0xFF66..=0xFF9F).contains(&v)
    }

    pub fn script_of_scalar(value: u32) -> Option<VocabularyScript> {
        if (0xAC00..=0xD7AF).contains(&value) {
            return Some(VocabularyScript::Hangul);
        }
        SCRIPT_RANGES
            .iter()
            .find(|((lo, hi), _)| (*lo..=*hi).contains(&value))
            .map(|(_, s)| *s)
    }

    pub fn dominant_script(text: &str) -> VocabularyScript {
        let mut counts: HashMap<VocabularyScript, usize> = HashMap::new();
        for ch in text.chars().filter(|c| c.is_alphabetic()) {
            if let Some(script) = Self::script_of_scalar(ch as u32) {
                *counts.entry(script).or_insert(0) += 1;
            }
        }
        counts
            .into_iter()
            .max_by_key(|(_, count)| *count)
            .map_or(VocabularyScript::Other, |(script, _)| script)
    }

    pub fn edit_distance(lhs: &str, rhs: &str, limit: usize) -> Option<usize> {
        if lhs == rhs {
            return Some(0);
        }
        let left: Vec<char> = lhs.chars().collect();
        let right: Vec<char> = rhs.chars().collect();
        if limit == 0 || left.len().abs_diff(right.len()) > limit {
            return None;
        }
        let mut costs: Vec<usize> = (0..=right.len()).collect();
        for (row, &left_char) in left.iter().enumerate() {
            let mut previous = costs[0];
            costs[0] = row + 1;
            let mut row_min = costs[0];
            for (col, &right_char) in right.iter().enumerate() {
                let saved = costs[col + 1];
                let step = usize::from(left_char != right_char);
                let updated = (costs[col + 1] + 1).min(costs[col] + 1).min(previous + step);
                costs[col + 1] = updated;
                row_min = row_min.min(updated);
                previous = saved;
            }
            if row_min > limit {
                return None;
            }
        }
        if costs[right.len()] <= limit {
            Some(costs[right.len()])
        } else {
            None
        }
    }
}
