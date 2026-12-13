use std::fs;
use std::path::{Component as PathComponent, Path, PathBuf};
use std::sync::atomic::AtomicBool;

use serde::{Deserialize, Serialize};

use super::dictation_files::{DictationModelFiles, DictationPrepareError, map_snapshot_err};
use super::dictation_model::{COREML_PARTS, DictationModel};
use super::hub::{HubClient, local_repo_location};
use super::revision_store::{RevisionStore, metadata_revision, valid_key};
use super::snapshot::ModelSnapshot;

#[derive(Debug, PartialEq, Eq)]
pub struct SpeechPaths {
    pub root: PathBuf,
    pub folder: PathBuf,
    pub tokenizer: Option<PathBuf>,
    pub detector: PathBuf,
}

impl SpeechPaths {
    fn from_catalog(model: DictationModel, paths: (PathBuf, Option<PathBuf>, PathBuf)) -> Self {
        let (root, tokenizer, detector) = paths;
        let folder = if model.variant().is_empty() {
            root.clone()
        } else {
            root.join(model.variant())
        };
        Self {
            root,
            folder,
            tokenizer,
            detector,
        }
    }
}

#[derive(Serialize, Deserialize)]
struct Component {
    repository: String,
    revision: String,
    variant: String,
    required: Vec<String>,
}

impl Component {
    fn valid(&self) -> bool {
        let relative = |value: &str| {
            !value.is_empty()
                && Path::new(value)
                    .components()
                    .all(|part| matches!(part, PathComponent::Normal(_)))
        };
        relative(&self.repository)
            && Path::new(&self.repository).components().count() == 2
            && (self.variant.is_empty() || relative(&self.variant))
            && !self.required.is_empty()
            && self.required.iter().all(|name| relative(name))
    }

    fn snapshot(&self, base: &Path) -> ModelSnapshot {
        ModelSnapshot::new(
            local_repo_location(base, &self.repository),
            &self.revision,
            &self.variant,
            self.required.clone(),
        )
    }

    fn from_catalog(repository: &str, revision: &str, variant: &str, required: Vec<String>) -> Self {
        Self {
            repository: repository.into(),
            revision: revision.into(),
            variant: variant.into(),
            required,
        }
    }

    fn read_cached_revision(mut self, base: &Path) -> Option<Self> {
        let snapshot = self.snapshot(base);
        if !snapshot.is_complete() {
            return None;
        }
        let first = self.required.first()?;
        let name = if self.variant.is_empty() {
            first.clone()
        } else {
            format!("{}/{first}", self.variant)
        };
        self.revision = metadata_revision(&snapshot.root, &name)?;
        Some(self)
    }

    fn checked(&self, base: &Path, cancel: Option<&AtomicBool>) -> Result<PathBuf, DictationPrepareError> {
        self.snapshot(base)
            .prepare(false, cancel, |_| Ok(()), || Ok(()))
            .map_err(map_snapshot_err)
    }
}

#[derive(Serialize, Deserialize)]
struct SpeechManifest {
    model: Component,
    tokenizer: Option<Component>,
    detector: Component,
}

impl SpeechManifest {
    fn desired(model: DictationModel) -> Self {
        Self {
            model: Component::from_catalog(
                model.repository(),
                model.revision(),
                model.variant(),
                model.required_files(),
            ),
            tokenizer: model.tokenizer().map(|tok| {
                Component::from_catalog(
                    tok.repository,
                    tok.revision,
                    "",
                    tok.files.iter().map(|(name, _)| (*name).into()).collect(),
                )
            }),
            detector: Component::from_catalog(
                DictationModel::DETECTOR_REPO,
                DictationModel::DETECTOR_REVISION,
                DictationModel::DETECTOR_MODEL,
                COREML_PARTS.into_iter().map(String::from).collect(),
            ),
        }
    }

    fn legacy(model: DictationModel, base: &Path) -> Option<Self> {
        let Self {
            model,
            tokenizer,
            detector,
        } = Self::desired(model);
        Some(Self {
            model: model.read_cached_revision(base)?,
            tokenizer: match tokenizer {
                Some(tok) => Some(tok.read_cached_revision(base)?),
                None => None,
            },
            detector: detector.read_cached_revision(base)?,
        })
    }

    fn valid(&self) -> bool {
        valid_key(&self.key())
            && self.model.valid()
            && self.detector.valid()
            && self.tokenizer.as_ref().is_none_or(Component::valid)
    }

    fn key(&self) -> String {
        let mut parts = vec![self.model.revision.as_str(), self.detector.revision.as_str()];
        parts.extend(self.tokenizer.iter().map(|tok| tok.revision.as_str()));
        parts.join(".")
    }

    fn complete(&self, base: &Path) -> bool {
        self.model.snapshot(base).is_complete()
            && self.detector.snapshot(base).is_complete()
            && self
                .tokenizer
                .as_ref()
                .is_none_or(|tok| tok.snapshot(base).is_complete())
    }

    fn paths(&self, base: &Path) -> SpeechPaths {
        let model = self.model.snapshot(base);
        SpeechPaths {
            folder: model.folder(),
            root: model.root,
            tokenizer: self.tokenizer.as_ref().map(|tok| tok.snapshot(base).root),
            detector: self.detector.snapshot(base).folder(),
        }
    }

    fn checked(
        &self,
        base: &Path,
        cancel: Option<&AtomicBool>,
    ) -> Result<SpeechPaths, DictationPrepareError> {
        let root = self.model.checked(base, cancel)?;
        let tokenizer = self
            .tokenizer
            .as_ref()
            .map(|tok| tok.checked(base, cancel))
            .transpose()?;
        let detector = self.detector.checked(base, cancel)?.join(&self.detector.variant);
        let folder = if self.model.variant.is_empty() {
            root.clone()
        } else {
            root.join(&self.model.variant)
        };
        Ok(SpeechPaths {
            root,
            folder,
            tokenizer,
            detector,
        })
    }
}

impl DictationModelFiles {
    fn revision_store(&self, model: DictationModel) -> RevisionStore {
        RevisionStore::new(self.base.join("dictation-revisions").join(model.as_str()))
    }

    fn active(&self, model: DictationModel) -> Option<(PathBuf, SpeechManifest)> {
        let store = self.revision_store(model);
        let manifest: SpeechManifest = serde_json::from_slice(&store.read_active()?).ok()?;
        let key = manifest.key();
        if !manifest.valid() {
            return None;
        }
        let base = store.directory(&key);
        (fs::read_to_string(base.join("verified")).ok().as_deref() == Some(key.as_str())
            && manifest.complete(&base))
        .then_some((base, manifest))
    }

    fn legacy_manifest_path(&self, model: DictationModel) -> PathBuf {
        self.base
            .join("legacy-manifests")
            .join(format!("{}.json", model.as_str()))
    }

    fn recorded_legacy_manifest(&self, model: DictationModel) -> Option<SpeechManifest> {
        let manifest: SpeechManifest =
            serde_json::from_slice(&fs::read(self.legacy_manifest_path(model)).ok()?).ok()?;
        manifest.valid().then_some(manifest)
    }

    fn legacy_manifest(&self, model: DictationModel) -> Option<SpeechManifest> {
        self.recorded_legacy_manifest(model)
            .filter(|manifest| manifest.complete(&self.base))
            .or_else(|| SpeechManifest::legacy(model, &self.base))
    }

    pub(super) fn remove_legacy_files(&self, model: DictationModel) -> Result<(), String> {
        let manifest = self
            .recorded_legacy_manifest(model)
            .unwrap_or_else(|| SpeechManifest::desired(model));
        let model_snapshot = manifest.model.snapshot(&self.base);
        let mut targets = vec![model_snapshot.folder()];
        if !manifest.model.variant.is_empty() {
            targets.push(
                model_snapshot
                    .root
                    .join(".cache/huggingface/download")
                    .join(manifest.model.variant),
            );
        }
        if let Some(tokenizer) = manifest.tokenizer {
            targets.push(tokenizer.snapshot(&self.base).folder());
        }
        for target in targets {
            super::revision_store::remove_if_present(fs::remove_dir_all(target))
                .map_err(|e| e.to_string())?;
        }
        super::revision_store::remove_if_present(fs::remove_file(self.legacy_manifest_path(model)))
            .map_err(|e| e.to_string())
    }

    fn record_legacy_manifest(&self, model: DictationModel) {
        let path = self.legacy_manifest_path(model);
        if path.is_file() {
            return;
        }
        if let Some(directory) = path.parent()
            && fs::create_dir_all(directory).is_ok()
            && let Ok(bytes) = serde_json::to_vec(&SpeechManifest::desired(model))
        {
            let pending = path.with_extension("next");
            let _ = fs::write(&pending, bytes).and_then(|()| fs::rename(&pending, path));
        }
    }

    pub fn installed_paths(&self, model: DictationModel) -> Option<SpeechPaths> {
        self.active(model)
            .map(|(base, manifest)| manifest.paths(&base))
            .or_else(|| {
                self.legacy_manifest(model)
                    .map(|manifest| manifest.paths(&self.base))
            })
    }

    pub fn update_pending(&self, model: DictationModel) -> bool {
        let installed = self
            .active(model)
            .map(|(_, active)| active)
            .or_else(|| self.legacy_manifest(model));
        installed.is_some_and(|active| active.key() != SpeechManifest::desired(model).key())
    }

    pub fn stage_update(
        &self,
        model: DictationModel,
        available_bytes: Option<i64>,
        hub: &HubClient<'_>,
        cancel: Option<&AtomicBool>,
        progress: impl FnMut(f64),
    ) -> Result<SpeechPaths, DictationPrepareError> {
        let manifest = SpeechManifest::desired(model);
        let key = manifest.key();
        let staged = Self::new(self.revision_store(model).directory(&key));
        let paths = staged.prepare_all(model, true, available_bytes, hub, cancel, progress)?;
        fs::write(staged.base.join("verified"), key)
            .map_err(|error| DictationPrepareError::DownloadFailed(error.to_string()))?;
        Ok(SpeechPaths::from_catalog(model, paths))
    }

    pub fn activate_update(&self, model: DictationModel) -> Result<(), String> {
        let manifest = SpeechManifest::desired(model);
        let store = self.revision_store(model);
        let key = manifest.key();
        let stage = store.directory(&key);
        if fs::read_to_string(stage.join("verified")).ok().as_deref() != Some(key.as_str())
            || !manifest.complete(&stage)
        {
            return Err("The staged speech model is incomplete".into());
        }
        store.activate(&manifest)
    }

    pub fn clean_up_update(&self, model: DictationModel) -> Result<(), String> {
        let Some((_, active)) = self.active(model) else {
            return Ok(());
        };
        // Legacy VAD is shared by every legacy installation. Each staged
        // snapshot owns its detector and tokenizer.
        self.remove_legacy_files(model)?;
        self.revision_store(model)
            .clean(&active.key(), &SpeechManifest::desired(model).key())
    }

    pub(super) fn remove_model_revisions(&self, model: DictationModel) -> Result<(), String> {
        self.revision_store(model).remove()
    }

    pub fn prepare_installed(
        &self,
        model: DictationModel,
        download: bool,
        available_bytes: Option<i64>,
        hub: &HubClient<'_>,
        cancel: Option<&AtomicBool>,
        mut progress: impl FnMut(f64),
    ) -> Result<SpeechPaths, DictationPrepareError> {
        if let Some((base, active)) = self.active(model) {
            if download && active.key() == SpeechManifest::desired(model).key() {
                return Self::new(base)
                    .prepare_all(model, true, available_bytes, hub, cancel, progress)
                    .map(|paths| SpeechPaths::from_catalog(model, paths));
            }
            let paths = active.checked(&base, cancel)?;
            progress(1.0);
            return Ok(paths);
        }
        if let Some(legacy) = self.legacy_manifest(model)
            && legacy.key() != SpeechManifest::desired(model).key()
        {
            let paths = legacy.checked(&self.base, cancel)?;
            progress(1.0);
            return Ok(paths);
        }
        let paths = self.prepare_all(model, download, available_bytes, hub, cancel, progress)?;
        self.record_legacy_manifest(model);
        Ok(SpeechPaths::from_catalog(model, paths))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::snapshot::hash_file_git_blob_sha1;

    struct Fixture(PathBuf);
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn place(component: &Component, base: &Path) {
        let snapshot = component.snapshot(base);
        for required in &component.required {
            let relative = Path::new(&component.variant).join(required);
            let path = snapshot.root.join(&relative);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, b"verified fixture").unwrap();
            let meta = snapshot
                .root
                .join(".cache/huggingface/download")
                .join(format!("{}.metadata", relative.display()));
            fs::create_dir_all(meta.parent().unwrap()).unwrap();
            let hash = hash_file_git_blob_sha1(&path, 16, None).unwrap();
            fs::write(meta, format!("{}\n{hash}\n1", component.revision)).unwrap();
        }
    }

    #[test]
    fn keeps_legacy_speech_available_until_activation_and_preserves_neighbors() {
        let fixture =
            Fixture(std::env::temp_dir().join(format!("tlm-speech-update-{}", uuid::Uuid::new_v4())));
        let files = DictationModelFiles::new(fixture.0.clone());
        let model = DictationModel::Turbo;
        let mut legacy = SpeechManifest::desired(model);
        legacy.model.revision = "1".repeat(40);
        place(&legacy.model, &files.base);
        place(legacy.tokenizer.as_ref().unwrap(), &files.base);
        place(&legacy.detector, &files.base);
        let neighbor = files.root_for(model).join("another-variant");
        fs::create_dir_all(&neighbor).unwrap();

        let hub = HubClient::default();
        assert!(files.update_pending(model));
        assert!(files.activate_update(model).is_err());
        let old_paths = files
            .prepare_installed(model, false, None, &hub, None, |_| {})
            .unwrap();
        assert_eq!(old_paths, legacy.paths(&files.base));

        let desired = SpeechManifest::desired(model);
        let stage = files.revision_store(model).directory(&desired.key());
        place(&desired.model, &stage);
        place(desired.tokenizer.as_ref().unwrap(), &stage);
        place(&desired.detector, &stage);
        assert!(files.activate_update(model).is_err());
        fs::write(stage.join("verified"), desired.key()).unwrap();
        files.clean_up_update(model).unwrap();
        assert_eq!(
            files
                .prepare_installed(model, false, None, &hub, None, |_| {})
                .unwrap(),
            old_paths
        );

        files.activate_update(model).unwrap();
        let reopened = DictationModelFiles::new(fixture.0.clone());
        assert_eq!(
            reopened
                .prepare_installed(model, false, None, &hub, None, |_| {})
                .unwrap(),
            desired.paths(&stage)
        );
        assert!(!reopened.update_pending(model));
        reopened.clean_up_update(model).unwrap();
        assert!(!files.folder_for(model).exists());
        assert!(!old_paths.tokenizer.unwrap().exists());
        assert!(
            old_paths.detector.exists(),
            "Legacy dictation shares its detector"
        );
        assert!(neighbor.exists());
        reopened.remove(model).unwrap();
        assert!(!stage.exists());
        assert!(neighbor.exists());
    }
}
