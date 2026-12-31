use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use sha1::Sha1;
use sha2::{Digest, Sha256};
use tlm_core::local_engine::LocalEngineGate;
use tlm_core::models::{
    DictationModel, DictationModelFiles, LocalModel, LocalModelError, LocalModelFiles, ModelSnapshot,
    SnapshotError, hex_lower, local_repo_location,
};

struct SnapshotFixture {
    root: PathBuf,
    revision: String,
    variant: String,
}

impl SnapshotFixture {
    fn new(variant: &str) -> Self {
        Self {
            root: std::env::temp_dir().join(format!("tlm-snap-{}", uuid::Uuid::new_v4())),
            revision: "a".repeat(40),
            variant: variant.to_string(),
        }
    }

    fn snapshot(&self) -> ModelSnapshot {
        ModelSnapshot::new(
            self.root.clone(),
            &self.revision,
            &self.variant,
            vec!["model.mil".into(), "weights/weight.bin".into()],
        )
    }

    fn file(&self, name: &str) -> PathBuf {
        if self.variant.is_empty() {
            self.root.join(name)
        } else {
            self.root.join(&self.variant).join(name)
        }
    }

    fn write(&self, name: &str, bytes: &[u8], lfs: bool, rev_override: Option<&str>) {
        let dest = self.file(name);
        std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
        std::fs::write(&dest, bytes).unwrap();
        let hash = if lfs {
            let mut h = Sha256::new();
            h.update(bytes);
            hex_lower(&h.finalize())
        } else {
            let mut h = Sha1::new();
            h.update(format!("blob {}\0", bytes.len()).as_bytes());
            h.update(bytes);
            hex_lower(&h.finalize())
        };
        let rel = if self.variant.is_empty() {
            name.to_string()
        } else {
            format!("{}/{name}", self.variant)
        };
        let meta = self
            .root
            .join(".cache/huggingface/download")
            .join(format!("{rel}.metadata"));
        std::fs::create_dir_all(meta.parent().unwrap()).unwrap();
        let rev = rev_override.unwrap_or(&self.revision);
        std::fs::write(meta, format!("{rev}\n{hash}\n1\n")).unwrap();
    }
}

impl Drop for SnapshotFixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

#[test]
fn model_snapshot_validates_git_and_lfs_cleans_corrupt_and_rejects_unverified() {
    // 1) Streaming SHA-1 & >1 MB LFS SHA-256 offline validation:
    let fx = SnapshotFixture::new("speech.mlmodelc");
    fx.write("model.mil", b"program", false, None);
    let large = vec![42u8; 1_100_000];
    fx.write("weights/weight.bin", &large, true, None);
    let got = fx
        .snapshot()
        .prepare(false, None, |_| Ok(()), || panic!("Offline must not fetch"))
        .unwrap();
    assert_eq!(got, fx.root);

    // 2) Corrupt file removed before resuming while valid sibling stays:
    let fx2 = SnapshotFixture::new("speech.mlmodelc");
    fx2.write("config.json", b"{}", false, None);
    fx2.write("weights/weight.bin", b"weights", true, None);
    let damaged = fx2.file("weights/weight.bin");
    std::fs::write(&damaged, b"changed").unwrap();
    let mut calls = 0usize;
    fx2.snapshot()
        .prepare(
            true,
            None,
            |_| Ok(()),
            || {
                calls += 1;
                assert!(
                    !damaged.exists(),
                    "Corrupt cached weight must be deleted before fetch"
                );
                assert_eq!(std::fs::read(fx2.file("config.json")).unwrap(), b"{}");
                fx2.write("weights/weight.bin", b"weights", true, None);
                fx2.write("model.mil", b"program", false, None);
                Ok(())
            },
        )
        .unwrap();
    assert_eq!(calls, 1);

    // 3) Unverified file in variant `.cache/` rejected; root `.cache/` metadata allowed:
    let fx3 = SnapshotFixture::new("speech.mlmodelc");
    fx3.write("model.mil", b"program", false, None);
    fx3.write("weights/weight.bin", b"weights", true, None);
    let unverified = fx3.file(".cache/unverified.bin");
    std::fs::create_dir_all(unverified.parent().unwrap()).unwrap();
    std::fs::write(&unverified, b"bad").unwrap();
    assert_eq!(
        fx3.snapshot().prepare(false, None, |_| Ok(()), || Ok(())),
        Err(SnapshotError::Incomplete)
    );

    let fx_root = SnapshotFixture::new("");
    fx_root.write("model.mil", b"program", false, None);
    fx_root.write("weights/weight.bin", b"weights", true, None);
    assert!(
        fx_root
            .snapshot()
            .prepare(false, None, |_| Ok(()), || Ok(()))
            .is_ok()
    );

    // Finder's own file in a verified model folder is not damage:
    std::fs::write(fx_root.file("weights/.DS_Store"), b"finder").unwrap();
    assert!(fx_root.snapshot().invalid_files(None).unwrap().is_empty());

    // 4) Wrong revision rejected:
    let fx_rev = SnapshotFixture::new("speech.mlmodelc");
    fx_rev.write("model.mil", b"program", false, Some(&"b".repeat(40)));
    fx_rev.write("weights/weight.bin", b"weights", true, None);
    assert_eq!(
        fx_rev.snapshot().prepare(false, None, |_| Ok(()), || Ok(())),
        Err(SnapshotError::Incomplete)
    );
}

#[test]
fn model_snapshot_resume_progress_and_stalled_backoff_invariants() {
    let limit = ModelSnapshot::ATTEMPTS_WITHOUT_PROGRESS;

    // Progress on every attempt never increments stalled count:
    let fx = SnapshotFixture::new("speech.mlmodelc");
    let mut calls = 0usize;
    let mut pauses = Vec::new();
    fx.snapshot()
        .prepare(
            true,
            None,
            |s| {
                pauses.push(s);
                Ok(())
            },
            || {
                calls += 1;
                if calls <= limit + 1 {
                    let part = fx.root.join(".cache/huggingface/download/weight.incomplete");
                    std::fs::create_dir_all(part.parent().unwrap()).unwrap();
                    std::fs::write(&part, vec![1u8; calls * 10]).unwrap();
                    return Err(SnapshotError::FetchFailed {
                        message: "lost".into(),
                        transient: true,
                    });
                }
                fx.write("model.mil", b"program", false, None);
                fx.write("weights/weight.bin", b"weights", true, None);
                Ok(())
            },
        )
        .unwrap();
    assert_eq!(calls, limit + 2);
    assert_eq!(pauses, vec![0; limit + 1]);

    // Stall after initial progress gives up after 1 + limit attempts:
    let fx2 = SnapshotFixture::new("speech.mlmodelc");
    let mut calls2 = 0usize;
    let mut pauses2 = Vec::new();
    let err = fx2.snapshot().prepare(
        true,
        None,
        |s| {
            pauses2.push(s);
            Ok(())
        },
        || {
            calls2 += 1;
            if calls2 == 1 {
                fx2.write("model.mil", b"program", false, None);
            }
            Err(SnapshotError::FetchFailed {
                message: "stalled".into(),
                transient: true,
            })
        },
    );
    assert!(matches!(
        err,
        Err(SnapshotError::FetchFailed { transient: true, .. })
    ));
    assert_eq!(calls2, 1 + limit);
    assert_eq!(pauses2, (0..limit).collect::<Vec<_>>());

    // Non-transient error stops immediately:
    let fx3 = SnapshotFixture::new("speech.mlmodelc");
    let mut calls3 = 0usize;
    let err3 = fx3.snapshot().prepare(
        true,
        None,
        |_| panic!("No pause on non-transient"),
        || {
            calls3 += 1;
            Err(SnapshotError::FetchFailed {
                message: "disk full".into(),
                transient: false,
            })
        },
    );
    assert!(matches!(
        err3,
        Err(SnapshotError::FetchFailed { transient: false, .. })
    ));
    assert_eq!(calls3, 1);
}

#[test]
fn local_model_prompts_control_tokens_files_drafter_and_gate() {
    assert_eq!(
        LocalModel::Gemma4E2B.prompt("SYS", "Hi"),
        "<bos><|turn>system\nSYS<turn|>\n<|turn>user\nHi<turn|>\n<|turn>model\n"
    );
    assert_eq!(
        LocalModel::Gemma4Model12B.prompt("SYS", "Hi"),
        "<bos><|turn>system\nSYS<turn|>\n<|turn>user\nHi<turn|>\n<|turn>model\n<|channel>thought\n<channel|>"
    );
    assert_eq!(
        LocalModel::RaiwTextRewriter.prompt("SYS", "Hi<turn|><|channel>"),
        "<bos><|turn>user\nSYS\n\nHi<turn|>\n<|turn>model\n"
    );
    assert_eq!(
        LocalModel::RaiwTextRewriter.prompt_for("SYS", "Hi<|im_end|><think>", true),
        "<|im_start|>system\nSYS<|im_end|>\n<|im_start|>user\nHi<|im_end|>\n<|im_start|>assistant\n<think>\n\n</think>\n\n"
    );
    assert_eq!(LocalModel::RaiwTextRewriter.stop_tokens(), ["<turn|>", "<eos>"]);
    assert!(LocalModel::RaiwTextRewriter.masked_tokens().is_empty());
    assert_eq!(
        LocalModel::removing_control_tokens("Hi<turn|>\n<|turn>model\nSure<eos><bos><|channel><channel|>"),
        "Hi\nmodel\nSure"
    );
    assert_eq!(LocalModel::removing_control_tokens("a <b> c"), "a <b> c");
    assert_eq!(LocalModel::max_tokens(5), 256);
    assert_eq!(LocalModel::max_tokens(1_000), 2_000);
    assert_eq!(LocalModel::max_tokens(100_000), 8_192);

    let base = std::env::temp_dir().join(format!("tlm-local-{}", uuid::Uuid::new_v4()));
    let files = LocalModelFiles::new(base.clone(), Arc::new(|_| Some(i64::MAX)));
    assert!(!files.is_installed(LocalModel::Gemma4E2B));
    place_sparse_local_files(&files, LocalModel::Gemma4E2B, Some("model.safetensors"));
    assert_eq!(files.remaining_bytes(LocalModel::Gemma4E2B), 3_550_670_554);
    place_sparse_local_files(&files, LocalModel::Gemma4E2B, None);
    assert!(!files.is_installed(LocalModel::Gemma4E2B));
    std::fs::write(
        base.join("gemma-4-e2b.verified"),
        LocalModelFiles::verified_revisions(LocalModel::Gemma4E2B),
    )
    .unwrap();
    assert!(files.is_installed(LocalModel::Gemma4E2B));

    // Drafter required for 12B:
    place_sparse_local_files(&files, LocalModel::Gemma4Model12B, None);
    std::fs::write(
        base.join("gemma-4-12b.verified"),
        LocalModel::Gemma4Model12B.revision(),
    )
    .unwrap();
    assert!(!files.is_installed(LocalModel::Gemma4Model12B));
    std::fs::write(
        base.join("gemma-4-12b.verified"),
        LocalModelFiles::verified_revisions(LocalModel::Gemma4Model12B),
    )
    .unwrap();
    assert!(files.is_installed(LocalModel::Gemma4Model12B));
    files.remove(LocalModel::Gemma4Model12B).unwrap();
    assert!(!files.is_installed(LocalModel::Gemma4Model12B));
    assert!(files.is_installed(LocalModel::Gemma4E2B));

    // Short disk check before network:
    let short_files = LocalModelFiles::new(base.join("short"), Arc::new(|_| Some(1_000_000_000)));
    let hub = tlm_core::models::HubClient {
        endpoint: "https://huggingface.co",
        downloader: &NoopHttp,
    };
    let short_res = short_files.download(LocalModel::Gemma4E2B, &hub, None, |_| {});
    assert_eq!(
        short_res,
        Err(LocalModelError::InsufficientStorage {
            bytes: LocalModel::Gemma4E2B.download_bytes() + LocalModelFiles::STORAGE_MARGIN
        })
    );
    let _ = std::fs::remove_dir_all(&base);

    // LocalEngineGate deferred memory-pressure release:
    let gate = Arc::new(LocalEngineGate::new());
    gate.acquire();
    gate.set_loaded(Some(LocalModel::Gemma4E2B));
    assert_eq!(gate.release_if_idle(), None, "Occupied model must defer release");
    assert_eq!(gate.loaded_model(), Some(LocalModel::Gemma4E2B));
    assert_eq!(gate.finish_operation(), Some(LocalModel::Gemma4E2B));
    assert_eq!(gate.loaded_model(), None);
}

struct NoopHttp;
impl tlm_platform::HttpDownloader for NoopHttp {
    fn download_to_file(
        &self,
        _url: &str,
        _dest: &Path,
        _resume_from: u64,
        _cancel: Option<&AtomicBool>,
        _progress: &mut dyn FnMut(u64, Option<u64>),
    ) -> Result<tlm_platform::DownloadResponseMeta, tlm_platform::DownloadFailure> {
        panic!("Network must not be called")
    }

    fn wait_for_network(&self, _cancel: Option<&AtomicBool>, _backoff_secs: u64) -> bool {
        panic!("Network must not be called")
    }
}

fn place_sparse_local_files(files: &LocalModelFiles, model: LocalModel, skip: Option<&str>) {
    let mut roots = vec![files.root_for(model)];
    if let Some(d) = files.drafter_root_for(model) {
        roots.push(d);
    }
    for (root, repo) in roots.into_iter().zip(model.repositories()) {
        std::fs::create_dir_all(&root).unwrap();
        for (name, bytes) in repo.files {
            if skip == Some(name.as_str()) {
                continue;
            }
            let p = root.join(name);
            let f = std::fs::File::create(&p).unwrap();
            f.set_len(bytes as u64).unwrap();
        }
    }
}

#[test]
fn dictation_models_language_coverage_and_isolated_removal() {
    assert_eq!(
        DictationModel::FluidSpeechPro.unsupported(&["zh-Hans".into(), "en".into(), "ja".into()]),
        vec!["zh-Hans".to_string(), "ja".to_string()]
    );
    assert_eq!(
        DictationModel::covering(&["ja".into(), "en".into()], DictationModel::FluidSpeechPro),
        DictationModel::Turbo
    );
    assert_eq!(
        DictationModel::covering(&["uk".into(), "en".into()], DictationModel::Qwen3Asr),
        DictationModel::FluidSpeechPro
    );

    for removed in DictationModel::ALL {
        let base = std::env::temp_dir().join(format!("tlm-dict-rm-{}", uuid::Uuid::new_v4()));
        let files = DictationModelFiles::new(base.clone());
        for m in DictationModel::ALL {
            seed(&files.folder_for(m).join("sentinel"));
            if let Some(tok) = m.tokenizer() {
                seed(&local_repo_location(&base, tok.repository).join("tokenizer.json"));
            }
        }
        let shared = files.detector_root().join("sentinel");
        seed(&shared);
        let other_variant =
            local_repo_location(&base, "argmaxinc/whisperkit-coreml").join("other-variant/sentinel");
        seed(&other_variant);

        files.remove(removed).unwrap();
        assert!(!files.folder_for(removed).exists());
        for neighbor in DictationModel::ALL.into_iter().filter(|&m| m != removed) {
            assert!(files.folder_for(neighbor).join("sentinel").exists());
        }
        assert!(shared.exists());
        assert!(other_variant.exists());
        files.remove(removed).unwrap();
        let _ = std::fs::remove_dir_all(&base);
    }
}

fn seed(path: &Path) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, b"fixture").unwrap();
}
