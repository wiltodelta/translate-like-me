use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use serde::{Deserialize, Serialize};
use tlm_platform::{application_support_dir, available_storage_important};

use crate::models::hub::{HubClient, local_repo_location};
use crate::models::snapshot::{ModelSnapshot, SnapshotError};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum LocalModel {
    #[serde(rename = "gemma-4-12b")]
    Gemma4Model12B,
    #[serde(rename = "gemma-4-e2b")]
    Gemma4E2B,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalModelRepository {
    pub repository: String,
    pub revision: String,
    pub files: Vec<(String, i64)>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum LocalModelError {
    NotDownloaded { model: LocalModel },
    InsufficientMemory { model: LocalModel },
    InsufficientStorage { bytes: i64 },
    Incomplete,
    OutputLimit,
    DownloadFailed { message: String },
    Cancelled,
}

impl LocalModel {
    pub const ALL: [Self; 2] = [Self::Gemma4Model12B, Self::Gemma4E2B];
    pub const STOP_TOKENS: [&'static str; 2] = ["<turn|>", "<eos>"];
    pub const CHANNEL_TOKENS: [&'static str; 2] = ["<|channel>", "<channel|>"];
    const CONTROL_TOKENS: [&'static str; 6] =
        ["<bos>", "<eos>", "<|turn>", "<turn|>", "<|channel>", "<channel|>"];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Gemma4Model12B => "gemma-4-12b",
            Self::Gemma4E2B => "gemma-4-e2b",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "gemma-4-12b" => Some(Self::Gemma4Model12B),
            "gemma-4-e2b" => Some(Self::Gemma4E2B),
            _ => None,
        }
    }

    pub const fn default_model(physical_memory: u64) -> Self {
        if Self::Gemma4Model12B.fits(physical_memory) {
            Self::Gemma4Model12B
        } else {
            Self::Gemma4E2B
        }
    }

    pub const fn title(self) -> &'static str {
        match self {
            Self::Gemma4Model12B => "Gemma 4 12B",
            Self::Gemma4E2B => "Gemma 4 E2B",
        }
    }

    pub const fn repository(self) -> &'static str {
        match self {
            Self::Gemma4Model12B => "mlx-community/gemma-4-12B-it-4bit",
            Self::Gemma4E2B => "mlx-community/gemma-4-e2b-it-4bit",
        }
    }

    pub const fn revision(self) -> &'static str {
        match self {
            Self::Gemma4Model12B => "73bcf09092aa277861d5a191b989b666f7f32e8f",
            Self::Gemma4E2B => "238767527555cb75a05732a84dff5d6ba0dd6809",
        }
    }

    pub fn files(self) -> Vec<(String, i64)> {
        match self {
            Self::Gemma4Model12B => vec![
                ("config.json".into(), 5_415),
                ("generation_config.json".into(), 260),
                ("processor_config.json".into(), 868),
                ("model.safetensors.index.json".into(), 135_329),
                ("tokenizer.json".into(), 32_169_626),
                ("tokenizer_config.json".into(), 2_719),
                ("model-00001-of-00002.safetensors".into(), 5_351_756_584),
                ("model-00002-of-00002.safetensors".into(), 1_389_282_927),
            ],
            Self::Gemma4E2B => vec![
                ("config.json".into(), 6_395),
                ("generation_config.json".into(), 208),
                ("model.safetensors.index.json".into(), 218_323),
                ("tokenizer.json".into(), 32_169_626),
                ("tokenizer_config.json".into(), 2_740),
                ("model.safetensors".into(), 3_550_670_554),
            ],
        }
    }

    pub fn drafter(self) -> Option<LocalModelRepository> {
        match self {
            Self::Gemma4Model12B => Some(LocalModelRepository {
                repository: "mlx-community/gemma-4-12B-it-assistant-4bit".into(),
                revision: "537797012376cd600cf94c16d880d0db51a98be5".into(),
                files: vec![
                    ("config.json".into(), 2_950),
                    ("model.safetensors.index.json".into(), 6_528),
                    ("model.safetensors".into(), 237_894_098),
                ],
            }),
            Self::Gemma4E2B => None,
        }
    }

    pub fn repositories(self) -> Vec<LocalModelRepository> {
        let mut out = vec![LocalModelRepository {
            repository: self.repository().into(),
            revision: self.revision().into(),
            files: self.files(),
        }];
        if let Some(d) = self.drafter() {
            out.push(d);
        }
        out
    }

    pub fn download_bytes(self) -> i64 {
        self.repositories()
            .into_iter()
            .flat_map(|r| r.files)
            .map(|(_, b)| b)
            .sum()
    }

    pub const fn loads_through_vlm(self) -> bool {
        matches!(self, Self::Gemma4Model12B)
    }

    pub const fn minimum_memory(self) -> u64 {
        match self {
            Self::Gemma4Model12B => 16 << 30,
            Self::Gemma4E2B => 8 << 30,
        }
    }

    pub const fn fits(self, physical_memory: u64) -> bool {
        physical_memory >= self.minimum_memory()
    }

    pub fn prompt_head(self, system: &str) -> String {
        let _ = self;
        format!("<bos><|turn>system\n{system}<turn|>\n<|turn>user\n")
    }

    pub fn prompt(self, system: &str, text: &str) -> String {
        let input = Self::removing_control_tokens(text);
        let head = self.prompt_head(system);
        match self {
            Self::Gemma4Model12B => {
                format!("{head}{input}<turn|>\n<|turn>model\n<|channel>thought\n<channel|>")
            }
            Self::Gemma4E2B => format!("{head}{input}<turn|>\n<|turn>model\n"),
        }
    }

    pub fn masked_tokens(self) -> Vec<String> {
        match self {
            Self::Gemma4Model12B => Self::CHANNEL_TOKENS.into_iter().map(String::from).collect(),
            Self::Gemma4E2B => Vec::new(),
        }
    }

    pub fn removing_control_tokens(text: &str) -> String {
        let mut out = text.to_string();
        for tok in Self::CONTROL_TOKENS {
            out = out.replace(tok, "");
        }
        out
    }

    pub fn max_tokens(input_characters: usize) -> usize {
        (input_characters.saturating_mul(2)).clamp(256, 8192)
    }
}

pub type AvailableStorageFn = Arc<dyn Fn(&Path) -> Option<i64> + Send + Sync>;

#[derive(Clone)]
pub struct LocalModelFiles {
    pub base: PathBuf,
    storage_fn: AvailableStorageFn,
}

impl LocalModelFiles {
    pub const STORAGE_MARGIN: i64 = 2_000_000_000;

    pub fn new(base: PathBuf, storage_fn: AvailableStorageFn) -> Self {
        Self { base, storage_fn }
    }

    pub fn live() -> Self {
        Self::new(
            application_support_dir("com.wiltodelta.translatelikeme.dev").join("Translation"),
            Arc::new(available_storage_important),
        )
    }

    pub fn root_of(&self, part: &LocalModelRepository) -> PathBuf {
        local_repo_location(&self.base, &part.repository)
    }

    pub fn root_for(&self, model: LocalModel) -> PathBuf {
        local_repo_location(&self.base, model.repository())
    }

    pub fn drafter_root_for(&self, model: LocalModel) -> Option<PathBuf> {
        model.drafter().map(|d| self.root_of(&d))
    }

    pub fn marker_for(&self, model: LocalModel) -> PathBuf {
        self.base.join(format!("{}.verified", model.as_str()))
    }

    pub fn verified_revisions(model: LocalModel) -> String {
        model
            .repositories()
            .into_iter()
            .map(|r| r.revision)
            .collect::<Vec<_>>()
            .join("\n")
    }

    pub fn has_exact_file(root: &Path, name: &str, bytes: i64) -> bool {
        std::fs::metadata(root.join(name))
            .map(|m| m.is_file() && m.len() as i64 == bytes)
            .unwrap_or(false)
    }

    pub fn is_installed(&self, model: LocalModel) -> bool {
        let Ok(marker_text) = std::fs::read_to_string(self.marker_for(model)) else {
            return false;
        };
        if marker_text != Self::verified_revisions(model) {
            return false;
        }
        model.repositories().into_iter().all(|part| {
            let root = self.root_of(&part);
            part.files
                .iter()
                .all(|(name, bytes)| Self::has_exact_file(&root, name, *bytes))
        })
    }

    pub fn remaining_bytes(&self, model: LocalModel) -> i64 {
        model
            .repositories()
            .into_iter()
            .map(|part| {
                let root = self.root_of(&part);
                part.files
                    .into_iter()
                    .map(|(name, bytes)| {
                        if Self::has_exact_file(&root, &name, bytes) {
                            0
                        } else {
                            bytes
                        }
                    })
                    .sum::<i64>()
            })
            .sum()
    }

    pub fn download(
        &self,
        model: LocalModel,
        hub: &HubClient<'_>,
        cancel: Option<&AtomicBool>,
        mut progress: impl FnMut(f64),
    ) -> Result<(), LocalModelError> {
        std::fs::create_dir_all(&self.base).map_err(|e| LocalModelError::DownloadFailed {
            message: e.to_string(),
        })?;
        let needed = self.remaining_bytes(model);
        let avail = (self.storage_fn)(&self.base).ok_or(LocalModelError::DownloadFailed {
            message: "Could not query free disk space.".into(),
        })?;
        if avail < needed + Self::STORAGE_MARGIN {
            return Err(LocalModelError::InsufficientStorage {
                bytes: needed + Self::STORAGE_MARGIN,
            });
        }
        let _ = std::fs::remove_file(self.marker_for(model));
        let total = model.download_bytes() as f64;
        let mut done = 0i64;

        for part in model.repositories() {
            let root = self.root_of(&part);
            let required_names: Vec<String> = part.files.iter().map(|(n, _)| n.clone()).collect();
            let expected_sizes = part
                .files
                .iter()
                .filter_map(|(n, b)| u64::try_from(*b).ok().map(|sz| (n.clone(), sz)))
                .collect();
            let snapshot = ModelSnapshot::new(root.clone(), part.revision.clone(), "", required_names)
                .with_expected_sizes(expected_sizes);
            let start = done;
            snapshot
                .prepare(
                    true,
                    cancel,
                    |stalled| hub.network_pause(cancel, stalled),
                    || {
                        let mut fetched = start;
                        for (name, bytes) in &part.files {
                            if !Self::has_exact_file(&root, name, *bytes) {
                                let before = fetched as f64;
                                let b = *bytes as f64;
                                hub.download_file(
                                    &root,
                                    &part.repository,
                                    &part.revision,
                                    name,
                                    cancel,
                                    |frac| progress((before + frac * b) / total),
                                )?;
                            }
                            fetched += *bytes;
                            progress(fetched as f64 / total);
                        }
                        Ok(())
                    },
                )
                .map_err(|e| match e {
                    SnapshotError::Incomplete => LocalModelError::Incomplete,
                    SnapshotError::Cancelled => LocalModelError::Cancelled,
                    SnapshotError::FetchFailed { message, .. } => LocalModelError::DownloadFailed { message },
                })?;
            done += part.files.iter().map(|(_, b)| *b).sum::<i64>();
        }

        std::fs::write(self.marker_for(model), Self::verified_revisions(model)).map_err(|e| {
            LocalModelError::DownloadFailed {
                message: e.to_string(),
            }
        })?;
        Ok(())
    }

    pub fn remove(&self, model: LocalModel) -> Result<(), String> {
        let _ = std::fs::remove_file(self.marker_for(model));
        for part in model.repositories() {
            let root = self.root_of(&part);
            if root.exists() {
                std::fs::remove_dir_all(&root).map_err(|e| e.to_string())?;
            }
        }
        Ok(())
    }
}
