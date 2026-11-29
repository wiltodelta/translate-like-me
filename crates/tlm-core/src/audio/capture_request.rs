use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use tlm_platform::{AudioInputRoute, AudioInputWatching, InputAudioGraph};
use uuid::Uuid;

use crate::audio::ring_buffer::DictationTapRelay;
use crate::audio::sink_file::DictationAudioFile;
use crate::models::DictationError;

pub struct DictationCaptureRequest {
    pub id: Uuid,
    pub url: PathBuf,
    state: Mutex<(bool, Option<Arc<DictationAudioFile>>, Option<DictationError>)>,
}

impl Default for DictationCaptureRequest {
    fn default() -> Self {
        Self::new()
    }
}

impl DictationCaptureRequest {
    pub fn new() -> Self {
        let id = Uuid::new_v4();
        let url = std::env::temp_dir().join(format!("tlm-dictation-{id}.wav"));
        Self {
            id,
            url,
            state: Mutex::new((true, None, None)),
        }
    }

    pub fn sink(&self) -> Option<Arc<DictationAudioFile>> {
        self.state.lock().unwrap().1.clone()
    }

    pub fn failure(&self) -> Option<DictationError> {
        self.state.lock().unwrap().2
    }

    pub fn is_active(&self) -> bool {
        self.state.lock().unwrap().0
    }

    pub fn publish(&self, sink: Arc<DictationAudioFile>) {
        self.state.lock().unwrap().1 = Some(sink);
    }

    pub fn fail(&self, err: DictationError) {
        self.state.lock().unwrap().2 = Some(err);
    }

    pub fn end(&self) {
        self.state.lock().unwrap().0 = false;
    }
}

pub type MakeGraphFn = Box<
    dyn Fn(
            u32,
            Arc<DictationTapRelay>,
            Box<dyn Fn() + Send + Sync>,
        ) -> Result<Box<dyn InputAudioGraph>, String>
        + Send
        + Sync,
>;
pub type ResolveInputFn = Box<dyn Fn(Option<&str>) -> Option<AudioInputRoute> + Send + Sync>;
pub type ObserveInputsFn = Box<dyn Fn(Box<dyn Fn() + Send + Sync>) -> Box<dyn AudioInputWatching> + Send>;
