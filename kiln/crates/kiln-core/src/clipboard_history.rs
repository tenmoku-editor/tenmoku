// SPDX-License-Identifier: Apache-2.0

//! [`ClipboardHistory`]: the texts an app copied, cut or yanked, newest
//! first, with pins and limits. GPUI-free; kiln-ui keeps one in a global
//! and records into it as it writes the system clipboard.
//!
//! One row per text: recording a text that's already there moves that row
//! to the top with the new origin and time. Pinned rows sit above the rest
//! and are never evicted; the rest go oldest first once there are more than
//! [`Limits::max_entries`] of them, or more than [`Limits::max_total_bytes`]
//! in all. Pins alone may pass the byte cap (when it's lowered), and then
//! nothing unpinned is kept.

use std::{rc::Rc, time::SystemTime};

/// One recorded text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// Stable for the entry's life, through merges, moves and pins.
    pub id: u64,
    /// Shared, so a picker's rows needn't copy it.
    pub text: Rc<str>,
    /// Where the text last came from.
    pub origin: Origin,
    /// When it was last recorded.
    pub at: SystemTime,
    pub pinned: bool,
    /// Recency among the unpinned: higher is newer.
    touched: u64,
}

/// Where a recorded text came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Origin {
    pub kind: OriginKind,
    /// The vim register it was also stored in, if any.
    pub register: Option<char>,
    /// Whole lines, as a linewise yank or delete.
    pub linewise: bool,
    /// A secret (a masked field, a password prompt): never recorded.
    pub sensitive: bool,
}

impl Origin {
    /// An origin of `kind`: no register, not linewise, not sensitive.
    pub fn new(kind: OriginKind) -> Self {
        Self {
            kind,
            register: None,
            linewise: false,
            sensitive: false,
        }
    }
}

/// What put a text on the clipboard.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum OriginKind {
    Copy,
    Cut,
    Yank,
    Delete,
    Terminal,
    /// Another app, seen on the system clipboard.
    External,
}

/// How much a [`ClipboardHistory`] keeps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// Unpinned entries kept; pins don't count.
    pub max_entries: usize,
    /// A longer text isn't recorded.
    pub max_entry_bytes: usize,
    /// All entries' text together, pins included.
    pub max_total_bytes: usize,
}

impl Default for Limits {
    /// 100 entries, 512 KiB each, 16 MiB in all.
    fn default() -> Self {
        Self {
            max_entries: 100,
            max_entry_bytes: 512 * 1024,
            max_total_bytes: 16 * 1024 * 1024,
        }
    }
}

/// The recorded texts: pinned, then the rest, each newest first.
#[derive(Debug)]
pub struct ClipboardHistory {
    /// Oldest pin first.
    pinned: Vec<Entry>,
    /// Oldest first, by `touched`.
    rest: Vec<Entry>,
    limits: Limits,
    next_id: u64,
    next_touch: u64,
    total_bytes: usize,
    pinned_bytes: usize,
}

impl Default for ClipboardHistory {
    fn default() -> Self {
        Self::new(Limits::default())
    }
}

impl ClipboardHistory {
    pub fn new(limits: Limits) -> Self {
        Self {
            pinned: Vec::new(),
            rest: Vec::new(),
            limits,
            next_id: 1,
            next_touch: 0,
            total_bytes: 0,
            pinned_bytes: 0,
        }
    }

    pub fn limits(&self) -> Limits {
        self.limits
    }

    /// Changes the limits, evicting at once what they no longer allow:
    /// unpinned entries over the entry size, then the oldest unpinned over
    /// the count or the total. Pins stay, even past the total.
    pub fn set_limits(&mut self, limits: Limits) {
        self.limits = limits;
        let mut dropped = 0;
        self.rest.retain(|entry| {
            let keep = entry.text.len() <= limits.max_entry_bytes;
            if !keep {
                dropped += entry.text.len();
            }
            keep
        });
        self.total_bytes -= dropped;
        self.evict();
    }

    /// Records `text`, returning its entry's id, or `None` if it wasn't
    /// kept: sensitive, empty or whitespace only, longer than
    /// [`Limits::max_entry_bytes`], or with no room beside the pins under
    /// [`Limits::max_total_bytes`] or [`Limits::max_entries`] 0. A text
    /// already recorded keeps its entry, which takes `origin`
    /// and `at` and moves to the top of its group.
    pub fn record(&mut self, text: &str, origin: Origin, at: SystemTime) -> Option<u64> {
        if origin.sensitive || text.trim().is_empty() || text.len() > self.limits.max_entry_bytes {
            return None;
        }
        let touched = self.touch();
        // A pin keeps its place among the pins, but is now the newest
        // record, which is where it rejoins the rest if unpinned.
        if let Some(entry) = self.pinned.iter_mut().find(|e| &*e.text == text) {
            entry.origin = origin;
            entry.at = at;
            entry.touched = touched;
            return Some(entry.id);
        }
        if let Some(ix) = self.rest.iter().position(|e| &*e.text == text) {
            let mut entry = self.rest.remove(ix);
            entry.origin = origin;
            entry.at = at;
            entry.touched = touched;
            let id = entry.id;
            self.rest.push(entry);
            return Some(id);
        }
        let id = self.next_id;
        self.next_id += 1;
        self.total_bytes += text.len();
        self.rest.push(Entry {
            id,
            text: text.into(),
            origin,
            at,
            pinned: false,
            touched,
        });
        self.evict();
        self.get(id).map(|entry| entry.id)
    }

    /// Every entry: the pins, newest pin first, then the rest, newest first.
    pub fn entries(&self) -> impl DoubleEndedIterator<Item = &Entry> {
        self.pinned.iter().rev().chain(self.rest.iter().rev())
    }

    pub fn len(&self) -> usize {
        self.pinned.len() + self.rest.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// All entries' text together, in bytes.
    pub fn total_bytes(&self) -> usize {
        self.total_bytes
    }

    pub fn get(&self, id: u64) -> Option<&Entry> {
        self.pinned.iter().chain(&self.rest).find(|e| e.id == id)
    }

    /// Pins or unpins entry `id`: false if there's none, or if pinning it
    /// would take the pins past [`Limits::max_total_bytes`] (a guard: with
    /// the cap kept, every entry already fits beside the pins). A new pin goes
    /// to the top; an unpinned entry rejoins the rest where its last record
    /// puts it, and may be evicted at once if the count is over.
    pub fn set_pinned(&mut self, id: u64, pinned: bool) -> bool {
        if pinned {
            if self.pinned.iter().any(|e| e.id == id) {
                return true;
            }
            let Some(ix) = self.rest.iter().position(|e| e.id == id) else {
                return false;
            };
            let len = self.rest[ix].text.len();
            if self.pinned_bytes + len > self.limits.max_total_bytes {
                return false;
            }
            let mut entry = self.rest.remove(ix);
            entry.pinned = true;
            self.pinned_bytes += len;
            self.pinned.push(entry);
            true
        } else {
            if self.rest.iter().any(|e| e.id == id) {
                return true;
            }
            let Some(ix) = self.pinned.iter().position(|e| e.id == id) else {
                return false;
            };
            let mut entry = self.pinned.remove(ix);
            entry.pinned = false;
            self.pinned_bytes -= entry.text.len();
            let at = self.rest.partition_point(|e| e.touched < entry.touched);
            self.rest.insert(at, entry);
            self.evict();
            true
        }
    }

    /// Removes entry `id`, pinned or not: false if there's none.
    pub fn remove(&mut self, id: u64) -> bool {
        if let Some(ix) = self.pinned.iter().position(|e| e.id == id) {
            let entry = self.pinned.remove(ix);
            self.pinned_bytes -= entry.text.len();
            self.total_bytes -= entry.text.len();
            true
        } else if let Some(ix) = self.rest.iter().position(|e| e.id == id) {
            let entry = self.rest.remove(ix);
            self.total_bytes -= entry.text.len();
            true
        } else {
            false
        }
    }

    /// Removes every entry, or every unpinned one if `keep_pinned`.
    pub fn clear(&mut self, keep_pinned: bool) {
        self.rest.clear();
        if !keep_pinned {
            self.pinned.clear();
            self.pinned_bytes = 0;
        }
        self.total_bytes = self.pinned_bytes;
    }

    fn touch(&mut self) -> u64 {
        self.next_touch += 1;
        self.next_touch
    }

    /// Drops the oldest unpinned entries while the count or the total is
    /// over its limit.
    fn evict(&mut self) {
        let over_count = self.rest.len().saturating_sub(self.limits.max_entries);
        let mut drop = over_count;
        let mut total = self.total_bytes;
        for entry in &self.rest[..over_count] {
            total -= entry.text.len();
        }
        for entry in &self.rest[over_count..] {
            if total <= self.limits.max_total_bytes {
                break;
            }
            total -= entry.text.len();
            drop += 1;
        }
        self.rest.drain(..drop);
        self.total_bytes = total;
    }
}
