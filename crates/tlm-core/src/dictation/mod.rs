pub mod context;
pub mod fuzzy;
pub(crate) mod fuzzy_tokenizer;
pub mod insertion;
pub mod language_pref;
pub mod phonetics;
pub mod pipeline;
pub mod qwen_decoding;
pub mod session;
pub mod vocabulary;

pub use context::{
    DictationContext, DictationDestinationSnapshot, DictationInsertionContext, DictationInsertionTarget,
    DictationTextSpacing, TextCaretSlices,
};
pub use fuzzy::{DictationVocabularyFuzzy, VocabularyFuzzyTerm};
pub use insertion::DictationInsertion;
pub use language_pref::{DictationLanguagePreference, DictationLanguagePrefix};
pub use phonetics::{VocabularyPhonetics, VocabularyScript};
pub use pipeline::{DictationPipeline, NormalizedSpeechInput, PreparedSpeechAudio, SpeechSpan};
pub use qwen_decoding::{DictationQwenDecoding, QwenDecodeFailure, QwenHeaderOutcome, QwenShortCandidate};
pub use session::{DictationPhase, DictationReleaseAction, DictationSession};
pub use vocabulary::{DictationVocabulary, Replacement, case_key, contains_turkic_dot, turkic_lowercase};
