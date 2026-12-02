use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tlm_core::audio::{
    DictationAudioFile, DictationAudioLoader, DictationAudioMetrics, DictationCaptureRequest,
    DictationCaptureWorker, DictationTapRelay,
};
use tlm_platform::{
    AudioInputRoute, AudioInputTransport, AudioInputWatching, DictationMuting, InputAudioGraph,
    PcmStreamFormat,
};

#[test]
fn audio_metrics_track_timeline_gaps_overlaps_nan_and_signal_threshold() {
    let chunk = [0.5f32; 160];
    let mut m = DictationAudioMetrics::new(16_000.0, 1);
    for t in [0i64, 160, 640, 720] {
        let meas = m.observe(&[&chunk], 160, Some((t, 16_000.0)));
        assert!(meas.valid);
        assert!(meas.has_signal);
    }
    assert_eq!(m.frames, 640);
    assert_eq!(m.missing_frames, 320);
    assert_eq!(m.overlapping_frames, 80);

    let mut m2 = DictationAudioMetrics::new(16_000.0, 1);
    m2.observe(&[&chunk], 160, Some((0, 16_000.0)));
    m2.observe(&[&chunk], 160, None);
    m2.observe(&[&chunk], 160, Some((100_000, 16_000.0)));
    m2.observe(&[&chunk], 160, Some((0, 24_000.0)));
    m2.observe(&[&chunk], 160, Some((0, 16_000.0)));
    assert_eq!(m2.untimed_buffers, 1);
    assert_eq!(m2.invalid_timestamps, 1);
    assert_eq!(m2.missing_frames, 0);
    assert_eq!(m2.overlapping_frames, 0);

    let ch0 = [0.0f32, 1.0, f32::NAN, 0.5];
    let ch1 = [f32::NEG_INFINITY, 0.5, 0.5, 0.5];
    let mut m3 = DictationAudioMetrics::new(16_000.0, 2);
    assert!(!m3.observe(&[&ch0, &ch1], 4, None).valid);
    assert_eq!(m3.invalid_samples, 2);
    assert!(m3.summary().contains("clipped=1 invalid=2"));
    assert!(!m3.summary().to_lowercase().contains("nan"));

    let threshold = 0.000_01f32;
    let below = f32::from_bits(threshold.to_bits() - 1);
    let above = f32::from_bits(threshold.to_bits() + 1);
    for (samples, expected) in [
        (&[][..], false),
        (&[0.0], false),
        (&[threshold], false),
        (&[-threshold], false),
        (&[below], false),
        (&[above], true),
        (&[0.0, -above, 0.0], true),
    ] {
        let norm = DictationAudioMetrics::normalized(samples);
        assert_eq!(norm.has_signal_above(threshold), expected);
    }
}

#[test]
fn sink_file_cold_start_listening_trailing_quiet_duration_limit_and_relay() {
    let fmt16 = PcmStreamFormat {
        sample_rate: 16_000.0,
        channels: 1,
    };

    let p1 = temp_wav();
    let muted = DictationAudioFile::create(&p1, fmt16, 60.0).unwrap();
    let zeros_half = vec![0.0f32; 8_000];
    assert_eq!(muted.append(fmt16, &[&zeros_half], 8_000, None), None);
    assert!(muted.is_delivering_audio());
    assert!(!muted.is_listening());
    assert_eq!(muted.append(fmt16, &[&zeros_half], 8_000, None), None);
    assert!(muted.is_listening());
    muted.finish().unwrap();
    let _ = std::fs::remove_file(&p1);

    let p2 = temp_wav();
    let cap = DictationAudioFile::create(&p2, fmt16, 60.0).unwrap();
    let vowel = vec![0.5f32; 1_600];
    let consonant = vec![0.02f32; 1_600];
    let room = vec![0.002f32; 1_600];
    assert_eq!(cap.append(fmt16, &[&vowel], 1_600, None), None);
    assert_eq!(cap.append(fmt16, &[&consonant], 1_600, None), None);
    assert_eq!(cap.append(fmt16, &[&consonant], 1_600, None), None);
    assert_eq!(cap.trailing_quiet(), 0.0);
    assert_eq!(cap.append(fmt16, &[&room], 1_600, None), None);
    assert!((cap.trailing_quiet() - 0.1).abs() < 0.002);
    assert_eq!(cap.append(fmt16, &[&vowel], 1_600, None), None);
    assert_eq!(cap.trailing_quiet(), 0.0);
    cap.finish().unwrap();
    let _ = std::fs::remove_file(&p2);

    let p3 = temp_wav();
    let quiet_cap = DictationAudioFile::create(&p3, fmt16, 60.0).unwrap();
    let cold = vec![0.0f32; 1_600];
    let q_speech = vec![0.005f32; 1_600];
    let q_room = vec![0.000_2f32; 1_600];
    for _ in 0..5 {
        quiet_cap.append(fmt16, &[&cold], 1_600, None);
    }
    assert_eq!(quiet_cap.trailing_quiet(), 0.0);
    quiet_cap.append(fmt16, &[&q_speech], 1_600, None);
    quiet_cap.append(fmt16, &[&q_speech], 1_600, None);
    quiet_cap.append(fmt16, &[&q_room], 1_600, None);
    assert!((quiet_cap.trailing_quiet() - 0.1).abs() < 0.002);
    quiet_cap.finish().unwrap();
    let _ = std::fs::remove_file(&p3);

    let p4 = temp_wav();
    let lim = DictationAudioFile::create(&p4, fmt16, 5.0 / 16_000.0).unwrap();
    assert_eq!(lim.append(fmt16, &[&[0.5, 0.5, 0.5]], 3, None), None);
    assert_eq!(lim.append(fmt16, &[&[0.5, 0.5, 0.5]], 3, None), Some(true));
    lim.finish().unwrap();
    assert_eq!(DictationAudioLoader::load(&p4).unwrap().len(), 5);
    let _ = std::fs::remove_file(&p4);

    let p5 = temp_wav();
    let sink = DictationAudioFile::create(&p5, fmt16, 60.0).unwrap();
    let relay = DictationTapRelay::new();
    let frame_160 = vec![0.25f32; 160];
    relay.receive(None, &[&frame_160], 160);
    assert!(!sink.is_delivering_audio());
    relay.attach(Arc::clone(&sink), Arc::new(|_| {}));
    relay.receive(Some(0), &[&frame_160], 160);
    relay.receive(Some(320), &[&frame_160], 160);
    relay.detach(true);
    relay.receive(None, &[&frame_160], 160);
    sink.finish().unwrap();
    assert_eq!(sink.diagnostics().missing_frames, 160);
    assert_eq!(DictationAudioLoader::load(&p5).unwrap().len(), 320);
    let _ = std::fs::remove_file(&p5);
}

struct NoopMute;
impl DictationMuting for NoopMute {
    fn engage(&mut self) {}
    fn release(&mut self) {}
    fn recover_interrupted(&mut self) {}
}

struct NoopBoost;
impl tlm_platform::DictationInputBoosting for NoopBoost {
    fn engage(&mut self, _route: &AudioInputRoute) {}
    fn release(&mut self) {}
    fn recover_interrupted(&mut self) {}
}

struct TestWatcher {
    stopped: Arc<AtomicBool>,
}
impl AudioInputWatching for TestWatcher {
    fn watch(&mut self, _route: Option<&AudioInputRoute>) {}
    fn stop(&mut self) {
        self.stopped.store(true, Ordering::Release);
    }
}

type StartGraphFn =
    Box<dyn FnMut(&Arc<Mutex<PcmStreamFormat>>, &Arc<AtomicBool>) -> Result<(), String> + Send>;

struct FakeGraph {
    fmt: Arc<Mutex<PcmStreamFormat>>,
    running: Arc<AtomicBool>,
    on_start: StartGraphFn,
}

impl InputAudioGraph for FakeGraph {
    fn format(&self) -> Option<PcmStreamFormat> {
        Some(*self.fmt.lock().unwrap())
    }
    fn is_running(&self) -> bool {
        self.running.load(Ordering::Acquire)
    }
    fn prepare(&mut self) -> Result<(), String> {
        Ok(())
    }
    fn start(&mut self) -> Result<(), String> {
        self.running.store(true, Ordering::Release);
        (self.on_start)(&self.fmt, &self.running)
    }
    fn stop(&mut self) {
        self.running.store(false, Ordering::Release);
    }
    fn shutdown(&mut self) {
        self.stop();
    }
}

fn test_route() -> AudioInputRoute {
    AudioInputRoute {
        device: 77,
        uid: "test".to_string(),
        channels: 1,
        sample_rate: Some(16_000.0),
        data_source: None,
        transport: AudioInputTransport::BuiltIn,
        follows_system: true,
    }
}

#[test]
fn capture_request_and_worker_recovery_retries_and_route_guards() {
    let req = DictationCaptureRequest::new();
    assert!(req.is_active());
    req.end();
    assert!(!req.is_active());

    let graphs = Arc::new(AtomicUsize::new(0));
    let graphs_cl = Arc::clone(&graphs);
    let (done_tx, done_rx) = std::sync::mpsc::channel();
    let stopped_obs = Arc::new(AtomicBool::new(false));
    let stopped_cl = Arc::clone(&stopped_obs);

    let worker = DictationCaptureWorker::with_seams(
        Box::new(NoopMute),
        Box::new(NoopBoost),
        Box::new(|_| Some(test_route())),
        Box::new(move |_| {
            Box::new(TestWatcher {
                stopped: Arc::clone(&stopped_cl),
            })
        }),
        Duration::from_secs(60),
        Box::new(move |_, relay, changed| {
            let idx = graphs_cl.fetch_add(1, Ordering::AcqRel);
            let fmt = Arc::new(Mutex::new(PcmStreamFormat {
                sample_rate: if idx == 0 { 44_100.0 } else { 16_000.0 },
                channels: 1,
            }));
            let running = Arc::new(AtomicBool::new(false));
            let done_tx = done_tx.clone();
            Ok(Box::new(FakeGraph {
                fmt: Arc::clone(&fmt),
                running: Arc::clone(&running),
                on_start: Box::new(move |f, r| {
                    if idx == 0 {
                        let zeros = [0.0f32; 160];
                        relay.receive(None, &[&zeros], 160);
                        *f.lock().unwrap() = PcmStreamFormat {
                            sample_rate: 16_000.0,
                            channels: 1,
                        };
                        r.store(false, Ordering::Release);
                        changed();
                    } else {
                        let speech = [0.25f32; 160];
                        relay.receive(None, &[&speech], 160);
                        let _ = done_tx.send(());
                    }
                    Ok(())
                }),
            }))
        }),
    );

    let hold = Arc::new(DictationCaptureRequest::new());
    worker.start(Arc::clone(&hold), Arc::new(|_| {}));
    done_rx.recv_timeout(Duration::from_secs(2)).unwrap();
    hold.end();
    let wav_path = worker.stop(Arc::clone(&hold)).unwrap();
    assert_eq!(DictationAudioLoader::load(&wav_path).unwrap().len(), 160);
    assert_eq!(graphs.load(Ordering::Acquire), 2);
    worker.discard(Arc::clone(&hold));
    worker.shutdown();
    assert!(stopped_obs.load(Ordering::Acquire));
    assert!(!wav_path.exists());

    let fail_graphs = Arc::new(AtomicUsize::new(0));
    let fail_graphs_cl = Arc::clone(&fail_graphs);
    let (ended_tx, ended_rx) = std::sync::mpsc::channel();
    let fail_worker = DictationCaptureWorker::with_seams(
        Box::new(NoopMute),
        Box::new(NoopBoost),
        Box::new(|_| Some(test_route())),
        Box::new(|_| {
            Box::new(TestWatcher {
                stopped: Arc::new(AtomicBool::new(false)),
            })
        }),
        Duration::from_secs(60),
        Box::new(move |_, _, _| {
            fail_graphs_cl.fetch_add(1, Ordering::AcqRel);
            Ok(Box::new(FakeGraph {
                fmt: Arc::new(Mutex::new(PcmStreamFormat {
                    sample_rate: 16_000.0,
                    channels: 1,
                })),
                running: Arc::new(AtomicBool::new(false)),
                on_start: Box::new(|_, r| {
                    r.store(false, Ordering::Release);
                    Err("-10868".into())
                }),
            }))
        }),
    );
    let fail_req = Arc::new(DictationCaptureRequest::new());
    fail_worker.start(
        Arc::clone(&fail_req),
        Arc::new(move |ok| {
            let _ = ended_tx.send(ok);
        }),
    );
    assert!(!ended_rx.recv_timeout(Duration::from_secs(2)).unwrap());
    assert_eq!(fail_graphs.load(Ordering::Acquire), 3);
    fail_worker.shutdown();
}

#[test]
fn stale_first_buffer_timer_from_cancelled_hold_does_not_rebuild_next_hold() {
    let graphs = Arc::new(AtomicUsize::new(0));
    let graphs_cl = Arc::clone(&graphs);
    let starts = Arc::new(AtomicUsize::new(0));
    let starts_cl = Arc::clone(&starts);
    let (started1_tx, started1_rx) = std::sync::mpsc::channel();
    let started1_tx = Arc::new(Mutex::new(Some(started1_tx)));
    let (started2_tx, started2_rx) = std::sync::mpsc::channel();
    let started2_tx = Arc::new(Mutex::new(Some(started2_tx)));
    let (delivered2_tx, delivered2_rx) = std::sync::mpsc::channel();
    let delivered2_tx = Arc::new(Mutex::new(Some(delivered2_tx)));

    let worker = DictationCaptureWorker::with_seams(
        Box::new(NoopMute),
        Box::new(NoopBoost),
        Box::new(|_| Some(test_route())),
        Box::new(|_| {
            Box::new(TestWatcher {
                stopped: Arc::new(AtomicBool::new(false)),
            })
        }),
        Duration::from_millis(500),
        Box::new(move |_, relay, _| {
            graphs_cl.fetch_add(1, Ordering::AcqRel);
            let starts = Arc::clone(&starts_cl);
            let started1_tx = Arc::clone(&started1_tx);
            let started2_tx = Arc::clone(&started2_tx);
            let delivered2_tx = Arc::clone(&delivered2_tx);
            Ok(Box::new(FakeGraph {
                fmt: Arc::new(Mutex::new(PcmStreamFormat {
                    sample_rate: 16_000.0,
                    channels: 1,
                })),
                running: Arc::new(AtomicBool::new(false)),
                on_start: Box::new(move |_, _| {
                    let n = starts.fetch_add(1, Ordering::AcqRel) + 1;
                    if n == 1 {
                        if let Some(tx) = started1_tx.lock().unwrap().take() {
                            let _ = tx.send(());
                        }
                    } else if n == 2 {
                        if let Some(tx) = started2_tx.lock().unwrap().take() {
                            let _ = tx.send(());
                        }
                        let relay_cl = Arc::clone(&relay);
                        let delivered2_tx = Arc::clone(&delivered2_tx);
                        std::thread::spawn(move || {
                            std::thread::sleep(Duration::from_millis(220));
                            let speech = [0.25f32; 160];
                            relay_cl.receive(None, &[&speech], 160);
                            if let Some(tx) = delivered2_tx.lock().unwrap().take() {
                                let _ = tx.send(());
                            }
                        });
                    }
                    Ok(())
                }),
            }))
        }),
    );

    worker.prepare(false);
    let hold1 = Arc::new(DictationCaptureRequest::new());
    worker.start(Arc::clone(&hold1), Arc::new(|_| {}));
    started1_rx.recv_timeout(Duration::from_secs(2)).unwrap();
    hold1.end();
    worker.discard(Arc::clone(&hold1));

    // Start hold 2 before hold 1's 500 ms timer fires; hold 2 delivers audio 220 ms later
    // (well within its own 500 ms budget, but after hold 1's stale timer fires at ~130 ms into hold 2).
    std::thread::sleep(Duration::from_millis(350));
    let hold2 = Arc::new(DictationCaptureRequest::new());
    worker.start(Arc::clone(&hold2), Arc::new(|_| {}));
    started2_rx.recv_timeout(Duration::from_secs(2)).unwrap();
    delivered2_rx.recv_timeout(Duration::from_secs(2)).unwrap();
    hold2.end();
    let wav = worker.stop(Arc::clone(&hold2)).unwrap();
    assert_eq!(
        graphs.load(Ordering::Acquire),
        1,
        "stale timer from hold 1 rebuilt graph during hold 2"
    );
    let _ = std::fs::remove_file(wav);
    worker.shutdown();
}

fn temp_wav() -> std::path::PathBuf {
    std::env::temp_dir().join(format!("tlm-audio-{}.wav", uuid::Uuid::new_v4()))
}

struct RecordingBoost(Arc<Mutex<Vec<String>>>);

impl tlm_platform::DictationInputBoosting for RecordingBoost {
    fn engage(&mut self, route: &AudioInputRoute) {
        self.0.lock().unwrap().push(format!("engage:{}", route.uid));
    }

    fn release(&mut self) {
        self.0.lock().unwrap().push("release".into());
    }

    fn recover_interrupted(&mut self) {
        self.0.lock().unwrap().push("recover".into());
    }
}

#[test]
fn capture_worker_engages_and_releases_input_boost_around_hold() {
    let events = Arc::new(Mutex::new(Vec::<String>::new()));
    let route = test_route();
    let expected_engage = format!("engage:{}", route.uid);
    let events_start = Arc::clone(&events);
    let (started_tx, started_rx) = std::sync::mpsc::channel();
    let started_tx = Arc::new(Mutex::new(Some(started_tx)));

    let worker = DictationCaptureWorker::with_seams(
        Box::new(NoopMute),
        Box::new(RecordingBoost(Arc::clone(&events))),
        Box::new(move |_| Some(route.clone())),
        Box::new(|_| {
            Box::new(TestWatcher {
                stopped: Arc::new(AtomicBool::new(false)),
            })
        }),
        Duration::from_secs(2),
        Box::new(move |_dev, relay, _changed| {
            let events_cl = Arc::clone(&events_start);
            let started_cl = Arc::clone(&started_tx);
            Ok(Box::new(FakeGraph {
                fmt: Arc::new(Mutex::new(PcmStreamFormat {
                    sample_rate: 16_000.0,
                    channels: 1,
                })),
                running: Arc::new(AtomicBool::new(false)),
                on_start: Box::new(move |_, _| {
                    events_cl.lock().unwrap().push("graph_start".into());
                    let speech = vec![0.2f32; 160];
                    relay.receive(None, &[&speech], 160);
                    if let Some(tx) = started_cl.lock().unwrap().take() {
                        let _ = tx.send(());
                    }
                    Ok(())
                }),
            }))
        }),
    );

    let req = Arc::new(DictationCaptureRequest::new());
    worker.start(Arc::clone(&req), Arc::new(|_| {}));
    started_rx.recv_timeout(Duration::from_secs(2)).unwrap();
    req.end();
    let wav = worker.stop(Arc::clone(&req)).unwrap();
    let _ = std::fs::remove_file(wav);
    worker.shutdown();

    let log = events.lock().unwrap().clone();
    assert_eq!(log.first().map(String::as_str), Some("recover"));
    let engage_pos = log.iter().position(|e| e == &expected_engage).unwrap();
    let start_pos = log.iter().position(|e| e == "graph_start").unwrap();
    let release_pos = log.iter().position(|e| e == "release").unwrap();
    assert!(
        engage_pos < start_pos && start_pos < release_pos,
        "unexpected order: {log:?}"
    );
}
