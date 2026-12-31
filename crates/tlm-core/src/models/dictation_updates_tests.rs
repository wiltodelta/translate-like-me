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
fn keeps_core_ml_whisper_available_until_mlx_is_active_and_preserves_neighbors() {
    let fixture = Fixture(std::env::temp_dir().join(format!("tlm-speech-update-{}", uuid::Uuid::new_v4())));
    let files = DictationModelFiles::new(fixture.0.clone());
    let model = DictationModel::Turbo;
    let mut legacy = SpeechManifest::desired(model);
    legacy.model = Component::previous(model).unwrap();
    place(&legacy.model, &files.base);
    place(legacy.tokenizer.as_ref().unwrap(), &files.base);
    place(&legacy.detector, &files.base);
    let old_model = legacy.model.snapshot(&files.base);
    let neighbor = old_model.root.join("another-variant");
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
    assert!(!old_model.folder().exists());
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

#[test]
fn keeps_an_older_revision_of_the_same_repository_until_activation() {
    let fixture = Fixture(std::env::temp_dir().join(format!("tlm-speech-rev-{}", uuid::Uuid::new_v4())));
    let files = DictationModelFiles::new(fixture.0.clone());
    let model = DictationModel::FluidSpeechPro;
    let mut legacy = SpeechManifest::desired(model);
    legacy.model.revision = "1".repeat(40);
    place(&legacy.model, &files.base);
    place(&legacy.detector, &files.base);
    assert!(files.update_pending(model));
    assert_eq!(files.installed_paths(model), Some(legacy.paths(&files.base)));
}

#[test]
fn removal_deletes_new_files_beside_a_recorded_core_ml_manifest() {
    let fixture = Fixture(std::env::temp_dir().join(format!("tlm-speech-remove-{}", uuid::Uuid::new_v4())));
    let files = DictationModelFiles::new(fixture.0.clone());
    let model = DictationModel::Turbo;
    let desired = SpeechManifest::desired(model);
    let mut legacy = SpeechManifest::desired(model);
    legacy.model = Component::previous(model).unwrap();
    place(&legacy.model, &files.base);
    place(&desired.model, &files.base);
    let record = files.legacy_manifest_path(model);
    fs::create_dir_all(record.parent().unwrap()).unwrap();
    fs::write(&record, serde_json::to_vec(&legacy).unwrap()).unwrap();

    files.remove_legacy_files(model).unwrap();
    assert!(!legacy.model.snapshot(&files.base).folder().exists());
    assert!(!desired.model.snapshot(&files.base).folder().exists());
    assert!(!record.exists());
}
