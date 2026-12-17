use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::local_model::{LocalModel, LocalModelFiles, LocalModelRepository};
use super::revision_store::remove_if_present;

const MODEL: LocalModel = LocalModel::RaiwTextRewriter;
// The flat cache predates stored manifests. Keep the last flat layout for
// each model so a user can skip releases before migrating.
const LEGACY_REWRITER: LegacyPart = (
    "wiltodelta/raiw-text-rewriter-9b-mlx-4bit",
    "f97246c3a914487130fff976503ee144f403bfb9",
    &[
        ("config.json", 2_392),
        ("generation_config.json", 116),
        ("model.safetensors.index.json", 81_194),
        ("tokenizer.json", 19_989_339),
        ("tokenizer_config.json", 1_502),
        ("model.safetensors", 5_038_161_163),
    ],
);
const LEGACY_GEMMA_12B: &[LegacyPart] = &[
    (
        "mlx-community/gemma-4-12B-it-4bit",
        "73bcf09092aa277861d5a191b989b666f7f32e8f",
        &[
            ("config.json", 5_415),
            ("generation_config.json", 260),
            ("processor_config.json", 868),
            ("model.safetensors.index.json", 135_329),
            ("tokenizer.json", 32_169_626),
            ("tokenizer_config.json", 2_719),
            ("model-00001-of-00002.safetensors", 5_351_756_584),
            ("model-00002-of-00002.safetensors", 1_389_282_927),
        ],
    ),
    (
        "mlx-community/gemma-4-12B-it-assistant-4bit",
        "537797012376cd600cf94c16d880d0db51a98be5",
        &[
            ("config.json", 2_950),
            ("model.safetensors.index.json", 6_528),
            ("model.safetensors", 237_894_098),
        ],
    ),
];
const LEGACY_GEMMA_E2B: &[LegacyPart] = &[(
    "mlx-community/gemma-4-e2b-it-4bit",
    "238767527555cb75a05732a84dff5d6ba0dd6809",
    &[
        ("config.json", 6_395),
        ("generation_config.json", 208),
        ("model.safetensors.index.json", 218_323),
        ("tokenizer.json", 32_169_626),
        ("tokenizer_config.json", 2_740),
        ("model.safetensors", 3_550_670_554),
    ],
)];
type LegacyPart = (&'static str, &'static str, &'static [(&'static str, i64)]);

fn flat_layout(model: LocalModel) -> Vec<LocalModelRepository> {
    let parts = match model {
        LocalModel::Gemma4Model12B => LEGACY_GEMMA_12B,
        LocalModel::Gemma4E2B => LEGACY_GEMMA_E2B,
        LocalModel::RaiwTextRewriter => std::slice::from_ref(&LEGACY_REWRITER),
    };
    parts
        .iter()
        .map(|(repository, revision, files)| LocalModelRepository {
            repository: (*repository).into(),
            revision: (*revision).into(),
            files: files.iter().map(|(name, size)| ((*name).into(), *size)).collect(),
        })
        .collect()
}

impl LocalModelFiles {
    fn revision_store(&self, model: LocalModel) -> super::revision_store::RevisionStore {
        let folder = if model == MODEL {
            self.base.join("rewriter-revisions")
        } else {
            self.base.join("model-revisions").join(model.as_str())
        };
        super::revision_store::RevisionStore::new(folder)
    }

    pub(super) fn staged_model(&self, model: LocalModel) -> Self {
        let key = revision_key(&model.repositories());
        Self::new(
            self.revision_store(model).directory(&key),
            Arc::clone(&self.storage_fn),
        )
    }

    fn active_model(&self, model: LocalModel) -> Option<(Self, Vec<LocalModelRepository>)> {
        let store = self.revision_store(model);
        let bytes = store.read_active()?;
        let parts: Vec<LocalModelRepository> = serde_json::from_slice(&bytes)
            .or_else(|_| serde_json::from_slice::<LocalModelRepository>(&bytes).map(|part| vec![part]))
            .ok()?;
        let key = revision_key(&parts);
        if !valid_parts(&parts) {
            return None;
        }
        let files = Self::new(store.directory(&key), Arc::clone(&self.storage_fn));
        files.matches_manifest(model, &parts).then_some((files, parts))
    }

    pub(super) fn legacy_manifest_path(&self, model: LocalModel) -> PathBuf {
        self.base.join(format!("{}.manifest", model.as_str()))
    }

    fn flat_manifest(&self, model: LocalModel) -> Vec<LocalModelRepository> {
        if let Ok(bytes) = fs::read(self.legacy_manifest_path(model))
            && let Ok(parts) = serde_json::from_slice::<Vec<LocalModelRepository>>(&bytes)
            && valid_parts(&parts)
        {
            return parts;
        }
        flat_layout(model)
    }

    fn legacy_manifest(&self, model: LocalModel) -> Option<Vec<LocalModelRepository>> {
        let parts = self.flat_manifest(model);
        self.matches_manifest(model, &parts).then_some(parts)
    }

    pub(super) fn legacy_model(&self, model: LocalModel) -> bool {
        self.legacy_manifest(model).is_some()
    }

    pub(super) fn legacy_model_roots(&self, model: LocalModel) -> Option<(PathBuf, Option<PathBuf>)> {
        self.legacy_manifest(model).map(|parts| self.roots_for(&parts))
    }

    pub(super) fn active_model_roots(&self, model: LocalModel) -> Option<(PathBuf, Option<PathBuf>)> {
        self.active_model(model)
            .map(|(files, parts)| files.roots_for(&parts))
    }

    pub fn installed_minimum_memory(model: LocalModel, root: &Path) -> u64 {
        if model == MODEL && root.ends_with(LEGACY_REWRITER.0) {
            return 16 << 30;
        }
        model.minimum_memory()
    }

    pub fn installed_uses_legacy_qwen(model: LocalModel, root: &Path) -> bool {
        #[derive(serde::Deserialize)]
        struct ModelConfig {
            model_type: Option<String>,
        }
        if model != MODEL {
            return false;
        }
        if root.ends_with(LEGACY_REWRITER.0) {
            return true;
        }
        let Ok(bytes) = fs::read(root.join("config.json")) else {
            return false;
        };
        serde_json::from_slice::<ModelConfig>(&bytes)
            .ok()
            .and_then(|config| config.model_type)
            .is_some_and(|model_type| model_type.starts_with("qwen"))
    }

    pub fn model_update_pending(&self, model: LocalModel) -> bool {
        if let Some((_, parts)) = self.active_model(model) {
            return revision_key(&parts) != revision_key(&model.repositories());
        }
        self.legacy_model(model) && !self.is_verified(model)
    }

    pub fn staged_model_roots(&self, model: LocalModel) -> Option<(PathBuf, Option<PathBuf>)> {
        let staged = self.staged_model(model);
        staged
            .is_verified(model)
            .then(|| staged.roots_for(&model.repositories()))
    }

    fn roots_for(&self, parts: &[LocalModelRepository]) -> (PathBuf, Option<PathBuf>) {
        (
            self.root_of(&parts[0]),
            parts.get(1).map(|part| self.root_of(part)),
        )
    }

    // The engine calls this only after the staged runtime has generated a result.
    pub fn activate_model(&self, model: LocalModel) -> Result<(), String> {
        if self.staged_model_roots(model).is_none() {
            return Err("The staged model is incomplete".into());
        }
        self.revision_store(model).activate(&model.repositories())
    }

    pub fn clean_up_model(&self, model: LocalModel) -> Result<(), String> {
        let Some((_, active)) = self.active_model(model) else {
            return Ok(());
        };
        self.remove_legacy_model(model)?;
        self.revision_store(model)
            .clean(&revision_key(&active), &revision_key(&model.repositories()))
    }

    pub(super) fn remove_legacy_model(&self, model: LocalModel) -> Result<(), String> {
        let parts = self.flat_manifest(model);
        for part in &parts {
            let shared = LocalModel::ALL
                .into_iter()
                .filter(|other| *other != model)
                .flat_map(LocalModel::repositories)
                .any(|other| other.repository == part.repository);
            if !shared {
                remove_if_present(fs::remove_dir_all(self.root_of(part))).map_err(|e| e.to_string())?;
            }
        }
        remove_if_present(fs::remove_file(self.marker_for(model))).map_err(|e| e.to_string())?;
        remove_if_present(fs::remove_file(self.legacy_manifest_path(model))).map_err(|e| e.to_string())
    }

    pub(super) fn remove_model_revisions(&self, model: LocalModel) -> Result<(), String> {
        self.revision_store(model).remove()
    }
}

impl LocalModel {
    pub fn prompt_head_for(self, system: &str, legacy_qwen: bool) -> String {
        if legacy_qwen && self == MODEL {
            format!("<|im_start|>system\n{system}<|im_end|>\n<|im_start|>user\n")
        } else {
            self.prompt_head(system)
        }
    }

    pub fn prompt_for(self, system: &str, text: &str, legacy_qwen: bool) -> String {
        if legacy_qwen && self == MODEL {
            let head = self.prompt_head_for(system, true);
            let input = super::local_model::strip_tokens(
                text,
                &[
                    "<|im_start|>",
                    "<|im_end|>",
                    "<|endoftext|>",
                    "<think>",
                    "</think>",
                ],
            );
            format!("{head}{input}<|im_end|>\n<|im_start|>assistant\n<think>\n\n</think>\n\n")
        } else {
            self.prompt(system, text)
        }
    }
}

fn valid_parts(parts: &[LocalModelRepository]) -> bool {
    (1..=2).contains(&parts.len())
        && super::revision_store::valid_key(&revision_key(parts))
        && parts.iter().all(|part| {
            !part.files.is_empty()
                && safe_path(&part.repository, 2)
                && part
                    .files
                    .iter()
                    .all(|(name, size)| safe_path(name, 1) && *size > 0)
        })
}

fn revision_key(parts: &[LocalModelRepository]) -> String {
    parts
        .iter()
        .map(|part| part.revision.as_str())
        .collect::<Vec<_>>()
        .join(".")
}

fn safe_path(value: &str, components: usize) -> bool {
    use std::path::Component;
    let path = Path::new(value);
    path.components().count() == components
        && path.components().all(|part| matches!(part, Component::Normal(_)))
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixture(PathBuf);

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn place_files<'a>(root: &Path, files: impl IntoIterator<Item = (&'a str, i64)>) {
        fs::create_dir_all(root).unwrap();
        for (name, size) in files {
            fs::File::create(root.join(name))
                .unwrap()
                .set_len(size.try_into().unwrap())
                .unwrap();
        }
    }

    #[test]
    fn rewriter_keeps_old_installation_until_activation_and_cleans_it_after_restart() {
        let fixture = Fixture(std::env::temp_dir().join(format!("tlm-rewriter-{}", uuid::Uuid::new_v4())));
        let files = LocalModelFiles::new(fixture.0.clone(), Arc::new(|_| Some(i64::MAX)));
        let legacy = files.root_of(&flat_layout(MODEL)[0]);
        place_files(&legacy, LEGACY_REWRITER.2.iter().copied());
        fs::write(files.marker_for(MODEL), LEGACY_REWRITER.1).unwrap();
        let neighbor = files.root_for(LocalModel::Gemma4E2B);
        fs::create_dir_all(&neighbor).unwrap();
        let staged = files.staged_model(MODEL);
        let part = MODEL.repositories().remove(0);
        let staged_root = staged.root_of(&part);

        assert!(files.model_update_pending(MODEL));
        assert!(files.activate_model(MODEL).is_err());
        assert_eq!(files.root_for(MODEL), legacy);

        place_files(
            &staged_root,
            part.files.iter().map(|(name, size)| (name.as_str(), *size)),
        );
        fs::write(staged.marker_for(MODEL), MODEL.revision()).unwrap();
        assert_eq!(
            files.staged_model_roots(MODEL).map(|entry| entry.0),
            Some(staged_root.clone())
        );
        files.clean_up_model(MODEL).unwrap();
        assert_eq!(files.root_for(MODEL), legacy);
        assert!(legacy.exists());

        files.activate_model(MODEL).unwrap();
        let reopened = LocalModelFiles::new(fixture.0.clone(), Arc::new(|_| Some(i64::MAX)));
        assert_eq!(reopened.root_for(MODEL), staged_root);
        assert!(!reopened.model_update_pending(MODEL));
        assert!(legacy.exists());
        reopened.clean_up_model(MODEL).unwrap();
        reopened.clean_up_model(MODEL).unwrap();
        assert!(reopened.is_installed(MODEL));
        assert!(!legacy.exists());
        assert!(neighbor.exists());

        reopened.remove(MODEL).unwrap();
        assert!(!reopened.is_installed(MODEL));
        assert!(!staged_root.exists());
        assert!(neighbor.exists());
    }
    #[test]
    fn a_drafter_only_update_switches_both_components_and_removes_the_old_snapshot() {
        let fixture =
            Fixture(std::env::temp_dir().join(format!("tlm-drafter-update-{}", uuid::Uuid::new_v4())));
        let files = LocalModelFiles::new(fixture.0.clone(), Arc::new(|_| Some(i64::MAX)));
        let model = LocalModel::Gemma4Model12B;
        let mut previous = model.repositories();
        previous[1].revision = "2".repeat(40);
        let key = revision_key(&previous);
        let store = files.revision_store(model);
        let older = LocalModelFiles::new(store.directory(&key), Arc::clone(&files.storage_fn));
        let stage = files.staged_model(model);
        for (slot, parts) in [(&older, &previous), (&stage, &model.repositories())] {
            for part in parts {
                place_files(
                    &slot.root_of(part),
                    part.files.iter().map(|(name, size)| (name.as_str(), *size)),
                );
            }
            let marker = parts
                .iter()
                .map(|part| part.revision.as_str())
                .collect::<Vec<_>>()
                .join("\n");
            fs::write(slot.marker_for(model), marker).unwrap();
        }

        store.activate(&previous).unwrap();
        assert!(files.model_update_pending(model));
        assert_eq!(files.root_for(model), older.root_of(&previous[0]));
        assert_eq!(files.drafter_root_for(model), Some(older.root_of(&previous[1])));
        files.clean_up_model(model).unwrap();
        assert!(older.base.exists() && stage.base.exists());

        files.activate_model(model).unwrap();
        assert_eq!(files.root_for(model), stage.root_of(&previous[0]));
        assert_eq!(files.drafter_root_for(model), Some(stage.root_of(&previous[1])));
        assert!(!files.model_update_pending(model));
        files.clean_up_model(model).unwrap();
        assert!(!older.base.exists());
        assert!(stage.base.exists());
    }

    #[test]
    fn installed_uses_legacy_qwen_identifies_qwen_rewriter_snapshots() {
        let fixture = Fixture(std::env::temp_dir().join(format!("tlm-qwen-detect-{}", uuid::Uuid::new_v4())));
        let legacy_9b = fixture.0.join(LEGACY_REWRITER.0);
        let qwen_4b = fixture.0.join("qwen-4b");
        let gemma_4b = fixture.0.join("gemma-4b");
        fs::create_dir_all(&qwen_4b).unwrap();
        fs::create_dir_all(&gemma_4b).unwrap();
        fs::write(qwen_4b.join("config.json"), br#"{"model_type":"qwen3_5"}"#).unwrap();
        fs::write(gemma_4b.join("config.json"), br#"{"model_type":"gemma4"}"#).unwrap();

        assert!(LocalModelFiles::installed_uses_legacy_qwen(MODEL, &legacy_9b));
        assert!(LocalModelFiles::installed_uses_legacy_qwen(MODEL, &qwen_4b));
        assert!(!LocalModelFiles::installed_uses_legacy_qwen(MODEL, &gemma_4b));
        assert!(!LocalModelFiles::installed_uses_legacy_qwen(
            LocalModel::Gemma4E2B,
            &qwen_4b
        ));
    }
}
