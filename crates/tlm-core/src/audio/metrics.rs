use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AudioMeasurement {
    pub level: f64,
    pub energy: f64,
    pub has_signal: bool,
    pub valid: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DictationAudioMetrics {
    pub rate: f64,
    pub frames: i64,
    #[serde(rename = "invalidSamples")]
    pub invalid_samples: usize,
    #[serde(rename = "missingFrames")]
    pub missing_frames: i64,
    #[serde(rename = "overlappingFrames")]
    pub overlapping_frames: i64,
    #[serde(rename = "untimedBuffers")]
    pub untimed_buffers: usize,
    #[serde(rename = "invalidTimestamps")]
    pub invalid_timestamps: usize,
    expected_time: Option<i64>,
    energy: Vec<f64>,
    peaks: Vec<f64>,
    zeros: usize,
    clipped: usize,
}

impl DictationAudioMetrics {
    pub fn new(rate: f64, channels: usize) -> Self {
        Self {
            rate,
            frames: 0,
            invalid_samples: 0,
            missing_frames: 0,
            overlapping_frames: 0,
            untimed_buffers: 0,
            invalid_timestamps: 0,
            expected_time: None,
            energy: vec![0.0; channels],
            peaks: vec![0.0; channels],
            zeros: 0,
            clipped: 0,
        }
    }

    pub fn observe(
        &mut self,
        channel_slices: &[&[f32]],
        frame_len: usize,
        sample_time: Option<(i64, f64)>,
    ) -> AudioMeasurement {
        if channel_slices.len() != self.energy.len() || channel_slices.iter().any(|s| s.len() < frame_len) {
            return AudioMeasurement {
                level: 0.0,
                energy: 0.0,
                has_signal: false,
                valid: false,
            };
        }
        let old_invalid = self.invalid_samples;
        let mut buffer_energy = 0.0f64;
        for (ch, samples) in channel_slices.iter().enumerate() {
            buffer_energy += self.observe_channel(&samples[..frame_len], ch);
        }
        self.frames = self.frames.saturating_add(frame_len as i64);
        self.observe_time(sample_time, frame_len as i64);
        let level = Self::normalized_level(buffer_energy, frame_len * self.energy.len());
        AudioMeasurement {
            level,
            energy: buffer_energy,
            has_signal: buffer_energy > 0.0,
            valid: self.invalid_samples == old_invalid,
        }
    }

    pub fn decibels(energy: f64, samples: usize, floor: f64) -> f64 {
        let mean = energy / (samples.max(1) as f64);
        floor.max(10.0 * mean.max(1e-12).log10())
    }

    pub fn normalized_level(energy: f64, samples: usize) -> f64 {
        ((Self::decibels(energy, samples, -60.0) + 60.0) / 60.0).clamp(0.0, 1.0)
    }

    fn observe_channel(&mut self, samples: &[f32], channel: usize) -> f64 {
        let mut sum = 0.0f64;
        for &val in samples {
            if !val.is_finite() {
                self.invalid_samples += 1;
                continue;
            }
            let sample = val as f64;
            sum += sample * sample;
            let abs_s = sample.abs();
            if abs_s > self.peaks[channel] {
                self.peaks[channel] = abs_s;
            }
            if sample == 0.0 {
                self.zeros += 1;
            }
            if abs_s >= 1.0 {
                self.clipped += 1;
            }
        }
        self.energy[channel] += sum;
        sum
    }

    fn observe_time(&mut self, sample_time: Option<(i64, f64)>, frames: i64) {
        let Some((stime, srate)) = sample_time else {
            self.untimed_buffers += 1;
            self.expected_time = None;
            return;
        };
        let Some(next) = stime.checked_add(frames) else {
            self.invalid_timestamps += 1;
            self.expected_time = None;
            return;
        };
        if srate != self.rate {
            self.invalid_timestamps += 1;
            self.expected_time = None;
            return;
        }
        if let Some(exp) = self.expected_time {
            match stime.checked_sub(exp) {
                None | Some(i64::MIN) => {
                    self.invalid_timestamps += 1;
                }
                Some(delta) if delta > 0 => {
                    self.missing_frames = self.missing_frames.saturating_add(delta);
                }
                Some(delta) if delta < 0 => {
                    self.overlapping_frames = self.overlapping_frames.saturating_add(-delta);
                }
                Some(_) => {}
            }
        }
        self.expected_time = Some(next);
    }

    pub fn summary(&self) -> String {
        let denom = self.frames.max(1) as f64;
        let rms = self
            .energy
            .iter()
            .map(|e| format!("{:.6}", (e / denom).sqrt()))
            .collect::<Vec<_>>()
            .join(",");
        let peak = self
            .peaks
            .iter()
            .map(|p| format!("{p:.6}"))
            .collect::<Vec<_>>()
            .join(",");
        format!(
            "rate={} channels={} frames={} rms=[{rms}] peak=[{peak}] zeros={} clipped={} invalid={} gaps={} overlaps={} untimed={} badTimes={}",
            self.rate,
            self.energy.len(),
            self.frames,
            self.zeros,
            self.clipped,
            self.invalid_samples,
            self.missing_frames,
            self.overlapping_frames,
            self.untimed_buffers,
            self.invalid_timestamps
        )
    }

    pub fn peak(&self) -> f32 {
        self.peaks.iter().copied().fold(0.0f64, f64::max) as f32
    }

    pub fn has_signal_above(&self, threshold: f32) -> bool {
        self.frames > 0 && self.peaks.iter().any(|&p| p > (threshold as f64))
    }

    pub fn normalized(samples: &[f32]) -> Self {
        let mut m = Self::new(16_000.0, 1);
        let _ = m.observe_channel(samples, 0);
        m.frames = samples.len() as i64;
        m
    }
}
