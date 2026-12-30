use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tlm_platform::{
    DictationMuting, Logger, OptionAction, PeerSecurityPolicy, UnixBridgeClient, app_bundle_identifier,
    frontmost_app_localized_name, group_container_dir, open_app_by_bundle_id, pasteboard_get_string,
    spawn_thread,
};
use uuid::Uuid;

use crate::dictation::{
    DictationDestinationSnapshot, DictationInsertion, DictationInsertionTarget, DictationVocabulary,
};
use crate::selection::workflow::{CancelledError, SelectionOutcome};

pub struct BridgeConfig;

impl BridgeConfig {
    pub const TEAM_ID: &'static str = "K2GT9Q4S6U";
    pub const APP_GROUP: &'static str = "K2GT9Q4S6U.tlm";
    pub const DEV_APP_GROUP: &'static str = "K2GT9Q4S6U.tlm.dev";
    pub const DIRECT_DEV_BUNDLE_ID: &'static str = "com.wiltodelta.translatelikeme.dev";
    pub const MAS_BUNDLE_ID: &'static str = "com.wiltodelta.translatelikeme.mas";
    pub const MAS_DEV_BUNDLE_ID: &'static str = "com.wiltodelta.translatelikeme.mas.dev";
    pub const BRIDGE_BUNDLE_ID: &'static str = "com.wiltodelta.translatelikeme.bridge";
    pub const BRIDGE_DEV_BUNDLE_ID: &'static str = "com.wiltodelta.translatelikeme.bridge.dev";

    pub fn default_socket_path(bundle_id: Option<&str>) -> PathBuf {
        if let Ok(override_path) = std::env::var("TLM_BRIDGE_SOCKET")
            && !override_path.is_empty()
        {
            return PathBuf::from(override_path);
        }
        let is_dev = bundle_id.is_some_and(|b| b.ends_with(".dev"));
        let group = if is_dev {
            Self::DEV_APP_GROUP
        } else {
            Self::APP_GROUP
        };
        group_container_dir(group).join("s")
    }

    pub fn open_bridge_app() -> bool {
        open_app_by_bundle_id(Self::BRIDGE_BUNDLE_ID) || open_app_by_bundle_id(Self::BRIDGE_DEV_BUNDLE_ID)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum BridgeRequest {
    Hello,
    BeginSelection,
    FinishSelection {
        id: Uuid,
        replacement: Option<String>,
    },
    DictationTarget,
    DeliverDictation {
        pid: i32,
        text: String,
    },
    DictationSnapshot,
    SetOptionHoldKey {
        #[serde(rename = "keyCode")]
        key_code: Option<i32>,
    },
    SetOutputMuted {
        muted: bool,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum BridgeResponse {
    Status {
        #[serde(rename = "accessibilityTrusted")]
        accessibility_trusted: bool,
        version: String,
    },
    SelectionStarted {
        id: Uuid,
        text: Option<String>,
    },
    Delivered {
        delivered: bool,
    },
    DictationTarget {
        target: Option<DictationInsertionTarget>,
    },
    DictationSnapshot {
        snapshot: DictationDestinationSnapshot,
    },
    Ack,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum BridgePushEvent {
    StatusChanged {
        #[serde(rename = "accessibilityTrusted")]
        accessibility_trusted: bool,
    },
    OptionAction {
        action: OptionAction,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "frame", rename_all = "camelCase")]
pub enum BridgeWireFrame {
    Request { id: u64, payload: BridgeRequest },
    Response { id: u64, payload: BridgeResponse },
    Event { payload: BridgePushEvent },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ClientConnState {
    Disconnected,
    Connected { trusted: bool },
}

struct ClientState {
    conn: ClientConnState,
    version: Option<String>,
    generation: u64,
}

pub type BridgeStateChangedFn = Arc<dyn Fn(bool, bool, Option<String>) + Send + Sync>;

pub struct BridgeClientController {
    socket_path: PathBuf,
    policy: PeerSecurityPolicy,
    state: Arc<Mutex<ClientState>>,
    client: Mutex<Option<Arc<UnixBridgeClient<BridgeResponse>>>>,
    read_clipboard: Box<dyn Fn() -> Option<String> + Send + Sync>,
    on_state_changed: BridgeStateChangedFn,
    on_option_action: Arc<dyn Fn(OptionAction) + Send + Sync>,
}

impl BridgeClientController {
    pub fn new(
        socket_path: PathBuf,
        policy: PeerSecurityPolicy,
        read_clipboard: Box<dyn Fn() -> Option<String> + Send + Sync>,
        on_state_changed: BridgeStateChangedFn,
        on_option_action: Arc<dyn Fn(OptionAction) + Send + Sync>,
    ) -> Self {
        Self {
            socket_path,
            policy,
            state: Arc::new(Mutex::new(ClientState {
                conn: ClientConnState::Disconnected,
                version: None,
                generation: 0,
            })),
            client: Mutex::new(None),
            read_clipboard,
            on_state_changed,
            on_option_action,
        }
    }

    pub fn live(
        socket_path: PathBuf,
        on_state_changed: BridgeStateChangedFn,
        on_option_action: Arc<dyn Fn(OptionAction) + Send + Sync>,
    ) -> Self {
        let bundle_id = app_bundle_identifier();
        Self::new(
            socket_path,
            PeerSecurityPolicy::production(bundle_id.as_deref()),
            Box::new(pasteboard_get_string),
            on_state_changed,
            on_option_action,
        )
    }

    pub fn is_connected(&self) -> bool {
        matches!(self.state.lock().unwrap().conn, ClientConnState::Connected { .. })
    }

    pub fn is_accessibility_trusted(&self) -> bool {
        matches!(
            self.state.lock().unwrap().conn,
            ClientConnState::Connected { trusted: true }
        )
    }

    pub fn bridge_version(&self) -> Option<String> {
        self.state.lock().unwrap().version.clone()
    }

    pub fn start(&self) {
        let mut guard = self.client.lock().unwrap();
        if guard.is_some() {
            return;
        }
        let transport = UnixBridgeClient::new(self.socket_path.clone(), self.policy.clone());
        let transport_conn = Arc::clone(&transport);
        let transport_frame = Arc::clone(&transport);
        let state_conn = Arc::clone(&self.state);
        let cb_conn = Arc::clone(&self.on_state_changed);
        let state_disc = Arc::clone(&self.state);
        let cb_disc = Arc::clone(&self.on_state_changed);
        let state_evt = Arc::clone(&self.state);
        let cb_evt = Arc::clone(&self.on_state_changed);
        let opt_cb = Arc::clone(&self.on_option_action);

        transport.start(
            Arc::new(move || {
                let generation = {
                    let mut st = state_conn.lock().unwrap();
                    st.generation = st.generation.wrapping_add(1);
                    st.generation
                };
                let tc = Arc::clone(&transport_conn);
                let st = Arc::clone(&state_conn);
                let cb = Arc::clone(&cb_conn);
                spawn_thread(move || {
                    let req_id = tc.next_request_id();
                    let Some(wire_json) = request_line(req_id, BridgeRequest::Hello) else {
                        return;
                    };
                    if let Some(BridgeResponse::Status {
                        accessibility_trusted,
                        version,
                    }) = tc.send_request_wait(req_id, &wire_json, Duration::from_secs(2))
                    {
                        let changed = {
                            let mut guard = st.lock().unwrap();
                            if guard.generation != generation {
                                return;
                            }
                            let prev = matches!(guard.conn, ClientConnState::Connected { trusted: true });
                            guard.conn = ClientConnState::Connected {
                                trusted: accessibility_trusted,
                            };
                            guard.version = Some(version.clone());
                            prev != accessibility_trusted
                        };
                        if changed {
                            Logger::new("bridge").notice(&format!(
                                "Bridge direct insertion availability: {accessibility_trusted}"
                            ));
                        }
                        cb(true, accessibility_trusted, Some(version));
                    }
                });
            }),
            Arc::new(move || {
                let prev = {
                    let mut guard = state_disc.lock().unwrap();
                    guard.generation = guard.generation.wrapping_add(1);
                    let was_trusted = matches!(guard.conn, ClientConnState::Connected { trusted: true });
                    guard.conn = ClientConnState::Disconnected;
                    guard.version = None;
                    was_trusted
                };
                if prev {
                    Logger::new("bridge").notice("Bridge direct insertion availability: false");
                }
                cb_disc(false, false, None);
            }),
            Arc::new(move |line: String| {
                let Ok(frame) = serde_json::from_str::<BridgeWireFrame>(&line) else {
                    return;
                };
                match frame {
                    BridgeWireFrame::Response { id, payload } => {
                        // The caller timed out, so nobody else will close this selection in Bridge.
                        if let Some(BridgeResponse::SelectionStarted { id, text: Some(_) }) =
                            transport_frame.resolve_pending(id, payload)
                        {
                            let finish = BridgeRequest::FinishSelection {
                                id,
                                replacement: None,
                            };
                            if let Some(wire_json) = request_line(transport_frame.next_request_id(), finish) {
                                transport_frame.send_line(&wire_json);
                            }
                        }
                    }
                    BridgeWireFrame::Event { payload } => match payload {
                        BridgePushEvent::StatusChanged {
                            accessibility_trusted,
                        } => {
                            let connected_ver = {
                                let mut st = state_evt.lock().unwrap();
                                if let ClientConnState::Connected { ref mut trusted } = st.conn {
                                    *trusted = accessibility_trusted;
                                    Some(st.version.clone())
                                } else {
                                    None
                                }
                            };
                            if let Some(ver) = connected_ver {
                                cb_evt(true, accessibility_trusted, ver);
                            }
                        }
                        BridgePushEvent::OptionAction { action } => opt_cb(action),
                    },
                    BridgeWireFrame::Request { .. } => {}
                }
            }),
        );
        *guard = Some(transport);
    }

    pub fn stop(&self) {
        if let Some(c) = self.client.lock().unwrap().take() {
            c.stop();
        }
        let mut st = self.state.lock().unwrap();
        st.generation = st.generation.wrapping_add(1);
        st.conn = ClientConnState::Disconnected;
        st.version = None;
    }

    pub fn call(&self, req: &BridgeRequest, timeout: Duration) -> Option<BridgeResponse> {
        self.call_cancellable(req, timeout, None)
    }

    pub fn call_cancellable(
        &self,
        req: &BridgeRequest,
        timeout: Duration,
        cancel: Option<&AtomicBool>,
    ) -> Option<BridgeResponse> {
        let transport = self.client.lock().unwrap().clone()?;
        let req_id = transport.next_request_id();
        let wire_json = request_line(req_id, req.clone())?;
        transport.send_request_wait_cancellable(req_id, &wire_json, timeout, cancel)
    }

    pub fn set_option_hold_key(&self, key_code: Option<i32>) {
        if !self.is_accessibility_trusted() {
            return;
        }
        let _ = self.call(
            &BridgeRequest::SetOptionHoldKey { key_code },
            Duration::from_secs(1),
        );
    }

    pub fn set_output_muted(&self, muted: bool) {
        if !self.is_connected() {
            return;
        }
        let _ = self.call(&BridgeRequest::SetOutputMuted { muted }, Duration::from_secs(1));
    }

    pub fn fetch_dictation_snapshot(&self) -> DictationDestinationSnapshot {
        if self.is_accessibility_trusted()
            && let Some(BridgeResponse::DictationSnapshot { snapshot }) =
                self.call(&BridgeRequest::DictationSnapshot, Duration::from_millis(400))
        {
            return snapshot;
        }
        DictationDestinationSnapshot {
            app_name: frontmost_app_localized_name(),
            window_title: None,
            surrounding_text: None,
        }
    }

    pub fn deliver_dictation(
        &self,
        text: &str,
        vocabulary: &DictationVocabulary,
        language_identifiers: &[String],
        cancel: Option<&AtomicBool>,
    ) -> Result<bool, CancelledError> {
        if !self.is_accessibility_trusted() {
            return Ok(false);
        }
        if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
            return Err(CancelledError);
        }
        let Some(BridgeResponse::DictationTarget { target: Some(target) }) =
            self.call(&BridgeRequest::DictationTarget, Duration::from_secs(1))
        else {
            return Ok(false);
        };
        if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
            return Err(CancelledError);
        }
        let formatted = DictationInsertion::format(text, &target.context, vocabulary, language_identifiers);
        let Some(BridgeResponse::Delivered { delivered }) = self.call(
            &BridgeRequest::DeliverDictation {
                pid: target.pid,
                text: formatted,
            },
            Duration::from_secs(5),
        ) else {
            return Ok(false);
        };
        Ok(delivered)
    }

    pub fn abandon_selection(&self, id: Uuid) {
        let req = BridgeRequest::FinishSelection {
            id,
            replacement: None,
        };
        let _ = self.call(&req, Duration::from_secs(1));
    }

    pub fn run_selection<E>(
        &self,
        cancel: Option<&AtomicBool>,
        mut record_result: impl FnMut(&str),
        transform: impl FnOnce(&str) -> Result<String, E>,
        cancelled_err: impl FnOnce() -> E,
    ) -> Result<SelectionOutcome, E> {
        if self.is_accessibility_trusted() {
            let Some(BridgeResponse::SelectionStarted { id, text }) =
                self.call(&BridgeRequest::BeginSelection, Duration::from_secs(2))
            else {
                return Ok(SelectionOutcome::NoSelection);
            };
            let Some(selection) = text.filter(|s| !s.trim().is_empty()) else {
                return Ok(SelectionOutcome::NoSelection);
            };
            let result = match transform(&selection) {
                Ok(r) => r,
                Err(err) => {
                    self.abandon_selection(id);
                    return Err(err);
                }
            };
            if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
                self.abandon_selection(id);
                return Err(cancelled_err());
            }
            record_result(&result);
            if let Some(BridgeResponse::Delivered { delivered }) = self.call(
                &BridgeRequest::FinishSelection {
                    id,
                    replacement: Some(result.clone()),
                },
                Duration::from_secs(5),
            ) {
                return Ok(if delivered {
                    SelectionOutcome::Pasted
                } else {
                    SelectionOutcome::Result(result)
                });
            }
            return Ok(SelectionOutcome::Result(result));
        }

        let Some(copied) = (self.read_clipboard)().filter(|s| !s.trim().is_empty()) else {
            return Ok(SelectionOutcome::EmptyClipboard);
        };
        let result = transform(&copied)?;
        if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
            return Err(cancelled_err());
        }
        record_result(&result);
        Ok(SelectionOutcome::Result(result))
    }
}

fn request_line(id: u64, payload: BridgeRequest) -> Option<String> {
    serde_json::to_string(&BridgeWireFrame::Request { id, payload }).ok()
}

pub struct BridgeDictationMute {
    muted: bool,
    client: Arc<BridgeClientController>,
}

impl BridgeDictationMute {
    pub fn new(client: Arc<BridgeClientController>) -> Self {
        Self { muted: false, client }
    }
}

impl DictationMuting for BridgeDictationMute {
    fn engage(&mut self) {
        if !self.muted {
            self.muted = true;
            self.client.set_output_muted(true);
        }
    }

    fn release(&mut self) {
        if self.muted {
            self.muted = false;
            self.client.set_output_muted(false);
        }
    }

    fn recover_interrupted(&mut self) {}
}
