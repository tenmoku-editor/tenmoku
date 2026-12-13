// SPDX-License-Identifier: Apache-2.0

//! Which buffers the plugin checks, and when, with no host: `tests/` drive it natively.
//!
//! A delivery's events make buffers due ([`Schedule::take`]); [`Schedule::run`] checks them
//! until the call has spent [`BUDGET`], the focused buffer first among those a settings change
//! or lag made due, and hands what's left to a background job, one at a time, so a settings
//! save or a lag that makes every Python buffer due never runs a call past the host's deadline
//! (100 ms), and the checks finish with no further events: the host calls `job-finished` when a
//! job ends, and that call hands off what came due meanwhile. The plugin has no timer to ask for
//! a later call (G1 in the decision record).
//!
//! Which buffers are Python is the host's to say, and it can change: a buffer saved as a `.py`
//! file, one whose open was dropped, one switched to another language. Opens say it; a change
//! of a buffer not known as Python, and every save, asks (`probe`); the check reads it anyway;
//! and a buffer that stopped being Python is forgotten and its diagnostics go.

use std::collections::{BTreeSet, HashMap};
use std::path::Path;
use std::time::Duration;

use crate::ruff_core::SettingsCache;

/// The language the editor names Python by.
pub const PYTHON: &str = "python";

/// How long one call checks for before leaving the rest to a later one. A check that starts
/// before it runs to its end: a 10,000-line file takes 23–38 ms (the decision record's
/// latency table), so a call ends well inside the host's 100 ms.
pub const BUDGET: Duration = Duration::from_millis(20);

/// The events the schedule reads, from the host's.
pub enum Event {
    Opened {
        buffer: u64,
        path: Option<String>,
        language: Option<String>,
    },
    Changed(u64),
    Saved {
        buffer: u64,
        path: String,
    },
    Closed(u64),
    Focused(Option<u64>),
    /// The host dropped events: any of them may have been a settings save.
    Lagged,
}

/// What a buffer is now, as a read of it says.
pub struct Probe {
    pub path: Option<String>,
    pub language: Option<String>,
}

#[derive(Default)]
pub struct Schedule {
    /// The Python buffers open, by id, with their paths.
    python: HashMap<u64, Option<String>>,
    /// Buffers their own events made due.
    due: BTreeSet<u64>,
    /// Buffers a settings change or a lag made due: after `due`, the focused one first.
    stale: BTreeSet<u64>,
    focused: Option<u64>,
    /// Whether a job checking buffers is out.
    job: bool,
}

impl Schedule {
    /// Takes one delivery's events: `probe` reads what a buffer is now, and `settings` hears of
    /// saves and lag. Returns the buffers that stopped being Python, whose diagnostics go.
    pub fn take(
        &mut self,
        events: impl IntoIterator<Item = Event>,
        settings: &mut SettingsCache,
        mut probe: impl FnMut(u64) -> Option<Probe>,
    ) -> Vec<u64> {
        let mut gone = Vec::new();
        for event in events {
            match event {
                Event::Opened {
                    buffer,
                    path,
                    language,
                } => self.reconcile(buffer, path, language.as_deref(), &mut gone),
                Event::Changed(buffer) => {
                    if self.python.contains_key(&buffer) {
                        self.due.insert(buffer);
                    } else if let Some(now) = probe(buffer) {
                        self.reconcile(buffer, now.path, now.language.as_deref(), &mut gone);
                    }
                }
                Event::Saved { buffer, path } => {
                    if settings.saved(Path::new(&path)) {
                        self.stale.extend(self.python.keys());
                    }
                    // Saved as another file or language, or with one chosen since.
                    if let Some(now) = probe(buffer) {
                        self.reconcile(buffer, now.path, now.language.as_deref(), &mut gone);
                    }
                }
                Event::Closed(buffer) => self.forget(buffer),
                Event::Focused(buffer) => self.focused = buffer,
                Event::Lagged => {
                    settings.clear();
                    self.stale.extend(self.python.keys());
                }
            }
        }
        gone
    }

    /// Tracks `buffer` if it's Python, making it due unless it was already tracked at that path,
    /// else stops tracking it, adding it to `gone` if it was.
    fn reconcile(
        &mut self,
        buffer: u64,
        path: Option<String>,
        language: Option<&str>,
        gone: &mut Vec<u64>,
    ) {
        if language == Some(PYTHON) {
            if self.python.get(&buffer) != Some(&path) {
                self.python.insert(buffer, path);
                self.due.insert(buffer);
            }
        } else if self.python.contains_key(&buffer) {
            self.forget(buffer);
            gone.push(buffer);
        }
    }

    /// Stops tracking `buffer`: it closed, or a check found it isn't Python now.
    pub fn forget(&mut self, buffer: u64) {
        self.python.remove(&buffer);
        self.due.remove(&buffer);
        self.stale.remove(&buffer);
    }

    /// Checks what's due, `check` saying whether each buffer is still Python, until `spent()`
    /// is past [`BUDGET`]; then returns what's left for a job to check, unless one is out.
    pub fn run(
        &mut self,
        mut check: impl FnMut(u64) -> bool,
        spent: impl Fn() -> Duration,
    ) -> Option<Vec<u64>> {
        while let Some(buffer) = self.next(spent()) {
            if !check(buffer) {
                self.forget(buffer);
            }
        }
        self.hand_off()
    }

    /// The next buffer to check, `spent` into the call: none once that's past [`BUDGET`].
    fn next(&mut self, spent: Duration) -> Option<u64> {
        if spent >= BUDGET {
            return None;
        }
        if let Some(buffer) = self.due.pop_first() {
            self.stale.remove(&buffer);
            return Some(buffer);
        }
        if let Some(focused) = self.focused.filter(|focused| self.stale.remove(focused)) {
            return Some(focused);
        }
        self.stale.pop_first()
    }

    /// How many checks wait.
    pub fn waiting(&self) -> usize {
        self.due.len() + self.stale.len()
    }

    /// Every waiting buffer, in the order [`Schedule::next`] gives them, for a job to check:
    /// none while a job is out, which this marks it.
    fn hand_off(&mut self) -> Option<Vec<u64>> {
        if self.job || self.waiting() == 0 {
            return None;
        }
        let buffers: Vec<u64> = std::iter::from_fn(|| self.next(Duration::ZERO)).collect();
        self.job = true;
        Some(buffers)
    }

    /// The job ended; it found `gone` aren't Python now. What it didn't get to (cancelled,
    /// timed out) waits for each buffer's next change. Returns what came due meanwhile, for the
    /// next job.
    pub fn job_ended(&mut self, gone: &[u64]) -> Option<Vec<u64>> {
        self.job = false;
        for buffer in gone {
            self.forget(*buffer);
        }
        self.hand_off()
    }

    /// The job [`Schedule::hand_off`] gave `buffers` to didn't start: they wait again.
    pub fn not_started(&mut self, buffers: Vec<u64>) {
        self.job = false;
        let tracked: Vec<u64> = (buffers.into_iter())
            .filter(|buffer| self.python.contains_key(buffer))
            .collect();
        self.stale.extend(tracked);
    }
}
