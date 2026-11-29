use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use tlm_platform::{Logger, PcmStreamFormat};

use crate::audio::metrics::DictationAudioMetrics;
use crate::audio::wav::Float32WavWriter;
use crate::models::DictationError;

#[derive(Default)]
pub struct AudioStreamFlags {
    pub heard: AtomicBool,
    pub signal: AtomicBool,
    pub listening: AtomicBool,
}

impl AudioStreamFlags {
    pub fn reset(&self) {
        self.heard.store(false, Ordering::Relaxed);
        self.signal.store(false, Ordering::Relaxed);
        self.listening.store(false, Ordering::Relaxed);
    }

    pub fn mark_delivered(&self) {
        self.heard.store(true, Ordering::Relaxed);
    }

    pub fn mark_signal(&self) {
        self.signal.store(true, Ordering::Relaxed);
        self.heard.store(true, Ordering::Relaxed);
        self.listening.store(true, Ordering::Relaxed);
    }
}

struct SinkState {
    writer: Option<Float32WavWriter>,
    stream_flags: Option<Arc<AudioStreamFlags>>,
    frames: i64,
    meter: f64,
    floor: f64,
    peak: f64,
    quiet_frames: i64,
    pending_track_energy: f64,
    pending_track_frames: i64,
    ended: bool,
    failure: Option<DictationError>,
    metrics: DictationAudioMetrics,
}

pub struct DictationAudioFile {
    pub format: PcmStreamFormat,
    pub flags: Arc<AudioStreamFlags>,
    frame_limit: i64,
    track_window_frames: i64,
    state: Mutex<SinkState>,
}

impl DictationAudioFile {
    const MIN_DB: f64 = -84.0;
    const MARGIN_DB: f64 = 9.0;
    const CONTRAST_DB: f64 = 15.0;
    const MAX_FLOOR_DB: f64 = -39.0;

    pub fn create(
        path: &Path,
        format: PcmStreamFormat,
        max_duration_secs: f64,
    ) -> Result<Arc<Self>, DictationError> {
        if !format.sample_rate.is_finite()
            || format.sample_rate <= 0.0
            || format.channels == 0
            || max_duration_secs <= 0.0
        {
            return Err(DictationError::Microphone);
        }
        let writer = Float32WavWriter::create(path, format).map_err(|_| DictationError::Microphone)?;
        let frame_limit = (format.sample_rate * max_duration_secs) as i64;
        let track_window_frames = ((format.sample_rate * 0.1).round() as i64).max(1);
        Ok(Arc::new(Self {
            format,
            flags: Arc::new(AudioStreamFlags::default()),
            frame_limit,
            track_window_frames,
            state: Mutex::new(SinkState {
                writer: Some(writer),
                stream_flags: None,
                frames: 0,
                meter: 0.0,
                floor: f64::INFINITY,
                peak: Self::MIN_DB,
                quiet_frames: 0,
                pending_track_energy: 0.0,
                pending_track_frames: 0,
                ended: false,
                failure: None,
                metrics: DictationAudioMetrics::new(format.sample_rate, format.channels as usize),
            }),
        }))
    }

    pub fn level(&self) -> f64 {
        self.state.lock().unwrap().meter
    }

    pub fn diagnostics(&self) -> DictationAudioMetrics {
        self.state.lock().unwrap().metrics.clone()
    }

    fn check_flag(&self, get: fn(&AudioStreamFlags) -> &AtomicBool) -> bool {
        get(&self.flags).load(Ordering::Relaxed)
            || self
                .state
                .lock()
                .unwrap()
                .stream_flags
                .as_ref()
                .is_some_and(|f| get(f).load(Ordering::Relaxed))
    }

    pub fn is_delivering_audio(&self) -> bool {
        self.check_flag(|f| &f.heard)
    }

    pub fn has_signal(&self) -> bool {
        self.check_flag(|f| &f.signal)
    }

    pub fn is_listening(&self) -> bool {
        self.check_flag(|f| &f.listening)
    }

    pub fn attach_stream_flags(&self, active: Arc<AudioStreamFlags>) {
        self.state.lock().unwrap().stream_flags = Some(active);
    }

    pub fn detach_stream_flags(&self) {
        let mut st = self.state.lock().unwrap();
        if let Some(ref sf) = st.stream_flags {
            if sf.heard.load(Ordering::Relaxed) {
                self.flags.mark_delivered();
            }
            if sf.signal.load(Ordering::Relaxed) {
                self.flags.mark_signal();
            }
            if sf.listening.load(Ordering::Relaxed) {
                self.flags.listening.store(true, Ordering::Relaxed);
            }
        }
        st.stream_flags = None;
    }

    fn fail_microphone(st: &mut SinkState) -> Option<bool> {
        st.failure = Some(DictationError::Microphone);
        st.ended = true;
        Some(false)
    }

    pub fn fail_format(&self) -> bool {
        let mut st = self.state.lock().unwrap();
        if st.ended {
            return false;
        }
        Self::fail_microphone(&mut st);
        true
    }

    /// Appends non-interleaved channel frames. Returns `None` to continue, `Some(true)` on
    /// clean frame-limit completion, or `Some(false)` on terminal failure.
    pub fn append(
        &self,
        buf_format: PcmStreamFormat,
        channel_slices: &[&[f32]],
        frames: usize,
        sample_time: Option<(i64, f64)>,
    ) -> Option<bool> {
        let mut st = self.state.lock().unwrap();
        if st.ended || st.writer.is_none() {
            return None;
        }
        if buf_format != self.format || channel_slices.len() != self.format.channels as usize {
            return Self::fail_microphone(&mut st);
        }
        let remaining = (self.frame_limit - st.frames).max(0) as usize;
        let to_write = frames.min(remaining);
        if to_write == 0 {
            return None;
        }
        let trimmed: Vec<&[f32]> = channel_slices.iter().map(|s| &s[..to_write]).collect();
        let meas = st.metrics.observe(&trimmed, to_write, sample_time);
        if !meas.valid {
            return Self::fail_microphone(&mut st);
        }
        if st
            .writer
            .as_mut()
            .unwrap()
            .append_non_interleaved(&trimmed, to_write)
            .is_err()
        {
            return Self::fail_microphone(&mut st);
        }
        let count = to_write as i64;
        st.frames += count;
        self.flags.mark_delivered();
        if meas.has_signal {
            self.flags.mark_signal();
        } else if st.frames >= (self.format.sample_rate as i64) {
            self.flags.listening.store(true, Ordering::Relaxed);
        }
        st.meter = meas.level;
        self.record_track_window(&mut st, meas.energy, count);
        if st.frames >= self.frame_limit {
            st.ended = true;
            return Some(true);
        }
        None
    }

    fn record_track_window(&self, st: &mut SinkState, energy: f64, count: i64) {
        st.pending_track_energy += energy;
        st.pending_track_frames += count;
        if st.pending_track_frames < self.track_window_frames {
            return;
        }
        let has_sig = st.pending_track_energy > 0.0;
        let db = DictationAudioMetrics::decibels(
            st.pending_track_energy,
            (st.pending_track_frames as usize) * (self.format.channels as usize),
            Self::MIN_DB,
        );
        Self::track_window(st, db, st.pending_track_frames, has_sig);
        st.pending_track_energy = 0.0;
        st.pending_track_frames = 0;
    }

    fn track_window(st: &mut SinkState, db: f64, count: i64, has_signal: bool) {
        if !has_signal && st.peak <= Self::MIN_DB {
            return;
        }
        st.peak = st.peak.max(db);
        if st.frames > count
            && db <= Self::MAX_FLOOR_DB
            && db < st.floor
            && (has_signal || !st.floor.is_finite())
        {
            st.floor = db;
            st.quiet_frames = count;
        } else if db > st.floor + Self::MARGIN_DB {
            st.quiet_frames = 0;
        } else {
            st.quiet_frames += count;
        }
    }

    pub fn trailing_quiet(&self) -> f64 {
        let st = self.state.lock().unwrap();
        if st.floor <= Self::MAX_FLOOR_DB && (st.peak - st.floor) >= Self::CONTRAST_DB {
            (st.quiet_frames as f64) / self.format.sample_rate
        } else {
            0.0
        }
    }

    pub fn finish(&self) -> Result<(), DictationError> {
        let mut st = self.state.lock().unwrap();
        st.ended = true;
        if let Some(writer) = st.writer.take() {
            Logger::new("dictation").notice(&format!(
                "Dictation native audio: writtenFrames={} {}",
                st.frames,
                st.metrics.summary()
            ));
            if writer.finalize().is_err() && st.failure.is_none() {
                st.failure = Some(DictationError::Microphone);
            }
        }
        if let Some(err) = st.failure {
            Err(err)
        } else {
            Ok(())
        }
    }
}
