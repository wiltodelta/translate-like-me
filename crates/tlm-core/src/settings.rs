use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use tlm_platform::{MicrophoneDevice, PreferencesStore, remove_legacy_keychain_keys};

use crate::edition::AppEdition;
use crate::languages::{LanguagePair, Languages};
use crate::models::{DictationModel, LocalModel};
use crate::rewrite::RewritePreset;
use crate::shortcut::{KeyCombo, SHIFT_KEY, is_option_only};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Provider {
    Anthropic,
    Openai,
    Grok,
    Antigravity,
    Local,
}

impl Provider {
    pub const ALL: [Self; 5] = [
        Self::Anthropic,
        Self::Openai,
        Self::Grok,
        Self::Antigravity,
        Self::Local,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Anthropic => "anthropic",
            Self::Openai => "openai",
            Self::Grok => "grok",
            Self::Antigravity => "antigravity",
            Self::Local => "local",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "anthropic" => Some(Self::Anthropic),
            "openai" => Some(Self::Openai),
            "grok" => Some(Self::Grok),
            "antigravity" => Some(Self::Antigravity),
            "local" => Some(Self::Local),
            _ => None,
        }
    }

    pub const fn product_name(self) -> &'static str {
        match self {
            Self::Anthropic => "Claude Code",
            Self::Openai => "Codex",
            Self::Grok => "Grok Build",
            Self::Antigravity => "Antigravity",
            Self::Local => "Local model",
        }
    }

    pub const fn uses_cli(self) -> bool {
        !matches!(self, Self::Local)
    }

    pub const fn cli_binary_name(self) -> &'static str {
        match self {
            Self::Anthropic => "claude",
            Self::Openai => "codex",
            Self::Grok => "grok",
            Self::Antigravity => "agy",
            Self::Local => "",
        }
    }

    pub const fn login_command(self) -> &'static str {
        match self {
            Self::Anthropic => "claude auth login",
            Self::Openai => "codex login",
            Self::Grok => "grok login",
            Self::Antigravity => "agy",
            Self::Local => "",
        }
    }

    pub const fn probe_reports_models(self) -> bool {
        matches!(self, Self::Grok | Self::Antigravity)
    }

    pub fn status_arguments(self) -> Vec<String> {
        match self {
            Self::Anthropic => vec!["auth".into(), "status".into()],
            Self::Openai => vec!["login".into(), "status".into()],
            Self::Grok | Self::Antigravity => vec!["models".into()],
            Self::Local => Vec::new(),
        }
    }

    pub fn cli_environment(self) -> HashMap<String, String> {
        if self != Self::Grok {
            return HashMap::new();
        }
        let mut env = HashMap::new();
        env.insert("GROK_MEMORY".into(), "0".into());
        env.insert("GROK_WORKFLOWS".into(), "0".into());
        env.insert("GROK_DISABLE_AUTOUPDATER".into(), "1".into());
        for vendor in ["CLAUDE", "CURSOR"] {
            for cell in ["AGENTS", "HOOKS", "MCPS", "RULES", "SKILLS"] {
                env.insert(format!("GROK_{vendor}_{cell}_ENABLED"), "false".into());
            }
        }
        env
    }

    pub fn is_signed_in(self, status_output: &str, exit_code: i32) -> bool {
        let lowered = status_output.to_lowercase();
        match self {
            Self::Anthropic => lowered.replace(' ', "").contains("\"loggedin\":true"),
            Self::Openai => {
                exit_code == 0 && lowered.contains("logged in") && !lowered.contains("not logged in")
            }
            Self::Grok => exit_code == 0 && lowered.contains("you are logged in"),
            Self::Antigravity => exit_code == 0 && !lowered.contains("sign in"),
            Self::Local => true,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HarnessChoice {
    pub model: Option<String>,
    pub effort: Option<String>,
}

pub struct Settings;

impl Settings {
    pub const DICTATION_ID: &'static str = "0452A428-00E5-4A44-9CB9-CEED213CC9DC";

    pub fn dictation_model(store: &dyn PreferencesStore) -> DictationModel {
        store
            .get_string("dictationModel")
            .and_then(|s| DictationModel::parse(&s))
            .unwrap_or(DictationModel::Turbo)
    }

    pub fn set_dictation_model(store: &dyn PreferencesStore, model: DictationModel) {
        store.set_string("dictationModel", Some(model.as_str()));
    }

    pub fn dictation_microphone(store: &dyn PreferencesStore) -> Option<MicrophoneDevice> {
        let bytes = store.get_bytes("dictationMicrophone")?;
        serde_json::from_slice::<Option<MicrophoneDevice>>(&bytes)
            .ok()
            .flatten()
    }

    pub fn set_dictation_microphone(store: &dyn PreferencesStore, mic: Option<&MicrophoneDevice>) {
        let encoded = serde_json::to_vec(&mic).ok();
        store.set_bytes("dictationMicrophone", encoded.as_deref());
    }

    pub fn local_model(store: &dyn PreferencesStore, physical_memory: u64) -> LocalModel {
        store
            .get_string("localModel")
            .and_then(|s| LocalModel::parse(&s))
            .filter(|model| model.is_primary())
            .unwrap_or_else(|| LocalModel::default_model(physical_memory))
    }

    pub fn set_local_model(store: &dyn PreferencesStore, model: LocalModel) {
        if model.is_primary() {
            store.set_string("localModel", Some(model.as_str()));
        }
    }

    pub fn result_polishing_enabled(store: &dyn PreferencesStore) -> bool {
        store.get_bool("resultPolishingEnabled").unwrap_or(false)
    }

    pub fn set_result_polishing_enabled(store: &dyn PreferencesStore, enabled: bool) {
        store.set_bool("resultPolishingEnabled", enabled);
    }

    pub fn dictation_enabled(store: &dyn PreferencesStore) -> bool {
        store.get_bool("dictationEnabled").unwrap_or(false)
    }

    pub fn set_dictation_enabled(store: &dyn PreferencesStore, enabled: bool) {
        store.set_bool("dictationEnabled", enabled);
    }

    pub fn dictation_shortcut(store: &dyn PreferencesStore, edition: AppEdition) -> Option<KeyCombo> {
        let Some(bytes) = store.get_bytes("dictationShortcut") else {
            return Some(edition.default_dictation_shortcut());
        };
        let saved = serde_json::from_slice::<Option<KeyCombo>>(&bytes)
            .ok()
            .flatten()?;
        let valid_chord = edition == AppEdition::AppStore && ((saved.modifiers as u32) & !SHIFT_KEY) != 0;
        Some(if is_option_only(saved) || valid_chord {
            saved
        } else {
            edition.default_dictation_shortcut()
        })
    }

    pub fn set_dictation_shortcut(store: &dyn PreferencesStore, combo: Option<KeyCombo>) {
        let encoded = serde_json::to_vec(&combo).ok();
        store.set_bytes("dictationShortcut", encoded.as_deref());
    }

    pub fn dictation_vocabulary(store: &dyn PreferencesStore) -> String {
        store.get_string("dictationVocabulary").unwrap_or_default()
    }

    pub fn set_dictation_vocabulary(store: &dyn PreferencesStore, vocab: &str) {
        store.set_string("dictationVocabulary", Some(vocab));
    }

    pub fn stored_pairs(store: &dyn PreferencesStore) -> Option<Vec<LanguagePair>> {
        let bytes = store.get_bytes("languagePairs")?;
        serde_json::from_slice::<Vec<LanguagePair>>(&bytes).ok()
    }

    pub fn legacy_pair(store: &dyn PreferencesStore) -> Option<LanguagePair> {
        let keys = [
            "languageA",
            "languageB",
            "replaceKeyCode",
            "replaceModifiers",
            "didCompleteFirstRun",
        ];
        if !keys.iter().any(|k| store.has_key(k)) {
            return None;
        }
        let default_sc = Languages::default_shortcut();
        let code = store
            .get_i64("replaceKeyCode")
            .map(|v| v as i32)
            .unwrap_or(default_sc.key_code);
        let mods = store
            .get_i64("replaceModifiers")
            .map(|v| v as i32)
            .unwrap_or(default_sc.modifiers);
        let first = Languages::normalized(&store.get_string("languageA").unwrap_or_else(|| "ru".into()));
        let second = Languages::normalized(&store.get_string("languageB").unwrap_or_else(|| "en".into()));
        Some(LanguagePair::new(
            first,
            second,
            Some(KeyCombo {
                key_code: code,
                modifiers: mods,
            }),
        ))
    }

    pub fn initial_pairs(store: &dyn PreferencesStore) -> Vec<LanguagePair> {
        Self::legacy_pair(store).into_iter().collect()
    }

    pub fn language_pairs(store: &dyn PreferencesStore) -> Vec<LanguagePair> {
        Self::stored_pairs(store).unwrap_or_else(|| Self::initial_pairs(store))
    }

    pub fn store_pairs(store: &dyn PreferencesStore, pairs: &[LanguagePair]) {
        if let Ok(bytes) = serde_json::to_vec(pairs) {
            store.set_bytes("languagePairs", Some(&bytes));
        }
    }

    pub fn persist_language_pairs(store: &dyn PreferencesStore) {
        if store.get_bytes("languagePairs").is_none() {
            let pairs = Self::language_pairs(store);
            Self::store_pairs(store, &pairs);
        }
    }

    pub fn move_style_into_pairs(store: &dyn PreferencesStore) {
        if store.argument_domain_keys().contains("languagePairs") {
            return;
        }
        let Some(style) = store.get_string("style") else {
            return;
        };
        if let Some(mut pairs) = Self::stored_pairs(store)
            && pairs.iter().all(|p| p.trimmed_style().is_empty())
            && !style.trim().is_empty()
        {
            for p in &mut pairs {
                p.style = style.clone();
            }
            Self::store_pairs(store, &pairs);
        }
        store.remove_key("style");
    }

    pub fn rewrite_presets(store: &dyn PreferencesStore) -> Vec<RewritePreset> {
        store
            .get_bytes("rewritePresets")
            .and_then(|b| serde_json::from_slice::<Vec<RewritePreset>>(&b).ok())
            .unwrap_or_default()
    }

    pub fn set_rewrite_presets(store: &dyn PreferencesStore, presets: &[RewritePreset]) {
        if let Ok(bytes) = serde_json::to_vec(presets) {
            store.set_bytes("rewritePresets", Some(&bytes));
        }
    }

    pub fn grok_default_model(store: &dyn PreferencesStore) -> Option<String> {
        store.get_string("grokDefaultModel")
    }

    pub fn set_grok_default_model(store: &dyn PreferencesStore, model: Option<&str>) {
        store.set_string("grokDefaultModel", model);
    }

    pub fn antigravity_models(store: &dyn PreferencesStore) -> Option<String> {
        store.get_string("antigravityModels")
    }

    pub fn set_antigravity_models(store: &dyn PreferencesStore, raw: Option<&str>) {
        store.set_string("antigravityModels", raw);
    }

    pub fn did_complete_first_run(store: &dyn PreferencesStore) -> bool {
        store.get_bool("didCompleteFirstRun").unwrap_or(false)
    }

    pub fn set_did_complete_first_run(store: &dyn PreferencesStore, done: bool) {
        store.set_bool("didCompleteFirstRun", done);
    }

    pub fn provider(store: &dyn PreferencesStore, edition: AppEdition) -> Provider {
        if !edition.supports_cli_engines() {
            return Provider::Local;
        }
        store
            .get_string("provider")
            .and_then(|s| Provider::parse(&s))
            .unwrap_or(Provider::Anthropic)
    }

    pub fn set_provider(store: &dyn PreferencesStore, provider: Provider) {
        store.set_string("provider", Some(provider.as_str()));
        store.set_bool("automaticallySelectedProvider", false);
    }

    pub fn can_recommend_provider(store: &dyn PreferencesStore) -> bool {
        !Self::did_complete_first_run(store)
            && (!store.has_key("provider")
                || store.get_bool("automaticallySelectedProvider").unwrap_or(false))
    }

    pub fn store_recommended_provider(store: &dyn PreferencesStore, provider: Provider) {
        store.set_string("provider", Some(provider.as_str()));
        store.set_bool("automaticallySelectedProvider", true);
    }

    pub fn remove_api_keys(store: &dyn PreferencesStore, service: &str) {
        for key in ["authMode", "anthropicKey", "openaiKey"] {
            store.remove_key(key);
        }
        remove_legacy_keychain_keys(service);
    }

    pub fn harness_pick(store: &dyn PreferencesStore, provider: Provider) -> HarnessChoice {
        let p = provider.as_str();
        HarnessChoice {
            model: store.get_string(&format!("harnessModel.{p}")),
            effort: store.get_string(&format!("harnessEffort.{p}")),
        }
    }

    pub fn set_harness_pick(store: &dyn PreferencesStore, provider: Provider, pick: &HarnessChoice) {
        let p = provider.as_str();
        store.set_string(&format!("harnessModel.{p}"), pick.model.as_deref());
        store.set_string(&format!("harnessEffort.{p}"), pick.effort.as_deref());
    }
}
