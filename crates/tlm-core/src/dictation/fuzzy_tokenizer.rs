use std::ops::Range;

use tlm_platform::uchar_props;

use crate::dictation::context::DictationTextSpacing;
use crate::dictation::insertion::DictationInsertion;
use crate::dictation::phonetics::{VocabularyPhonetics, VocabularyScript};
use crate::dictation::vocabulary::requires_word_boundary;

pub(crate) const JOINER_CHARS: [char; 9] = [' ', '\t', '-', '–', '—', '‑', '_', '・', '·'];

pub(crate) struct WordToken {
    pub range: Range<usize>,
    pub script: VocabularyScript,
    pub is_sentence_start: bool,
    pub is_single_letter: bool,
    pub collapsed: String,
    pub phonetic: String,
    pub east_asian_phonetic: String,
}

pub(crate) fn is_single_letter_str(s: &str) -> bool {
    let mut base_letters = 0usize;
    for ch in s.chars() {
        if uchar_props(ch).is_combining_mark() {
            continue;
        }
        if !ch.is_alphabetic() {
            return false;
        }
        base_letters += 1;
        if base_letters > 1 {
            return false;
        }
    }
    base_letters == 1
}

pub(crate) fn tokenize(text: &str, starts_mid_sentence: bool) -> Vec<WordToken> {
    let mut tokens = Vec::new();
    let mut cursor = 0usize;
    let mut at_sentence_start = !starts_mid_sentence;
    while cursor < text.len() {
        let ch = text[cursor..].chars().next().unwrap();
        if VocabularyPhonetics::is_katakana_word_char(ch) {
            let start = cursor;
            while cursor < text.len() {
                let c = text[cursor..].chars().next().unwrap();
                if VocabularyPhonetics::is_katakana_word_char(c) || uchar_props(c).is_combining_mark() {
                    cursor += c.len_utf8();
                } else {
                    break;
                }
            }
            tokens.push(make_token(
                start..cursor,
                text,
                VocabularyScript::Katakana,
                at_sentence_start,
            ));
            at_sentence_start = false;
        } else if requires_word_boundary(ch) {
            let start = cursor;
            while cursor < text.len() {
                let c = text[cursor..].chars().next().unwrap();
                if requires_word_boundary(c) || uchar_props(c).is_combining_mark() {
                    cursor += c.len_utf8();
                } else {
                    break;
                }
            }
            let script = VocabularyPhonetics::dominant_script(&text[start..cursor]);
            tokens.push(make_token(start..cursor, text, script, at_sentence_start));
            at_sentence_start = false;
        } else {
            if matches!(ch, '\n' | '\r') || DictationInsertion::is_sentence_ending(ch) {
                at_sentence_start = true;
            } else if !ch.is_whitespace()
                && !JOINER_CHARS.contains(&ch)
                && DictationTextSpacing::is_script_without_word_spaces(ch)
            {
                at_sentence_start = false;
            }
            cursor += ch.len_utf8();
        }
    }
    tokens
}

fn make_token(
    range: Range<usize>,
    text: &str,
    script: VocabularyScript,
    is_sentence_start: bool,
) -> WordToken {
    let word = &text[range.clone()];
    WordToken {
        range,
        script,
        is_sentence_start,
        is_single_letter: is_single_letter_str(word),
        collapsed: VocabularyPhonetics::collapsed_key(word),
        phonetic: VocabularyPhonetics::word_phonetic(word, script, false),
        east_asian_phonetic: VocabularyPhonetics::word_phonetic(word, script, true),
    }
}
