use std::sync::atomic::AtomicBool;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tlm_platform::{PreferencesStore, ProcessFailure, ProcessRunSpec, physical_memory_bytes, run_process};

use crate::harness::adapters::CliEngines;
use crate::harness::models::HarnessModels;
use crate::languages::LanguagePair;
use crate::models::{LocalModel, LocalModelFiles};
use crate::settings::{Provider, Settings};
use crate::translator::{Translator, TranslatorError};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum EngineReadiness {
    Ready,
    NotInstalled,
    NotLoggedIn,
    InsufficientMemory { model: LocalModel },
    TranslatorFailure { error: TranslatorError },
    Failed { message: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum EngineHealth {
    Checking,
    Working,
    NotInstalled,
    NotSignedIn,
    LimitReached { message: String },
    IncorrectTranslation,
    InsufficientMemory { model: LocalModel },
    TranslatorFailure { error: TranslatorError },
    Failed { message: String },
}

impl EngineHealth {
    pub fn from_readiness(readiness: &EngineReadiness) -> Option<Self> {
        match readiness {
            EngineReadiness::Ready => None,
            EngineReadiness::NotInstalled => Some(Self::NotInstalled),
            EngineReadiness::NotLoggedIn => Some(Self::NotSignedIn),
            EngineReadiness::InsufficientMemory { model } => Some(Self::InsufficientMemory { model: *model }),
            EngineReadiness::TranslatorFailure { error } => {
                Some(Self::TranslatorFailure { error: error.clone() })
            }
            EngineReadiness::Failed { message } => Some(Self::Failed {
                message: message.clone(),
            }),
        }
    }

    pub fn from_translator_error(err: TranslatorError) -> Self {
        match err {
            TranslatorError::LimitReached { message } => Self::LimitReached { message },
            TranslatorError::NotSignedIn { .. } => Self::NotSignedIn,
            TranslatorError::BinaryNotFound { .. } => Self::NotInstalled,
            other => Self::TranslatorFailure { error: other },
        }
    }
}

pub struct StatusCheckResult {
    pub readiness: EngineReadiness,
    pub recorded_models: bool,
}

pub struct EngineStatus;

impl EngineStatus {
    pub fn check(
        provider: Provider,
        store: &dyn PreferencesStore,
        local_files: &LocalModelFiles,
        cancel: Option<&AtomicBool>,
    ) -> StatusCheckResult {
        if !provider.uses_cli() {
            let mem = physical_memory_bytes();
            let model = Settings::local_model(store, mem);
            return StatusCheckResult {
                readiness: Self::local_readiness(model, local_files.is_installed(model), mem),
                recorded_models: false,
            };
        }
        let Ok(binary) = Translator::resolve_binary(provider.cli_binary_name()) else {
            return StatusCheckResult {
                readiness: EngineReadiness::NotInstalled,
                recorded_models: false,
            };
        };
        Self::readiness_with_binary(&binary, provider, store, cancel)
    }

    pub fn local_readiness(model: LocalModel, installed: bool, physical_memory: u64) -> EngineReadiness {
        if !model.fits(physical_memory) {
            return EngineReadiness::InsufficientMemory { model };
        }
        if installed {
            EngineReadiness::Ready
        } else {
            EngineReadiness::NotInstalled
        }
    }

    pub fn readiness_with_binary(
        binary: &str,
        provider: Provider,
        store: &dyn PreferencesStore,
        cancel: Option<&AtomicBool>,
    ) -> StatusCheckResult {
        let args = provider.status_arguments();
        let env = Translator::tool_environment(&provider.cli_environment());
        let res = run_process(ProcessRunSpec {
            binary,
            arguments: &args,
            input: None,
            environment: &env,
            directory: None,
            timeout: Duration::from_secs(10),
            output_limit: 2 * 1024 * 1024,
            cancel,
            is_answered: None,
        });
        let output = match res {
            Ok(o) => o,
            Err(ProcessFailure::Cancelled) => {
                return StatusCheckResult {
                    readiness: EngineReadiness::Failed {
                        message: "Cancelled".into(),
                    },
                    recorded_models: false,
                };
            }
            Err(e) => {
                return StatusCheckResult {
                    readiness: EngineReadiness::TranslatorFailure {
                        error: TranslatorError::from(e),
                    },
                    recorded_models: false,
                };
            }
        };

        let combined = format!("{}{}", output.stdout, output.stderr);
        let mut recorded_models = false;
        if provider == Provider::Grok
            && let Some(def_model) = HarnessModels::grok_default_model(&combined)
        {
            Settings::set_grok_default_model(store, Some(&def_model));
            recorded_models = true;
        }
        if provider == Provider::Antigravity && output.status == 0 {
            Settings::set_antigravity_models(store, Some(&output.stdout));
            recorded_models = true;
        }

        let readiness = if provider.is_signed_in(&combined, output.status) {
            EngineReadiness::Ready
        } else {
            EngineReadiness::NotLoggedIn
        };
        StatusCheckResult {
            readiness,
            recorded_models,
        }
    }
}

pub struct EngineProbe;

impl EngineProbe {
    pub const SAMPLE: &'static str = "Hello";

    pub fn sample_pair() -> LanguagePair {
        LanguagePair::new("en", "es", None)
    }

    pub fn translation_health(response: &str) -> EngineHealth {
        let cleaned = response
            .trim_matches(|c: char| c.is_whitespace() || is_unicode_punctuation(c))
            .to_lowercase();
        if cleaned == "hola" {
            EngineHealth::Working
        } else {
            EngineHealth::IncorrectTranslation
        }
    }

    pub fn probe_cli(
        provider: Provider,
        store: &dyn PreferencesStore,
        local_files: &LocalModelFiles,
        cancel: Option<&AtomicBool>,
    ) -> (EngineHealth, bool) {
        let status = EngineStatus::check(provider, store, local_files, cancel);
        if let Some(early) = EngineHealth::from_readiness(&status.readiness) {
            return (early, status.recorded_models);
        }
        let sys = Translator::system_prompt(&Self::sample_pair());
        let health = match CliEngines::run(&sys, Self::SAMPLE, provider, store, None, cancel) {
            Ok(resp) => Self::translation_health(&resp),
            Err(err) => EngineHealth::from_translator_error(err),
        };
        (health, status.recorded_models)
    }
}

fn is_unicode_punctuation(c: char) -> bool {
    c.is_ascii_punctuation()
        || matches!(
            c,
            '¡' | '¿'
                | '«'
                | '»'
                | '“'
                | '”'
                | '‘'
                | '’'
                | '—'
                | '–'
                | '…'
                | '。'
                | '！'
                | '？'
                | '，'
        )
}
