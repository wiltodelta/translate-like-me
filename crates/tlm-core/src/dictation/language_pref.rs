use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};
use tlm_platform::{canonical_and_maximal_tag, english_language_name_for_code};

use crate::languages::LanguagePair;

#[derive(Debug, Clone)]
pub struct DictationLanguagePreference {
    pub codes: HashSet<String>,
    has_unresolved_identifiers: bool,
}

impl DictationLanguagePreference {
    pub const LOG_WEIGHT: f32 = 1.386_294_4; // ln(4)
    pub const SHORT_WHISPER_LOG_WEIGHT: f32 = 2.995_732_3; // ln(20)
    pub const SHORT_QWEN_LOG_WEIGHT: f32 = 4.158_883; // ln(64)
    pub const SHORT_SPEECH_SAMPLES: usize = 18_432;

    pub fn new(identifiers: &[String]) -> Self {
        let parsed: Vec<String> = identifiers
            .iter()
            .filter_map(|id| Self::language_code(id))
            .collect();
        let has_unresolved_identifiers = parsed.len() != identifiers.len();
        Self {
            codes: parsed.into_iter().collect(),
            has_unresolved_identifiers,
        }
    }

    pub fn identifiers(
        pairs: &[LanguagePair],
        fallback_suggestions: impl FnOnce() -> Vec<String>,
    ) -> Vec<String> {
        let configured: Vec<String> = pairs
            .iter()
            .flat_map(|p| [p.first.clone(), p.second.clone()])
            .filter(|s| !s.is_empty())
            .collect();
        if configured.is_empty() {
            fallback_suggestions()
                .into_iter()
                .filter(|s| !s.is_empty())
                .collect()
        } else {
            configured
        }
    }

    pub fn resolved_codes(&self, supported: &HashSet<String>) -> HashSet<String> {
        if self.has_unresolved_identifiers {
            return HashSet::new();
        }
        let mut inventory: Vec<&String> = supported.iter().collect();
        inventory.sort();
        self.codes
            .iter()
            .filter_map(|code| {
                inventory
                    .iter()
                    .find(|item| Self::language_code(item).as_deref() == Some(code.as_str()))
                    .map(|item| (*item).clone())
            })
            .collect()
    }

    pub fn resolved_names(&self, supported: &[String]) -> HashSet<String> {
        if self.has_unresolved_identifiers {
            return HashSet::new();
        }
        let mut inventory: HashMap<String, String> = HashMap::new();
        for name in supported {
            inventory
                .entry(name.to_lowercase())
                .or_insert_with(|| name.clone());
        }
        self.codes
            .iter()
            .filter_map(|code| english_language_name_for_code(code))
            .filter_map(|name| inventory.get(&name.to_lowercase()).cloned())
            .collect()
    }

    pub fn language_code(identifier: &str) -> Option<String> {
        let trimmed = identifier.trim();
        if trimmed.is_empty() {
            return None;
        }
        let info = canonical_and_maximal_tag(trimmed);
        let code = info.language_code.trim();
        if code.is_empty() || !code.chars().all(|c| c.is_ascii_alphabetic()) {
            None
        } else {
            Some(code.to_string())
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DictationLanguagePrefix {
    pub start: Vec<i32>,
    pub preferred: Vec<Vec<i32>>,
    pub no_speech: Vec<i32>,
    pub log_weight: f32,
}

impl DictationLanguagePrefix {
    pub fn new(start: Vec<i32>, preferred: Vec<Vec<i32>>, no_speech: Vec<i32>, log_weight: f32) -> Self {
        Self {
            start,
            preferred,
            no_speech,
            log_weight,
        }
    }

    pub fn no_speech_boost(&self) -> f32 {
        if !self.preferred.is_empty()
            && !self.no_speech.is_empty()
            && self.log_weight > DictationLanguagePreference::LOG_WEIGHT
        {
            self.log_weight - DictationLanguagePreference::LOG_WEIGHT
        } else {
            0.0
        }
    }

    pub fn reach(&self) -> usize {
        let preferred_reach = self.preferred.iter().map(Vec::len).max().unwrap_or(0);
        if self.no_speech_boost() > 0.0 {
            preferred_reach.max(self.no_speech.len())
        } else {
            preferred_reach
        }
    }

    pub fn next_tokens(&self, generated: &[i32]) -> HashSet<i32> {
        if !generated.starts_with(&self.start) || self.preferred.iter().any(|p| p.as_slice() == generated) {
            return HashSet::new();
        }
        self.preferred
            .iter()
            .filter_map(|path| {
                if path.starts_with(generated) && path.len() > generated.len() {
                    Some(path[generated.len()])
                } else {
                    None
                }
            })
            .collect()
    }

    pub fn no_speech_token(&self, generated: &[i32]) -> Option<i32> {
        if self.no_speech_boost() > 0.0
            && generated.starts_with(&self.start)
            && self.no_speech.starts_with(generated)
            && self.no_speech.len() > generated.len()
        {
            Some(self.no_speech[generated.len()])
        } else {
            None
        }
    }
}
