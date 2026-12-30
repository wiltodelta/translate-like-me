use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tlm_core::audio::{DictationCaptureRequest, DictationCaptureWorker};
use tlm_core::dictation::DictationDestinationSnapshot;
use tlm_core::local_engine::LocalEngineGate;
use tlm_core::models::{
    DictationError, DictationModel, DictationModelFiles, DictationPrepareError, HubClient, LocalModel,
    LocalModelError, LocalModelFiles,
};
use tlm_core::selection::{
    BridgeClientController, BridgeHostCoordinator, BridgeHostDependencies, BridgePushEvent, BridgeRequest,
    RunningBridgeServer,
};
use tlm_core::translator::{Translator, TranslatorError};
use tlm_platform::{
    AudioInputRoute, AudioInputTransport, AudioInputWatching, DictationInputBoosting, DictationMuting,
    DownloadFailure, DownloadResponseMeta, HttpDownloader, InputAudioGraph, OptionAction, PcmStreamFormat,
    PeerSecurityPolicy, UnixBridgeServer,
};
use uuid::Uuid;

struct TempDir(PathBuf);

impl TempDir {
    fn new(prefix: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("{prefix}-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct MockDownloader {
    payload: Vec<u8>,
    fail_message: Option<String>,
}

impl HttpDownloader for MockDownloader {
    fn download_to_file(
        &self,
        _url: &str,
        incomplete_dest: &Path,
        _resume_from: u64,
        cancel: Option<&AtomicBool>,
        _on_progress: &mut dyn FnMut(u64, Option<u64>),
    ) -> Result<DownloadResponseMeta, DownloadFailure> {
        if cancel.is_some_and(|c| c.load(Ordering::Acquire)) {
            return Err(DownloadFailure {
                message: "Cancelled".into(),
                status_code: None,
                transient: false,
                cancelled: true,
            });
        }
        if let Some(ref msg) = self.fail_message {
            return Err(DownloadFailure {
                message: msg.clone(),
                status_code: Some(503),
                transient: false,
                cancelled: false,
            });
        }
        std::fs::write(incomplete_dest, &self.payload).unwrap();
        Ok(DownloadResponseMeta {
            status_code: 200,
            etag: None,
            linked_etag: None,
            commit_hash: None,
            redirected_cross_origin: false,
        })
    }

    fn wait_for_network(&self, cancel: Option<&AtomicBool>, _backoff_secs: u64) -> bool {
        !cancel.is_some_and(|c| c.load(Ordering::Acquire))
    }
}

#[test]
fn translator_is_echo_handles_unicode_nfd_nfc_and_case_folding() {
    assert!(Translator::is_echo("café", "cafe\u{0301}"));
    assert!(Translator::is_echo("ЙОГУРТ", "и\u{0306}огурт"));
    assert!(Translator::is_echo("ёлка", "е\u{0308}лка"));
    assert!(Translator::is_echo("straße", "STRASSE"));
    assert!(!Translator::is_echo("hello", "hola"));
}

#[test]
fn local_engine_gate_enforces_strict_mutual_exclusion_and_fifo() {
    let gate = Arc::new(LocalEngineGate::new());
    let active = Arc::new(AtomicUsize::new(0));
    let max_active = Arc::new(AtomicUsize::new(0));
    let order = Arc::new(Mutex::new(Vec::new()));

    gate.acquire();
    assert_eq!(gate.queued_operations(), 0);

    let mut handles = Vec::new();
    for id in 0..3 {
        let g = Arc::clone(&gate);
        let a = Arc::clone(&active);
        let m = Arc::clone(&max_active);
        let o = Arc::clone(&order);
        let h = std::thread::spawn(move || {
            g.acquire();
            let cur = a.fetch_add(1, Ordering::AcqRel) + 1;
            m.fetch_max(cur, Ordering::AcqRel);
            o.lock().unwrap().push(id);
            std::thread::sleep(Duration::from_millis(20));
            a.fetch_sub(1, Ordering::AcqRel);
            let _ = g.finish_operation();
        });
        // Wait until this waiter has enqueued so FIFO order is deterministic.
        let deadline = Instant::now() + Duration::from_secs(2);
        while gate.queued_operations() < id + 1 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(2));
        }
        handles.push(h);
    }

    assert_eq!(gate.queued_operations(), 3);
    assert_eq!(active.load(Ordering::Acquire), 0);
    let _ = gate.finish_operation();

    for h in handles {
        h.join().unwrap();
    }
    assert_eq!(max_active.load(Ordering::Acquire), 1);
    assert_eq!(*order.lock().unwrap(), vec![0, 1, 2]);
    assert_eq!(gate.queued_operations(), 0);
}

#[test]
fn local_model_download_rejects_mismatched_size_before_verified_marker() {
    let dir = TempDir::new("tlm-local-size-check");
    let files = LocalModelFiles::new(dir.0.clone(), Arc::new(|_| Some(50 << 30)));
    let dl = MockDownloader {
        payload: vec![1u8; 32],
        fail_message: None,
    };
    let hub = HubClient {
        endpoint: "http://127.0.0.1",
        downloader: &dl,
    };
    let res = files.download(LocalModel::Gemma4Model12B, &hub, None, |_| {});
    assert_eq!(res, Err(LocalModelError::Incomplete));
    assert!(!files.marker_for(LocalModel::Gemma4Model12B).exists());
}

#[test]
fn dictation_prepare_propagates_download_error_and_preserves_cache_on_cancel() {
    let dir = TempDir::new("tlm-dict-err-and-cancel");
    let files = DictationModelFiles::new(dir.0.clone());

    let failing_dl = MockDownloader {
        payload: Vec::new(),
        fail_message: Some("HTTP 503 Service Unavailable".into()),
    };
    let hub = HubClient {
        endpoint: "http://127.0.0.1",
        downloader: &failing_dl,
    };
    let res = files.prepare_models(DictationModel::FluidSpeechPro, true, &hub, None, |_| {});
    assert_eq!(
        res,
        Err(DictationPrepareError::DownloadFailed(
            "HTTP 503 Service Unavailable".into()
        ))
    );

    // Pre-create a cached tokenizer file and verify a pre-cancelled prepare_tokenizer
    // returns Cancelled without deleting the cached file.
    let tok_root = files.tokenizer_root(DictationModel::Turbo).unwrap();
    std::fs::create_dir_all(&tok_root).unwrap();
    let cached = tok_root.join("tokenizer.json");
    std::fs::write(&cached, b"{\"cached\":true}").unwrap();

    let cancel = AtomicBool::new(true);
    let cancel_res = files.prepare_tokenizer(DictationModel::Turbo, true, &hub, Some(&cancel), |_| {});
    assert_eq!(
        cancel_res,
        Err(DictationPrepareError::Error(DictationError::Cancelled))
    );
    assert!(
        cached.exists(),
        "Cancelled check must not delete cached tokenizer files"
    );
}

fn short_socket_path(tag: &str) -> PathBuf {
    let id = Uuid::new_v4().simple().to_string();
    PathBuf::from(format!("/tmp/tlm-{tag}-{}.sock", &id[..8]))
}

struct CountingMute(Arc<AtomicBool>);
impl DictationMuting for CountingMute {
    fn engage(&mut self) {
        self.0.store(true, Ordering::Release);
    }
    fn release(&mut self) {
        self.0.store(false, Ordering::Release);
    }
    fn recover_interrupted(&mut self) {}
}

struct CountingBoost(Arc<AtomicBool>);
impl DictationInputBoosting for CountingBoost {
    fn engage(&mut self, _route: &AudioInputRoute) {
        self.0.store(true, Ordering::Release);
    }
    fn release(&mut self) {
        self.0.store(false, Ordering::Release);
    }
    fn recover_interrupted(&mut self) {}
}

struct NoopWatcher;
impl AudioInputWatching for NoopWatcher {
    fn watch(&mut self, _route: Option<&AudioInputRoute>) {}
    fn stop(&mut self) {}
}

struct SilentGraph {
    running: bool,
}
impl InputAudioGraph for SilentGraph {
    fn format(&self) -> Option<PcmStreamFormat> {
        Some(PcmStreamFormat {
            sample_rate: 16_000.0,
            channels: 1,
        })
    }
    fn is_running(&self) -> bool {
        self.running
    }
    fn prepare(&mut self) -> Result<(), String> {
        Ok(())
    }
    fn start(&mut self) -> Result<(), String> {
        self.running = true;
        Ok(())
    }
    fn stop(&mut self) {
        self.running = false;
    }
    fn shutdown(&mut self) {
        self.running = false;
    }
}

#[test]
fn capture_fail_running_releases_mute_boost_and_clears_capture_for_next_hold() {
    let mute_active = Arc::new(AtomicBool::new(false));
    let boost_active = Arc::new(AtomicBool::new(false));
    let route = AudioInputRoute {
        device: 42,
        uid: "built-in".into(),
        transport: AudioInputTransport::BuiltIn,
        follows_system: true,
        sample_rate: Some(16_000.0),
        channels: 1,
        data_source: None,
    };
    let (ended_tx, ended_rx) = std::sync::mpsc::channel();
    let worker = DictationCaptureWorker::with_seams(
        Box::new(CountingMute(Arc::clone(&mute_active))),
        Box::new(CountingBoost(Arc::clone(&boost_active))),
        Box::new(move |_| Some(route.clone())),
        Box::new(|_| Box::new(NoopWatcher)),
        Duration::from_millis(30),
        Box::new(|_, _, _| Ok(Box::new(SilentGraph { running: false }))),
    );

    let req = Arc::new(DictationCaptureRequest::new());
    worker.start(
        Arc::clone(&req),
        Arc::new(move |ok| {
            let _ = ended_tx.send(ok);
        }),
    );
    assert!(!ended_rx.recv_timeout(Duration::from_secs(2)).unwrap());
    assert_eq!(worker.stop(Arc::clone(&req)), Err(DictationError::Microphone));
    assert!(!mute_active.load(Ordering::Acquire));
    assert!(!boost_active.load(Ordering::Acquire));
    worker.shutdown();
}

#[test]
fn bridge_broadcast_on_dead_client_and_stop_are_reentrancy_and_join_safe() {
    let sock = short_socket_path("bh1");
    let coord = Arc::new(BridgeHostCoordinator::new(BridgeHostDependencies {
        version: Box::new(|| "3.7.26".into()),
        is_trusted: Box::new(|| true),
        start_selection: Box::new(|| None),
        dictation_target: Box::new(|| None),
        deliver_dictation: Box::new(|_, _| false),
        dictation_snapshot: Box::new(DictationDestinationSnapshot::default),
        mute: Box::new(CountingMute(Arc::new(AtomicBool::new(false)))),
    }));
    let srv = RunningBridgeServer::start(
        sock.clone(),
        PeerSecurityPolicy::SameUserOnly,
        Arc::clone(&coord),
        Arc::new(|_| {}),
    )
    .unwrap();

    let raw_client = UnixStream::connect(&sock).unwrap();
    let deadline = Instant::now() + Duration::from_secs(2);
    while srv.client_count() == 0 && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(srv.client_count(), 1);
    drop(raw_client);

    // Broadcasting onto the closed peer must not deadlock or panic.
    coord.broadcast_event(BridgePushEvent::OptionAction {
        action: OptionAction::Press,
    });
    let deadline = Instant::now() + Duration::from_secs(2);
    while srv.client_count() != 0 && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(srv.client_count(), 0);
    srv.stop();
    let _ = std::fs::remove_file(&sock);

    // Standalone UnixBridgeServer::stop() must join accept/reader threads cleanly.
    let sock2 = short_socket_path("bh2");
    let raw_srv = UnixBridgeServer::start(
        sock2.clone(),
        PeerSecurityPolicy::SameUserOnly,
        Arc::new(|_| {}),
        Arc::new(|_| {}),
        Arc::new(|_| {}),
        Arc::new(|_, _| None),
    )
    .unwrap();
    raw_srv.stop();
    let _ = std::fs::remove_file(&sock2);
}

#[test]
fn bridge_client_call_cancellable_wakes_immediately_on_cancel() {
    let sock = short_socket_path("bc");
    let srv = UnixBridgeServer::start(
        sock.clone(),
        PeerSecurityPolicy::SameUserOnly,
        Arc::new(|_| {}),
        Arc::new(|_| {}),
        Arc::new(|_| {}),
        // Never reply to simulate a stalled server call.
        Arc::new(|_, _| None),
    )
    .unwrap();

    let client = BridgeClientController::new(
        sock.clone(),
        PeerSecurityPolicy::SameUserOnly,
        Box::new(|| None),
        Arc::new(|_, _, _| {}),
        Arc::new(|_| {}),
    );
    client.start();
    std::thread::sleep(Duration::from_millis(80));

    let cancel = Arc::new(AtomicBool::new(false));
    let c2 = Arc::clone(&cancel);
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(40));
        c2.store(true, Ordering::Release);
    });
    let started = Instant::now();
    let resp = client.call_cancellable(&BridgeRequest::Hello, Duration::from_secs(5), Some(&cancel));
    assert!(resp.is_none());
    assert!(started.elapsed() < Duration::from_secs(1));
    client.stop();
    srv.stop();
    let _ = std::fs::remove_file(&sock);
}

#[test]
fn resolve_binary_cancellable_and_tis_off_main_thread_are_safe() {
    let cancel = AtomicBool::new(true);
    let err = Translator::resolve_binary_cancellable("nonexistent-tlm-binary-xyz", Some(&cancel));
    assert_eq!(err, Err(TranslatorError::Cancelled));

    let handle = tlm_platform::spawn_thread(|| {
        let langs = tlm_platform::keyboard_languages();
        let copy = tlm_platform::copy_key_code();
        (langs, copy)
    });
    let (_langs, copy_code) = handle.join().unwrap();
    assert!(copy_code <= 127);
}
