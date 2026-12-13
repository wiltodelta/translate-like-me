use std::fs;
use std::io;
use std::path::{Path, PathBuf};

pub(super) struct RevisionStore(PathBuf);

impl RevisionStore {
    pub fn new(root: PathBuf) -> Self {
        Self(root)
    }

    pub fn directory(&self, key: &str) -> PathBuf {
        self.0.join(key)
    }

    pub fn read_active(&self) -> Option<Vec<u8>> {
        fs::read(self.0.join("active.json")).ok()
    }

    pub fn activate(&self, manifest: &impl serde::Serialize) -> Result<(), String> {
        let bytes = serde_json::to_vec(manifest).map_err(|e| e.to_string())?;
        let pending = self.0.join("active.next");
        fs::write(&pending, bytes)
            .and_then(|()| fs::rename(&pending, self.0.join("active.json")))
            .map_err(|e| e.to_string())
    }

    pub fn clean(&self, active: &str, desired: &str) -> Result<(), String> {
        for entry in fs::read_dir(&self.0).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            if valid_key(name) && name != active && name != desired {
                remove_if_present(fs::remove_dir_all(entry.path())).map_err(|e| e.to_string())?;
            }
        }
        Ok(())
    }

    pub fn remove(&self) -> Result<(), String> {
        remove_if_present(fs::remove_dir_all(&self.0)).map_err(|e| e.to_string())
    }
}

pub(super) fn valid_key(value: &str) -> bool {
    value
        .split('.')
        .all(|part| part.len() == 40 && part.bytes().all(|byte| byte.is_ascii_hexdigit()))
}

pub(super) fn metadata_revision(root: &Path, file: &str) -> Option<String> {
    let metadata = root
        .join(".cache/huggingface/download")
        .join(format!("{file}.metadata"));
    let contents = fs::read_to_string(metadata).ok()?;
    let revision = contents.lines().next()?;
    (revision.len() == 40 && valid_key(revision)).then(|| revision.to_owned())
}

pub(super) fn remove_if_present(result: io::Result<()>) -> io::Result<()> {
    match result {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}
