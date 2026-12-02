use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use tlm_platform::{
    AudioInputRoute, AudioInputWatching, DictationInputBoosting, DictationMuting, InputAudioGraph, Logger,
    PcmStreamFormat, spawn_thread,
};

use crate::audio::capture_request::{DictationCaptureRequest, MakeGraphFn, ResolveInputFn};
use crate::audio::capture_worker::WorkerCmd;
use crate::audio::ring_buffer::DictationTapRelay;
use crate::audio::sink_file::DictationAudioFile;
use crate::models::DictationError;

pub(crate) struct WorkerInner {
    tx: Sender<WorkerCmd>,
    pending_input_check: Arc<AtomicBool>,
    relay: Option<Arc<DictationTapRelay>>,
    make_graph: MakeGraphFn,
    first_buffer_limit: Duration,
    resolve_input: ResolveInputFn,
    input_observer: Option<Box<dyn AudioInputWatching>>,
    mute: Box<dyn DictationMuting>,
    input_boost: Box<dyn DictationInputBoosting>,
    engine: Option<Box<dyn InputAudioGraph>>,
    format: Option<PcmStreamFormat>,
    input_route: Option<AudioInputRoute>,
    generation: usize,
    keeps_prepared: bool,
    capture: Option<Arc<DictationAudioFile>>,
    current: Option<Arc<DictationCaptureRequest>>,
    preferred_input: Option<String>,
    capture_ended: Option<Arc<dyn Fn(bool) + Send + Sync>>,
    startup_restarts: usize,
    stopped_for_release: bool,
}

impl WorkerInner {
    pub(crate) fn new(
        tx: Sender<WorkerCmd>,
        pending_input_check: Arc<AtomicBool>,
        make_graph: MakeGraphFn,
        first_buffer_limit: Duration,
        resolve_input: ResolveInputFn,
        mut mute: Box<dyn DictationMuting>,
        mut input_boost: Box<dyn DictationInputBoosting>,
    ) -> Self {
        mute.recover_interrupted();
        input_boost.recover_interrupted();
        Self {
            tx,
            pending_input_check,
            relay: None,
            make_graph,
            first_buffer_limit,
            resolve_input,
            input_observer: None,
            mute,
            input_boost,
            engine: None,
            format: None,
            input_route: None,
            generation: 0,
            keeps_prepared: false,
            capture: None,
            current: None,
            preferred_input: None,
            capture_ended: None,
            startup_restarts: 0,
            stopped_for_release: false,
        }
    }

    pub(crate) fn sender(&self) -> Sender<WorkerCmd> {
        self.tx.clone()
    }

    pub(crate) fn set_observer(&mut self, obs: Box<dyn AudioInputWatching>) {
        self.input_observer = Some(obs);
    }

    pub(crate) fn handle(&mut self, cmd: WorkerCmd) -> bool {
        match cmd {
            WorkerCmd::UseInput(uid) => self.preferred_input = uid,
            WorkerCmd::Prepare { rebuild } => {
                self.keeps_prepared = true;
                if self.capture.is_none() {
                    if rebuild {
                        self.tear_down();
                    }
                    self.prepare_idle();
                }
            }
            WorkerCmd::Release => {
                self.keeps_prepared = false;
                if self.capture.is_none() {
                    self.tear_down();
                }
            }
            WorkerCmd::Start { request, ended } => {
                self.current = Some(Arc::clone(&request));
                self.capture_ended = Some(ended);
                self.startup_restarts = 0;
                self.stopped_for_release = false;
                self.begin(request);
            }
            WorkerCmd::Stop { request, reply } => {
                let res = self.stop_active(&request);
                self.settle();
                *reply.0.lock().unwrap() = Some(res);
                reply.1.notify_all();
            }
            WorkerCmd::Discard { request } => {
                if self.current.as_ref().is_some_and(|c| c.id == request.id) {
                    self.discard_current();
                    self.settle();
                } else {
                    let _ = std::fs::remove_file(&request.url);
                }
            }
            WorkerCmd::InputDevicesChanged => {
                self.pending_input_check.store(false, Ordering::Release);
                if self.engine.is_none() {
                    if self.keeps_prepared && self.capture.is_none() {
                        self.prepare_idle();
                    }
                } else if self.is_stale() {
                    self.configuration_changed(self.generation, true);
                }
            }
            WorkerCmd::ConfigChanged {
                generation,
                known_stale,
            } => {
                self.configuration_changed(generation, known_stale);
            }
            WorkerCmd::CheckFirstBuffer {
                generation,
                request_id,
            } => {
                if generation == self.generation
                    && let Some(ref cur) = self.current
                    && cur.id == request_id
                    && cur.is_active()
                    && let Some(ref cap) = self.capture
                    && self.engine.as_ref().is_some_and(|e| e.is_running())
                    && !cap.is_delivering_audio()
                {
                    let req = Arc::clone(cur);
                    self.fail_running(req, "no audio buffer within the startup limit");
                }
            }
            WorkerCmd::Shutdown { ack } => {
                self.keeps_prepared = false;
                if let Some(mut obs) = self.input_observer.take() {
                    obs.stop();
                }
                self.discard_current();
                self.tear_down();
                *ack.0.lock().unwrap() = true;
                ack.1.notify_all();
                return false;
            }
        }
        true
    }

    fn begin(&mut self, request: Arc<DictationCaptureRequest>) {
        let Some(ended) = self.capture_ended.clone() else {
            return;
        };
        if !request.is_active() {
            self.start_failed(&request, DictationError::Cancelled, &ended);
            return;
        }
        if let Err(err) = self.start_engine(&request, &ended) {
            if err != DictationError::Cancelled
                && self.restarts_startup(Arc::clone(&request), &format!("a failed start: {err:?}"))
            {
                return;
            }
            self.start_failed(&request, err, &ended);
        }
    }

    fn restarts_startup(&mut self, request: Arc<DictationCaptureRequest>, cause: &str) -> bool {
        self.stop_capture(false);
        self.tear_down();
        if let Some(ref cap) = self.capture {
            let _ = cap.finish();
        }
        let had_signal = self.capture.as_ref().is_some_and(|c| c.has_signal());
        if !request.is_active() || had_signal || self.startup_restarts >= 2 {
            return false;
        }
        self.startup_restarts += 1;
        Logger::new("dictation").notice(&format!("Dictation rebuilding input after {cause}"));
        self.capture = None;
        self.begin(request);
        true
    }

    fn fail_running(&mut self, request: Arc<DictationCaptureRequest>, cause: &str) {
        if self.restarts_startup(Arc::clone(&request), cause) {
            return;
        }
        Logger::new("dictation").error(&format!("Dictation capture failed after {cause}"));
        request.fail(DictationError::Microphone);
        let ended = self.capture_ended.clone();
        self.discard_current();
        if let Some(ended) = ended {
            ended(false);
        }
    }

    fn start_failed(
        &mut self,
        request: &DictationCaptureRequest,
        err: DictationError,
        ended: &Arc<dyn Fn(bool) + Send + Sync>,
    ) {
        request.fail(err);
        if err != DictationError::Cancelled {
            Logger::new("dictation").error(&format!("Microphone startup failed: {err:?}"));
        }
        self.discard_current();
        if request.is_active() {
            ended(false);
        }
        self.tear_down();
        self.settle();
    }

    fn start_engine(
        &mut self,
        request: &Arc<DictationCaptureRequest>,
        ended: &Arc<dyn Fn(bool) + Send + Sync>,
    ) -> Result<(), DictationError> {
        let started = Instant::now();
        if self.is_stale() {
            self.tear_down();
        }
        let format = self.ensure_prepared()?;
        let capture = DictationAudioFile::create(&request.url, format, 300.0)?;
        self.capture = Some(Arc::clone(&capture));
        request.publish(Arc::clone(&capture));
        if let Some(ref relay) = self.relay {
            relay.attach(Arc::clone(&capture), Arc::clone(ended));
        }
        self.mute.engage();
        if let Some(ref route) = self.input_route {
            self.input_boost.engage(route);
        }
        if !request.is_active() {
            return Err(DictationError::Cancelled);
        }
        self.engine
            .as_mut()
            .ok_or(DictationError::Microphone)?
            .start()
            .map_err(|_| DictationError::Microphone)?;

        if request.is_active() {
            let generation = self.generation;
            let request_id = request.id;
            let limit = self.first_buffer_limit;
            let tx_timer = self.tx.clone();
            spawn_thread(move || {
                std::thread::sleep(limit);
                let _ = tx_timer.send(WorkerCmd::CheckFirstBuffer {
                    generation,
                    request_id,
                });
            });
        }

        if !request.is_active() && self.engine.as_ref().is_some_and(|e| e.is_running()) {
            self.stopped_for_release = true;
            self.stop_capture(true);
        }
        let ms = started.elapsed().as_secs_f64() * 1000.0;
        Logger::new("dictation").notice(&format!("Dictation microphone started in {ms:.2} ms"));
        Ok(())
    }

    fn stop_active(&mut self, request: &DictationCaptureRequest) -> Result<PathBuf, DictationError> {
        let is_current = self.current.as_ref().is_some_and(|c| c.id == request.id);
        if let Some(err) = request.failure() {
            if is_current {
                self.discard_current();
            }
            return Err(err);
        }
        let Some(capture) = (if is_current { self.capture.clone() } else { None }) else {
            return Err(DictationError::Microphone);
        };
        let running = self.engine.as_ref().is_some_and(|e| e.is_running());
        if (!running && !self.stopped_for_release) || self.is_stale() {
            request.fail(DictationError::Microphone);
            self.discard_current();
            return Err(DictationError::Microphone);
        }
        self.stop_capture(true);
        self.capture = None;
        self.current = None;
        self.capture_ended = None;
        capture.finish()?;
        Ok(request.url.clone())
    }

    fn discard_current(&mut self) {
        self.stop_capture(false);
        if let Some(cap) = self.capture.take() {
            let _ = cap.finish();
        }
        if let Some(cur) = self.current.take() {
            let _ = std::fs::remove_file(&cur.url);
        }
        self.capture_ended = None;
    }

    fn stop_capture(&mut self, flush: bool) {
        if let Some(ref mut eng) = self.engine
            && eng.is_running()
        {
            eng.stop();
        }
        if let Some(ref relay) = self.relay {
            relay.detach(flush);
        }
        self.mute.release();
        self.input_boost.release();
    }

    fn settle(&mut self) {
        if self.keeps_prepared {
            self.prepare_idle();
        } else {
            self.tear_down();
        }
    }

    fn prepare_idle(&mut self) {
        if !self.keeps_prepared || self.capture.is_some() {
            return;
        }
        self.mute.recover_interrupted();
        self.input_boost.recover_interrupted();
        let res = self.ensure_prepared().and_then(|_| {
            self.engine
                .as_mut()
                .ok_or(DictationError::Microphone)?
                .prepare()
                .map_err(|_| DictationError::Microphone)
        });
        if let Err(err) = res {
            Logger::new("dictation").error(&format!("Microphone preparation failed: {err:?}"));
            self.tear_down();
        }
    }

    fn ensure_prepared(&mut self) -> Result<PcmStreamFormat, DictationError> {
        if let (Some(_), Some(fmt)) = (&self.engine, self.format) {
            return Ok(fmt);
        }
        let route =
            (self.resolve_input)(self.preferred_input.as_deref()).ok_or(DictationError::Microphone)?;
        self.generation += 1;
        let generation = self.generation;
        let relay = Arc::new(DictationTapRelay::new());
        let tx_cfg = self.tx.clone();
        let mut engine = (self.make_graph)(
            route.device,
            Arc::clone(&relay),
            Box::new(move || {
                let _ = tx_cfg.send(WorkerCmd::ConfigChanged {
                    generation,
                    known_stale: false,
                });
            }),
        )
        .map_err(|_| DictationError::Microphone)?;
        let Some(format) = engine.format() else {
            engine.shutdown();
            return Err(DictationError::Microphone);
        };
        relay.prepare(format);
        let selection = self.selection_label(&route);
        Logger::new("dictation").notice(&format!(
            "Dictation input prepared: transport={} selection={selection} rate={} channels={}",
            route.transport.as_str(),
            format.sample_rate,
            format.channels
        ));
        let mut built = route.clone();
        if let Some(current) = (self.resolve_input)(self.preferred_input.as_deref())
            && current.uid == route.uid
        {
            built = current;
        }
        if let Some(ref mut obs) = self.input_observer {
            obs.watch(Some(&built));
        }
        self.relay = Some(relay);
        self.engine = Some(engine);
        self.format = Some(format);
        self.input_route = Some(built);
        Ok(format)
    }

    fn selection_label(&self, route: &AudioInputRoute) -> &'static str {
        if self.preferred_input.as_deref() == Some(route.uid.as_str()) {
            "chosen"
        } else if !route.follows_system {
            if self.preferred_input.is_none() {
                "automatic-bypass"
            } else {
                "fallback-bypass"
            }
        } else if self.preferred_input.is_none() {
            "system"
        } else {
            "fallback"
        }
    }

    fn configuration_changed(&mut self, generation: usize, known_stale: bool) {
        if generation != self.generation || self.engine.is_none() {
            return;
        }
        if let Some(cur) = self.current.clone()
            && self.capture.is_some()
        {
            let running = self.engine.as_ref().is_some_and(|e| e.is_running());
            if !running || known_stale || self.is_stale() {
                self.fail_running(cur, "an input configuration change");
            }
        } else {
            self.tear_down();
            self.settle();
        }
    }

    fn is_stale(&self) -> bool {
        let (Some(eng), Some(fmt)) = (&self.engine, self.format) else {
            return false;
        };
        let now_hw = (self.resolve_input)(self.preferred_input.as_deref()).map(|r| r.hardware_identity());
        let saved_hw = self.input_route.as_ref().map(|r| r.hardware_identity());
        now_hw != saved_hw || eng.format() != Some(fmt)
    }

    fn tear_down(&mut self) {
        self.generation += 1;
        if let Some(ref relay) = self.relay {
            relay.detach(false);
        }
        if let Some(ref mut obs) = self.input_observer {
            obs.watch(None);
        }
        if let Some(mut eng) = self.engine.take() {
            eng.shutdown();
        }
        self.format = None;
        self.input_route = None;
        self.relay = None;
    }
}
