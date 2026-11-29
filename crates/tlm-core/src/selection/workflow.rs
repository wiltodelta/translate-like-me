use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tlm_platform::{
    Logger, PasteboardSnapshotHandle, PromisedPasteReceiptHandle, SelectionActivityHandle,
    copy_selection_live, pasteboard_change_count,
};

use crate::dictation::{DictationInsertion, DictationInsertionTarget, DictationVocabulary};
use crate::selection::target::SelectionTarget;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CopiedSelection {
    pub text: Option<String>,
    pub change_count: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "text", rename_all = "camelCase")]
pub enum SelectionOutcome {
    NoSelection,
    EmptyClipboard,
    Pasted,
    Result(String),
}

pub trait ReceiptProbe: Send + Sync {
    fn change_count(&self) -> i64;
    fn was_read(&self) -> bool;
}

impl ReceiptProbe for PromisedPasteReceiptHandle {
    fn change_count(&self) -> i64 {
        self.change_count
    }

    fn was_read(&self) -> bool {
        PromisedPasteReceiptHandle::was_read(self)
    }
}

pub trait PasteAccess: Send + Sync {
    type Snapshot: Send + Sync;
    type Receipt: ReceiptProbe;

    fn change_count(&self) -> i64;
    fn snapshot(&self) -> Self::Snapshot;
    fn restore(&self, snapshot: &Self::Snapshot, if_unchanged_since: i64);
    fn destination(&self) -> Option<i32>;
    fn dictation_target(&self) -> Option<DictationInsertionTarget> {
        self.destination()
            .map(|pid| DictationInsertionTarget::new(pid, Default::default()))
    }
    fn paste(&self, text: &str, pid: i32, if_unchanged_since: i64) -> Option<Self::Receipt>;
}

pub trait SelectionAccess: PasteAccess {
    fn copy_selection(&self) -> CopiedSelection;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CancelledError;

pub struct PasteDelivery<'a, A: PasteAccess> {
    pub access: &'a A,
    pause: Box<dyn Fn(Duration) + Send + Sync + 'a>,
}

impl<'a, A: PasteAccess> PasteDelivery<'a, A> {
    pub const READ_DEADLINE: Duration = Duration::from_secs(3);
    pub const HOLD_AFTER_READ: Duration = Duration::from_millis(300);
    pub const MINIMUM_HOLD: Duration = Duration::from_millis(700);
    pub const STEP: Duration = Duration::from_millis(50);

    pub fn new(access: &'a A) -> Self {
        Self {
            access,
            pause: Box::new(std::thread::sleep),
        }
    }

    pub fn with_pause(access: &'a A, pause: impl Fn(Duration) + Send + Sync + 'a) -> Self {
        Self {
            access,
            pause: Box::new(pause),
        }
    }

    pub fn insert_dictation(
        &self,
        text: &str,
        vocabulary: &DictationVocabulary,
        language_identifiers: &[String],
        cancel: Option<&AtomicBool>,
    ) -> Result<bool, CancelledError> {
        check_cancel(cancel)?;
        let Some(target) = self.access.dictation_target() else {
            return Ok(false);
        };
        check_cancel(cancel)?;
        let formatted = DictationInsertion::format(text, &target.context, vocabulary, language_identifiers);
        self.insert_preformatted(&formatted, target.pid, cancel)
    }

    pub fn insert_preformatted(
        &self,
        formatted: &str,
        pid: i32,
        cancel: Option<&AtomicBool>,
    ) -> Result<bool, CancelledError> {
        check_cancel(cancel)?;
        let mark = self.access.change_count();
        let snapshot = self.access.snapshot();
        check_cancel(cancel)?;
        self.deliver_to_pid(formatted, pid, &snapshot, mark, cancel)
    }

    pub fn deliver(
        &self,
        text: &str,
        original: &A::Snapshot,
        mark: i64,
        cancel: Option<&AtomicBool>,
    ) -> Result<bool, CancelledError> {
        check_cancel(cancel)?;
        let Some(pid) = self.access.destination() else {
            return Ok(false);
        };
        check_cancel(cancel)?;
        self.deliver_to_pid(text, pid, original, mark, cancel)
    }

    pub fn deliver_to_pid(
        &self,
        text: &str,
        pid: i32,
        original: &A::Snapshot,
        mark: i64,
        cancel: Option<&AtomicBool>,
    ) -> Result<bool, CancelledError> {
        let log = Logger::new("selection");
        let Some(paste) = self.access.paste(text, pid, mark) else {
            log.notice("Paste skipped: the clipboard changed before writing");
            return Ok(false);
        };
        let paste_mark = paste.change_count();
        let mut waited = Duration::ZERO;
        let mut read_at: Option<Duration> = None;
        let result = loop {
            if read_at.is_none() && waited >= Self::READ_DEADLINE {
                break Ok(false);
            }
            (self.pause)(Self::STEP);
            waited += Self::STEP;
            if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
                break Err(CancelledError);
            }
            if read_at.is_none() && paste.was_read() {
                read_at = Some(waited);
            }
            if let Some(at) = read_at
                && waited >= (at + Self::HOLD_AFTER_READ).max(Self::MINIMUM_HOLD)
            {
                break Ok(true);
            }
        };
        self.access.restore(original, paste_mark);
        if let Ok(was_read) = result {
            let latency = read_at.map_or(-1i64, |d| d.as_millis() as i64);
            log.notice(&format!("Paste to pid {pid} read {was_read} after {latency} ms"));
        }
        result
    }
}

pub struct PreparedSelection<A: SelectionAccess> {
    pub access: A,
    pub original: A::Snapshot,
    pub mark: i64,
    pub text: String,
}

impl<A: SelectionAccess> PreparedSelection<A> {
    pub fn capture(access: A) -> Option<Self> {
        let original = access.snapshot();
        let copied = access.copy_selection();
        let Some(selection) = copied.text.filter(|s| !s.trim().is_empty()) else {
            if let Some(mark) = copied.change_count {
                access.restore(&original, mark);
            }
            return None;
        };
        let mark = copied.change_count?;
        Some(Self {
            access,
            original,
            mark,
            text: selection,
        })
    }

    pub fn restore(&self) {
        self.access.restore(&self.original, self.mark);
    }

    pub fn deliver(
        &self,
        replacement: &str,
        pause: impl Fn(Duration) + Send + Sync,
        cancel: Option<&AtomicBool>,
    ) -> Result<bool, CancelledError> {
        let res = PasteDelivery::with_pause(&self.access, pause).deliver(
            replacement,
            &self.original,
            self.mark,
            cancel,
        );
        self.restore();
        res
    }
}

pub struct SelectionWorkflow<A: SelectionAccess> {
    pub access: A,
}

impl<A: SelectionAccess> SelectionWorkflow<A> {
    pub fn new(access: A) -> Self {
        Self { access }
    }

    pub fn run<E>(
        self,
        cancel: Option<&AtomicBool>,
        pause: impl Fn(Duration) + Send + Sync,
        mut did_produce_result: impl FnMut(&str),
        transform: impl FnOnce(&str) -> Result<String, E>,
        cancelled_err: impl FnOnce() -> E,
    ) -> Result<SelectionOutcome, E> {
        let Some(prepared) = PreparedSelection::capture(self.access) else {
            return Ok(SelectionOutcome::NoSelection);
        };
        let transformed = transform(&prepared.text);
        let result = match transformed {
            Ok(r) => r,
            Err(err) => {
                prepared.restore();
                return Err(err);
            }
        };
        if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
            prepared.restore();
            return Err(cancelled_err());
        }
        did_produce_result(&result);
        match prepared.deliver(&result, pause, cancel) {
            Ok(true) => Ok(SelectionOutcome::Pasted),
            Ok(false) => Ok(SelectionOutcome::Result(result)),
            Err(CancelledError) => {
                prepared.restore();
                Err(cancelled_err())
            }
        }
    }
}

pub struct LiveSelectionAccess {
    pub pid: i32,
    pub activity: Arc<SelectionActivityHandle>,
    pub copy_key: u16,
    pub paste_key: u16,
}

impl PasteAccess for LiveSelectionAccess {
    type Snapshot = PasteboardSnapshotHandle;
    type Receipt = PromisedPasteReceiptHandle;

    fn change_count(&self) -> i64 {
        pasteboard_change_count()
    }

    fn snapshot(&self) -> Self::Snapshot {
        PasteboardSnapshotHandle::capture()
    }

    fn restore(&self, snapshot: &Self::Snapshot, if_unchanged_since: i64) {
        snapshot.restore_if_unchanged(if_unchanged_since);
    }

    fn destination(&self) -> Option<i32> {
        let log = Logger::new("selection");
        if !self.activity.is_unchanged() {
            log.notice(&format!(
                "Insertion invalidated by {} activity",
                self.activity.invalidation_reason()
            ));
            return None;
        }
        let dest = SelectionTarget::live_destination();
        if dest != Some(self.pid) {
            log.notice(&format!(
                "Insertion target unavailable, original pid {}, destination {}",
                self.pid,
                dest.unwrap_or(-1)
            ));
            return None;
        }
        Some(self.pid)
    }

    fn paste(&self, text: &str, pid: i32, if_unchanged_since: i64) -> Option<Self::Receipt> {
        PromisedPasteReceiptHandle::start(text, pid, self.paste_key, if_unchanged_since)
    }
}

impl SelectionAccess for LiveSelectionAccess {
    fn copy_selection(&self) -> CopiedSelection {
        let (text, change_count) = copy_selection_live(self.pid, self.copy_key, &self.activity);
        CopiedSelection { text, change_count }
    }
}

pub struct LiveDictationAccess {
    pub paste_key: u16,
}

impl PasteAccess for LiveDictationAccess {
    type Snapshot = PasteboardSnapshotHandle;
    type Receipt = PromisedPasteReceiptHandle;

    fn change_count(&self) -> i64 {
        pasteboard_change_count()
    }

    fn snapshot(&self) -> Self::Snapshot {
        PasteboardSnapshotHandle::capture()
    }

    fn restore(&self, snapshot: &Self::Snapshot, if_unchanged_since: i64) {
        snapshot.restore_if_unchanged(if_unchanged_since);
    }

    fn destination(&self) -> Option<i32> {
        SelectionTarget::live_destination()
    }

    fn dictation_target(&self) -> Option<DictationInsertionTarget> {
        SelectionTarget::dictation_target(
            SelectionTarget::live_focused_pid(),
            SelectionTarget::SNAPSHOT_BUDGET,
        )
    }

    fn paste(&self, text: &str, pid: i32, if_unchanged_since: i64) -> Option<Self::Receipt> {
        PromisedPasteReceiptHandle::start(text, pid, self.paste_key, if_unchanged_since)
    }
}

fn check_cancel(cancel: Option<&AtomicBool>) -> Result<(), CancelledError> {
    if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
        Err(CancelledError)
    } else {
        Ok(())
    }
}
