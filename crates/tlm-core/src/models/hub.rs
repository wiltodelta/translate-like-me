use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use tlm_platform::{HttpDownloader, Logger, SystemHttpDownloader};

use crate::models::snapshot::{SnapshotError, hash_file_git_blob_sha1, hash_file_sha256};

pub fn local_repo_location(download_base: &Path, repo_id: &str) -> PathBuf {
    download_base.join("models").join(repo_id)
}

pub fn normalize_etag(raw: &str) -> String {
    let mut s = raw.trim();
    if let Some(rest) = s.strip_prefix("W/") {
        s = rest.trim();
    }
    s.trim_matches('"').to_string()
}

pub struct HubClient<'a> {
    pub endpoint: &'a str,
    pub downloader: &'a dyn HttpDownloader,
}

impl Default for HubClient<'static> {
    fn default() -> Self {
        static SYS: SystemHttpDownloader = SystemHttpDownloader;
        Self {
            endpoint: "https://huggingface.co",
            downloader: &SYS,
        }
    }
}

impl<'a> HubClient<'a> {
    pub fn file_url(&self, repo_id: &str, revision: &str, relative_file: &str) -> String {
        let base = self.endpoint.trim_end_matches('/');
        let rev = revision.replace('/', "%2F");
        let rel = relative_file.trim_start_matches('/');
        format!("{base}/{repo_id}/resolve/{rev}/{rel}")
    }

    pub fn incomplete_path(repo_root: &Path, revision: &str, relative_file: &str) -> PathBuf {
        let cache_base = repo_root.join(".cache/huggingface/download");
        let rev_tag: String = revision
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .take(12)
            .collect();
        if rev_tag.is_empty() {
            cache_base.join(format!("{relative_file}.incomplete"))
        } else {
            cache_base.join(format!("{relative_file}.{rev_tag}.incomplete"))
        }
    }

    pub fn download_file(
        &self,
        repo_root: &Path,
        repo_id: &str,
        revision: &str,
        relative_file: &str,
        cancel: Option<&AtomicBool>,
        mut on_fraction: impl FnMut(f64),
    ) -> Result<PathBuf, SnapshotError> {
        if cancel.is_some_and(|c| c.load(Ordering::Acquire)) {
            return Err(SnapshotError::Cancelled);
        }
        let dest = repo_root.join(relative_file);
        let cache_base = repo_root.join(".cache/huggingface/download");
        let meta_path = cache_base.join(format!("{relative_file}.metadata"));
        let incomplete_path = Self::incomplete_path(repo_root, revision, relative_file);

        // Fast skip if file + valid metadata for this revision already exist.
        if let Ok(meta) = std::fs::metadata(&dest)
            && meta.is_file()
            && meta.len() > 0
            && let Ok(meta_str) = std::fs::read_to_string(&meta_path)
        {
            let lines: Vec<&str> = meta_str.lines().collect();
            if lines.len() >= 3 && lines[0].trim() == revision {
                on_fraction(1.0);
                return Ok(dest);
            }
        }

        if let Some(parent) = incomplete_path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| SnapshotError::FetchFailed {
                message: e.to_string(),
                transient: false,
            })?;
        }
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent).map_err(|e| SnapshotError::FetchFailed {
                message: e.to_string(),
                transient: false,
            })?;
        }

        let mut resume_from = std::fs::metadata(&incomplete_path)
            .map(|m| if m.is_file() { m.len() } else { 0 })
            .unwrap_or(0);
        let url = self.file_url(repo_id, revision, relative_file);

        let resp = loop {
            let attempt = self.downloader.download_to_file(
                &url,
                &incomplete_path,
                resume_from,
                cancel,
                &mut |written, total| {
                    if let Some(tot) = total
                        && tot > 0
                    {
                        on_fraction((written as f64 / tot as f64).clamp(0.0, 1.0));
                    }
                },
            );
            match attempt {
                Ok(meta) => break meta,
                Err(f) if f.cancelled => return Err(SnapshotError::Cancelled),
                Err(f) if f.status_code == Some(416) && resume_from > 0 => {
                    Logger::new("models").warning(&format!(
                        "Model download {repo_id}/{relative_file} received HTTP 416 at offset {resume_from}; resetting partial file"
                    ));
                    let _ = std::fs::remove_file(&incomplete_path);
                    resume_from = 0;
                }
                Err(f) => {
                    Logger::new("models").error(&format!(
                        "Model download failed for {repo_id}/{relative_file}: {} (transient={})",
                        f.message, f.transient
                    ));
                    return Err(SnapshotError::FetchFailed {
                        message: f.message,
                        transient: f.transient,
                    });
                }
            }
        };

        std::fs::rename(&incomplete_path, &dest).map_err(|e| SnapshotError::FetchFailed {
            message: e.to_string(),
            transient: false,
        })?;

        let final_size = std::fs::metadata(&dest).map(|m| m.len()).unwrap_or(0);
        // Hugging Face returns the authoritative SHA-256 / Git-blob SHA-1 in `x-linked-etag`
        // on the redirect; a cross-origin CDN `ETag` (such as Xet) is not the file's SHA-256.
        let trusted_etag = resp
            .linked_etag
            .or_else(|| (!resp.redirected_cross_origin).then_some(resp.etag).flatten());
        let etag = trusted_etag
            .map(|e| normalize_etag(&e).to_ascii_lowercase())
            .filter(|e| (e.len() == 64 || e.len() == 40) && e.bytes().all(|b| b.is_ascii_hexdigit()))
            .map(Ok)
            .unwrap_or_else(|| {
                if final_size > 10_000_000 {
                    hash_file_sha256(&dest, cancel)
                } else {
                    hash_file_git_blob_sha1(&dest, final_size, cancel)
                }
            })?;

        let now_secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs_f64())
            .unwrap_or(1.0);
        let meta_body = format!("{revision}\n{etag}\n{now_secs}\n");
        if let Some(parent) = meta_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        std::fs::write(&meta_path, meta_body).map_err(|e| SnapshotError::FetchFailed {
            message: e.to_string(),
            transient: false,
        })?;

        on_fraction(1.0);
        Ok(dest)
    }

    pub fn network_pause(&self, cancel: Option<&AtomicBool>, stalled: usize) -> Result<(), SnapshotError> {
        let backoff = 1u64.checked_shl(stalled as u32).unwrap_or(16);
        if self.downloader.wait_for_network(cancel, backoff) {
            Ok(())
        } else {
            Err(SnapshotError::Cancelled)
        }
    }
}
