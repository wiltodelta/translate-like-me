use std::sync::{Condvar, Mutex};

use crate::languages::LanguagePair;
use crate::models::LocalModel;
use crate::rewrite::{Rewrite, RewritePreset};
use crate::translator::Translator;

pub const PROMPT_HEAD_LIMIT: usize = 3;

/// Computes the system prompts to pre-warm into the resident KV-cache, prioritizing translation pairs.
pub fn preparation_system_prompts(pairs: &[LanguagePair], presets: &[RewritePreset]) -> Vec<String> {
    let mut systems: Vec<String> = pairs
        .iter()
        .take(PROMPT_HEAD_LIMIT)
        .map(Translator::system_prompt)
        .collect();
    let remaining = PROMPT_HEAD_LIMIT.saturating_sub(pairs.len());
    systems.extend(presets.iter().take(remaining).map(Rewrite::system_prompt));
    systems
}

struct GateState {
    occupied: bool,
    next_ticket: u64,
    serving_ticket: u64,
    loaded: Option<LocalModel>,
    release_requested: bool,
}

/// Exclusive FIFO operation coordinator and deferred memory-pressure release state machine for `LocalEngine`.
pub struct LocalEngineGate {
    state: Mutex<GateState>,
    cvar: Condvar,
}

impl Default for LocalEngineGate {
    fn default() -> Self {
        Self::new()
    }
}

impl LocalEngineGate {
    pub fn new() -> Self {
        Self {
            state: Mutex::new(GateState {
                occupied: false,
                next_ticket: 0,
                serving_ticket: 0,
                loaded: None,
                release_requested: false,
            }),
            cvar: Condvar::new(),
        }
    }

    pub fn loaded_model(&self) -> Option<LocalModel> {
        self.state.lock().unwrap().loaded
    }

    pub fn queued_operations(&self) -> usize {
        let st = self.state.lock().unwrap();
        (st.next_ticket - st.serving_ticket) as usize
    }

    pub fn acquire(&self) {
        let mut st = self.state.lock().unwrap();
        if !st.occupied {
            st.occupied = true;
            return;
        }
        let ticket = st.next_ticket;
        st.next_ticket += 1;
        while st.occupied && st.serving_ticket != ticket {
            st = self.cvar.wait(st).unwrap();
        }
        if !st.occupied {
            st.occupied = true;
        }
    }

    /// Finishes the current exclusive operation. Returns `Some(model)` if a deferred memory-pressure
    /// release should unload the resident model right now before waking the next waiter.
    pub fn finish_operation(&self) -> Option<LocalModel> {
        let mut st = self.state.lock().unwrap();
        let unloaded = if st.release_requested {
            st.release_requested = false;
            st.loaded.take()
        } else {
            None
        };
        if st.serving_ticket < st.next_ticket {
            st.serving_ticket += 1;
            self.cvar.notify_all();
        } else {
            st.occupied = false;
            self.cvar.notify_all();
        }
        unloaded
    }

    pub fn set_loaded(&self, model: Option<LocalModel>) {
        self.state.lock().unwrap().loaded = model;
    }

    /// Requests idle release; returns `Some(model)` if idle and unloaded immediately, or `None` if deferred.
    pub fn release_if_idle(&self) -> Option<LocalModel> {
        let mut st = self.state.lock().unwrap();
        if st.occupied {
            st.release_requested = true;
            None
        } else {
            st.loaded.take()
        }
    }
}
