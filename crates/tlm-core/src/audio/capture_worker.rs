use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use tlm_platform::{
    AuhalInputGraph, DictationInputBoost, DictationInputBoosting, DictationMuting, DictationOutputMute,
    SystemAudioInputObserver, resolve_live_input_route, spawn_thread,
};
use uuid::Uuid;

use crate::audio::capture_engine::WorkerInner;
use crate::audio::capture_request::{DictationCaptureRequest, MakeGraphFn, ObserveInputsFn, ResolveInputFn};
use crate::models::DictationError;

pub(crate) type StopReplySlot = Arc<(Mutex<Option<Result<PathBuf, DictationError>>>, Condvar)>;

pub(crate) enum WorkerCmd {
    UseInput(Option<String>),
    Prepare {
        rebuild: bool,
    },
    Release,
    Start {
        request: Arc<DictationCaptureRequest>,
        ended: Arc<dyn Fn(bool) + Send + Sync>,
    },
    Stop {
        request: Arc<DictationCaptureRequest>,
        reply: StopReplySlot,
    },
    Discard {
        request: Arc<DictationCaptureRequest>,
    },
    InputDevicesChanged,
    ConfigChanged {
        generation: usize,
        known_stale: bool,
    },
    CheckFirstBuffer {
        generation: usize,
        request_id: Uuid,
    },
    Shutdown {
        ack: Arc<(Mutex<bool>, Condvar)>,
    },
}

pub struct DictationCaptureWorker {
    tx: Sender<WorkerCmd>,
}

impl DictationCaptureWorker {
    pub fn live(mute: Box<dyn DictationMuting>) -> Self {
        Self::with_seams(
            mute,
            Box::new(DictationInputBoost::live()),
            Box::new(resolve_live_input_route),
            Box::new(|changed| Box::new(SystemAudioInputObserver::new(changed))),
            Duration::from_secs(1),
            Box::new(|dev, relay, changed| {
                let graph = AuhalInputGraph::create(
                    dev,
                    Box::new(move |stime, slices| {
                        let frames = slices.first().map_or(0, |s| s.len());
                        relay.receive(stime, slices, frames);
                    }),
                    changed,
                )?;
                Ok(Box::new(graph))
            }),
        )
    }

    pub fn live_direct() -> Self {
        Self::live(Box::new(DictationOutputMute::live()))
    }

    pub fn with_seams(
        mute: Box<dyn DictationMuting>,
        input_boost: Box<dyn DictationInputBoosting>,
        resolve_input: ResolveInputFn,
        observe_inputs: ObserveInputsFn,
        first_buffer_limit: Duration,
        make_graph: MakeGraphFn,
    ) -> Self {
        let (tx, rx) = mpsc::channel::<WorkerCmd>();
        let tx_init = tx.clone();
        spawn_thread(move || {
            let pending_input_check = Arc::new(AtomicBool::new(false));
            let mut inner = WorkerInner::new(
                tx_init,
                Arc::clone(&pending_input_check),
                make_graph,
                first_buffer_limit,
                resolve_input,
                mute,
                input_boost,
            );
            let tx_obs = inner.sender();
            inner.set_observer(observe_inputs(Box::new(move || {
                if !pending_input_check.swap(true, Ordering::AcqRel) {
                    let _ = tx_obs.send(WorkerCmd::InputDevicesChanged);
                }
            })));
            while let Ok(cmd) = rx.recv() {
                if !inner.handle(cmd) {
                    break;
                }
            }
        });
        Self { tx }
    }

    pub fn use_input(&self, uid: Option<String>) {
        let _ = self.tx.send(WorkerCmd::UseInput(uid));
    }

    pub fn prepare(&self, rebuild: bool) {
        let _ = self.tx.send(WorkerCmd::Prepare { rebuild });
    }

    pub fn release(&self) {
        let _ = self.tx.send(WorkerCmd::Release);
    }

    pub fn start(&self, request: Arc<DictationCaptureRequest>, ended: Arc<dyn Fn(bool) + Send + Sync>) {
        let _ = self.tx.send(WorkerCmd::Start { request, ended });
    }

    pub fn stop(&self, request: Arc<DictationCaptureRequest>) -> Result<PathBuf, DictationError> {
        let reply = Arc::new((Mutex::new(None), Condvar::new()));
        if self
            .tx
            .send(WorkerCmd::Stop {
                request,
                reply: Arc::clone(&reply),
            })
            .is_err()
        {
            return Err(DictationError::Microphone);
        }
        let guard = reply.0.lock().unwrap();
        let mut guard = reply.1.wait_while(guard, |res| res.is_none()).unwrap();
        guard.take().unwrap_or(Err(DictationError::Microphone))
    }

    pub fn discard(&self, request: Arc<DictationCaptureRequest>) {
        let _ = self.tx.send(WorkerCmd::Discard { request });
    }

    pub fn shutdown(&self) {
        let ack = Arc::new((Mutex::new(false), Condvar::new()));
        if self
            .tx
            .send(WorkerCmd::Shutdown {
                ack: Arc::clone(&ack),
            })
            .is_ok()
        {
            let guard = ack.0.lock().unwrap();
            drop(ack.1.wait_while(guard, |done| !*done));
        }
    }
}
