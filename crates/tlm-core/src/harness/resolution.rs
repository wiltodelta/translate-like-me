use serde::{Deserialize, Serialize};
use tlm_platform::PreferencesStore;

use crate::harness::defaults::HarnessDefaults;
use crate::harness::models::{HarnessCatalog, HarnessEffort, HarnessModels};
use crate::settings::{HarnessChoice, Provider, Settings};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ResolutionSource {
    Application,
    Configuration,
    Catalog,
    Cli,
}

impl ResolutionSource {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Application => "application",
            Self::Configuration => "configuration",
            Self::Catalog => "catalog",
            Self::Cli => "cli",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HarnessResolution {
    pub choice: HarnessChoice,
    pub model: Option<String>,
    #[serde(rename = "modelSource")]
    pub model_source: ResolutionSource,
    #[serde(rename = "effortSource")]
    pub effort_source: ResolutionSource,
    pub efforts: Option<Vec<HarnessEffort>>,
    #[serde(rename = "rejectedEffort")]
    pub rejected_effort: Option<String>,
}

impl HarnessResolution {
    pub fn current(provider: Provider, store: &dyn PreferencesStore) -> Self {
        Self::resolve(
            &Settings::harness_pick(store, provider),
            &HarnessDefaults::configured(provider),
            &HarnessModels::catalog(provider, store),
            provider == Provider::Antigravity,
        )
    }

    pub fn resolve(
        picked: &HarnessChoice,
        configured: &HarnessChoice,
        catalog: &HarnessCatalog,
        requires_model_for_effort: bool,
    ) -> Self {
        let flag_model = picked.model.clone().or_else(|| configured.model.clone());
        let model = flag_model.clone().or_else(|| catalog.default_model.clone());
        let efforts = catalog.efforts_for(model.as_deref());
        let requested = picked.effort.clone().or_else(|| configured.effort.clone());
        let incompatible = requested.as_ref().is_some_and(|val| {
            efforts
                .as_ref()
                .is_some_and(|list| !list.iter().any(|e| &e.id == val))
        });
        let rejected = incompatible || (requires_model_for_effort && flag_model.is_none());
        let effort = if rejected { None } else { requested.clone() };

        let model_source = if picked.model.is_some() {
            ResolutionSource::Application
        } else if configured.model.is_some() {
            ResolutionSource::Configuration
        } else if model.is_some() {
            ResolutionSource::Catalog
        } else {
            ResolutionSource::Cli
        };

        let effort_source = if effort.is_none() {
            ResolutionSource::Cli
        } else if picked.effort.is_some() {
            ResolutionSource::Application
        } else {
            ResolutionSource::Configuration
        };

        Self {
            choice: HarnessChoice {
                model: flag_model,
                effort,
            },
            model,
            model_source,
            effort_source,
            efforts,
            rejected_effort: if rejected { requested } else { None },
        }
    }
}
