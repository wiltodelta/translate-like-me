use std::collections::HashSet;

use tlm_platform::{anchored_match_utf8_len, nl_dominant_language, nl_leading_lexical_tag, uchar_props};

use crate::dictation::context::{DictationInsertionContext, DictationTextSpacing};
use crate::dictation::language_pref::DictationLanguagePreference;
use crate::dictation::phonetics::{VocabularyPhonetics, VocabularyScript};
use crate::dictation::vocabulary::{
    DictationVocabulary, base_last_char, first_cluster_end_index, is_word_scalar, turkic_lowercase,
};

const AUTO_PERIODS: [char; 5] = ['.', '。', '۔', '।', '։'];
const CONTINUATION_PUNCTUATION: [char; 9] = [',', ';', '،', '؛', '，', '、', '՝', '/', '&'];
const NON_SPACE_AFTER_PREFIXES: [char; 25] = [
    '(', '[', '{', '<', '"', '\'', '«', '“', '‘', '/', '\\', '-', '–', '—', '@', '#', '$', '€', '£', '¥',
    '₹', '₽', '¿', '¡', '‑',
];
const NON_SPACE_BEFORE_SUFFIXES: [char; 33] = [
    ')', ']', '}', '>', ',', ';', ':', '.', '!', '?', '…', '/', '\\', '-', '–', '—', '，', '、', '।', '۔',
    '؟', '؛', '：', '。', '！', '？', '）', '】', '」', '』', '»', '”', '’',
];

const LOWERCASE_LATIN_I_LANGUAGES: [&str; 14] = [
    "pl", "cs", "sk", "hr", "sl", "bs", "sr", "it", "ro", "ca", "sq", "vi", "tr", "az",
];

const NAME_AWARE_LANGUAGES: [&str; 6] = ["en", "fr", "es", "it", "pt", "de"];

// NLTagger tags these as plain nouns or adjectives. Words that are also ordinary English
// ("may", "march", "polish") are left out.
const ENGLISH_CAPITALIZED_WORDS: [&str; 37] = [
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
    "Sunday",
    "January",
    "February",
    "April",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
    "English",
    "Russian",
    "German",
    "French",
    "Spanish",
    "Italian",
    "Portuguese",
    "Chinese",
    "Japanese",
    "Korean",
    "Ukrainian",
    "Turkish",
    "Arabic",
    "Dutch",
    "Hindi",
    "Greek",
    "Hebrew",
    "American",
    "British",
    "European",
];

const GERMAN_LOWERCASE_CLASSES: [&str; 10] = [
    "Verb",
    "Adverb",
    "Adjective",
    "Pronoun",
    "Conjunction",
    "Preposition",
    "Determiner",
    "Particle",
    "Interjection",
    "Number",
];

const GERMAN_COMMON_LOWERCASE: [&str; 100] = [
    "und",
    "oder",
    "aber",
    "denn",
    "weil",
    "dass",
    "wenn",
    "ob",
    "wie",
    "wo",
    "was",
    "wer",
    "wir",
    "ihr",
    "sie",
    "er",
    "es",
    "ich",
    "du",
    "man",
    "mir",
    "dir",
    "ihm",
    "uns",
    "euch",
    "mein",
    "dein",
    "sein",
    "unser",
    "euer",
    "dies",
    "diese",
    "dieser",
    "dieses",
    "jede",
    "jeder",
    "kein",
    "keine",
    "nicht",
    "auch",
    "noch",
    "schon",
    "heute",
    "morgen",
    "gestern",
    "jetzt",
    "hier",
    "dort",
    "immer",
    "wieder",
    "sehr",
    "ganz",
    "fast",
    "nur",
    "bitte",
    "danke",
    "ja",
    "nein",
    "schnell",
    "langsam",
    "gut",
    "gern",
    "gerne",
    "vielleicht",
    "bereits",
    "sofort",
    "danach",
    "dabei",
    "damit",
    "dafür",
    "darauf",
    "daran",
    "mit",
    "ohne",
    "für",
    "gegen",
    "durch",
    "über",
    "unter",
    "vor",
    "nach",
    "bei",
    "seit",
    "von",
    "zu",
    "aus",
    "in",
    "an",
    "auf",
    "um",
    "ist",
    "sind",
    "war",
    "waren",
    "wird",
    "werden",
    "hat",
    "haben",
    "kann",
    "muss",
];

pub struct DictationInsertion;

impl DictationInsertion {
    pub fn format(
        text: &str,
        context: &DictationInsertionContext,
        vocabulary: &DictationVocabulary,
        language_identifiers: &[String],
    ) -> String {
        Self::format_with_tagger(
            text,
            context,
            vocabulary,
            language_identifiers,
            nl_leading_lexical_tag,
        )
    }

    pub fn format_with_tagger(
        text: &str,
        context: &DictationInsertionContext,
        vocabulary: &DictationVocabulary,
        language_identifiers: &[String],
        lexical_tag: impl Fn(&str, &str) -> Option<String>,
    ) -> String {
        if text.is_empty() {
            return String::new();
        }
        let continuing = Self::continues_sentence(context);
        let mut adjusted = if continuing {
            Self::lowercase_leading_word_if_safe(text, vocabulary, language_identifiers, lexical_tag)
        } else {
            text.to_string()
        };
        adjusted = Self::strip_auto_period_if_mid_line(&adjusted, context, continuing);
        if let (Some(before_caret), Some(first)) = (context.before_caret(), adjusted.chars().next())
            && Self::needs_leading_space(before_caret, first)
        {
            adjusted.insert(0, ' ');
        }
        if let (Some(after_caret), Some(last)) = (context.after_caret(), base_last_char(&adjusted))
            && Self::needs_leading_space(last, after_caret)
        {
            adjusted.push(' ');
        }
        adjusted
    }

    pub fn continues_sentence(context: &DictationInsertionContext) -> bool {
        let Some((line_prefix, line_starts_here)) = Self::line_prefix(context) else {
            return false;
        };
        if line_prefix.is_empty() {
            return false;
        }
        let trimmed = line_prefix.trim_end_matches(char::is_whitespace);
        let Some(previous) = base_last_char(trimmed) else {
            return false;
        };
        if line_starts_here && Self::is_list_or_heading_marker(trimmed) {
            return false;
        }
        let props = uchar_props(previous);
        if props.is_quotation_mark() || Self::is_sentence_ending(previous) {
            return false;
        }
        if is_word_scalar(previous) {
            return true;
        }
        if CONTINUATION_PUNCTUATION.contains(&previous) || props.is_dash() {
            return true;
        }
        props.is_open_punctuation() || props.is_close_punctuation()
    }

    pub fn needs_leading_space(previous: char, next: char) -> bool {
        if previous.is_whitespace()
            || Self::is_attached_prefix(previous)
            || DictationTextSpacing::is_script_without_word_spaces(previous)
            || DictationTextSpacing::is_script_without_word_spaces(next)
        {
            return false;
        }
        if is_word_scalar(next) {
            return true;
        }
        let next_props = uchar_props(next);
        matches!(next, '¿' | '¡') || next_props.is_open_punctuation() || next_props.is_initial_punctuation()
    }

    fn strip_auto_period_if_mid_line(
        text: &str,
        context: &DictationInsertionContext,
        is_continuation: bool,
    ) -> String {
        let Some(after_slice) = context.after_slice.as_deref().filter(|s| !s.is_empty()) else {
            return text.to_string();
        };
        let Some(last) = text.chars().next_back() else {
            return text.to_string();
        };
        if !AUTO_PERIODS.contains(&last) {
            return text.to_string();
        };
        let after_on_line: String = after_slice
            .chars()
            .take_while(|&c| !matches!(c, '\n' | '\r'))
            .collect();
        let trimmed_after = after_on_line.trim_start_matches(char::is_whitespace);
        let Some(next) = trimmed_after.chars().next() else {
            return text.to_string();
        };
        let stem = &text[..text.len() - last.len_utf8()];
        if stem.is_empty() || stem.chars().any(Self::is_sentence_ending) {
            return text.to_string();
        }
        let should_strip = NON_SPACE_BEFORE_SUFFIXES.contains(&next)
            || uchar_props(next).is_close_punctuation()
            || is_continuation
            || (Self::has_empty_line_prefix(context) && next.is_lowercase());
        if should_strip {
            stem.to_string()
        } else {
            text.to_string()
        }
    }

    fn line_prefix(context: &DictationInsertionContext) -> Option<(&str, bool)> {
        let before = context.before_slice.as_deref()?;
        if let Some(nl_pos) = before.rfind(['\n', '\r']) {
            let nl_char = before[nl_pos..].chars().next().unwrap();
            Some((&before[nl_pos + nl_char.len_utf8()..], true))
        } else {
            Some((before, context.has_complete_line_prefix))
        }
    }

    fn has_empty_line_prefix(context: &DictationInsertionContext) -> bool {
        let Some((prefix, is_complete)) = Self::line_prefix(context) else {
            return false;
        };
        is_complete && prefix.chars().all(char::is_whitespace)
    }

    fn lowercase_leading_word_if_safe(
        text: &str,
        vocabulary: &DictationVocabulary,
        language_identifiers: &[String],
        lexical_tag: impl Fn(&str, &str) -> Option<String>,
    ) -> String {
        let Some(first) = text.chars().next() else {
            return text.to_string();
        };
        if !first.is_alphabetic() || !first.is_uppercase() {
            return text.to_string();
        }
        let mut token_end = 0usize;
        for (idx, ch) in text.char_indices() {
            if ch.is_alphabetic()
                || ch.is_numeric()
                || uchar_props(ch).is_combining_mark()
                || matches!(ch, '-' | '\'' | '’' | '_')
            {
                token_end = idx + ch.len_utf8();
            } else {
                break;
            }
        }
        let token = &text[..token_end];
        if token.starts_with("I'") || token.starts_with("I’") {
            return text.to_string();
        }
        let first_cluster_end = first_cluster_end_index(token);
        let rest = &token[first_cluster_end..];
        if token.chars().any(char::is_numeric)
            || rest.chars().any(char::is_uppercase)
            || Self::matches_capitalized_vocabulary(text, vocabulary)
        {
            return text.to_string();
        }
        let first_cluster = &text[..first_cluster_end];
        if first != 'İ' && VocabularyPhonetics::dominant_script(first_cluster) != VocabularyScript::Latin {
            return format!("{}{}", first_cluster.to_lowercase(), &text[first_cluster_end..]);
        }

        let configured_codes = DictationLanguagePreference::new(language_identifiers).codes;
        let hint_vec: Vec<String> = configured_codes.iter().cloned().collect();
        let language = nl_dominant_language(text, &hint_vec);
        if Self::should_preserve_latin_i(token, language.as_deref(), &configured_codes) {
            return text.to_string();
        }
        if Self::should_preserve_by_lexical_tag(text, token, language.as_deref(), &lexical_tag) {
            return text.to_string();
        }
        let use_turkic = first == 'İ'
            || matches!(language.as_deref(), Some("tr" | "az"))
            || (language.is_none() && (configured_codes.contains("tr") || configured_codes.contains("az")));
        let lowered_head = if use_turkic {
            turkic_lowercase(first_cluster)
        } else {
            first_cluster.to_lowercase()
        };
        format!("{lowered_head}{}", &text[first_cluster_end..])
    }

    fn matches_capitalized_vocabulary(text: &str, vocabulary: &DictationVocabulary) -> bool {
        for term in &vocabulary.terms {
            if !term.chars().next().is_some_and(char::is_uppercase) {
                continue;
            }
            let Some(matched_len) = anchored_match_utf8_len(text, term, true, false) else {
                continue;
            };
            if matched_len == text.len() || !text[matched_len..].chars().next().is_some_and(is_word_scalar) {
                return true;
            }
        }
        false
    }

    fn should_preserve_latin_i(
        token: &str,
        language: Option<&str>,
        configured_codes: &HashSet<String>,
    ) -> bool {
        if token != "I" {
            return false;
        }
        if let Some(code) = language
            && LOWERCASE_LATIN_I_LANGUAGES.contains(&code)
        {
            return false;
        }
        !(!configured_codes.is_empty()
            && !configured_codes.contains("en")
            && LOWERCASE_LATIN_I_LANGUAGES
                .iter()
                .any(|c| configured_codes.contains(*c)))
    }

    fn should_preserve_by_lexical_tag(
        text: &str,
        token: &str,
        language: Option<&str>,
        lexical_tag: &impl Fn(&str, &str) -> Option<String>,
    ) -> bool {
        let Some(lang) = language.filter(|l| NAME_AWARE_LANGUAGES.contains(l)) else {
            return false;
        };
        if lang == "de" {
            let lower = token.to_lowercase();
            if GERMAN_COMMON_LOWERCASE.contains(&lower.as_str()) {
                return false;
            }
            let Some(tag) = lexical_tag(text, lang).filter(|t| t != "OtherWord") else {
                return true;
            };
            return !GERMAN_LOWERCASE_CLASSES.contains(&tag.as_str());
        }
        if lang == "en" && ENGLISH_CAPITALIZED_WORDS.contains(&token) {
            return true;
        }
        matches!(
            lexical_tag(text, lang).as_deref(),
            Some("PersonalName" | "PlaceName" | "OrganizationName")
        )
    }

    pub fn is_list_or_heading_marker(line: &str) -> bool {
        let stripped = line.trim_start_matches(char::is_whitespace);
        if stripped.is_empty() {
            return false;
        }
        if stripped.chars().all(|c| c == '#' || c == '>') {
            return true;
        }
        let mut chars = stripped.chars();
        let first = chars.next().unwrap();
        if chars.next().is_none() && matches!(first, '-' | '–' | '—' | '*' | '+' | '•') {
            return true;
        }
        if let Some(last) = stripped.chars().next_back()
            && matches!(last, ')' | '.')
        {
            let digits = &stripped[..stripped.len() - last.len_utf8()];
            if !digits.is_empty() && digits.chars().all(char::is_numeric) {
                return true;
            }
        }
        false
    }

    fn is_attached_prefix(ch: char) -> bool {
        if NON_SPACE_AFTER_PREFIXES.contains(&ch) {
            return true;
        }
        let props = uchar_props(ch);
        props.is_open_punctuation() || props.is_initial_punctuation()
    }

    pub fn is_sentence_ending(ch: char) -> bool {
        matches!(ch, '…' | '¿' | '¡' | '՜') || uchar_props(ch).is_sentence_terminal()
    }
}
