// SPDX-License-Identifier: Apache-2.0

//! Ruff, Python's formatter and linter, built into the plugin: no `ruff` on the machine. A spike
//! (T2471) toward toolchain-free formatters as plugins; see
//! `docs/decisions/scg7yrj6cd-ruff-wasm-spike.md`.
//!
//! - **Format.** `tenmoku.ruff.format` is Python's formatter through the formatting API: it reads
//!   the buffer, formats it with `ruff_python_formatter` and answers with one edit, of the lines
//!   that changed.
//! - **Check.** Each Python buffer is checked when it opens and after it changes, and what ruff
//!   finds is the buffer's `ruff` diagnostic set. There is no timer to debounce with: the host
//!   merges a buffer's changes while a check runs, and the changes in one delivery are checked
//!   once. [`schedule`] decides which buffers are Python; what one call can't check in its
//!   budget, as after a settings save, a background job checks (`jobs`), publishing from its
//!   worker store.
//! - **Settings.** Ruff's own, found from the buffer's path as `ruff` finds them
//!   ([`ruff_core::resolve`]), read through the folders `fs.read:workspace` preopens. They are
//!   kept per folder until a file they were read from, or a settings file, is saved, or the
//!   host drops events.

mod ruff_core;
mod schedule;

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Instant;

use serde::Deserialize;

use ruff_core::{Finding, Formatted, Resolved, SET, SettingsCache, Severity};
use schedule::{PYTHON, Probe, Schedule};

wit_bindgen::generate!({
    world: "fastedit:editor/jobs-editor-extension",
    // kiln:extension is read from its one copy, as the host's bindgen reads it.
    path: ["../../../kiln/crates/kiln-plugin/wit", "../../../crates/fe-plugin/wit"],
    generate_all,
});

use fastedit::editor::buffer::{self, Range, TextEdit};
use fastedit::editor::{diagnostics, formatting};
use kiln::extension::commands::{self, Command};
use kiln::extension::events::{self, Event, EventKinds};
use kiln::extension::job_context;
use kiln::extension::jobs::{self, JobId, JobKind, JobSpec, JobState, Progress};
use kiln::extension::log::{Level, log};
use kiln::extension::types::{self, Diagnostic};

/// The formatter command, `<plugin id>.format`.
const FORMAT: &str = "tenmoku.ruff.format";
/// The most diagnostics the host keeps of a plugin on one buffer.
const MAX_DIAGNOSTICS: usize = 10_000;
/// The job that checks buffers, its arguments their ids, its result those not Python now.
const CHECK: &str = "check";

/// A format request's arguments (`formatting.wit`).
#[derive(Deserialize)]
struct Request {
    request: u64,
    buffer: u64,
}

#[derive(Default)]
struct Ruff {
    schedule: Schedule,
    checker: Checker,
    /// The checking job out, if one is.
    job: Option<JobId>,
}

/// Ruff's settings and checks, in the interactive store or a job's worker store.
#[derive(Default)]
struct Checker {
    settings: SettingsCache,
    /// The folders whose settings failed, so it is logged once.
    failed: BTreeSet<PathBuf>,
}

thread_local! {
    static RUFF: RefCell<Ruff> = RefCell::new(Ruff::default());
}

impl Checker {
    /// The settings for the file at `path`, resolved once per folder; none when they don't
    /// resolve, which is logged.
    fn settings(&mut self, path: Option<&Path>) -> Option<Rc<Resolved>> {
        let folder = path.and_then(Path::parent).unwrap_or(Path::new(""));
        match self.settings.get(path) {
            Ok((resolved, fresh)) => {
                if fresh {
                    let files: Vec<_> = resolved.files.iter().map(|file| file.display()).collect();
                    log(
                        Level::Debug,
                        &format!("settings for {}: {files:?}", folder.display()),
                    );
                    self.failed.remove(folder);
                }
                Some(resolved)
            }
            Err(error) => {
                if self.failed.insert(folder.to_path_buf()) {
                    log(Level::Warn, &format!("ruff's settings: {error}"));
                }
                None
            }
        }
    }

    /// Checks `buffer` and publishes what ruff found, or clears the set if its settings don't
    /// resolve or it isn't Python now; false for the last. A buffer that moved on meanwhile is
    /// left: its change is on its way.
    fn check(&mut self, buffer: u64) -> bool {
        let snapshot = match buffer::read(buffer, None) {
            Ok(snapshot) => snapshot,
            Err(error) => {
                log(Level::Debug, &format!("read {buffer}: {error:?}"));
                return true;
            }
        };
        if snapshot.language.as_deref() != Some(PYTHON) {
            drop(diagnostics::clear(buffer, SET));
            return false;
        }
        let path = snapshot.path.as_deref().map(Path::new);
        let Some(resolved) = self.settings(path) else {
            drop(diagnostics::clear(buffer, SET));
            return true;
        };
        let started = Instant::now();
        let found = ruff_core::check(&snapshot.text, path, &resolved.settings);
        log(
            Level::Debug,
            &cost("checked", buffer, &snapshot.text, started),
        );
        let items: Vec<Diagnostic> = found.iter().take(MAX_DIAGNOSTICS).map(diagnostic).collect();
        match diagnostics::publish(buffer, snapshot.version, SET, &items) {
            Ok(()) | Err(types::Error::Conflict(_)) => {}
            Err(error) => log(Level::Warn, &format!("publish on {buffer}: {error:?}")),
        }
        true
    }
}

impl Ruff {
    /// Formats the buffer `request` names and answers it; an unchanged text, or one ruff skips,
    /// gets no answer.
    fn format(&mut self, args: &str) -> Result<(), types::Error> {
        let request: Request = serde_json::from_str(args)
            .map_err(|error| types::Error::InvalidArgument(error.to_string()))?;
        let snapshot = buffer::read(request.buffer, None)?;
        let path = snapshot.path.as_deref().map(Path::new);
        let resolved = (self.checker.settings(path)).ok_or_else(|| {
            types::Error::Failed("ruff's settings don't resolve: see the log".into())
        })?;
        let started = Instant::now();
        let formatted = ruff_core::format(&snapshot.text, path, &resolved.settings);
        log(
            Level::Debug,
            &cost("formatted", request.buffer, &snapshot.text, started),
        );
        match formatted {
            Ok(Formatted::Changed(text)) => {
                let edit = ruff_core::edit(&snapshot.text, &text);
                formatting::answer(
                    request.request,
                    &[TextEdit {
                        range: range(edit.start, edit.end),
                        text: edit.text,
                    }],
                )
            }
            Ok(Formatted::Unchanged | Formatted::Skipped) => Ok(()),
            Err(error) => Err(types::Error::Failed(error)),
        }
    }

    /// Takes a delivery's events, then checks what's due until the call's budget is spent.
    fn handle(&mut self, events: Vec<Event>) {
        let started = Instant::now();
        let events = events.into_iter().filter_map(|event| {
            Some(match event {
                Event::BufferOpened(opened) => schedule::Event::Opened {
                    buffer: opened.buffer,
                    path: opened.path,
                    language: opened.language,
                },
                Event::BufferChanged(changed) => schedule::Event::Changed(changed.buffer),
                Event::BufferSaved(saved) => schedule::Event::Saved {
                    buffer: saved.buffer,
                    path: saved.path,
                },
                Event::BufferClosed(buffer) => schedule::Event::Closed(buffer),
                Event::FocusChanged(buffer) => schedule::Event::Focused(buffer),
                Event::Lagged(_) => schedule::Event::Lagged,
                Event::SelectionChanged(_) | Event::ConfigReloaded => return None,
            })
        });
        let gone = (self.schedule).take(events, &mut self.checker.settings, probe);
        for buffer in gone {
            drop(diagnostics::clear(buffer, SET));
        }
        let checker = &mut self.checker;
        let rest = (self.schedule).run(|buffer| checker.check(buffer), || started.elapsed());
        self.start(rest);
    }

    /// Starts a job checking `buffers`, if there are any.
    fn start(&mut self, buffers: Option<Vec<u64>>) {
        let Some(buffers) = buffers else {
            return;
        };
        let spec = JobSpec {
            name: CHECK.into(),
            args: serde_json::to_string(&buffers).unwrap_or_default(),
            title: "Checking Python with Ruff".into(),
            kind: JobKind::Other,
            cancellable: true,
            root: None,
        };
        match jobs::start(&spec) {
            Ok(job) => self.job = Some(job),
            Err(error) => {
                // They wait for the next delivery.
                log(Level::Warn, &format!("no check job: {error:?}"));
                self.schedule.not_started(buffers);
            }
        }
    }

    /// The checking job ended: forgets what it found isn't Python, and hands off what came due
    /// meanwhile.
    fn finished(&mut self, job: JobId, state: JobState) {
        if self.job.take_if(|out| *out == job).is_none() {
            return;
        }
        let gone = match state {
            JobState::Finished(Ok(text)) => serde_json::from_str(&text).unwrap_or_default(),
            state => {
                log(Level::Debug, &format!("check job: {state:?}"));
                Vec::new()
            }
        };
        let next = self.schedule.job_ended(&gone);
        self.start(next);
    }
}

/// A check job in its worker store: checks `buffers` with settings read afresh, publishing as it
/// goes, and returns those that aren't Python now.
fn run_check(buffers: &[u64]) -> Vec<u64> {
    let mut worker = Checker::default();
    let mut gone = Vec::new();
    for (done, &buffer) in buffers.iter().enumerate() {
        if job_context::cancelled() {
            break;
        }
        job_context::report(&Progress {
            fraction: Some(done as f32 / buffers.len() as f32),
            message: None,
        });
        if !worker.check(buffer) {
            gone.push(buffer);
        }
    }
    gone
}

/// What `buffer` is now: its path and language, read without its text.
fn probe(buffer: u64) -> Option<Probe> {
    let snapshot = buffer::read(buffer, Some(range(0, 0))).ok()?;
    Some(Probe {
        path: snapshot.path,
        language: snapshot.language,
    })
}

/// What `done` to `buffer`'s `text` since `started` cost: the time, and the memory the instance
/// holds after it, which it keeps.
fn cost(done: &str, buffer: u64, text: &str, started: Instant) -> String {
    let lines = text.lines().count();
    let micros = started.elapsed().as_micros();
    format!(
        "{done} {buffer} ({lines} lines) in {micros} µs; memory {} KiB",
        memory() >> 10
    )
}

/// The bytes of linear memory the instance holds.
fn memory() -> usize {
    #[cfg(target_family = "wasm")]
    return core::arch::wasm32::memory_size(0) * 65_536;
    #[cfg(not(target_family = "wasm"))]
    0
}

fn range(start: usize, end: usize) -> Range {
    Range {
        start: start as u64,
        end: end as u64,
    }
}

fn diagnostic(found: &Finding) -> Diagnostic {
    Diagnostic {
        range: range(found.start, found.end),
        severity: match found.severity {
            Severity::Error => types::Severity::Error,
            Severity::Warning => types::Severity::Warning,
        },
        message: found.message.clone(),
        source: Some("ruff".into()),
        code: Some(found.code.clone()),
    }
}

struct Plugin;

impl Guest for Plugin {
    fn init() -> Result<(), types::Error> {
        log(Level::Debug, &format!("ruff {}", ruff_core::RUFF_VERSION));
        commands::register(&Command {
            id: FORMAT.into(),
            title: "Format with Ruff".into(),
            args_schema: None,
            when: None,
            mutates_buffer: true,
        })?;
        formatting::register(&[PYTHON.into()], FORMAT)?;
        events::subscribe(
            EventKinds::BUFFER_OPENED
                | EventKinds::BUFFER_CHANGED
                | EventKinds::BUFFER_SAVED
                | EventKinds::BUFFER_CLOSED
                | EventKinds::FOCUS_CHANGED,
        )
    }

    fn shutdown() {}
}

impl exports::kiln::extension::command_handler::Guest for Plugin {
    fn run_command(id: String, args: String) -> Result<(), types::Error> {
        match id.as_str() {
            FORMAT => RUFF.with_borrow_mut(|ruff| ruff.format(&args)),
            _ => Err(types::Error::NotFound(id)),
        }
    }
}

impl exports::kiln::extension::event_handler::Guest for Plugin {
    fn handle_events(events: Vec<Event>) {
        RUFF.with_borrow_mut(|ruff| ruff.handle(events));
    }
}

impl exports::kiln::extension::job_runner::Guest for Plugin {
    fn run_job(
        _job: JobId,
        name: String,
        args: String,
        _root: Option<String>,
    ) -> Result<String, types::Error> {
        if name != CHECK {
            return Err(types::Error::NotFound(name));
        }
        let buffers: Vec<u64> = serde_json::from_str(&args)
            .map_err(|error| types::Error::InvalidArgument(error.to_string()))?;
        serde_json::to_string(&run_check(&buffers))
            .map_err(|error| types::Error::Failed(error.to_string()))
    }
}

impl exports::kiln::extension::job_handler::Guest for Plugin {
    fn job_finished(job: JobId, state: JobState) {
        RUFF.with_borrow_mut(|ruff| ruff.finished(job, state));
    }
}

export!(Plugin);
