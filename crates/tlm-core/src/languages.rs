use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};
use tlm_platform::{
    PlatformLanguageEntry, available_system_languages, canonical_and_maximal_tag,
    interface_locale_identifier, keyboard_languages, localized_language_display_name, preferred_languages,
};
use uuid::Uuid;

use crate::shortcut::{CMD_KEY, KeyCombo, OPTION_KEY};

pub type Language = PlatformLanguageEntry;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LanguagePair {
    #[serde(default = "Uuid::new_v4")]
    pub id: Uuid,
    pub first: String,
    pub second: String,
    #[serde(default)]
    pub shortcut: Option<KeyCombo>,
    #[serde(default)]
    pub style: String,
}

impl LanguagePair {
    pub fn new(first: impl Into<String>, second: impl Into<String>, shortcut: Option<KeyCombo>) -> Self {
        Self {
            id: Uuid::new_v4(),
            first: first.into(),
            second: second.into(),
            shortcut,
            style: String::new(),
        }
    }

    pub fn is_complete(&self) -> bool {
        !self.first.is_empty() && !self.second.is_empty() && !self.first.eq_ignore_ascii_case(&self.second)
    }

    pub fn trimmed_style(&self) -> &str {
        self.style.trim()
    }

    pub fn title(&self) -> String {
        let left = Languages::display_name(&self.first);
        let right = if self.is_complete() {
            Languages::display_name(&self.second)
        } else {
            "…".to_string()
        };
        format!("{left} ↔ {right}")
    }
}

struct LanguageCatalog {
    all: Vec<Language>,
    by_lower: HashMap<String, Language>,
}

static CATALOG: OnceLock<LanguageCatalog> = OnceLock::new();

fn catalog() -> &'static LanguageCatalog {
    CATALOG.get_or_init(|| {
        let ui_loc = interface_locale_identifier();
        let all = available_system_languages(&ui_loc);
        let by_lower = all.iter().map(|l| (l.code.to_lowercase(), l.clone())).collect();
        LanguageCatalog { all, by_lower }
    })
}

pub struct Languages;

impl Languages {
    pub const MAX_PAIRS: usize = 3;

    pub const fn default_shortcut() -> KeyCombo {
        KeyCombo {
            key_code: 3,
            modifiers: (CMD_KEY | OPTION_KEY) as i32,
        }
    }

    pub fn all() -> &'static [Language] {
        &catalog().all
    }

    pub fn normalized(code: &str) -> String {
        match code {
            "zh" => "zh-Hans".to_string(),
            "pt" => "pt-BR".to_string(),
            other => other.to_string(),
        }
    }

    pub fn name(code: &str) -> String {
        catalog()
            .by_lower
            .get(&code.to_lowercase())
            .map(|l| l.name.clone())
            .unwrap_or_else(|| code.to_string())
    }

    pub fn display_name(code: &str) -> String {
        catalog()
            .by_lower
            .get(&code.to_lowercase())
            .map(|l| l.display_name.clone())
            .unwrap_or_else(|| code.to_string())
    }

    pub fn display_name_in_locale(code: &str, locale_id: &str) -> String {
        localized_language_display_name(code, locale_id)
    }

    pub fn code_for_preferred(identifier: &str) -> Option<String> {
        let tag = identifier.replace('_', "-");
        if let Some(direct) = Self::longest_listed_prefix(&tag, false) {
            return Some(direct);
        }
        let info = canonical_and_maximal_tag(&tag);
        if info.canonical != tag
            && let Some(can) = Self::longest_listed_prefix(&info.canonical, false)
        {
            return Some(can);
        }
        Self::longest_listed_prefix(&info.maximal, false)
            .or_else(|| Self::longest_listed_prefix(&info.canonical, true))
    }

    fn longest_listed_prefix(tag: &str, use_legacy_defaults: bool) -> Option<String> {
        let parts: Vec<&str> = tag
            .split('-')
            .filter(|s| !s.is_empty())
            .map(|p| if p == "Aran" { "Arab" } else { p })
            .collect();
        for count in (1..=parts.len()).rev() {
            let joined = parts[..count].join("-");
            let candidate = if use_legacy_defaults {
                Self::normalized(&joined)
            } else {
                joined
            };
            if let Some(hit) = catalog().by_lower.get(&candidate.to_lowercase()) {
                return Some(hit.code.clone());
            }
        }
        None
    }

    pub fn suggestions(preferred: &[String], keyboards: &[String]) -> Vec<String> {
        let mut seen = Vec::new();
        for ident in preferred.iter().chain(keyboards.iter()) {
            if let Some(code) = Self::code_for_preferred(ident)
                && !seen.contains(&code)
            {
                seen.push(code);
            }
        }
        seen
    }

    pub fn system_suggestions() -> Vec<String> {
        Self::suggestions(&preferred_languages(), &keyboard_languages())
    }

    pub fn new_pair(existing: &[LanguagePair], suggestions: &[String]) -> LanguagePair {
        let first = existing
            .first()
            .map(|p| p.first.clone())
            .or_else(|| suggestions.first().cloned())
            .unwrap_or_else(|| "en".to_string());
        let taken: HashSet<&str> = existing
            .iter()
            .filter(|p| p.first == first || p.second == first)
            .flat_map(|p| [p.first.as_str(), p.second.as_str()])
            .collect();
        let second = suggestions
            .iter()
            .find(|c| c.as_str() != first && !taken.contains(c.as_str()))
            .cloned()
            .unwrap_or_default();
        LanguagePair {
            id: Uuid::new_v4(),
            first,
            second,
            shortcut: if existing.is_empty() {
                Some(Self::default_shortcut())
            } else {
                None
            },
            style: String::new(),
        }
    }

    pub fn setting(mut pair: LanguagePair, is_first: bool, code: &str) -> LanguagePair {
        if code.is_empty() {
            return pair;
        }
        if is_first {
            if code == pair.second {
                pair.second = pair.first.clone();
            }
            pair.first = code.to_string();
        } else {
            if code == pair.first && pair.second.is_empty() {
                return pair;
            }
            if code == pair.first {
                pair.first = pair.second.clone();
            }
            pair.second = code.to_string();
        }
        pair
    }
}
