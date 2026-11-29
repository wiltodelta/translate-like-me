pub(crate) mod capture_engine;
pub mod capture_request;
pub mod capture_worker;
pub mod metrics;
pub mod ring_buffer;
pub mod sink_file;
pub mod wav;

use std::path::Path;

use tlm_platform::load_and_resample_16k;

use crate::models::DictationError;

pub use capture_request::{DictationCaptureRequest, MakeGraphFn, ObserveInputsFn, ResolveInputFn};
pub use capture_worker::DictationCaptureWorker;
pub use metrics::{AudioMeasurement, DictationAudioMetrics};
pub use ring_buffer::{DictationSinkStream, DictationTapRelay};
pub use sink_file::{AudioStreamFlags, DictationAudioFile};
pub use wav::Float32WavWriter;

pub struct DictationAudioGain;

impl DictationAudioGain {
    pub const MINIMUM_PEAK: f32 = 0.003;
    pub const ACTIVATION_PEAK: f32 = 0.15;
    pub const TARGET_PEAK: f32 = 0.30;
    pub const MAXIMUM_GAIN: f32 = 16.0;

    pub fn normalize(samples: &[f32], measured_peak: Option<f32>) -> (Vec<f32>, f32) {
        let peak = measured_peak.unwrap_or_else(|| samples.iter().fold(0.0f32, |acc, &v| acc.max(v.abs())));
        if !(Self::MINIMUM_PEAK..Self::ACTIVATION_PEAK).contains(&peak) {
            return (samples.to_vec(), 1.0);
        }
        let gain = (Self::TARGET_PEAK / peak).min(Self::MAXIMUM_GAIN);
        let scaled = samples.iter().map(|&v| (v * gain).clamp(-1.0, 1.0)).collect();
        (scaled, gain)
    }
}

pub struct DictationAudioLoader;

impl DictationAudioLoader {
    pub fn load(path: &Path) -> Result<Vec<f32>, DictationError> {
        load_and_resample_16k(path)
            .map(|r| r.samples)
            .map_err(|_| DictationError::Microphone)
    }
}
