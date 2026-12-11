use std::time::Duration;

use tlm_platform::{RawFocusedAxQuery, focused_pid, query_focused_ax, resolve_paste_destination};

use crate::dictation::{
    DictationDestinationSnapshot, DictationInsertionContext, DictationInsertionTarget, TextCaretSlices,
};

pub struct SelectionTarget;

impl SelectionTarget {
    pub const SNAPSHOT_BUDGET: Duration = Duration::from_millis(250);

    pub fn live_focused_pid() -> Option<i32> {
        focused_pid()
    }

    pub fn live_destination() -> Option<i32> {
        resolve_paste_destination(focused_pid())
    }

    pub fn dictation_snapshot(pid: Option<i32>, budget: Duration) -> DictationDestinationSnapshot {
        let Some(pid) = pid.filter(|&p| p > 0) else {
            return DictationDestinationSnapshot::default();
        };
        let Some(raw) = query_focused_ax(pid, budget, true) else {
            return DictationDestinationSnapshot::default();
        };
        Self::snapshot_from_raw(&raw)
    }

    pub fn dictation_target(pid: Option<i32>, budget: Duration) -> Option<DictationInsertionTarget> {
        let pid = pid.filter(|&p| p > 0)?;
        let raw = query_focused_ax(pid, budget, false)?;
        Self::target_from_raw(&raw)
    }

    pub fn snapshot_from_raw(raw: &RawFocusedAxQuery) -> DictationDestinationSnapshot {
        if raw.rejected {
            return DictationDestinationSnapshot::default();
        }
        let surrounding_text = if raw.has_verified_focused {
            Self::surrounding_from_raw(raw)
        } else {
            None
        };
        DictationDestinationSnapshot {
            app_name: raw.app_name.clone(),
            window_title: raw.window_title.clone(),
            surrounding_text,
        }
    }

    pub fn target_from_raw(raw: &RawFocusedAxQuery) -> Option<DictationInsertionTarget> {
        if raw.rejected || raw.pid <= 0 {
            return None;
        }
        let context = if raw.has_verified_focused {
            Self::insertion_context_from_raw(raw)
        } else {
            DictationInsertionContext::default()
        };
        Some(DictationInsertionTarget::new(raw.pid, context))
    }

    fn insertion_context_from_raw(raw: &RawFocusedAxQuery) -> DictationInsertionContext {
        let (Some(sel_loc), Some(0)) = (raw.sel_location, raw.sel_length) else {
            return DictationInsertionContext::default();
        };
        let before = if sel_loc == 0 {
            String::new()
        } else if let Some(ref b) = raw.ranged_before {
            b.clone()
        } else if raw.before_status.as_deref() == Some("aborted") {
            return DictationInsertionContext::default();
        } else {
            return Self::fallback_insertion_context(raw, sel_loc, 0);
        };

        let before_utf16 = before.encode_utf16().count();
        let complete = sel_loc <= before_utf16 || before.chars().any(|c| matches!(c, '\n' | '\r'));

        if let Some(ref after_text) = raw.ranged_after {
            DictationInsertionContext::new(Some(before), Some(after_text.clone()), complete)
        } else if raw.after_status.as_deref() == Some("aborted") {
            DictationInsertionContext::new(Some(before), None, complete)
        } else {
            let fallback = Self::fallback_insertion_context(raw, sel_loc, 0);
            if fallback.before_slice.is_some() || before.is_empty() {
                fallback
            } else {
                DictationInsertionContext::new(Some(before), None, complete)
            }
        }
    }

    fn fallback_insertion_context(
        raw: &RawFocusedAxQuery,
        sel_loc: usize,
        sel_len: usize,
    ) -> DictationInsertionContext {
        let Some(ref val) = raw.bounded_value else {
            return if sel_loc == 0 {
                DictationInsertionContext::new(Some(String::new()), None, true)
            } else {
                DictationInsertionContext::default()
            };
        };
        TextCaretSlices::insertion_context(val, sel_loc, sel_len, DictationInsertionContext::SLICE_LIMIT)
    }

    fn surrounding_from_raw(raw: &RawFocusedAxQuery) -> Option<String> {
        if let (Some(sel_loc), Some(sel_len)) = (raw.sel_location, raw.sel_length) {
            if raw.before_status.as_deref() == Some("aborted")
                || raw.after_status.as_deref() == Some("aborted")
            {
                return None;
            }
            let before_unsupported = sel_loc > 0 && raw.ranged_before.is_none();
            if !before_unsupported {
                let before = if sel_loc > 0 {
                    raw.ranged_before.clone()
                } else {
                    None
                };
                let after = match &raw.ranged_after {
                    Some(t) if !t.is_empty() => Some(t.clone()),
                    Some(_) => None,
                    None if before.is_some() => None,
                    None => {
                        return Self::fallback_surrounding(raw, Some((sel_loc, sel_len)));
                    }
                };
                if before.is_some() || after.is_some() {
                    let combined = [before, after]
                        .into_iter()
                        .flatten()
                        .collect::<Vec<_>>()
                        .join(" ")
                        .trim()
                        .to_string();
                    return if combined.is_empty() { None } else { Some(combined) };
                }
                if raw.known_count == Some(0) {
                    return None;
                }
            }
        }
        let sel = raw.sel_location.zip(raw.sel_length);
        Self::fallback_surrounding(raw, sel)
    }

    fn fallback_surrounding(raw: &RawFocusedAxQuery, sel: Option<(usize, usize)>) -> Option<String> {
        let val = raw.bounded_value.as_deref()?;
        let (loc, len) = sel.unwrap_or_else(|| (val.encode_utf16().count(), 0));
        TextCaretSlices::surrounding_text(val, loc, len)
    }
}
