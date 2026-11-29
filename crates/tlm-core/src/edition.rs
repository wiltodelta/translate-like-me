use serde::{Deserialize, Serialize};

use crate::shortcut::{CMD_KEY, KeyCombo, OPTION_KEY, is_option_only};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum AppEdition {
    #[serde(rename = "direct")]
    Direct,
    #[serde(rename = "appStore")]
    AppStore,
}

impl AppEdition {
    pub const PRIVACY_URL: &'static str = "https://wiltodelta.com/projects/translate-like-me/privacy/";
    pub const SUPPORT_URL: &'static str = "https://wiltodelta.com/projects/translate-like-me/support/";

    pub const MAS_BUNDLE_ID: &'static str = "com.wiltodelta.translatelikeme.mas";
    pub const MAS_DEV_BUNDLE_ID: &'static str = "com.wiltodelta.translatelikeme.mas.dev";

    pub fn resolve(bundle_id: Option<&str>, argument: Option<&str>, compiled_for_app_store: bool) -> Self {
        if let Some(arg) = argument {
            if arg == "mas" || arg == "appStore" {
                return Self::AppStore;
            }
            if arg == "direct" {
                return Self::Direct;
            }
        }
        if compiled_for_app_store {
            return Self::AppStore;
        }
        if let Some(bid) = bundle_id
            && (bid == Self::MAS_BUNDLE_ID || bid == Self::MAS_DEV_BUNDLE_ID)
        {
            return Self::AppStore;
        }
        Self::Direct
    }

    pub const fn supports_cli_engines(self) -> bool {
        matches!(self, Self::Direct)
    }

    pub const fn supports_self_update(self) -> bool {
        matches!(self, Self::Direct)
    }

    pub const fn requires_own_accessibility(self) -> bool {
        matches!(self, Self::Direct)
    }

    pub const fn shows_direct_insertion_help(self, can_insert_directly: bool) -> bool {
        matches!(self, Self::AppStore) && !can_insert_directly
    }

    pub const fn app_store_default_dictation_shortcut() -> KeyCombo {
        KeyCombo {
            key_code: 40,
            modifiers: (CMD_KEY | OPTION_KEY) as i32,
        }
    }

    pub const fn default_dictation_shortcut(self) -> KeyCombo {
        match self {
            Self::Direct => KeyCombo {
                key_code: 61,
                modifiers: OPTION_KEY as i32,
            },
            Self::AppStore => Self::app_store_default_dictation_shortcut(),
        }
    }

    pub fn active_dictation_shortcut(
        self,
        combo: Option<KeyCombo>,
        can_insert_directly: bool,
    ) -> Option<KeyCombo> {
        let combo = combo?;
        if self == Self::AppStore && is_option_only(combo) && !can_insert_directly {
            return Some(Self::app_store_default_dictation_shortcut());
        }
        Some(combo)
    }
}
