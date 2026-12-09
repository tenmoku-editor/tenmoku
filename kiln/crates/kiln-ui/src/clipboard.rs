// SPDX-License-Identifier: Apache-2.0

//! The app's clipboard history: a [`ClipboardLog`] global holding a
//! [`ClipboardHistory`], and [`write_text`], the one way kiln's widgets
//! write text to the system clipboard, which records it there too.
//!
//! The app installs the log ([`ClipboardLog::install`]); with none
//! installed, [`write_text`] only writes the clipboard. Views showing the
//! history follow it with `cx.observe_global::<ClipboardLog>`, which fires
//! on each change made here or through [`update`].

use std::{cell::RefCell, rc::Rc, time::SystemTime};

use gpui::{App, BorrowAppContext as _, ClipboardItem, Global};
pub use kiln_core::clipboard_history::{ClipboardHistory, Entry, Limits, Origin, OriginKind};

/// The app's [`ClipboardHistory`], as a GPUI global.
pub struct ClipboardLog {
    history: Rc<RefCell<ClipboardHistory>>,
    recording: bool,
    changed: u64,
}

impl Global for ClipboardLog {}

impl ClipboardLog {
    /// Installs an empty history with `limits`, recording, in place of any
    /// earlier one.
    pub fn install(cx: &mut App, limits: Limits) {
        cx.set_global(Self {
            history: Rc::new(RefCell::new(ClipboardHistory::new(limits))),
            recording: true,
            changed: 0,
        });
    }
}

/// Writes `text` to the system clipboard, then records it in the history
/// (if one is installed and recording) as from `origin`.
pub fn write_text(cx: &mut App, text: String, origin: Origin) {
    if is_recording(cx) {
        cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
        record(cx, &text, origin);
    } else {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
    }
}

/// Records `text` as from `origin`, now, without writing the clipboard: for
/// a text that's on it already. Nothing if no history is installed or it
/// isn't recording.
pub fn record(cx: &mut App, text: &str, origin: Origin) {
    if !is_recording(cx) {
        return;
    }
    let history = cx.global::<ClipboardLog>().history.clone();
    let recorded = history.borrow_mut().record(text, origin, SystemTime::now());
    if recorded.is_some() {
        changed(cx);
    }
}

/// The installed history, if any. Change it through [`update`], so its
/// observers hear.
pub fn history(cx: &App) -> Option<Rc<RefCell<ClipboardHistory>>> {
    cx.try_global::<ClipboardLog>()
        .map(|log| log.history.clone())
}

/// Changes the installed history with `f` (pin, remove, clear, limits) and
/// tells its observers: `None` if no history is installed.
pub fn update<R>(cx: &mut App, f: impl FnOnce(&mut ClipboardHistory) -> R) -> Option<R> {
    let history = history(cx)?;
    let result = f(&mut history.borrow_mut());
    changed(cx);
    Some(result)
}

/// Starts or stops recording; writes go on either way. Nothing if no
/// history is installed.
pub fn set_recording(cx: &mut App, recording: bool) {
    if cx
        .try_global::<ClipboardLog>()
        .is_some_and(|log| log.recording != recording)
    {
        cx.update_global::<ClipboardLog, _>(|log, _| log.recording = recording);
    }
}

/// Whether a history is installed and recording.
pub fn is_recording(cx: &App) -> bool {
    cx.try_global::<ClipboardLog>()
        .is_some_and(|log| log.recording)
}

/// How many times the history has changed since it was installed, for a
/// view that redraws on a change: 0 if none is installed.
pub fn generation(cx: &App) -> u64 {
    cx.try_global::<ClipboardLog>().map_or(0, |log| log.changed)
}

/// Counts a change, which notifies the global's observers.
fn changed(cx: &mut App) {
    cx.update_global::<ClipboardLog, _>(|log, _| log.changed += 1);
}
