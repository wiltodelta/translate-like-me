use std::sync::atomic::AtomicBool;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tlm_platform::{PreferencesStore, ProcessFailure, ProcessRunSpec, physical_memory_bytes, run_process};

use crate::harness::models::HarnessModels;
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
    Working,
    IncorrectTranslation,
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
        let binary = match Translator::resolve_binary_cancellable(provider.cli_binary_name(), cancel) {
            Ok(bin) => bin,
            Err(TranslatorError::Cancelled) => {
                return StatusCheckResult {
                    readiness: EngineReadiness::Failed {
                        message: "Cancelled".into(),
                    },
                    recorded_models: false,
                };
            }
            Err(_) => {
                return StatusCheckResult {
                    readiness: EngineReadiness::NotInstalled,
                    recorded_models: false,
                };
            }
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
