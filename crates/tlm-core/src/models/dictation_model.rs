use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use serde::{Deserialize, Serialize};
use tlm_platform::{application_support_dir, system_free_size};

use crate::dictation::language_pref::DictationLanguagePreference;
use crate::models::hub::{HubClient, local_repo_location};
use crate::models::snapshot::{ModelSnapshot, SnapshotError, hash_file_sha256};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum DictationModel {
    #[serde(rename = "fluid-speech-pro")]
    FluidSpeechPro,
    #[serde(rename = "turbo")]
    Turbo,
    #[serde(rename = "qwen3ASR")]
    Qwen3Asr,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TokenizerSpec {
    pub repository: &'static str,
    pub revision: &'static str,
    pub files: &'static [(&'static str, &'static str)],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DictationError {
    NotReady,
    Microphone,
    InsufficientStorage,
    RecognitionLimit,
    Cancelled,
}

const TURBO_TOKENIZER_FILES: [(&str, &str); 2] = [
    (
        "tokenizer.json",
        "297b13372ac43916285644fb9687add3cc62ee2a1adb60da3dc25cc94c1871fd",
    ),
    (
        "tokenizer_config.json",
        "844b642c73a91359722f47b35705f7174686df33d252695d8572cf9ac03a6389",
    ),
];

const COREML_PARTS: [&str; 4] = [
    "coremldata.bin",
    "metadata.json",
    "model.mil",
    "weights/weight.bin",
];

// Whisper multilingual language codes from Constants.languageCodes (OpenAI Whisper 99 languages + cantonese).
pub const WHISPER_LANGUAGE_CODES: [&str; 100] = [
    "en", "zh", "de", "es", "ru", "ko", "fr", "ja", "pt", "tr", "pl", "ca", "nl", "ar", "sv", "it", "id",
    "hi", "fi", "vi", "he", "uk", "el", "ms", "cs", "ro", "da", "hu", "ta", "no", "th", "ur", "hr", "bg",
    "lt", "la", "mi", "ml", "cy", "sk", "te", "fa", "lv", "bn", "sr", "az", "sl", "kn", "et", "mk", "br",
    "eu", "is", "hy", "ne", "mn", "bs", "kk", "sq", "sw", "gl", "mr", "pa", "si", "km", "sn", "yo", "so",
    "af", "oc", "ka", "be", "tg", "sd", "gu", "am", "yi", "lo", "uz", "fo", "ht", "ps", "tk", "nn", "mt",
    "sa", "lb", "my", "bo", "tl", "mg", "as", "tt", "haw", "ln", "ha", "ba", "jw", "su", "yue",
];

pub const FLUID_SPEECH_CODES: [&str; 25] = [
    "bg", "cs", "da", "de", "el", "en", "es", "et", "fi", "fr", "hr", "hu", "it", "lt", "lv", "mt", "nl",
    "pl", "pt", "ro", "ru", "sk", "sl", "sv", "uk",
];

pub const QWEN_LANGUAGES: [&str; 30] = [
    "Chinese",
    "English",
    "Cantonese",
    "Arabic",
    "German",
    "French",
    "Spanish",
    "Portuguese",
    "Indonesian",
    "Italian",
    "Korean",
    "Russian",
    "Thai",
    "Vietnamese",
    "Japanese",
    "Turkish",
    "Hindi",
    "Malay",
    "Dutch",
    "Swedish",
    "Danish",
    "Finnish",
    "Polish",
    "Czech",
    "Filipino",
    "Persian",
    "Greek",
    "Romanian",
    "Hungarian",
    "Macedonian",
];

impl DictationModel {
    pub const ALL: [Self; 3] = [Self::FluidSpeechPro, Self::Turbo, Self::Qwen3Asr];
    pub const DETECTOR_REPO: &'static str = "FluidInference/silero-vad-coreml";
    pub const DETECTOR_REVISION: &'static str = "b419383c55c110e2c9271fa6ee0ea83d03c70d96";
    pub const DETECTOR_MODEL: &'static str = "silero-vad-unified-256ms-v6.2.1.mlmodelc";

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::FluidSpeechPro => "fluid-speech-pro",
            Self::Turbo => "turbo",
            Self::Qwen3Asr => "qwen3ASR",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "fluid-speech-pro" => Some(Self::FluidSpeechPro),
            "turbo" => Some(Self::Turbo),
            "qwen3ASR" => Some(Self::Qwen3Asr),
            _ => None,
        }
    }

    pub const fn title(self) -> &'static str {
        match self {
            Self::FluidSpeechPro => "Fluid Speech Pro (8-bit)",
            Self::Turbo => "Whisper large-v3-turbo",
            Self::Qwen3Asr => "Qwen3-ASR 1.7B (8-bit)",
        }
    }

    pub const fn variant(self) -> &'static str {
        match self {
            Self::FluidSpeechPro | Self::Qwen3Asr => "",
            Self::Turbo => "openai_whisper-large-v3-v20240930_626MB",
        }
    }

    pub const fn repository(self) -> &'static str {
        match self {
            Self::FluidSpeechPro => "FluidVoice-Labs/fluid-speech-pro-mlx",
            Self::Turbo => "argmaxinc/whisperkit-coreml",
            Self::Qwen3Asr => "mlx-community/Qwen3-ASR-1.7B-8bit",
        }
    }

    pub const fn revision(self) -> &'static str {
        match self {
            Self::FluidSpeechPro => "aeb1d4e43487586b15d86c0a1dd4511e1cf6b7a0",
            Self::Turbo => "0f63a7800b00dd0226abd051b906c246e1907482",
            Self::Qwen3Asr => "a8379a2e2f9e313c9292cdf1af4055ab56d50d55",
        }
    }

    pub fn required_files(self) -> Vec<String> {
        match self {
            Self::FluidSpeechPro => vec!["config.json".into(), "model.8bit.safetensors".into()],
            Self::Qwen3Asr => vec![
                "config.json".into(),
                "model.safetensors".into(),
                "vocab.json".into(),
                "merges.txt".into(),
                "tokenizer_config.json".into(),
            ],
            Self::Turbo => ["MelSpectrogram", "AudioEncoder", "TextDecoder"]
                .into_iter()
                .flat_map(|comp| {
                    COREML_PARTS
                        .into_iter()
                        .map(move |part| format!("{comp}.mlmodelc/{part}"))
                })
                .collect(),
        }
    }

    pub const fn tokenizer(self) -> Option<TokenizerSpec> {
        match self {
            Self::FluidSpeechPro | Self::Qwen3Asr => None,
            Self::Turbo => Some(TokenizerSpec {
                repository: "openai/whisper-large-v3-turbo",
                revision: "41f01f3fe87f28c78e2fbf8b568835947dd65ed9",
                files: &TURBO_TOKENIZER_FILES,
            }),
        }
    }

    pub fn recognizes(self, identifier: &str) -> bool {
        static FLUID_SET: std::sync::OnceLock<HashSet<String>> = std::sync::OnceLock::new();
        static WHISPER_SET: std::sync::OnceLock<HashSet<String>> = std::sync::OnceLock::new();
        static QWEN_VEC: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();

        let pref = DictationLanguagePreference::new(&[identifier.to_string()]);
        match self {
            Self::FluidSpeechPro => {
                let set =
                    FLUID_SET.get_or_init(|| FLUID_SPEECH_CODES.into_iter().map(String::from).collect());
                !pref.resolved_codes(set).is_empty()
            }
            Self::Turbo => {
                let set = WHISPER_SET
                    .get_or_init(|| WHISPER_LANGUAGE_CODES.into_iter().map(String::from).collect());
                !pref.resolved_codes(set).is_empty()
            }
            Self::Qwen3Asr => {
                let list = QWEN_VEC.get_or_init(|| QWEN_LANGUAGES.into_iter().map(String::from).collect());
                !pref.resolved_names(list).is_empty()
            }
        }
    }

    pub fn unsupported(self, identifiers: &[String]) -> Vec<String> {
        let mut seen = HashSet::new();
        identifiers
            .iter()
            .filter(|id| seen.insert((*id).clone()) && !self.recognizes(id))
            .cloned()
            .collect()
    }

    pub fn covering(identifiers: &[String], preferred: Self) -> Self {
        std::iter::once(preferred)
            .chain(Self::ALL.into_iter().filter(|&m| m != preferred))
            .min_by_key(|m| m.unsupported(identifiers).len())
            .unwrap_or(preferred)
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
    ) -> Result<PathBuf, DictationError> {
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
    ) -> Result<PathBuf, DictationError> {
        let tok = model.tokenizer().ok_or(DictationError::NotReady)?;
        let root = local_repo_location(&self.base, tok.repository);

        let is_valid = |name: &str, expected: &str| -> bool {
            let file = root.join(name);
            hash_file_sha256(&file, cancel)
                .map(|h| h == expected)
                .unwrap_or(false)
        };

        let missing: Vec<(&str, &str)> = tok
            .files
            .iter()
            .copied()
            .filter(|(n, exp)| !is_valid(n, exp))
            .collect();
        if missing.is_empty() {
            return Ok(root);
        }
        if !download {
            return Err(DictationError::NotReady);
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

        if tok.files.iter().all(|(n, exp)| is_valid(n, exp)) {
            Ok(root)
        } else {
            Err(DictationError::NotReady)
        }
    }

    pub fn prepare_speech_detector(
        &self,
        download: bool,
        hub: &HubClient<'_>,
        cancel: Option<&AtomicBool>,
        mut progress: impl FnMut(f64),
    ) -> Result<PathBuf, DictationError> {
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
    ) -> Result<(PathBuf, Option<PathBuf>, PathBuf), DictationError> {
        let _ = std::fs::create_dir_all(&self.base);
        let free = available_bytes
            .or_else(|| system_free_size(&self.base))
            .unwrap_or(0);
        if free < Self::MIN_PREPARATION_STORAGE {
            return Err(DictationError::InsufficientStorage);
        }
        let model_root = self.prepare_models(model, download, hub, cancel, &mut progress)?;
        if cancel.is_some_and(|c| c.load(Ordering::Acquire)) {
            return Err(DictationError::Cancelled);
        }
        let tok_root = if model.tokenizer().is_some() {
            Some(self.prepare_tokenizer(model, download, hub, cancel, &mut progress)?)
        } else {
            None
        };
        if cancel.is_some_and(|c| c.load(Ordering::Acquire)) {
            return Err(DictationError::Cancelled);
        }
        let det_root = self.prepare_speech_detector(download, hub, cancel, |f| progress(0.95 + f * 0.05))?;
        if cancel.is_some_and(|c| c.load(Ordering::Acquire)) {
            return Err(DictationError::Cancelled);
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

fn map_snapshot_err(err: SnapshotError) -> DictationError {
    match err {
        SnapshotError::Cancelled => DictationError::Cancelled,
        other => {
            tlm_platform::Logger::new("dictation")
                .error(&format!("Dictation model snapshot failed: {other:?}"));
            DictationError::NotReady
        }
    }
}
