use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;

use sha2::{Digest, Sha256};
use tlm_core::models::{HubClient, ModelSnapshot, SnapshotError, hex_lower};
use tlm_platform::SystemHttpDownloader;

struct TempDir(PathBuf);

impl TempDir {
    fn new(prefix: &str) -> Self {
        let p = std::env::temp_dir().join(format!("{prefix}-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&p).unwrap();
        Self(p)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn sha256_hex(data: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(data);
    hex_lower(&h.finalize())
}

fn read_http_request(stream: &mut TcpStream) -> String {
    let mut buf = Vec::new();
    let mut tmp = [0u8; 1024];
    loop {
        let n = stream.read(&mut tmp).unwrap_or(0);
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&tmp[..n]);
        if buf.windows(4).any(|w| w == b"\r\n\r\n") {
            break;
        }
    }
    String::from_utf8_lossy(&buf).into_owned()
}

struct TestHttpServer {
    port: u16,
    stop: Arc<AtomicBool>,
    handle: Option<thread::JoinHandle<()>>,
}

impl TestHttpServer {
    fn spawn(max_requests: usize, handler: impl Fn(String) -> Vec<u8> + Send + 'static) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_srv = Arc::clone(&stop);
        let handle = thread::spawn(move || {
            for _ in 0..max_requests {
                let Ok((mut stream, _)) = listener.accept() else {
                    break;
                };
                if stop_srv.load(Ordering::Acquire) {
                    break;
                }
                let req = read_http_request(&mut stream);
                let resp = handler(req);
                let _ = stream.write_all(&resp);
                let _ = stream.flush();
            }
        });
        Self {
            port,
            stop,
            handle: Some(handle),
        }
    }

    fn join(mut self) {
        self.stop.store(true, Ordering::Release);
        let _ = TcpStream::connect(("127.0.0.1", self.port));
        if let Some(h) = self.handle.take() {
            h.join().unwrap();
        }
    }
}

impl Drop for TestHttpServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        let _ = TcpStream::connect(("127.0.0.1", self.port));
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

fn prepare_file(dir: &Path, port: u16, revision: &str, file: &str) -> Result<PathBuf, SnapshotError> {
    let endpoint = format!("http://127.0.0.1:{port}");
    let downloader = SystemHttpDownloader;
    let hub = HubClient {
        endpoint: &endpoint,
        downloader: &downloader,
    };
    let snap = ModelSnapshot::new(dir.to_path_buf(), revision, "", vec![file.into()]);
    snap.prepare(
        true,
        None,
        |_| Ok(()),
        || {
            hub.download_file(dir, "org/repo", revision, file, None, |_| {})?;
            Ok(())
        },
    )
}

#[test]
fn huggingface_redirect_prefers_linked_etag_over_cdn_xet_etag() {
    let payload: Vec<u8> = (0..4096).map(|i| (i % 251) as u8).collect();
    let real_sha = sha256_hex(&payload);
    let revision = "a".repeat(40);

    let payload_cdn = payload.clone();
    let cdn = TestHttpServer::spawn(1, move |_| {
        let mut resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nETag: \"{}\"\r\nConnection: close\r\n\r\n",
            payload_cdn.len(),
            "f".repeat(64)
        )
        .into_bytes();
        resp.extend_from_slice(&payload_cdn);
        resp
    });
    let cdn_port = cdn.port;
    let real_origin = real_sha.clone();
    let rev_origin = revision.clone();
    let origin = TestHttpServer::spawn(1, move |_| {
        format!(
            "HTTP/1.1 302 Found\r\nLocation: http://localhost:{cdn_port}/xet-bridge/blob\r\nx-linked-etag: \"{real_origin}\"\r\nx-repo-commit: \"{rev_origin}\"\r\nETag: \"{}\"\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            "e".repeat(64)
        )
        .into_bytes()
    });

    let dir = TempDir::new("tlm-hub-redir");
    let res = prepare_file(&dir.0, origin.port, &revision, "model.8bit.safetensors");
    origin.join();
    cdn.join();

    assert!(res.is_ok(), "Expected snapshot prepare to succeed, got {res:?}");
    let meta = std::fs::read_to_string(
        dir.0
            .join(".cache/huggingface/download/model.8bit.safetensors.metadata"),
    )
    .unwrap();
    let lines: Vec<&str> = meta.lines().collect();
    assert_eq!(lines[0], revision);
    assert_eq!(
        lines[1], real_sha,
        "Must store x-linked-etag SHA-256, not CDN Xet ETag"
    );
    assert_eq!(
        std::fs::read(dir.0.join("model.8bit.safetensors")).unwrap(),
        payload
    );
}

#[test]
fn cross_origin_redirect_without_linked_etag_ignores_cdn_etag() {
    let payload: Vec<u8> = (0..2048).map(|i| ((i * 7) % 251) as u8).collect();
    let revision = "c".repeat(40);

    let cdn = TestHttpServer::spawn(1, move |_| {
        let mut resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nETag: \"{}\"\r\nConnection: close\r\n\r\n",
            payload.len(),
            "b".repeat(64)
        )
        .into_bytes();
        resp.extend_from_slice(&payload);
        resp
    });
    let cdn_port = cdn.port;
    let origin = TestHttpServer::spawn(1, move |_| {
        format!(
            "HTTP/1.1 302 Found\r\nLocation: http://localhost:{cdn_port}/blob\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        )
        .into_bytes()
    });

    let dir = TempDir::new("tlm-hub-no-linked");
    let res = prepare_file(&dir.0, origin.port, &revision, "weights.bin");
    origin.join();
    cdn.join();

    assert!(
        res.is_ok(),
        "Expected local hash fallback to succeed, got {res:?}"
    );
}

#[test]
fn resumed_download_preserves_range_and_linked_etag_across_redirect() {
    let payload: Vec<u8> = (0..3000).map(|i| ((i * 13) % 251) as u8).collect();
    let real_sha = sha256_hex(&payload);
    let revision = "d".repeat(40);
    let split = 512usize;

    let dir = TempDir::new("tlm-hub-resume");
    let incomplete = HubClient::incomplete_path(&dir.0, &revision, "model.bin");
    std::fs::create_dir_all(incomplete.parent().unwrap()).unwrap();
    std::fs::write(&incomplete, &payload[..split]).unwrap();

    let saw_range = Arc::new(AtomicBool::new(false));
    let saw_range_cdn = Arc::clone(&saw_range);
    let tail = payload[split..].to_vec();
    let total_len = payload.len();
    let cdn = TestHttpServer::spawn(1, move |req| {
        if req.to_ascii_lowercase().contains("range: bytes=512-") {
            saw_range_cdn.store(true, Ordering::SeqCst);
            let mut resp = format!(
                "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {split}-{}/{total_len}\r\nContent-Length: {}\r\nETag: \"{}\"\r\nConnection: close\r\n\r\n",
                total_len - 1,
                tail.len(),
                "9".repeat(64)
            )
            .into_bytes();
            resp.extend_from_slice(&tail);
            resp
        } else {
            b"HTTP/1.1 500 Internal Server Error\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec()
        }
    });
    let cdn_port = cdn.port;
    let origin = TestHttpServer::spawn(1, move |_| {
        format!(
            "HTTP/1.1 302 Found\r\nLocation: http://localhost:{cdn_port}/blob\r\nx-linked-etag: \"{real_sha}\"\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        )
        .into_bytes()
    });

    let res = prepare_file(&dir.0, origin.port, &revision, "model.bin");
    origin.join();
    cdn.join();

    assert!(
        saw_range.load(Ordering::SeqCst),
        "Range header must survive cross-origin redirect"
    );
    assert!(
        res.is_ok(),
        "Expected resumed download to verify cleanly, got {res:?}"
    );
    assert_eq!(std::fs::read(dir.0.join("model.bin")).unwrap(), payload);
}

#[test]
fn http_416_clears_stale_incomplete_and_retries_from_zero() {
    let payload: Vec<u8> = (0..1024).map(|i| ((i * 3) % 251) as u8).collect();
    let real_sha = sha256_hex(&payload);
    let revision = "e".repeat(40);

    let dir = TempDir::new("tlm-hub-416");
    let incomplete = HubClient::incomplete_path(&dir.0, &revision, "file.bin");
    std::fs::create_dir_all(incomplete.parent().unwrap()).unwrap();
    std::fs::write(&incomplete, vec![0u8; 2048]).unwrap();

    let payload_srv = payload.clone();
    let saw_416 = Arc::new(AtomicBool::new(false));
    let saw_416_srv = Arc::clone(&saw_416);
    let srv = TestHttpServer::spawn(2, move |req| {
        if req.to_ascii_lowercase().contains("range:") {
            saw_416_srv.store(true, Ordering::SeqCst);
            b"HTTP/1.1 416 Range Not Satisfiable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec()
        } else {
            let mut r = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nx-linked-etag: \"{real_sha}\"\r\nConnection: close\r\n\r\n",
                payload_srv.len()
            )
            .into_bytes();
            r.extend_from_slice(&payload_srv);
            r
        }
    });

    let res = prepare_file(&dir.0, srv.port, &revision, "file.bin");
    srv.join();
    assert!(
        saw_416.load(Ordering::SeqCst),
        "Expected initial Range to hit 416"
    );
    assert!(res.is_ok(), "Expected HTTP 416 recovery to succeed, got {res:?}");
    assert_eq!(std::fs::read(dir.0.join("file.bin")).unwrap(), payload);
}

#[test]
fn revision_bump_ignores_old_revision_incomplete_partial() {
    let payload: Vec<u8> = (0..1024).map(|i| ((i * 7) % 251) as u8).collect();
    let real_sha = sha256_hex(&payload);
    let old_rev = "1".repeat(40);
    let new_rev = "2".repeat(40);

    let dir = TempDir::new("tlm-hub-rev-bump");
    let old_incomplete = HubClient::incomplete_path(&dir.0, &old_rev, "model.bin");
    std::fs::create_dir_all(old_incomplete.parent().unwrap()).unwrap();
    std::fs::write(&old_incomplete, vec![0xAAu8; 512]).unwrap();

    let saw_range = Arc::new(AtomicBool::new(false));
    let saw_range_srv = Arc::clone(&saw_range);
    let payload_srv = payload.clone();
    let srv = TestHttpServer::spawn(1, move |req| {
        if req.to_ascii_lowercase().contains("range:") {
            saw_range_srv.store(true, Ordering::SeqCst);
        }
        let mut r = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nx-linked-etag: \"{real_sha}\"\r\nConnection: close\r\n\r\n",
            payload_srv.len()
        )
        .into_bytes();
        r.extend_from_slice(&payload_srv);
        r
    });

    let res = prepare_file(&dir.0, srv.port, &new_rev, "model.bin");
    srv.join();
    assert!(
        !saw_range.load(Ordering::SeqCst),
        "Must not send Range from old revision"
    );
    assert!(res.is_ok(), "Expected clean fresh download, got {res:?}");
    assert_eq!(std::fs::read(dir.0.join("model.bin")).unwrap(), payload);
}
