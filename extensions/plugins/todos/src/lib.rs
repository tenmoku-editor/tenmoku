// SPDX-License-Identifier: Apache-2.0

//! TODOs: a panel of the workspace's keyword comments, and a first-party plugin. A background job
//! walks the open folders, and the panel lists what it found in a tree by file; opening an item
//! opens its place in an editor. It asks for `panels`, `jobs` and `fs.read:workspace` only.
//!
//! The interactive instance reads no file: a job does, in a worker store, which shows its progress
//! in the panel itself and returns what it found as JSON ([`wire`]). One job runs at a time. A
//! scan starts when the panel is first shown; a file saved is looked in again on its own, while
//! the panel shows, or once it next does.

mod todos_core;
mod view;
mod walk;

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use todos_core::{FileKey, Globs, Hit, Keywords, Results};
use view::Bar;
use walk::{Found, Wanted};

wit_bindgen::generate!({
    // The editor's world with jobs, and the panel handler a plugin with panels exports.
    inline: "
        package tenmoku:todos;

        world todos {
            include fastedit:editor/jobs-editor-extension@1.1.0;
            export fastedit:editor/panel-handler@1.1.0;
        }
    ",
    // kiln:extension is read from its one copy, as the host's bindgen reads it.
    path: ["../../../kiln/crates/kiln-plugin/wit", "../../../crates/fe-plugin/wit"],
    world: "tenmoku:todos/todos",
    generate_all,
});

use exports::fastedit::editor::panel_handler::PanelEvent;
use fastedit::editor::language::{Location, Position};
use fastedit::editor::navigation;
use fastedit::editor::panels::{self, Tone};
use kiln::extension::events::{self, Event, EventKinds};
use kiln::extension::job_context;
use kiln::extension::jobs::{self, JobId, JobKind, JobSpec, JobState, Progress};
use kiln::extension::log::{Level, log};
use kiln::extension::settings;

/// The panel the manifest declares.
const PANEL: &str = "todos";
/// The one job: what it scans is in its args.
const SCAN: &str = "scan";
/// The saved files kept to look in again: more, and everything is.
const MAX_SAVED: usize = 500;
/// How often a job shows its progress.
const REPORT_EVERY: Duration = Duration::from_millis(250);

/// What a job is told, and returns.
mod wire {
    use super::*;

    #[derive(Serialize, Deserialize)]
    pub struct Args {
        /// The files to look in, as guest paths; none for every file.
        pub files: Option<Vec<String>>,
        /// Whether the panel lists nothing yet, so the job's view is all it shows.
        pub fresh: bool,
    }

    /// `(root, path, hits)`, a hit being `(line, start, end, label)`.
    type File = (String, String, Vec<(u32, u32, u32, String)>);

    #[derive(Serialize, Deserialize)]
    pub struct Output {
        files: Vec<File>,
        truncated: bool,
    }

    impl Output {
        pub fn of(found: Found) -> Self {
            let files = found.files.into_iter().map(|(key, hits)| {
                let hits = hits.into_iter();
                let hits = hits.map(|hit| (hit.line, hit.start, hit.end, hit.label));
                (key.root, key.path, hits.collect())
            });
            Self {
                files: files.collect(),
                truncated: found.truncated,
            }
        }

        pub fn into_found(self) -> (Vec<(FileKey, Vec<Hit>)>, bool) {
            let files = self.files.into_iter().map(|(root, path, hits)| {
                let hits = hits.into_iter().map(|(line, start, end, label)| Hit {
                    line,
                    start,
                    end,
                    label,
                });
                (FileKey { root, path }, hits.collect())
            });
            (files.collect(), self.truncated)
        }
    }

    /// A project's settings, as `settings.get` gives them.
    #[derive(Default, Deserialize)]
    #[serde(default)]
    pub struct Settings {
        pub keywords: Vec<String>,
        pub exclude: Vec<String>,
    }
}

/// The folders open and trusted, as guest paths: what the host preopened.
#[cfg(target_os = "wasi")]
fn roots() -> Vec<String> {
    (wasip2::filesystem::preopens::get_directories().into_iter())
        .map(|(_, path)| path)
        .collect()
}

#[cfg(not(target_os = "wasi"))]
fn roots() -> Vec<String> {
    Vec::new()
}

/// What `settings.get` gives for `root`: its own, or the user's while it isn't open.
fn settings_text(root: &str) -> String {
    (settings::get(Some(root)))
        .or_else(|_| settings::get(None))
        .unwrap_or_else(|error| {
            log(Level::Warn, &format!("no settings: {error:?}"));
            "{}".to_owned()
        })
}

/// A scan's job, under way.
struct Running {
    job: JobId,
    /// The files it looks in; none for all.
    files: Option<BTreeSet<String>>,
    cancelling: bool,
}

/// What changed since the last scan.
#[derive(Default)]
struct Pending {
    all: bool,
    files: BTreeSet<String>,
}

impl Pending {
    fn is_empty(&self) -> bool {
        !self.all && self.files.is_empty()
    }

    fn add(&mut self, files: impl IntoIterator<Item = String>) {
        self.files.extend(files);
        if self.files.len() > MAX_SAVED {
            self.all = true;
        }
        if self.all {
            self.files.clear();
        }
    }

    fn add_all(&mut self) {
        self.all = true;
        self.files.clear();
    }
}

/// How the last scan went wrong, if it did.
enum Ended {
    Cancelled,
    Failed(String),
}

#[derive(Default)]
struct Todos {
    results: Option<Results>,
    /// The files showing their items, by [`todos_core::FileItems::id`].
    expanded: BTreeSet<u64>,
    running: Option<Running>,
    pending: Pending,
    /// How many windows show the panel.
    shown: usize,
    ended: Option<Ended>,
    /// Why the last item asked for didn't open.
    note: Option<String>,
    /// The settings of the last full scan, to tell when they change.
    settings: Vec<String>,
}

impl Todos {
    fn show(&self) {
        let text;
        let bar = match &self.running {
            Some(running) if running.cancelling => Bar::Cancelling,
            Some(_) => Bar::Scanning("Scanning…"),
            None if roots().is_empty() => Bar::NoRoots,
            None => {
                let (summary, tone) = self.summary();
                text = summary;
                Bar::Idle { text: &text, tone }
            }
        };
        let results = self.results.as_ref();
        let view = view::panel(&bar, results, &self.expanded, self.note.as_deref());
        if let Err(error) = panels::set_view(PANEL, &view) {
            log(Level::Warn, &format!("the view was refused: {error:?}"));
        }
    }

    /// The bar's text with no scan under way.
    fn summary(&self) -> (String, Tone) {
        let found = match &self.results {
            None => None,
            Some(results) if results.is_empty() => Some("No TODOs.".to_owned()),
            Some(results) => {
                let items = view::count(results.len(), "TODO");
                let files = view::count(results.files().len(), "file");
                let only = if results.truncated { "The first " } else { "" };
                Some(format!("{only}{items} in {files}."))
            }
        };
        match (&self.ended, found) {
            (None, found) => (found.unwrap_or_default(), Tone::Muted),
            (Some(ended), found) => {
                let ended = match ended {
                    Ended::Cancelled => "Scan cancelled.".to_owned(),
                    Ended::Failed(why) => format!("Scan failed: {why}."),
                };
                match found {
                    None => (ended, Tone::Warning),
                    Some(found) => (format!("{ended} {found}"), Tone::Warning),
                }
            }
        }
    }

    /// Starts a scan of what changed, if the panel shows and none runs. Returns whether it did.
    fn scan(&mut self) -> bool {
        if self.running.is_some() || self.shown == 0 || self.pending.is_empty() {
            return false;
        }
        let roots = roots();
        if roots.is_empty() {
            return false;
        }
        let pending = std::mem::take(&mut self.pending);
        // With nothing listed yet, one file isn't what there is.
        let files = (!pending.all && self.results.is_some()).then_some(pending.files);
        if files.is_none() {
            self.settings = roots.iter().map(|root| settings_text(root)).collect();
        }
        let args = wire::Args {
            files: files.as_ref().map(|files| files.iter().cloned().collect()),
            fresh: self.results.as_ref().is_none_or(Results::is_empty),
        };
        let spec = JobSpec {
            name: SCAN.to_owned(),
            args: serde_json::to_string(&args).unwrap_or_default(),
            title: "Indexing TODOs".to_owned(),
            kind: JobKind::Index,
            cancellable: true,
            // Several folders are no one's: the job is shown in every window.
            root: <[String; 1]>::try_from(roots).ok().map(|[root]| root),
        };
        match jobs::start(&spec) {
            Ok(job) => {
                self.ended = None;
                self.running = Some(Running {
                    job,
                    files,
                    cancelling: false,
                });
            }
            Err(error) => {
                self.pending.add(files.into_iter().flatten());
                self.ended = Some(Ended::Failed(format!("{error:?}")));
            }
        }
        true
    }

    fn finished(&mut self, job: JobId, state: JobState) {
        let Some(running) = self.running.take_if(|running| running.job == job) else {
            return;
        };
        let found = match state {
            JobState::Finished(Ok(text)) => serde_json::from_str::<wire::Output>(&text)
                .map_err(|e| Ended::Failed(e.to_string())),
            JobState::Finished(Err(error)) => Err(Ended::Failed(format!("{error:?}"))),
            JobState::TimedOut => Err(Ended::Failed("it ran too long".to_owned())),
            JobState::Cancelled => Err(Ended::Cancelled),
        };
        match found {
            Ok(output) => {
                let (found, truncated) = output.into_found();
                let results = self.results.get_or_insert_default();
                match &running.files {
                    None => results.replace(found, truncated),
                    Some(_) => {
                        results.truncated |= truncated;
                        for (key, hits) in found {
                            results.set(key, hits);
                        }
                    }
                }
                // What is still listed stays expanded.
                let listed: BTreeSet<u64> = results.files().map(|(_, file)| file.id).collect();
                self.expanded.retain(|id| listed.contains(id));
                self.scan();
            }
            // Not started again by itself: Refresh does, and the next save for saved files.
            Err(ended) => {
                self.ended = Some(ended);
                self.pending.add(running.files.into_iter().flatten());
            }
        }
        self.show();
    }

    fn cancel(&mut self) {
        let Some(running) = &mut self.running else {
            return;
        };
        match jobs::cancel(running.job) {
            Ok(()) => running.cancelling = true,
            // It has ended: `job-finished` says how.
            Err(error) => log(Level::Debug, &format!("not cancelled: {error:?}")),
        }
    }

    /// Opens item `id`, or expands or collapses file `id`.
    fn activate(&mut self, id: u64) {
        let Some((key, item)) = self.results.as_ref().and_then(|results| results.find(id)) else {
            return;
        };
        let Some(item) = item else {
            let collapsed = !self.expanded.remove(&id);
            if collapsed {
                self.expanded.insert(id);
            }
            return;
        };
        let at = |byte| Position {
            line: item.hit.line,
            byte,
        };
        let location = Location {
            path: key.guest_path(),
            start: at(item.hit.start),
            end: at(item.hit.end),
        };
        self.note = match navigation::open(&location) {
            Ok(()) => None,
            Err(error) => {
                log(Level::Warn, &format!("{} didn't open: {error:?}", key.path));
                Some(format!("Can't open {}.", key.path))
            }
        };
    }

    /// What happened in the panel; true if it changed what the panel shows.
    fn event(&mut self, event: PanelEvent) -> bool {
        match event {
            PanelEvent::Shown => {
                self.shown += 1;
                // The first time, everything; a scan that failed or was cancelled waits for the
                // user.
                if self.results.is_none() && self.ended.is_none() {
                    self.pending.add_all();
                }
                if self.results.is_some() || self.ended.is_none() {
                    self.scan();
                }
            }
            PanelEvent::Hidden => {
                self.shown = self.shown.saturating_sub(1);
                return false;
            }
            PanelEvent::Activated(id) if id == view::REFRESH => {
                self.note = None;
                self.pending.add_all();
                self.scan();
            }
            PanelEvent::Activated(id) if id == view::CANCEL => self.cancel(),
            PanelEvent::Activated(id) => match id.parse() {
                Ok(id) => self.activate(id),
                Err(_) => return false,
            },
            PanelEvent::Expanded((id, expanded)) => {
                let Ok(id) = id.parse() else {
                    return false;
                };
                match expanded {
                    true => self.expanded.insert(id),
                    false => self.expanded.remove(&id),
                };
            }
            _ => return false,
        }
        true
    }

    /// What happened in the editor; true if it changed what the panel shows.
    fn editor_event(&mut self, event: Event) -> bool {
        match event {
            Event::BufferSaved(saved) => self.pending.add([saved.path]),
            // Saves may be among what was dropped.
            Event::Lagged(_) => self.pending.add_all(),
            Event::ConfigReloaded => {
                let now: Vec<String> = roots().iter().map(|root| settings_text(root)).collect();
                if self.settings.is_empty() || now == self.settings {
                    return false;
                }
                self.pending.add_all();
            }
            _ => return false,
        }
        // Before the first scan there is nothing to bring up to date.
        self.results.is_some() && self.scan()
    }
}

thread_local! {
    static TODOS: RefCell<Todos> = RefCell::default();
}

struct Plugin;

impl Guest for Plugin {
    fn init() -> Result<(), Error> {
        events::subscribe(EventKinds::BUFFER_SAVED | EventKinds::CONFIG_RELOADED)?;
        TODOS.with_borrow(Todos::show);
        Ok(())
    }

    fn shutdown() {}
}

impl exports::kiln::extension::command_handler::Guest for Plugin {
    fn run_command(id: String, _args: String) -> Result<(), Error> {
        Err(Error::NotFound(id))
    }
}

impl exports::kiln::extension::event_handler::Guest for Plugin {
    fn handle_events(events: Vec<Event>) {
        TODOS.with_borrow_mut(|todos| {
            let mut changed = false;
            for event in events {
                changed |= todos.editor_event(event);
            }
            if changed {
                todos.show();
            }
        });
    }
}

impl exports::fastedit::editor::panel_handler::Guest for Plugin {
    fn on_event(panel: String, event: PanelEvent) {
        if panel != PANEL {
            return;
        }
        TODOS.with_borrow_mut(|todos| {
            if todos.event(event) {
                todos.show();
            }
        });
    }
}

impl exports::kiln::extension::job_handler::Guest for Plugin {
    fn job_finished(job: JobId, state: JobState) {
        TODOS.with_borrow_mut(|todos| todos.finished(job, state));
    }
}

/// A scan in its worker store, showing its progress.
struct Scan {
    /// Whether the panel shows the progress and nothing else.
    fresh: bool,
    reported: Option<Instant>,
}

impl walk::Job for Scan {
    fn cancelled(&mut self) -> bool {
        job_context::cancelled()
    }

    fn progress(&mut self, found: &Found) {
        let now = Instant::now();
        if (self.reported).is_some_and(|last| now.duration_since(last) < REPORT_EVERY) {
            return;
        }
        self.reported = Some(now);
        let files = view::count(found.read as usize, "file");
        let items = view::count(found.items, "TODO");
        let message = format!("{files} read, {items}");
        job_context::report(&Progress {
            fraction: None,
            message: Some(message.clone()),
        });
        let text = format!("Scanning… {message}.");
        let bar = Bar::Scanning(&text);
        let shown = match self.fresh {
            true => panels::set_view(PANEL, &view::panel(&bar, None, &BTreeSet::new(), None)),
            false => panels::patch(PANEL, view::BAR, &view::bar(&bar)),
        };
        if let Err(error) = shown {
            log(Level::Debug, &format!("no progress shown: {error:?}"));
        }
    }
}

impl exports::kiln::extension::job_runner::Guest for Plugin {
    fn run_job(
        _job: JobId,
        name: String,
        args: String,
        _root: Option<String>,
    ) -> Result<String, Error> {
        if name != SCAN {
            return Err(Error::NotFound(name));
        }
        let args: wire::Args = (serde_json::from_str(&args))
            .map_err(|error| Error::InvalidArgument(error.to_string()))?;
        let roots = roots();
        let wanted: Vec<Wanted> = (roots.iter())
            .map(|root| {
                let settings: wire::Settings =
                    serde_json::from_str(&settings_text(root)).unwrap_or_default();
                Wanted {
                    keywords: Keywords::new(settings.keywords),
                    exclude: Globs::new(settings.exclude.iter().map(String::as_str)),
                }
            })
            .collect();
        let mut found = Found::default();
        let mut scan = Scan {
            fresh: args.fresh,
            reported: None,
        };
        match args.files {
            None => {
                for (root, wanted) in roots.iter().zip(&wanted) {
                    if walk::walk(root, &roots, wanted, &mut found, &mut scan).is_break() {
                        break;
                    }
                }
            }
            Some(files) => {
                for file in files {
                    // The innermost folder it is in.
                    let within = (roots.iter().zip(&wanted))
                        .filter_map(|(root, wanted)| {
                            let path = file.strip_prefix(root.trim_end_matches('/'))?;
                            Some((root, path.strip_prefix('/')?, wanted))
                        })
                        .max_by_key(|(root, ..)| root.len());
                    let Some((root, path, wanted)) = within else {
                        continue;
                    };
                    if walk::one(root, path, wanted, &mut found, &mut scan).is_break() {
                        break;
                    }
                }
            }
        }
        if job_context::cancelled() {
            // The host tells of the job as cancelled, whatever it returns.
            log(
                Level::Info,
                &format!("scan cancelled after {} files", found.read),
            );
            return Err(Error::Failed("cancelled".to_owned()));
        }
        serde_json::to_string(&wire::Output::of(found))
            .map_err(|error| Error::Failed(error.to_string()))
    }
}

export!(Plugin);
