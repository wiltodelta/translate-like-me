use std::cell::UnsafeCell;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicPtr, Ordering};
use std::sync::{Arc, Condvar, Mutex};

use tlm_platform::PcmStreamFormat;

use crate::audio::sink_file::{AudioStreamFlags, DictationAudioFile};

const SEGMENT_CAPACITY: usize = 8_192;
const STAGING_CAPACITY: usize = 8_192;

#[derive(Clone, Copy, Default)]
struct Segment {
    frame_offset: i64,
    frame_count: i32,
    sample_time: Option<i64>,
    valid_format: bool,
}

struct DrainControl {
    sink: Option<Arc<DictationAudioFile>>,
    ended: Option<Arc<dyn Fn(bool) + Send + Sync>>,
    reported_terminal: bool,
    shutting_down: bool,
    generation: u64,
}

/// Lock-free SPSC ring buffer bridging real-time AUHAL callbacks to the non-real-time WAV writer thread.
pub struct DictationSinkStream {
    pub format: PcmStreamFormat,
    capacity_frames: usize,
    samples: Box<[UnsafeCell<f32>]>,
    segments: Box<[UnsafeCell<Segment>]>,
    write_frame: AtomicI64,
    read_frame: AtomicI64,
    write_segment: AtomicI64,
    read_segment: AtomicI64,
    accepting: AtomicBool,
    cancelled: AtomicBool,
    stream_flags: Arc<AudioStreamFlags>,
    ctrl: Arc<(Mutex<DrainControl>, Condvar)>,
}

unsafe impl Send for DictationSinkStream {}
unsafe impl Sync for DictationSinkStream {}

impl DictationSinkStream {
    pub fn new(format: PcmStreamFormat) -> Option<Arc<Self>> {
        if format.channels == 0 || !format.sample_rate.is_finite() || format.sample_rate <= 0.0 {
            return None;
        }
        let channels = format.channels as usize;
        let capacity_frames = (STAGING_CAPACITY * 2).max((format.sample_rate * 4.0) as usize);
        let sample_count = channels.checked_mul(capacity_frames)?;
        let samples: Vec<UnsafeCell<f32>> = (0..sample_count).map(|_| UnsafeCell::new(0.0)).collect();
        let segments: Vec<UnsafeCell<Segment>> = (0..SEGMENT_CAPACITY)
            .map(|_| UnsafeCell::new(Segment::default()))
            .collect();

        let ctrl = Arc::new((
            Mutex::new(DrainControl {
                sink: None,
                ended: None,
                reported_terminal: false,
                shutting_down: false,
                generation: 0,
            }),
            Condvar::new(),
        ));

        let stream = Arc::new(Self {
            format,
            capacity_frames,
            samples: samples.into_boxed_slice(),
            segments: segments.into_boxed_slice(),
            write_frame: AtomicI64::new(0),
            read_frame: AtomicI64::new(0),
            write_segment: AtomicI64::new(0),
            read_segment: AtomicI64::new(0),
            accepting: AtomicBool::new(false),
            cancelled: AtomicBool::new(false),
            stream_flags: Arc::new(AudioStreamFlags::default()),
            ctrl: Arc::clone(&ctrl),
        });

        let worker_ref = Arc::downgrade(&stream);
        std::thread::Builder::new()
            .name("tlm-capture-sink".into())
            .spawn(move || {
                tlm_platform::clear_thread_signal_mask();
                loop {
                    let Some(s) = worker_ref.upgrade() else {
                        break;
                    };
                    s.drain_pending();
                    let guard = ctrl.0.lock().unwrap();
                    if guard.shutting_down {
                        break;
                    }
                    let has_more =
                        s.read_segment.load(Ordering::Relaxed) < s.write_segment.load(Ordering::Acquire);
                    if !has_more || s.cancelled.load(Ordering::Acquire) {
                        let _ = ctrl.1.wait_timeout(guard, std::time::Duration::from_millis(50));
                    }
                }
            })
            .ok()?;

        Some(stream)
    }

    pub fn attach(&self, sink: Arc<DictationAudioFile>, ended: Arc<dyn Fn(bool) + Send + Sync>) {
        self.accepting.store(false, Ordering::Release);
        self.cancelled.store(true, Ordering::Release);
        {
            let mut guard = self.ctrl.0.lock().unwrap();
            if let Some(ref prev) = guard.sink {
                prev.detach_stream_flags();
            }
            self.stream_flags.reset();
            self.read_segment
                .store(self.write_segment.load(Ordering::Acquire), Ordering::Release);
            self.read_frame
                .store(self.write_frame.load(Ordering::Acquire), Ordering::Release);
            sink.attach_stream_flags(Arc::clone(&self.stream_flags));
            guard.sink = Some(sink);
            guard.ended = Some(ended);
            guard.reported_terminal = false;
            guard.generation = guard.generation.wrapping_add(1);
            self.cancelled.store(false, Ordering::Release);
        }
        self.accepting.store(true, Ordering::Release);
    }

    pub fn detach(&self, flush: bool) {
        self.accepting.store(false, Ordering::Release);
        if !flush {
            self.cancelled.store(true, Ordering::Release);
        }
        if flush {
            self.drain_pending();
        }
        let mut guard = self.ctrl.0.lock().unwrap();
        if let Some(ref prev) = guard.sink {
            prev.detach_stream_flags();
        }
        self.read_segment
            .store(self.write_segment.load(Ordering::Acquire), Ordering::Release);
        self.read_frame
            .store(self.write_frame.load(Ordering::Acquire), Ordering::Release);
        guard.sink = None;
        guard.ended = None;
    }

    /// Real-time safe producer called from AUHAL callback: zero allocations, zero locks.
    pub fn enqueue(&self, sample_time: Option<i64>, channel_slices: &[&[f32]], frames: usize) {
        if !self.accepting.load(Ordering::Acquire) || frames == 0 {
            return;
        }
        let channels = self.format.channels as usize;
        let format_ok = channel_slices.len() == channels && channel_slices.iter().all(|s| s.len() >= frames);
        let next_seg = self.write_segment.load(Ordering::Relaxed);
        let consumed_seg = self.read_segment.load(Ordering::Acquire);
        if next_seg - consumed_seg >= SEGMENT_CAPACITY as i64 {
            return;
        }
        let seg_slot = (next_seg as usize) & (SEGMENT_CAPACITY - 1);
        if !format_ok {
            unsafe {
                *self.segments[seg_slot].get() = Segment {
                    valid_format: false,
                    ..Segment::default()
                };
            }
            self.write_segment.store(next_seg + 1, Ordering::Release);
            self.accepting.store(false, Ordering::Relaxed);
            self.ctrl.1.notify_one();
            return;
        }
        let next_frame = self.write_frame.load(Ordering::Relaxed);
        let consumed_frame = self.read_frame.load(Ordering::Acquire);
        if ((next_frame - consumed_frame) as usize) + frames > self.capacity_frames {
            return;
        }
        self.stream_flags.mark_delivered();
        self.copy_input(channel_slices, frames, next_frame);
        unsafe {
            *self.segments[seg_slot].get() = Segment {
                frame_offset: next_frame,
                frame_count: frames as i32,
                sample_time,
                valid_format: true,
            };
        }
        self.write_frame
            .store(next_frame + frames as i64, Ordering::Release);
        self.write_segment.store(next_seg + 1, Ordering::Release);
        self.ctrl.1.notify_one();
    }

    fn copy_input(&self, channel_slices: &[&[f32]], count: usize, frame_offset: i64) {
        let start = (frame_offset.rem_euclid(self.capacity_frames as i64)) as usize;
        let first_part = count.min(self.capacity_frames - start);
        let second_part = count - first_part;
        let mut found_signal = false;
        let check_signal = !self.stream_flags.signal.load(Ordering::Relaxed);

        for (ch, input) in channel_slices.iter().enumerate() {
            if check_signal && !found_signal && input[..count].iter().any(|&v| v != 0.0) {
                found_signal = true;
            }
            let ch_base = ch * self.capacity_frames;
            for i in 0..first_part {
                unsafe { *self.samples[ch_base + start + i].get() = input[i] };
            }
            for i in 0..second_part {
                unsafe { *self.samples[ch_base + i].get() = input[first_part + i] };
            }
        }
        if found_signal {
            self.stream_flags.mark_signal();
        }
    }

    pub fn drain_pending(&self) {
        let mut guard = self.ctrl.0.lock().unwrap();
        let Some(sink) = guard.sink.clone() else {
            return;
        };
        let channels = self.format.channels as usize;
        let mut staging: Vec<Vec<f32>> = (0..channels).map(|_| vec![0.0f32; STAGING_CAPACITY]).collect();

        let mut current_seg = self.read_segment.load(Ordering::Relaxed);
        let avail_seg = self.write_segment.load(Ordering::Acquire);
        while current_seg < avail_seg && !self.cancelled.load(Ordering::Acquire) {
            let seg_slot = (current_seg as usize) & (SEGMENT_CAPACITY - 1);
            let seg = unsafe { *self.segments[seg_slot].get() };
            if !seg.valid_format {
                current_seg += 1;
                self.read_segment.store(current_seg, Ordering::Release);
                if sink.fail_format() {
                    Self::finish_once(&mut guard, &self.accepting, false);
                }
                return;
            }
            self.write_segment_frames(&seg, &sink, &mut staging, &mut guard);
            self.read_frame
                .store(seg.frame_offset + seg.frame_count as i64, Ordering::Release);
            current_seg += 1;
            self.read_segment.store(current_seg, Ordering::Release);
        }
    }

    fn write_segment_frames(
        &self,
        seg: &Segment,
        sink: &DictationAudioFile,
        staging: &mut [Vec<f32>],
        guard: &mut DrainControl,
    ) {
        let mut remaining = seg.frame_count.max(0) as usize;
        let mut offset = seg.frame_offset;
        let mut stime = seg.sample_time;
        while remaining > 0 {
            let chunk = remaining.min(STAGING_CAPACITY);
            let start = (offset.rem_euclid(self.capacity_frames as i64)) as usize;
            let first_part = chunk.min(self.capacity_frames - start);
            let second_part = chunk - first_part;
            for (ch, ch_buf) in staging.iter_mut().enumerate() {
                let ch_base = ch * self.capacity_frames;
                for i in 0..first_part {
                    ch_buf[i] = unsafe { *self.samples[ch_base + start + i].get() };
                }
                for i in 0..second_part {
                    ch_buf[first_part + i] = unsafe { *self.samples[ch_base + i].get() };
                }
            }
            let slice_refs: Vec<&[f32]> = staging.iter().map(|v| &v[..chunk]).collect();
            let time_arg = stime.map(|t| (t, self.format.sample_rate));
            if let Some(terminal) = sink.append(self.format, &slice_refs, chunk, time_arg) {
                Self::finish_once(guard, &self.accepting, terminal);
            }
            offset += chunk as i64;
            if let Some(t) = stime {
                stime = Some(t + chunk as i64);
            }
            remaining -= chunk;
        }
    }

    fn finish_once(guard: &mut DrainControl, accepting: &AtomicBool, success: bool) {
        if guard.reported_terminal {
            return;
        }
        guard.reported_terminal = true;
        accepting.store(false, Ordering::Relaxed);
        if let Some(ref cb) = guard.ended {
            let cb_clone = Arc::clone(cb);
            cb_clone(success);
        }
    }
}

impl Drop for DictationSinkStream {
    fn drop(&mut self) {
        self.ctrl.0.lock().unwrap().shutting_down = true;
        self.ctrl.1.notify_all();
    }
}

type RelayState = (Option<Arc<DictationSinkStream>>, Vec<Arc<DictationSinkStream>>);

pub struct DictationTapRelay {
    state: Mutex<RelayState>,
    active_ptr: AtomicPtr<DictationSinkStream>,
}

impl Default for DictationTapRelay {
    fn default() -> Self {
        Self::new()
    }
}

impl DictationTapRelay {
    pub const fn new() -> Self {
        Self {
            state: Mutex::new((None, Vec::new())),
            active_ptr: AtomicPtr::new(std::ptr::null_mut()),
        }
    }

    pub fn prepare(&self, format: PcmStreamFormat) -> Option<Arc<DictationSinkStream>> {
        {
            let guard = self.state.lock().unwrap();
            if let Some(ref active) = guard.0
                && active.format == format
            {
                return Some(Arc::clone(active));
            }
        }
        let created = DictationSinkStream::new(format)?;
        let mut guard = self.state.lock().unwrap();
        if let Some(ref active) = guard.0 {
            if active.format == created.format {
                return Some(Arc::clone(active));
            }
            let old = guard.0.take().unwrap();
            guard.1.push(old);
        }
        let raw = Arc::as_ptr(&created).cast_mut();
        guard.0 = Some(Arc::clone(&created));
        self.active_ptr.store(raw, Ordering::Release);
        Some(created)
    }

    pub fn attach(&self, sink: Arc<DictationAudioFile>, ended: Arc<dyn Fn(bool) + Send + Sync>) {
        if let Some(stream) = self.prepare(sink.format) {
            stream.attach(sink, ended);
        }
    }

    pub fn detach(&self, flush: bool) {
        let active = self.state.lock().unwrap().0.clone();
        if let Some(s) = active {
            s.detach(flush);
        }
    }

    pub fn receive(&self, sample_time: Option<i64>, channel_slices: &[&[f32]], frames: usize) {
        let raw = self.active_ptr.load(Ordering::Acquire);
        if raw.is_null() {
            return;
        }
        // SAFETY: `state` retains every allocated `Arc<DictationSinkStream>` in `0` or `1`
        // for the entire lifetime of `DictationTapRelay`.
        let stream = unsafe { &*raw };
        stream.enqueue(sample_time, channel_slices, frames);
    }
}
