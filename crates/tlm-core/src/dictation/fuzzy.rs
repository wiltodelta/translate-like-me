use serde::{Deserialize, Serialize};
use tlm_platform::uchar_props;

use crate::dictation::fuzzy_tokenizer::{JOINER_CHARS, WordToken, is_single_letter_str, tokenize};
use crate::dictation::phonetics::{VocabularyPhonetics, VocabularyScript};
use crate::dictation::vocabulary::is_word_scalar;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VocabularyFuzzyTerm {
    pub written: String,
    pub collapsed_key: String,
    pub phonetic_key: String,
    pub phonetic_stem: String,
    pub east_asian_consonants: String,
    pub script: VocabularyScript,
    pub word_count: usize,
    pub starts_with_single_letter_word: bool,
    pub ends_with_single_letter_word: bool,
    pub has_structured_spelling: bool,
}

impl VocabularyFuzzyTerm {
    pub fn parse(term: &str) -> Option<Self> {
        let collapsed = VocabularyPhonetics::collapsed_key(term);
        if VocabularyPhonetics::char_len_grapheme_approx(&collapsed) < 4 {
            return None;
        }
        let script = VocabularyPhonetics::dominant_script(term);
        if script == VocabularyScript::Other {
            return None;
        }
        let words = split_term_words(term);
        let phonetic: String = words
            .iter()
            .map(|w| VocabularyPhonetics::word_phonetic(w, script, false))
            .collect();
        if phonetic.chars().count() < 4 {
            return None;
        }
        let east_asian: String = words
            .iter()
            .map(|w| VocabularyPhonetics::word_phonetic(w, script, true))
            .collect();
        let starts_single = words.first().is_some_and(|w| is_single_letter_str(w));
        let ends_single = words.last().is_some_and(|w| is_single_letter_str(w));
        Some(Self {
            written: term.to_string(),
            collapsed_key: collapsed,
            phonetic_stem: VocabularyPhonetics::stem(&phonetic),
            phonetic_key: phonetic,
            east_asian_consonants: VocabularyPhonetics::consonants(&east_asian),
            script,
            word_count: words.len().max(1),
            starts_with_single_letter_word: starts_single,
            ends_with_single_letter_word: ends_single,
            has_structured_spelling: VocabularyPhonetics::has_structured_spelling(term),
        })
    }
}

fn split_term_words(term: &str) -> Vec<&str> {
    let mut words = Vec::new();
    let mut start: Option<usize> = None;
    for (idx, ch) in term.char_indices() {
        let part_of_word = is_word_scalar(ch) || (start.is_some() && uchar_props(ch).is_combining_mark());
        if part_of_word {
            if start.is_none() {
                start = Some(idx);
            }
        } else if let Some(s) = start.take() {
            words.push(&term[s..idx]);
        }
    }
    if let Some(s) = start {
        words.push(&term[s..]);
    }
    words
}

const INFLECTION_CHARS: [char; 9] = ['a', 'e', 'i', 'o', 'u', 'j', 'm', 'v', 'h'];
const HANGUL_PARTICLES: [&str; 15] = [
    "에서", "으로", "을", "를", "이", "가", "은", "는", "에", "로", "와", "과", "도", "의", "만",
];

struct SpanMatch {
    replacement: String,
    end: usize,
    cost: usize,
}

struct SpanFeatures {
    raw_text: String,
    token_count: usize,
    has_joiner_punctuation: bool,
    starts_with_single_letter: bool,
    ends_with_single_letter: bool,
    script: VocabularyScript,
    starts_uppercase: bool,
    is_all_uppercase: bool,
    is_sentence_start: bool,
    collapsed: String,
    phonetic: String,
    east_asian_consonants: String,
}

pub struct DictationVocabularyFuzzy;

impl DictationVocabularyFuzzy {
    pub fn apply(terms: &[VocabularyFuzzyTerm], text: &str, starts_mid_sentence: bool) -> String {
        if terms.is_empty() || text.is_empty() {
            return text.to_string();
        }
        let tokens = tokenize(text, starts_mid_sentence);
        if tokens.is_empty() {
            return text.to_string();
        }
        let max_words = terms.iter().map(|t| t.word_count).max().unwrap_or(1);
        let max_window = (max_words + 1).clamp(3, 4);
        let mut output = String::with_capacity(text.len());
        let mut cursor = 0usize;
        let mut index = 0usize;
        while index < tokens.len() {
            let token_start = tokens[index].range.start;
            if cursor < token_start {
                output.push_str(&text[cursor..token_start]);
            }
            if let Some(matched) = Self::best_match(index, &tokens, text, terms, max_window) {
                output.push_str(&matched.replacement);
                cursor = tokens[matched.end].range.end;
                index = matched.end + 1;
            } else {
                let end = tokens[index].range.end;
                output.push_str(&text[token_start..end]);
                cursor = end;
                index += 1;
            }
        }
        if cursor < text.len() {
            output.push_str(&text[cursor..]);
        }
        output
    }

    fn best_match(
        start: usize,
        tokens: &[WordToken],
        text: &str,
        terms: &[VocabularyFuzzyTerm],
        max_window: usize,
    ) -> Option<SpanMatch> {
        let mut limit = start;
        while limit + 1 < tokens.len() && limit - start + 1 < max_window {
            let gap = &text[tokens[limit].range.end..tokens[limit + 1].range.start];
            if (gap.is_empty() && tokens[limit].script != tokens[limit + 1].script)
                || !gap.chars().all(|c| JOINER_CHARS.contains(&c))
            {
                break;
            }
            limit += 1;
        }
        let mut best: Option<SpanMatch> = None;
        for end in (start..=limit).rev() {
            let Some(candidate) = Self::match_window(start, end, tokens, text, terms) else {
                continue;
            };
            if candidate.cost == 0 {
                return Some(candidate);
            }
            if best.as_ref().is_none_or(|b| candidate.cost < b.cost) {
                best = Some(candidate);
            }
        }
        best
    }

    fn match_window(
        start: usize,
        end: usize,
        tokens: &[WordToken],
        text: &str,
        terms: &[VocabularyFuzzyTerm],
    ) -> Option<SpanMatch> {
        let base = Self::build_features(start, end, tokens, text);
        if let Some((cost, term)) = Self::closest_term(&base, terms.iter()) {
            return Some(SpanMatch {
                replacement: term.written.clone(),
                end,
                cost,
            });
        }
        if tokens[end].script != VocabularyScript::Hangul {
            return None;
        }
        let last_str = &text[tokens[end].range.clone()];
        let (stem, particle) = Self::strip_hangul_particle(last_str)?;
        let stemmed = Self::build_stemmed_hangul_features(start, end, stem, tokens, text);
        let foreign = terms.iter().filter(|t| t.script != VocabularyScript::Hangul);
        Self::closest_term(&stemmed, foreign).map(|(cost, term)| SpanMatch {
            replacement: format!("{}{particle}", term.written),
            end,
            cost,
        })
    }

    /// The cheapest match, never merely the first: a listed spelling must not turn into a listed
    /// near-homophone. Equal costs prefer the identical spelling, then the vocabulary's order.
    fn closest_term<'a>(
        span: &SpanFeatures,
        terms: impl Iterator<Item = &'a VocabularyFuzzyTerm>,
    ) -> Option<(usize, &'a VocabularyFuzzyTerm)> {
        terms
            .filter_map(|term| Self::match_cost(span, term).map(|cost| (cost, term)))
            .min_by_key(|(cost, term)| {
                (
                    *cost,
                    span.raw_text != term.written,
                    span.collapsed != term.collapsed_key,
                )
            })
    }

    fn build_features(start: usize, end: usize, tokens: &[WordToken], text: &str) -> SpanFeatures {
        let slice = text[tokens[start].range.start..tokens[end].range.end].to_string();
        let (collapsed, phonetic, east_asian) = if start == end {
            let single = &tokens[start];
            (
                single.collapsed.clone(),
                single.phonetic.clone(),
                VocabularyPhonetics::consonants(&single.east_asian_phonetic),
            )
        } else {
            let window = &tokens[start..=end];
            let ea_joined: String = window.iter().map(|t| t.east_asian_phonetic.as_str()).collect();
            (
                window.iter().map(|t| t.collapsed.as_str()).collect(),
                window.iter().map(|t| t.phonetic.as_str()).collect(),
                VocabularyPhonetics::consonants(&ea_joined),
            )
        };
        Self::make_features(slice, start, end, tokens, text, collapsed, phonetic, east_asian)
    }

    fn build_stemmed_hangul_features(
        start: usize,
        end: usize,
        stem: &str,
        tokens: &[WordToken],
        text: &str,
    ) -> SpanFeatures {
        let prefix = &tokens[start..end];
        let stem_phonetic = VocabularyPhonetics::word_phonetic(stem, VocabularyScript::Hangul, false);
        let stem_ea = VocabularyPhonetics::word_phonetic(stem, VocabularyScript::Hangul, true);
        let stem_collapsed = VocabularyPhonetics::collapsed_key(stem);
        let collapsed: String = prefix
            .iter()
            .map(|t| t.collapsed.as_str())
            .chain(std::iter::once(stem_collapsed.as_str()))
            .collect();
        let phonetic: String = prefix
            .iter()
            .map(|t| t.phonetic.as_str())
            .chain(std::iter::once(stem_phonetic.as_str()))
            .collect();
        let ea_joined: String = prefix
            .iter()
            .map(|t| t.east_asian_phonetic.as_str())
            .chain(std::iter::once(stem_ea.as_str()))
            .collect();
        let raw = format!(
            "{}{stem}",
            &text[tokens[start].range.start..tokens[end].range.start]
        );
        Self::make_features(
            raw,
            start,
            end,
            tokens,
            text,
            collapsed,
            phonetic,
            VocabularyPhonetics::consonants(&ea_joined),
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn make_features(
        raw: String,
        start: usize,
        end: usize,
        tokens: &[WordToken],
        text: &str,
        collapsed: String,
        phonetic: String,
        east_asian_consonants: String,
    ) -> SpanFeatures {
        let mut has_joiner = false;
        for idx in start..end {
            let gap = &text[tokens[idx].range.end..tokens[idx + 1].range.start];
            if gap.chars().any(|c| !c.is_whitespace()) {
                has_joiner = true;
                break;
            }
        }
        let starts_uppercase = raw.chars().next().is_some_and(char::is_uppercase);
        let is_all_uppercase = is_all_uppercase(&raw);
        SpanFeatures {
            raw_text: raw,
            token_count: end - start + 1,
            has_joiner_punctuation: has_joiner,
            starts_with_single_letter: tokens[start].is_single_letter,
            ends_with_single_letter: tokens[end].is_single_letter,
            script: tokens[start].script,
            starts_uppercase,
            is_all_uppercase,
            is_sentence_start: tokens[start].is_sentence_start,
            collapsed,
            phonetic,
            east_asian_consonants,
        }
    }

    fn match_cost(span: &SpanFeatures, term: &VocabularyFuzzyTerm) -> Option<usize> {
        if span.token_count >= 2 {
            if span.starts_with_single_letter && !term.starts_with_single_letter_word {
                return None;
            }
            if span.ends_with_single_letter && !term.ends_with_single_letter_word {
                return None;
            }
        }
        if span.raw_text == term.written || Self::matches_collapsed(span, term) {
            return Some(0);
        }
        if span.script == term.script {
            Self::same_script_phonetic_cost(span, term)
        } else {
            Self::cross_script_cost(span, term)
        }
    }

    fn matches_collapsed(span: &SpanFeatures, term: &VocabularyFuzzyTerm) -> bool {
        if span.collapsed != term.collapsed_key {
            return false;
        }
        let len = VocabularyPhonetics::char_len_grapheme_approx(&term.collapsed_key);
        if span.token_count >= 2 || span.has_joiner_punctuation {
            return len >= 5;
        }
        term.has_structured_spelling
            || span.is_all_uppercase
            || len >= 8
            || (span.starts_uppercase && !span.is_sentence_start)
    }

    fn same_script_phonetic_cost(span: &SpanFeatures, term: &VocabularyFuzzyTerm) -> Option<usize> {
        let span_len = span.phonetic.chars().count();
        let term_len = term.phonetic_key.chars().count();
        if span.script.is_syllabic_or_abjad()
            || span.phonetic.chars().next()? != term.phonetic_key.chars().next()?
            || span_len.abs_diff(term_len) > 1
        {
            return None;
        }
        if term_len >= 8 {
            return VocabularyPhonetics::edit_distance(&span.phonetic, &term.phonetic_key, 1);
        }
        if term.word_count >= 2 && term_len >= 6 {
            return (span.phonetic == term.phonetic_key).then_some(0);
        }
        if term_len >= 5 && span.token_count == 1 && span.starts_uppercase && !span.is_sentence_start {
            return VocabularyPhonetics::edit_distance(&span.phonetic, &term.phonetic_key, 1);
        }
        None
    }

    fn cross_script_cost(span: &SpanFeatures, term: &VocabularyFuzzyTerm) -> Option<usize> {
        let term_len = term.phonetic_key.chars().count();
        if span.script == VocabularyScript::Other || term_len < 5 {
            return None;
        }
        if span.script.is_syllabic_or_abjad() || term.script.is_syllabic_or_abjad() {
            let term_ea_len = term.east_asian_consonants.chars().count();
            if term_ea_len < 4
                || span.east_asian_consonants.chars().next()? != term.east_asian_consonants.chars().next()?
            {
                return None;
            }
            let limit = usize::from(term_ea_len >= 6);
            return VocabularyPhonetics::edit_distance(
                &span.east_asian_consonants,
                &term.east_asian_consonants,
                limit,
            );
        }
        if span.phonetic.chars().next()? != term.phonetic_key.chars().next()? {
            return None;
        }
        let span_len = span.phonetic.chars().count();
        let limit = if term_len >= 8 { 2 } else { 0 };
        if span_len.abs_diff(term_len) <= 1
            && let Some(dist) = VocabularyPhonetics::edit_distance(&span.phonetic, &term.phonetic_key, limit)
        {
            return Some(dist);
        }
        let stem_len = term.phonetic_stem.chars().count();
        if span.token_count != 1 || stem_len < 4 || !span.phonetic.starts_with(&term.phonetic_stem) {
            return None;
        }
        let suffix = &span.phonetic[term.phonetic_stem.len()..];
        let suffix_len = suffix.chars().count();
        ((1..=3).contains(&suffix_len) && suffix.chars().all(|c| INFLECTION_CHARS.contains(&c))).then_some(1)
    }

    fn strip_hangul_particle(last_token: &str) -> Option<(&str, &'static str)> {
        for &particle in &HANGUL_PARTICLES {
            if let Some(stem) = last_token.strip_suffix(particle)
                && !stem.is_empty()
            {
                return Some((stem, particle));
            }
        }
        None
    }
}

fn is_all_uppercase(text: &str) -> bool {
    let mut letter_count = 0usize;
    for ch in text.chars().filter(|c| c.is_alphabetic()) {
        if !ch.is_uppercase() {
            return false;
        }
        letter_count += 1;
    }
    letter_count >= 2
}
