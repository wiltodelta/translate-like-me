use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DictationReleaseAction {
    Stop,
    Ignore,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DictationPhase {
    Disabled,
    Preparing,
    Ready,
    Starting,
    Recording,
    Recognizing,
    Cancelling,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DictationSession {
    id: Uuid,
    phase: DictationPhase,
}

impl Default for DictationSession {
    fn default() -> Self {
        Self::new()
    }
}

impl DictationSession {
    pub fn new() -> Self {
        Self {
            id: Uuid::new_v4(),
            phase: DictationPhase::Disabled,
        }
    }

    pub const fn id(&self) -> Uuid {
        self.id
    }

    pub const fn phase(&self) -> DictationPhase {
        self.phase
    }

    pub fn begin(&mut self, phase: DictationPhase) -> Uuid {
        let next = Uuid::new_v4();
        self.id = next;
        self.phase = phase;
        next
    }

    pub fn transition(&mut self, phase: DictationPhase, id: Uuid) -> bool {
        if self.id != id {
            return false;
        }
        let allowed = matches!(
            (self.phase, phase),
            (DictationPhase::Preparing, DictationPhase::Ready)
                | (DictationPhase::Starting, DictationPhase::Recording)
                | (DictationPhase::Starting, DictationPhase::Recognizing)
                | (DictationPhase::Recording, DictationPhase::Recognizing)
                | (DictationPhase::Recognizing, DictationPhase::Ready)
        ) || self.phase == phase
            || phase == DictationPhase::Failed;
        if !allowed {
            return false;
        }
        self.phase = phase;
        true
    }

    pub fn accepts(&self, id: Uuid, phase: DictationPhase) -> bool {
        self.id == id && self.phase == phase
    }

    pub const fn release_action(&self) -> DictationReleaseAction {
        match self.phase {
            DictationPhase::Starting | DictationPhase::Recording => DictationReleaseAction::Stop,
            _ => DictationReleaseAction::Ignore,
        }
    }
}
