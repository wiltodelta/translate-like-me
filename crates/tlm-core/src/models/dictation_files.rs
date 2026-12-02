use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use tlm_platform::{application_support_dir, system_free_size};

use crate::models::dictation_model::{COREML_PARTS, DictationError, DictationModel};
use crate::models::hub::{HubClient, local_repo_location};
use crate::models::snapshot::{ModelSnapshot, SnapshotError, hash_file_sha256};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DictationPrepareError {
    Error(DictationError),
    DownloadFailed(String),
}

impl From<DictationError> for DictationPrepareError {
    fn from(err: DictationError) -> Self {
        Self::Error(err)
    }
}

#[derive(Clone)]
pub struct DictationModelFiles {
    pub base: PathBuf,
}

impl DictationModelFiles {
    pub const MIN_PREPARATION_STORAGE: i64 = 8_000_000_000;

    pub fn new(base: PathBuf) -> Self {
        Self { base }
    }

    pub fn live() -> Self {
        Self::new(application_support_dir("com.wiltodelta.translatelikeme.dev").join("Dictation"))
    }

    pub fn root_for(&self, model: DictationModel) -> PathBuf {
        local_repo_location(&self.base, model.repository())
    }

    pub fn folder_for(&self, model: DictationModel) -> PathBuf {
        let root = self.root_for(model);
        if model.variant().is_empty() {
            root
        } else {
            root.join(model.variant())
        }
    }

    pub fn detector_root(&self) -> PathBuf {
        local_repo_location(&self.base, DictationModel::DETECTOR_REPO)
    }

    pub fn tokenizer_root(&self, model: DictationModel) -> Option<PathBuf> {
        model
            .tokenizer()
            .map(|t| local_repo_location(&self.base, t.repository))
    }

    pub fn is_downloaded(&self, model: DictationModel) -> bool {
        let folder = self.folder_for(model);
        model.required_files().into_iter().all(|part| {
            std::fs::metadata(folder.join(part))
                .map(|m| m.is_file() && m.len() > 0)
                .unwrap_or(false)
        })
    }

    pub fn prepare_models(
        &self,
        model: DictationModel,
        download: bool,
        hub: &HubClient<'_>,
        cancel: Option<&AtomicBool>,
        mut progress: impl FnMut(f64),
    ) -> Result<PathBuf, DictationPrepareError> {
        let weight = if model.tokenizer().is_none() { 0.95 } else { 0.85 };
        let root = self.root_for(model);
        let required = model.required_files();
        let variant = model.variant().to_string();
        let snapshot = ModelSnapshot::new(root.clone(), model.revision(), variant.clone(), required.clone());

        snapshot
            .prepare(
                download,
                cancel,
                |stalled| hub.network_pause(cancel, stalled),
                || {
                    let count = required.len().max(1) as f64;
                    for (idx, part) in required.iter().enumerate() {
                        let rel = if variant.is_empty() {
                            part.clone()
                        } else {
                            format!("{variant}/{part}")
                        };
                        let base_frac = idx as f64 / count;
                        hub.download_file(&root, model.repository(), model.revision(), &rel, cancel, |f| {
                            progress((base_frac + f / count) * weight)
                        })?;
                    }
                    Ok(())
                },
            )
            .map_err(map_snapshot_err)
    }

    pub fn prepare_tokenizer(
        &self,
        model: DictationModel,
        download: bool,
        hub: &HubClient<'_>,
        cancel: Option<&AtomicBool>,
        mut progress: impl FnMut(f64),
    ) -> Result<PathBuf, DictationPrepareError> {
        let tok = model.tokenizer().ok_or(DictationError::NotReady)?;
        let root = local_repo_location(&self.base, tok.repository);

        let check_valid = |name: &str, expected: &str| -> Result<bool, DictationPrepareError> {
            let file = root.join(name);
            if !file.is_file() {
                return Ok(false);
            }
            match hash_file_sha256(&file, cancel) {
                Ok(h) => Ok(h == expected),
                Err(SnapshotError::Cancelled) => Err(DictationError::Cancelled.into()),
                Err(_) => Ok(false),
            }
        };

        let mut missing: Vec<(&str, &str)> = Vec::new();
        for &(n, exp) in tok.files {
            if !check_valid(n, exp)? {
                missing.push((n, exp));
            }
        }
        if missing.is_empty() {
            return Ok(root);
        }
        if !download {
            return Err(DictationError::NotReady.into());
        }
        for (name, _) in &missing {
            let p = root.join(name);
            if p.exists() {
                let _ = std::fs::remove_file(p);
            }
        }
        ModelSnapshot::resuming(
            &root,
            cancel,
            &mut |stalled| hub.network_pause(cancel, stalled),
            &mut || {
                let count = tok.files.len().max(1) as f64;
                for (idx, (name, _)) in tok.files.iter().enumerate() {
                    let base_frac = idx as f64 / count;
                    hub.download_file(&root, tok.repository, tok.revision, name, cancel, |f| {
                        progress(0.85 + (base_frac + f / count) * 0.10)
                    })?;
                }
                Ok(())
            },
        )
        .map_err(map_snapshot_err)?;

        for &(n, exp) in tok.files {
            if !check_valid(n, exp)? {
                return Err(DictationError::NotReady.into());
            }
        }
        Ok(root)
    }

    pub fn prepare_speech_detector(
        &self,
        download: bool,
        hub: &HubClient<'_>,
        cancel: Option<&AtomicBool>,
        mut progress: impl FnMut(f64),
    ) -> Result<PathBuf, DictationPrepareError> {
        let root = self.detector_root();
        let required: Vec<String> = COREML_PARTS.into_iter().map(String::from).collect();
        let variant = DictationModel::DETECTOR_MODEL.to_string();
        let snapshot = ModelSnapshot::new(
            root.clone(),
            DictationModel::DETECTOR_REVISION,
            variant.clone(),
            required.clone(),
        );
        snapshot
            .prepare(
                download,
                cancel,
                |stalled| hub.network_pause(cancel, stalled),
                || {
                    let count = required.len().max(1) as f64;
                    for (idx, part) in required.iter().enumerate() {
                        let rel = format!("{variant}/{part}");
                        let base_frac = idx as f64 / count;
                        hub.download_file(
                            &root,
                            DictationModel::DETECTOR_REPO,
                            DictationModel::DETECTOR_REVISION,
                            &rel,
                            cancel,
                            |f| progress(base_frac + f / count),
                        )?;
                    }
                    Ok(())
                },
            )
            .map_err(map_snapshot_err)
    }

    pub fn prepare_all(
        &self,
        model: DictationModel,
        download: bool,
        available_bytes: Option<i64>,
        hub: &HubClient<'_>,
        cancel: Option<&AtomicBool>,
        mut progress: impl FnMut(f64),
    ) -> Result<(PathBuf, Option<PathBuf>, PathBuf), DictationPrepareError> {
        std::fs::create_dir_all(&self.base)
            .map_err(|e| DictationPrepareError::DownloadFailed(e.to_string()))?;
        let free = available_bytes
            .or_else(|| system_free_size(&self.base))
            .unwrap_or(0);
        if free < Self::MIN_PREPARATION_STORAGE {
            return Err(DictationError::InsufficientStorage.into());
        }
        let model_root = self.prepare_models(model, download, hub, cancel, &mut progress)?;
        if cancel.is_some_and(|c| c.load(Ordering::Acquire)) {
            return Err(DictationError::Cancelled.into());
        }
        let tok_root = if model.tokenizer().is_some() {
            Some(self.prepare_tokenizer(model, download, hub, cancel, &mut progress)?)
        } else {
            None
        };
        if cancel.is_some_and(|c| c.load(Ordering::Acquire)) {
            return Err(DictationError::Cancelled.into());
        }
        let det_root = self.prepare_speech_detector(download, hub, cancel, |f| progress(0.95 + f * 0.05))?;
        if cancel.is_some_and(|c| c.load(Ordering::Acquire)) {
            return Err(DictationError::Cancelled.into());
        }
        progress(1.0);
        Ok((
            model_root,
            tok_root,
            det_root.join(DictationModel::DETECTOR_MODEL),
        ))
    }

    pub fn remove(&self, model: DictationModel) -> Result<(), String> {
        let mut targets = vec![self.folder_for(model)];
        if !model.variant().is_empty() {
            targets.push(
                self.root_for(model)
                    .join(".cache/huggingface/download")
                    .join(model.variant()),
            );
        }
        if let Some(tok_root) = self.tokenizer_root(model) {
            targets.push(tok_root);
        }
        for t in targets {
            remove_if_exists(&t)?;
        }
        Ok(())
    }
}

fn remove_if_exists(path: &Path) -> Result<(), String> {
    if !path.exists() {
        return Ok(());
    }
    if path.is_dir() {
        std::fs::remove_dir_all(path).map_err(|e| e.to_string())
    } else {
        std::fs::remove_file(path).map_err(|e| e.to_string())
    }
}

fn map_snapshot_err(err: SnapshotError) -> DictationPrepareError {
    match err {
        SnapshotError::Cancelled => DictationError::Cancelled.into(),
        SnapshotError::Incomplete => {
            tlm_platform::Logger::new("dictation").error("Dictation model snapshot is incomplete");
            DictationError::NotReady.into()
        }
        SnapshotError::FetchFailed { message, .. } => {
            tlm_platform::Logger::new("dictation")
                .error(&format!("Dictation model snapshot failed: {message}"));
            DictationPrepareError::DownloadFailed(message)
        }
    }
}
