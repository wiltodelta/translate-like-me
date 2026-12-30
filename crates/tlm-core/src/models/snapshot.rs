use std::collections::HashMap;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use sha1::Sha1;
use sha2::{Digest, Sha256};
use tlm_platform::Logger;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SnapshotError {
    Incomplete,
    Cancelled,
    FetchFailed { message: String, transient: bool },
}

pub struct ModelSnapshot {
    pub root: PathBuf,
    pub revision: String,
    pub variant: String,
    pub required: Vec<String>,
    pub expected_sizes: HashMap<String, u64>,
}

impl ModelSnapshot {
    pub const ATTEMPTS_WITHOUT_PROGRESS: usize = 5;

    pub fn new(
        root: PathBuf,
        revision: impl Into<String>,
        variant: impl Into<String>,
        required: Vec<String>,
    ) -> Self {
        Self {
            root,
            revision: revision.into(),
            variant: variant.into(),
            required,
            expected_sizes: HashMap::new(),
        }
    }

    pub fn with_expected_sizes(mut self, sizes: HashMap<String, u64>) -> Self {
        self.expected_sizes = sizes;
        self
    }

    pub fn folder(&self) -> PathBuf {
        if self.variant.is_empty() {
            self.root.clone()
        } else {
            self.root.join(&self.variant)
        }
    }

    pub fn prepare(
        &self,
        download: bool,
        cancel: Option<&AtomicBool>,
        mut pause: impl FnMut(usize) -> Result<(), SnapshotError>,
        mut fetch: impl FnMut() -> Result<(), SnapshotError>,
    ) -> Result<PathBuf, SnapshotError> {
        let invalid = self.invalid_files(cancel)?;
        if self.is_complete() && invalid.is_empty() {
            return Ok(self.root.clone());
        }
        if !download {
            return Err(SnapshotError::Incomplete);
        }
        for file in invalid {
            let _ = std::fs::remove_file(&file);
        }
        Self::resuming(&self.root, cancel, &mut pause, &mut fetch)?;
        let missing = self.missing_files();
        if !missing.is_empty() {
            Logger::new("models").error(&format!(
                "Model snapshot incomplete at {}: missing={missing:?}",
                self.root.display()
            ));
            return Err(SnapshotError::Incomplete);
        }
        let remaining_invalid = self.invalid_files(cancel)?;
        if !remaining_invalid.is_empty() {
            let rels: Vec<String> = remaining_invalid
                .iter()
                .filter_map(|p| p.strip_prefix(&self.root).ok())
                .map(|p| p.to_string_lossy().into_owned())
                .collect();
            Logger::new("models").error(&format!(
                "Model snapshot verification failed at {}: invalid={rels:?}",
                self.root.display()
            ));
            return Err(SnapshotError::Incomplete);
        }
        Ok(self.root.clone())
    }

    pub fn resuming(
        root: &Path,
        cancel: Option<&AtomicBool>,
        pause: &mut dyn FnMut(usize) -> Result<(), SnapshotError>,
        fetch: &mut dyn FnMut() -> Result<(), SnapshotError>,
    ) -> Result<(), SnapshotError> {
        let mut stalled = 0usize;
        let mut before = Self::bytes_on_disk(root);
        loop {
            if cancel.is_some_and(|c| c.load(Ordering::Acquire)) {
                return Err(SnapshotError::Cancelled);
            }
            match fetch() {
                Ok(()) => return Ok(()),
                Err(SnapshotError::FetchFailed {
                    message,
                    transient: true,
                }) => {
                    let after = Self::bytes_on_disk(root);
                    stalled = if after > before { 0 } else { stalled + 1 };
                    before = after;
                    if stalled >= Self::ATTEMPTS_WITHOUT_PROGRESS {
                        return Err(SnapshotError::FetchFailed {
                            message,
                            transient: true,
                        });
                    }
                    let repo_tail = root
                        .file_name()
                        .map(|s| s.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    Logger::new("models").warning(&format!(
                        "Model download from {repo_tail} interrupted ({message}), resuming after attempt {stalled} without progress"
                    ));
                    pause(stalled)?;
                }
                Err(other) => return Err(other),
            }
        }
    }

    pub fn bytes_on_disk(root: &Path) -> u64 {
        fn walk(dir: &Path) -> u64 {
            let Ok(entries) = std::fs::read_dir(dir) else {
                return 0;
            };
            let mut sum = 0u64;
            for entry in entries.filter_map(Result::ok) {
                let path = entry.path();
                let Ok(ft) = entry.file_type() else {
                    continue;
                };
                if ft.is_dir() {
                    sum = sum.saturating_add(walk(&path));
                } else if ft.is_file()
                    && let Ok(meta) = entry.metadata()
                {
                    sum = sum.saturating_add(meta.len());
                }
            }
            sum
        }
        walk(root)
    }

    fn has_required_file(folder: &Path, part: &str) -> bool {
        std::fs::metadata(folder.join(part))
            .map(|m| m.is_file() && m.len() > 0)
            .unwrap_or(false)
    }

    pub fn missing_files(&self) -> Vec<String> {
        let folder = self.folder();
        self.required
            .iter()
            .filter(|part| !Self::has_required_file(&folder, part))
            .cloned()
            .collect()
    }

    pub fn is_complete(&self) -> bool {
        let folder = self.folder();
        self.required
            .iter()
            .all(|part| Self::has_required_file(&folder, part))
    }

    pub fn invalid_files(&self, cancel: Option<&AtomicBool>) -> Result<Vec<PathBuf>, SnapshotError> {
        let folder = self.folder();
        if !folder.exists() {
            return Ok(Vec::new());
        }
        let mut rel_paths = Vec::new();
        collect_relative_files(&folder, &folder, &mut rel_paths);
        rel_paths.sort();

        let mut invalid = Vec::new();
        for rel in rel_paths {
            if cancel.is_some_and(|c| c.load(Ordering::Acquire)) {
                return Err(SnapshotError::Cancelled);
            }
            if self.variant.is_empty() && rel.starts_with(".cache/") {
                continue;
            }
            let file_path = folder.join(&rel);
            let Ok(meta) = std::fs::metadata(&file_path) else {
                continue;
            };
            if !meta.is_file() {
                continue;
            }
            let full_rel = if self.variant.is_empty() {
                rel
            } else {
                format!("{}/{rel}", self.variant)
            };
            if !self.is_valid_file(&file_path, &full_rel, meta.len(), cancel)? {
                invalid.push(file_path);
            }
        }
        Ok(invalid)
    }

    fn is_valid_file(
        &self,
        file: &Path,
        relative: &str,
        size: u64,
        cancel: Option<&AtomicBool>,
    ) -> Result<bool, SnapshotError> {
        if size == 0 {
            return Ok(false);
        }
        if let Some(&expected_size) = self.expected_sizes.get(relative)
            && size != expected_size
        {
            return Ok(false);
        }
        let meta_path = self
            .root
            .join(".cache/huggingface/download")
            .join(format!("{relative}.metadata"));
        let Ok(contents) = std::fs::read_to_string(&meta_path) else {
            return Ok(false);
        };
        let fields: Vec<&str> = contents.lines().collect();
        if fields.len() < 3 || fields[0].trim() != self.revision || fields[2].trim().parse::<f64>().is_err() {
            return Ok(false);
        }
        let expected = fields[1].trim();
        match expected.len() {
            64 => Ok(hash_file_sha256(file, cancel)? == expected),
            40 => Ok(hash_file_git_blob_sha1(file, size, cancel)? == expected),
            _ => Ok(false),
        }
    }
}

fn collect_relative_files(base: &Path, current: &Path, out: &mut Vec<String>) {
    let Ok(entries) = std::fs::read_dir(current) else {
        return;
    };
    for entry in entries.filter_map(Result::ok) {
        let path = entry.path();
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_dir() {
            collect_relative_files(base, &path, out);
        } else if ft.is_file()
            // Finder leaves this in any folder it opens; it says nothing about the model.
            && entry.file_name() != ".DS_Store"
            && let Ok(rel) = path.strip_prefix(base)
        {
            out.push(rel.to_string_lossy().replace('\\', "/"));
        }
    }
}

fn hash_file_with<D: Digest>(
    file: &Path,
    mut hasher: D,
    cancel: Option<&AtomicBool>,
) -> Result<String, SnapshotError> {
    let mut f = File::open(file).map_err(|e| SnapshotError::FetchFailed {
        message: e.to_string(),
        transient: false,
    })?;
    let mut buf = vec![0u8; 1_048_576];
    loop {
        if cancel.is_some_and(|c| c.load(Ordering::Acquire)) {
            return Err(SnapshotError::Cancelled);
        }
        let n = f.read(&mut buf).map_err(|e| SnapshotError::FetchFailed {
            message: e.to_string(),
            transient: false,
        })?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex_lower(&hasher.finalize()))
}

pub fn hash_file_sha256(file: &Path, cancel: Option<&AtomicBool>) -> Result<String, SnapshotError> {
    hash_file_with(file, Sha256::new(), cancel)
}

pub fn hash_file_git_blob_sha1(
    file: &Path,
    size: u64,
    cancel: Option<&AtomicBool>,
) -> Result<String, SnapshotError> {
    let mut hasher = Sha1::new();
    hasher.update(format!("blob {size}\0").as_bytes());
    hash_file_with(file, hasher, cancel)
}

pub fn hex_lower(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        use std::fmt::Write;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}
