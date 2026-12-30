use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use tlm_platform::{
    DictationMuting, DictationOutputMute, Logger, OptionAction, OptionHoldMonitor, PeerSecurityPolicy,
    SelectionActivityHandle, UnixBridgeServer, ax_is_trusted, bundle_short_version, copy_key_code,
    paste_key_code,
};
use uuid::Uuid;

use crate::dictation::{DictationDestinationSnapshot, DictationInsertionTarget};
use crate::selection::bridge::{BridgePushEvent, BridgeRequest, BridgeResponse, BridgeWireFrame};
use crate::selection::target::SelectionTarget;
use crate::selection::workflow::{
    LiveDictationAccess, LiveSelectionAccess, PasteDelivery, PreparedSelection,
};

pub trait BridgeSelectionSession: Send {
    fn copied_text(&self) -> &str;
    fn finish(&mut self, replacement: Option<&str>) -> bool;
}

pub struct LiveBridgeSelectionSession {
    prepared: PreparedSelection<LiveSelectionAccess>,
    finished: bool,
}

impl LiveBridgeSelectionSession {
    pub fn start() -> Option<Self> {
        let copy_key = copy_key_code();
        let paste_key = paste_key_code();
        let activity = Arc::new(SelectionActivityHandle::new());
        activity.start_monitoring();
        let pid = SelectionTarget::live_focused_pid().unwrap_or(0);
        let access = LiveSelectionAccess {
            pid,
            activity: Arc::clone(&activity),
            copy_key,
            paste_key,
        };
        let Some(prepared) = PreparedSelection::capture(access) else {
            activity.stop_monitoring();
            return None;
        };
        Some(Self {
            prepared,
            finished: false,
        })
    }
}

impl BridgeSelectionSession for LiveBridgeSelectionSession {
    fn copied_text(&self) -> &str {
        &self.prepared.text
    }

    fn finish(&mut self, replacement: Option<&str>) -> bool {
        if self.finished {
            return false;
        }
        self.finished = true;
        let delivered = if let Some(rep) = replacement {
            self.prepared
                .deliver(rep, std::thread::sleep, None)
                .unwrap_or(false)
        } else {
            self.prepared.restore();
            false
        };
        self.prepared.access.activity.stop_monitoring();
        delivered
    }
}

pub type DeliverDictationFn = Box<dyn Fn(i32, &str) -> bool + Send + Sync>;

pub struct BridgeHostDependencies {
    pub version: Box<dyn Fn() -> String + Send + Sync>,
    pub is_trusted: Box<dyn Fn() -> bool + Send + Sync>,
    pub start_selection: Box<dyn Fn() -> Option<Box<dyn BridgeSelectionSession>> + Send + Sync>,
    pub dictation_target: Box<dyn Fn() -> Option<DictationInsertionTarget> + Send + Sync>,
    pub deliver_dictation: DeliverDictationFn,
    pub dictation_snapshot: Box<dyn Fn() -> DictationDestinationSnapshot + Send + Sync>,
    pub mute: Box<dyn DictationMuting>,
}

impl BridgeHostDependencies {
    pub fn live() -> Self {
        Self {
            version: Box::new(bundle_short_version),
            is_trusted: Box::new(ax_is_trusted),
            start_selection: Box::new(|| {
                LiveBridgeSelectionSession::start().map(|s| Box::new(s) as Box<dyn BridgeSelectionSession>)
            }),
            dictation_target: Box::new(|| {
                SelectionTarget::dictation_target(
                    SelectionTarget::live_focused_pid(),
                    SelectionTarget::SNAPSHOT_BUDGET,
                )
            }),
            deliver_dictation: Box::new(|pid, formatted| {
                let access = LiveDictationAccess {
                    paste_key: paste_key_code(),
                };
                PasteDelivery::new(&access)
                    .insert_preformatted(formatted, pid, None)
                    .unwrap_or(false)
            }),
            dictation_snapshot: Box::new(|| {
                SelectionTarget::dictation_snapshot(
                    SelectionTarget::live_focused_pid(),
                    SelectionTarget::SNAPSHOT_BUDGET,
                )
            }),
            mute: Box::new(DictationOutputMute::live()),
        }
    }
}

struct HostMutableState {
    sessions: HashMap<Uuid, (Uuid, Box<dyn BridgeSelectionSession>)>,
    /// Requests run on their own threads, so one can finish after its client has gone.
    connected_clients: HashSet<Uuid>,
    option_client_id: Option<Uuid>,
    option_generation: u64,
    muted_client_id: Option<Uuid>,
    mute: Box<dyn DictationMuting>,
}

pub struct BridgeHostCoordinator {
    deps_version: Box<dyn Fn() -> String + Send + Sync>,
    deps_trusted: Box<dyn Fn() -> bool + Send + Sync>,
    deps_start_selection: Box<dyn Fn() -> Option<Box<dyn BridgeSelectionSession>> + Send + Sync>,
    deps_dictation_target: Box<dyn Fn() -> Option<DictationInsertionTarget> + Send + Sync>,
    deps_deliver_dictation: DeliverDictationFn,
    deps_dictation_snapshot: Box<dyn Fn() -> DictationDestinationSnapshot + Send + Sync>,
    state: Mutex<HostMutableState>,
    option_monitor: Mutex<OptionHoldMonitor>,
    send_event: Mutex<Arc<dyn Fn(BridgePushEvent) + Send + Sync>>,
}

impl BridgeHostCoordinator {
    pub fn new(mut deps: BridgeHostDependencies) -> Self {
        deps.mute.recover_interrupted();
        Self {
            deps_version: deps.version,
            deps_trusted: deps.is_trusted,
            deps_start_selection: deps.start_selection,
            deps_dictation_target: deps.dictation_target,
            deps_deliver_dictation: deps.deliver_dictation,
            deps_dictation_snapshot: deps.dictation_snapshot,
            state: Mutex::new(HostMutableState {
                sessions: HashMap::new(),
                connected_clients: HashSet::new(),
                option_client_id: None,
                option_generation: 0,
                muted_client_id: None,
                mute: deps.mute,
            }),
            option_monitor: Mutex::new(OptionHoldMonitor::new()),
            send_event: Mutex::new(Arc::new(|_| {})),
        }
    }

    pub fn set_event_sender(&self, sender: Arc<dyn Fn(BridgePushEvent) + Send + Sync>) {
        *self.send_event.lock().unwrap() = sender;
    }

    pub fn handle(&self, client_id: Uuid, request: BridgeRequest) -> BridgeResponse {
        match request {
            BridgeRequest::Hello => BridgeResponse::Status {
                accessibility_trusted: (self.deps_trusted)(),
                version: (self.deps_version)(),
            },
            BridgeRequest::BeginSelection => {
                let id = Uuid::new_v4();
                if !(self.deps_trusted)() {
                    return BridgeResponse::SelectionStarted { id, text: None };
                }
                let Some(mut session) = (self.deps_start_selection)() else {
                    return BridgeResponse::SelectionStarted { id, text: None };
                };
                let text = session.copied_text().to_string();
                let mut st = self.state.lock().unwrap();
                if !st.connected_clients.contains(&client_id) {
                    drop(st);
                    session.finish(None);
                    return BridgeResponse::SelectionStarted { id, text: None };
                }
                st.sessions.insert(id, (client_id, session));
                BridgeResponse::SelectionStarted { id, text: Some(text) }
            }
            BridgeRequest::FinishSelection { id, replacement } => {
                let removed = self.state.lock().unwrap().sessions.remove(&id);
                let delivered = if let Some((_, mut session)) = removed {
                    session.finish(replacement.as_deref())
                } else {
                    false
                };
                BridgeResponse::Delivered { delivered }
            }
            BridgeRequest::DictationTarget => {
                let target = if (self.deps_trusted)() {
                    (self.deps_dictation_target)()
                } else {
                    None
                };
                BridgeResponse::DictationTarget { target }
            }
            BridgeRequest::DeliverDictation { pid, text } => {
                let delivered = if (self.deps_trusted)() {
                    (self.deps_deliver_dictation)(pid, &text)
                } else {
                    false
                };
                BridgeResponse::Delivered { delivered }
            }
            BridgeRequest::DictationSnapshot => {
                let snapshot = if (self.deps_trusted)() {
                    (self.deps_dictation_snapshot)()
                } else {
                    DictationDestinationSnapshot::default()
                };
                BridgeResponse::DictationSnapshot { snapshot }
            }
            BridgeRequest::SetOptionHoldKey { key_code } => {
                self.update_option_hold(client_id, key_code);
                BridgeResponse::Ack
            }
            BridgeRequest::SetOutputMuted { muted } => {
                self.set_muted(client_id, muted);
                BridgeResponse::Ack
            }
        }
    }

    pub fn client_connected(&self, client_id: Uuid) {
        self.state.lock().unwrap().connected_clients.insert(client_id);
    }

    pub fn client_disconnected(&self, client_id: Uuid) {
        let mut stop_option = false;
        let abandoned: Vec<Box<dyn BridgeSelectionSession>> = {
            let mut st = self.state.lock().unwrap();
            st.connected_clients.remove(&client_id);
            let list: Vec<_> = st
                .sessions
                .extract_if(|_, (cid, _)| *cid == client_id)
                .map(|(_, (_, sess))| sess)
                .collect();
            if st.option_client_id == Some(client_id) {
                st.option_client_id = None;
                st.option_generation = st.option_generation.wrapping_add(1);
                stop_option = true;
            }
            if st.muted_client_id == Some(client_id) {
                st.muted_client_id = None;
                st.mute.release();
            }
            list
        };
        if stop_option {
            self.option_monitor.lock().unwrap().stop();
        }
        for mut sess in abandoned {
            let _ = sess.finish(None);
        }
    }

    pub fn broadcast_event(&self, event: BridgePushEvent) {
        let sender = self.send_event.lock().unwrap().clone();
        sender(event);
    }

    pub fn broadcast_trust_if_changed(&self, trusted: bool) {
        self.broadcast_event(BridgePushEvent::StatusChanged {
            accessibility_trusted: trusted,
        });
    }

    fn set_muted(&self, client_id: Uuid, muted: bool) {
        let mut st = self.state.lock().unwrap();
        if muted {
            if !st.connected_clients.contains(&client_id) {
                return;
            }
            st.muted_client_id = Some(client_id);
            st.mute.engage();
        } else if st.muted_client_id == Some(client_id) {
            st.muted_client_id = None;
            st.mute.release();
        }
    }

    fn update_option_hold(&self, client_id: Uuid, key_code: Option<i32>) {
        let trusted = (self.deps_trusted)();
        let sender = self.send_event.lock().unwrap().clone();
        let desired_code = key_code.filter(|&c| c >= 0 && trusted);
        let generation = {
            let mut st = self.state.lock().unwrap();
            if !st.connected_clients.contains(&client_id) {
                return;
            }
            st.option_generation = st.option_generation.wrapping_add(1);
            st.option_client_id = desired_code.map(|_| client_id);
            st.option_generation
        };
        let mut monitor = self.option_monitor.lock().unwrap();
        if self.state.lock().unwrap().option_generation != generation {
            return;
        }
        monitor.stop();
        let Some(code) = desired_code else {
            return;
        };
        let _ = monitor.start(
            code as u16,
            None,
            Box::new(move |action: OptionAction| {
                sender(BridgePushEvent::OptionAction { action });
            }),
        );
        Logger::new("bridge").notice(&format!("Bridge Option hold monitor active for key {code}"));
    }
}

pub struct RunningBridgeServer {
    pub coordinator: Arc<BridgeHostCoordinator>,
    server: Arc<UnixBridgeServer>,
    client_count: Arc<AtomicUsize>,
}

impl RunningBridgeServer {
    pub fn start(
        socket_path: PathBuf,
        policy: PeerSecurityPolicy,
        coordinator: Arc<BridgeHostCoordinator>,
        on_clients_changed: Arc<dyn Fn(usize) + Send + Sync>,
    ) -> Result<Self, String> {
        let coord_req = Arc::clone(&coordinator);
        let coord_conn = Arc::clone(&coordinator);
        let coord_disc = Arc::clone(&coordinator);
        let client_count = Arc::new(AtomicUsize::new(0));
        let count_store = Arc::clone(&client_count);
        let server = Arc::new(UnixBridgeServer::start(
            socket_path,
            policy,
            Arc::new(move |n| {
                count_store.store(n, Ordering::Relaxed);
                on_clients_changed(n);
            }),
            Arc::new(move |client_id| {
                coord_conn.client_connected(client_id);
            }),
            Arc::new(move |client_id| {
                coord_disc.client_disconnected(client_id);
            }),
            Arc::new(move |client_id, line| {
                let BridgeWireFrame::Request { id, payload } =
                    serde_json::from_str::<BridgeWireFrame>(&line).ok()?
                else {
                    return None;
                };
                let resp = coord_req.handle(client_id, payload);
                let reply = BridgeWireFrame::Response { id, payload: resp };
                serde_json::to_string(&reply).ok()
            }),
        )?);
        let srv_broadcast = Arc::clone(&server);
        coordinator.set_event_sender(Arc::new(move |evt| {
            let frame = BridgeWireFrame::Event { payload: evt };
            if let Ok(json) = serde_json::to_string(&frame) {
                srv_broadcast.broadcast_line(&json);
            }
        }));
        Ok(Self {
            coordinator,
            server,
            client_count,
        })
    }

    pub fn client_count(&self) -> usize {
        self.client_count.load(Ordering::Relaxed)
    }

    pub fn stop(&self) {
        self.server.stop();
    }
}
