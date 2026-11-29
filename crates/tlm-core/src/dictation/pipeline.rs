use serde::{Deserialize, Serialize};
use tlm_platform::Logger;

use crate::audio::{DictationAudioGain, DictationAudioMetrics};
use crate::dictation::context::DictationTextSpacing;
use crate::dictation::language_pref::DictationLanguagePreference;
use crate::dictation::qwen_decoding::DictationQwenDecoding;
use crate::dictation::vocabulary::DictationVocabulary;
use crate::models::DictationError;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpeechSpan {
    pub start: usize,
    pub end: usize,
    pub active_samples: usize,
}

#[derive(Debug, Clone)]
pub struct NormalizedSpeechInput {
    pub samples: Vec<f32>,
    pub gain: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreparedSpeechAudio {
    pub samples: Vec<f32>,
    pub is_short_utterance: bool,
}

pub struct DictationPipeline;

impl DictationPipeline {
    /// Validates loaded 16 kHz audio, skips silent clips (`None`), and applies bounded quiet-mic gain.
    pub fn validate_and_normalize(
        raw_samples: &[f32],
    ) -> Result<Option<NormalizedSpeechInput>, DictationError> {
        let log = Logger::new("dictation");
        let metrics = DictationAudioMetrics::normalized(raw_samples);
        log.notice(&format!("Dictation normalized audio: {}", metrics.summary()));
        if metrics.invalid_samples != 0 {
            return Err(DictationError::Microphone);
        }
        let has_signal = metrics.has_signal_above(0.000_01);
        log.notice(&format!(
            "Dictation audio loaded: samples {}, signal {has_signal}",
            raw_samples.len()
        ));
        if !has_signal {
            log.notice("Dictation decoding skipped: silent or empty audio");
            return Ok(None);
        }
        let (samples, gain) = DictationAudioGain::normalize(raw_samples, Some(metrics.peak()));
        if gain > 1.0 {
            log.notice(&format!("Dictation quiet audio normalized: gain={gain:.2}"));
        }
        Ok(Some(NormalizedSpeechInput { samples, gain }))
    }

    /// Trims and pads VAD-accepted audio for the target ASR runtime.
    pub fn trim_and_pad_speech(samples: &[f32], span: SpeechSpan, is_qwen: bool) -> PreparedSpeechAudio {
        let is_short_utterance = span.active_samples <= DictationLanguagePreference::SHORT_SPEECH_SAMPLES;
        let end = span.end.min(samples.len());
        let start = span.start.min(end);
        let bounds_len = end - start;
        let mut out = if is_qwen || samples.len().saturating_sub(bounds_len) >= 16_000 {
            samples[start..end].to_vec()
        } else {
            samples.to_vec()
        };
        if out.len() < 16_000 {
            out.resize(16_000, 0.0);
        }
        if !is_qwen {
            out.resize(out.len() + 8_000, 0.0);
        }
        PreparedSpeechAudio {
            samples: out,
            is_short_utterance,
        }
    }

    pub fn clean_transcript(source: &str) -> String {
        let mut text = source.trim().to_string();
        let silence = "[BLANK_AUDIO]";
        while let Some(stripped) = text.strip_suffix(silence) {
            text = stripped.trim().to_string();
        }
        if DictationQwenDecoding::has_alphanumeric(&text) {
            text
        } else {
            String::new()
        }
    }

    pub fn clean_whisper_chunks(chunks: &[String]) -> String {
        Self::clean_transcript(&DictationTextSpacing::join_chunks(chunks))
    }

    pub fn finalize_transcript(raw: &str, vocabulary: &DictationVocabulary) -> String {
        let cleaned = Self::clean_transcript(raw);
        if cleaned.is_empty() {
            String::new()
        } else {
            vocabulary.apply_replacements(&cleaned).trim().to_string()
        }
    }
}
