use tlm_platform::{PreferencesStore, available_storage_important, physical_memory_bytes};

use crate::dictation::DictationLanguagePreference;
use crate::languages::Languages;
use crate::models::{DictationModel, LocalModel, LocalModelFiles};
use crate::rewrite::RewritePreset;
use crate::settings::{Provider, Settings};
use crate::shortcut::{CMD_KEY, KeyCombo, OPTION_KEY};

pub struct FirstRunRecommendations;

impl FirstRunRecommendations {
    pub const MARKER: &'static str = "didApplyFirstRunRecommendations";

    pub fn apply(
        store: &dyn PreferencesStore,
        suggestions: Option<&[String]>,
        physical_memory: u64,
        default_preset_name: &str,
    ) {
        if store.has_key(Self::MARKER) {
            return;
        }
        let mut keys: Vec<String> = [
            "didCompleteFirstRun",
            "languagePairs",
            "rewritePresets",
            "languageA",
            "languageB",
            "replaceKeyCode",
            "replaceModifiers",
            "style",
            "provider",
            "localModel",
            "dictationModel",
            "dictationEnabled",
            "dictationShortcut",
            "dictationMicrophone",
            "dictationVocabulary",
        ]
        .into_iter()
        .map(String::from)
        .collect();
        for p in Provider::ALL {
            keys.push(format!("harnessModel.{}", p.as_str()));
            keys.push(format!("harnessEffort.{}", p.as_str()));
        }
        let arg_keys = store.argument_domain_keys();
        if keys.iter().any(|k| arg_keys.contains(k)) {
            return;
        }
        if keys.iter().any(|k| store.has_key(k)) {
            store.set_bool(Self::MARKER, true);
            return;
        }

        let resolved_sugg;
        let sugg_slice = if let Some(s) = suggestions {
            s
        } else {
            resolved_sugg = Languages::system_suggestions();
            &resolved_sugg
        };
        let pairs = if sugg_slice.is_empty() {
            Vec::new()
        } else {
            vec![Languages::new_pair(&[], sugg_slice)]
        };
        Settings::store_pairs(store, &pairs);
        Settings::set_local_model(store, Self::local_model(physical_memory));

        let lang_ids = DictationLanguagePreference::identifiers(&pairs, Vec::new);
        let dict_model = DictationModel::covering(&lang_ids, DictationModel::FluidSpeechPro);
        Settings::set_dictation_model(store, dict_model);
        Settings::store_recommended_provider(store, Provider::Local);

        let preset = RewritePreset::new(
            default_preset_name,
            Some(KeyCombo {
                key_code: 38,
                modifiers: (CMD_KEY | OPTION_KEY) as i32,
            }),
        );
        Settings::set_rewrite_presets(store, &[preset]);
        store.set_bool(Self::MARKER, true);
    }

    pub const fn local_model(physical_memory: u64) -> LocalModel {
        if physical_memory <= (16 << 30) {
            LocalModel::Gemma4E2B
        } else {
            LocalModel::Gemma4Model12B
        }
    }

    pub fn local_fallback(
        languages: &[String],
        physical_memory: u64,
        available_storage: Option<i64>,
        installed: bool,
    ) -> Option<LocalModel> {
        let model = Self::local_model(physical_memory);
        if installed
            || languages.is_empty()
            || !languages.iter().all(|l| matches!(l.as_str(), "en" | "ru" | "de"))
            || !model.fits(physical_memory)
        {
            return None;
        }
        let avail = available_storage?;
        if avail >= model.download_bytes() + LocalModelFiles::STORAGE_MARGIN {
            Some(model)
        } else {
            None
        }
    }

    pub fn available_local_fallback(languages: &[String], files: &LocalModelFiles) -> Option<LocalModel> {
        let mem = physical_memory_bytes();
        let model = Self::local_model(mem);
        Self::local_fallback(
            languages,
            mem,
            available_storage_important(&files.base),
            files.is_installed(model),
        )
    }
}
