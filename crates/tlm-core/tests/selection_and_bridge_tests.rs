use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tlm_core::dictation::{
    DictationDestinationSnapshot, DictationInsertion, DictationInsertionContext, DictationInsertionTarget,
    DictationPhase, DictationReleaseAction, DictationSession, DictationVocabulary,
};
use tlm_core::selection::{
    BridgeClientController, BridgeHostCoordinator, BridgeHostDependencies, BridgePushEvent, BridgeRequest,
    BridgeResponse, BridgeSelectionSession, CancelledError, CopiedSelection, PasteAccess, PasteDelivery,
    ReceiptProbe, RunningBridgeServer, SelectionAccess, SelectionOutcome, SelectionTarget, SelectionWorkflow,
};
use tlm_platform::{DictationMuting, OptionAction, PeerSecurityPolicy, RawFocusedAxQuery};

#[test]
fn dictation_keeps_the_prefix_when_reading_after_the_caret_times_out() {
    let before = "Да, давай первым";
    let raw = RawFocusedAxQuery {
        pid: 41,
        has_verified_focused: true,
        sel_location: Some(before.encode_utf16().count()),
        sel_length: Some(0),
        ranged_before: Some(before.into()),
        after_status: Some("aborted".into()),
        ..RawFocusedAxQuery::default()
    };
    let vocabulary = DictationVocabulary::empty();
    let target = SelectionTarget::target_from_raw(&raw).unwrap();
    assert_eq!(target.context.after_slice, None);
    assert_eq!(
        DictationInsertion::format("Для начала.", &target.context, &vocabulary, &[]),
        " для начала."
    );

    let raw_without_prefix = RawFocusedAxQuery {
        ranged_before: None,
        before_status: Some("aborted".into()),
        ..raw
    };
    let target = SelectionTarget::target_from_raw(&raw_without_prefix).unwrap();
    assert_eq!(
        DictationInsertion::format("Для начала.", &target.context, &vocabulary, &[]),
        "Для начала."
    );
}

struct FakeReceipt {
    count: i64,
    read: Arc<AtomicBool>,
}
impl ReceiptProbe for FakeReceipt {
    fn change_count(&self) -> i64 {
        self.count
    }
    fn was_read(&self) -> bool {
        self.read.load(Ordering::Acquire)
    }
}

struct FakeAccessState {
    dest: Option<i32>,
    before: Option<char>,
    clipboard: String,
    count: i64,
    selection: String,
    pastes: Vec<(String, i32)>,
    receipt_read: Option<Arc<AtomicBool>>,
    read_delay: Option<Duration>,
    elapsed: Duration,
}

#[derive(Clone)]
struct FakeAccess {
    st: Arc<Mutex<FakeAccessState>>,
}

impl FakeAccess {
    fn new(read_delay: Option<Duration>) -> Self {
        Self {
            st: Arc::new(Mutex::new(FakeAccessState {
                dest: Some(41),
                before: None,
                clipboard: "original clipboard".into(),
                count: 0,
                selection: "selection".into(),
                pastes: Vec::new(),
                receipt_read: None,
                read_delay,
                elapsed: Duration::ZERO,
            })),
        }
    }

    fn advance(&self, d: Duration) {
        let mut s = self.st.lock().unwrap();
        s.elapsed += d;
        if let (Some(delay), Some(r)) = (s.read_delay, s.receipt_read.as_ref())
            && s.elapsed >= delay
        {
            r.store(true, Ordering::Release);
        }
    }
}

impl PasteAccess for FakeAccess {
    type Snapshot = String;
    type Receipt = FakeReceipt;

    fn change_count(&self) -> i64 {
        self.st.lock().unwrap().count
    }
    fn snapshot(&self) -> String {
        self.st.lock().unwrap().clipboard.clone()
    }
    fn restore(&self, snap: &String, mark: i64) {
        let mut s = self.st.lock().unwrap();
        if s.count == mark {
            s.clipboard = snap.clone();
            s.count += 1;
        }
    }
    fn destination(&self) -> Option<i32> {
        self.st.lock().unwrap().dest
    }
    fn dictation_target(&self) -> Option<DictationInsertionTarget> {
        let s = self.st.lock().unwrap();
        s.dest.map(|pid| {
            DictationInsertionTarget::new(pid, DictationInsertionContext::from_before_caret(s.before))
        })
    }
    fn paste(&self, text: &str, pid: i32, mark: i64) -> Option<FakeReceipt> {
        let mut s = self.st.lock().unwrap();
        if s.count != mark {
            return None;
        }
        s.clipboard = text.to_string();
        s.count += 1;
        s.pastes.push((text.to_string(), pid));
        let read = Arc::new(AtomicBool::new(false));
        s.receipt_read = Some(Arc::clone(&read));
        Some(FakeReceipt { count: s.count, read })
    }
}

impl SelectionAccess for FakeAccess {
    fn copy_selection(&self) -> CopiedSelection {
        let mut s = self.st.lock().unwrap();
        s.clipboard = s.selection.clone();
        s.count += 1;
        let text = Some(s.selection.clone());
        let change_count = Some(s.count);
        CopiedSelection { text, change_count }
    }
}

#[test]
fn session_selection_workflow_and_paste_delivery_invariants() {
    let mut sess = DictationSession::new();
    let id = sess.begin(DictationPhase::Starting);
    assert_eq!(sess.release_action(), DictationReleaseAction::Stop);
    assert!(sess.transition(DictationPhase::Recording, id));
    assert!(sess.transition(DictationPhase::Recognizing, id));
    assert!(!sess.transition(DictationPhase::Recording, id));

    let access = FakeAccess::new(Some(Duration::from_millis(100)));
    let wf = SelectionWorkflow::new(access.clone());
    let out: Result<SelectionOutcome, CancelledError> = wf.run(
        None,
        |d| access.advance(d),
        |_| {},
        |_| Ok("result".to_string()),
        || CancelledError,
    );
    assert_eq!(out, Ok(SelectionOutcome::Pasted));
    assert_eq!(access.st.lock().unwrap().elapsed, Duration::from_millis(700));
    assert_eq!(access.st.lock().unwrap().clipboard, "original clipboard");

    let unread = FakeAccess::new(None);
    let wf_unread = SelectionWorkflow::new(unread.clone());
    let out_unread: Result<SelectionOutcome, CancelledError> = wf_unread.run(
        None,
        |d| unread.advance(d),
        |_| {},
        |_| Ok("result".to_string()),
        || CancelledError,
    );
    assert_eq!(out_unread, Ok(SelectionOutcome::Result("result".into())));
    assert_eq!(unread.st.lock().unwrap().elapsed, Duration::from_secs(3));
    assert_eq!(unread.st.lock().unwrap().clipboard, "original clipboard");

    let slow = FakeAccess::new(Some(Duration::from_millis(2_950)));
    let pd = PasteDelivery::with_pause(&slow, |d| slow.advance(d));
    assert_eq!(
        pd.insert_dictation("text", &DictationVocabulary::empty(), &["en".into()], None),
        Ok(true)
    );
    assert_eq!(slow.st.lock().unwrap().elapsed, Duration::from_millis(3_250));
    assert_eq!(slow.st.lock().unwrap().clipboard, "original clipboard");

    // Cancelled after Cmd-V but before the app reads: the text stays until it has been read.
    let late = FakeAccess::new(Some(Duration::from_millis(900)));
    let cancel = AtomicBool::new(false);
    let pd = PasteDelivery::with_pause(&late, |d| {
        cancel.store(true, Ordering::Release);
        let st = late.st.lock().unwrap();
        assert!(st.elapsed >= Duration::from_millis(1_200) || st.clipboard == "text");
        drop(st);
        late.advance(d);
    });
    assert_eq!(
        pd.insert_dictation(
            "text",
            &DictationVocabulary::empty(),
            &["en".into()],
            Some(&cancel)
        ),
        Err(CancelledError)
    );
    assert_eq!(late.st.lock().unwrap().elapsed, Duration::from_millis(1_200));
    assert_eq!(late.st.lock().unwrap().clipboard, "original clipboard");
}

#[test]
fn live_unix_bridge_server_and_client_end_to_end() {
    let short = &uuid::Uuid::new_v4().simple().to_string()[..8];
    let dir = std::path::PathBuf::from(format!("/tmp/tlm-rb-{short}"));
    let sock = dir.join("s");
    let trusted = Arc::new(AtomicBool::new(false));
    let trusted_cl = Arc::clone(&trusted);
    let delivered = Arc::new(Mutex::new(None::<(i32, String)>));
    let delivered_cl = Arc::clone(&delivered);
    let muted_state = Arc::new(AtomicBool::new(false));
    let muted_cl = Arc::clone(&muted_state);
    let connected_clients = Arc::new(Mutex::new(0usize));
    let connected_cl = Arc::clone(&connected_clients);

    let aborted_sessions = Arc::new(AtomicUsize::new(0));
    let aborted_cl = Arc::clone(&aborted_sessions);
    let start_delay_ms = Arc::new(AtomicU64::new(0));
    let start_delay_cl = Arc::clone(&start_delay_ms);

    let deps = BridgeHostDependencies {
        version: Box::new(|| "3.8.0".into()),
        is_trusted: Box::new(move || trusted_cl.load(Ordering::Acquire)),
        start_selection: Box::new(move || {
            std::thread::sleep(Duration::from_millis(start_delay_cl.load(Ordering::Acquire)));
            Some(Box::new(FakeBridgeSession {
                text: "Rough notes".into(),
                aborted: Arc::clone(&aborted_cl),
            }))
        }),
        dictation_target: Box::new(|| {
            Some(DictationInsertionTarget::new(
                4242,
                DictationInsertionContext::new(Some("Bitte, ".into()), Some(String::new()), true),
            ))
        }),
        deliver_dictation: Box::new(move |pid, txt| {
            *delivered_cl.lock().unwrap() = Some((pid, txt.to_string()));
            true
        }),
        dictation_snapshot: Box::new(|| DictationDestinationSnapshot {
            app_name: Some("Notes".into()),
            window_title: Some("Draft".into()),
            surrounding_text: Some("Context".into()),
        }),
        mute: Box::new(FakeBridgeMute(Arc::clone(&muted_cl))),
    };

    let coordinator = Arc::new(BridgeHostCoordinator::new(deps));
    let server = RunningBridgeServer::start(
        sock.clone(),
        PeerSecurityPolicy::SameUserOnly,
        Arc::clone(&coordinator),
        Arc::new(move |c| *connected_cl.lock().unwrap() = c),
    )
    .expect("start bridge server");

    let opt_events = Arc::new(Mutex::new(Vec::new()));
    let opt_cl = Arc::clone(&opt_events);
    let client = Arc::new(BridgeClientController::new(
        sock,
        PeerSecurityPolicy::SameUserOnly,
        Box::new(|| Some("Clipboard fallback".into())),
        Arc::new(|_, _, _| {}),
        Arc::new(move |act| opt_cl.lock().unwrap().push(act)),
    ));
    client.start();

    wait_until(|| client.is_connected());
    assert!(!client.is_accessibility_trusted());

    trusted.store(true, Ordering::Release);
    server.coordinator.broadcast_trust_if_changed(true);
    wait_until(|| client.is_accessibility_trusted());

    let sel_out: SelectionOutcome = client
        .run_selection(None, |_| {}, |t| Ok::<_, ()>(format!("Polished: {t}")), || ())
        .unwrap();
    assert_eq!(sel_out, SelectionOutcome::Pasted);
    assert_eq!(aborted_sessions.load(Ordering::Acquire), 0);

    // A long selection must not disconnect Bridge, whichever side sends it.
    let long_out = client
        .run_selection(None, |_| {}, |_| Ok::<_, ()>("ы".repeat(400_000)), || ())
        .unwrap();
    assert_eq!(long_out, SelectionOutcome::Pasted);
    assert!(client.is_connected());

    let cancel_flag = AtomicBool::new(true);
    let cancelled_out = client.run_selection(
        Some(&cancel_flag),
        |_| {},
        |t| Ok::<_, &'static str>(format!("Never pasted: {t}")),
        || "cancelled",
    );
    assert_eq!(cancelled_out, Err("cancelled"));
    assert_eq!(aborted_sessions.load(Ordering::Acquire), 1);

    // Nobody waits for a selection that starts after the client's timeout, so it is closed.
    start_delay_ms.store(200, Ordering::Release);
    assert!(
        client
            .call(&BridgeRequest::BeginSelection, Duration::from_millis(50))
            .is_none()
    );
    wait_until(|| aborted_sessions.load(Ordering::Acquire) == 2);
    start_delay_ms.store(0, Ordering::Release);

    let dict_ok = client
        .deliver_dictation(
            "Schnell erledigt.",
            &DictationVocabulary::empty(),
            &["de".into(), "en".into()],
            None,
        )
        .unwrap();
    assert!(dict_ok);
    assert_eq!(
        *delivered.lock().unwrap(),
        Some((4242, "schnell erledigt.".into()))
    );
    assert_eq!(
        client.fetch_dictation_snapshot().app_name.as_deref(),
        Some("Notes")
    );

    server.coordinator.broadcast_event(BridgePushEvent::OptionAction {
        action: OptionAction::Press,
    });
    wait_until(|| opt_events.lock().unwrap().as_slice() == [OptionAction::Press]);

    client.set_output_muted(true);
    wait_until(|| muted_state.load(Ordering::Acquire));
    client.stop();
    wait_until(|| !muted_state.load(Ordering::Acquire));

    // Requests still running when their client leaves must not keep a session or the mute.
    let gone = uuid::Uuid::new_v4();
    server.coordinator.client_connected(gone);
    server.coordinator.client_disconnected(gone);
    let late = server.coordinator.handle(gone, BridgeRequest::BeginSelection);
    assert!(matches!(
        late,
        BridgeResponse::SelectionStarted { text: None, .. }
    ));
    assert_eq!(aborted_sessions.load(Ordering::Acquire), 3);
    server
        .coordinator
        .handle(gone, BridgeRequest::SetOutputMuted { muted: true });
    assert!(!muted_state.load(Ordering::Acquire));

    server.stop();
    let _ = std::fs::remove_dir_all(&dir);
}

struct FakeBridgeSession {
    text: String,
    aborted: Arc<AtomicUsize>,
}
impl BridgeSelectionSession for FakeBridgeSession {
    fn copied_text(&self) -> &str {
        &self.text
    }
    fn finish(&mut self, replacement: Option<&str>) -> bool {
        if replacement.is_none() {
            self.aborted.fetch_add(1, Ordering::AcqRel);
            false
        } else {
            true
        }
    }
}

struct FakeBridgeMute(Arc<AtomicBool>);
impl DictationMuting for FakeBridgeMute {
    fn engage(&mut self) {
        self.0.store(true, Ordering::Release);
    }
    fn release(&mut self) {
        self.0.store(false, Ordering::Release);
    }
    fn recover_interrupted(&mut self) {}
}

fn wait_until(cond: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(3);
    while !cond() {
        assert!(
            Instant::now() < deadline,
            "Timed out waiting for bridge condition"
        );
        std::thread::sleep(Duration::from_millis(15));
    }
}
