//! Consent for the programs a project's task and launch files run (security
//! review F2): the entries of its `.tenmoku/tasks.toml`, its
//! `.tenmoku/launch.toml` and its `.vscode/launch.json`. A plugin with
//! `fs.write` can write all three under a trusted root.
//!
//! - **What's consented to.** An entry's [`Runs`], by its file and name:
//!   its shell line or program, arguments, folder and environment, and for a
//!   launch configuration its adapter, request, pre-launch task and the
//!   settings passed to the adapter. What doesn't change what runs (a task's
//!   group, default and problem matcher; a configuration's console and stop
//!   on entry) isn't part of it.
//! - **Trusting the folder consents to what's there.** As a window's root
//!   becomes trusted ([`init`]) and its folder has no record in the consent
//!   file ([`crate::CONSENT_FILE`]), each entry of the three files is
//!   granted and the record made, even with no entries. A folder trusted
//!   before records were kept gets one the same way. One the user stops
//!   trusting loses it ([`forget_untrusted`]), so trusting it again
//!   consents again. A folder trusted only by an ancestor's decision, never
//!   decided on itself, consents to nothing: its record is made with no
//!   grants, so each entry asks before its first run.
//! - **It's what's there before a plugin can write.** The files are read on
//!   the main thread, in the handler of the window's [`TrustChanged`]. A
//!   plugin with `fs` reaches the folder only by a call that handlers of that
//!   event defer ([`crate::plugin_host::workspace_changed`]), which runs
//!   once they all have. A file that isn't a regular one, or is over
//!   [`MAX_FILE`], isn't read: nothing in it is granted.
//! - **A new or changed one asks before it runs.** [`gate`] holds it until
//!   the user answers the native prompt ([`crate::lsp_consent_prompt`]):
//!   Allow grants it and runs it; Don't Allow keeps it from running, unasked
//!   until it changes again. What was granted before stays granted until
//!   something else is.
//! - **Every start is gated.** A task's by [`Workbench::run_task`]'s route
//!   (the picker, `:make`, the run widget, a pre-launch task), a launch
//!   configuration's by the debugger's. The Changes panel's automatic
//!   pre-commit checks never ask: one not granted says so and doesn't run.
//!
//! Only an entry read from one of the folder's files is gated: every read
//! notes the folder and what each entry runs ([`note_tasks`],
//! [`note_launches`]), and the gate applies to those. The tasks and
//! configurations the editor makes itself (a test's, a debug test's)
//! aren't, though they may be shaped alike, nor are those detected from
//! build files. One made to run exactly what the folder's file says, under
//! its name, is that entry. Whatever changes what an entry runs between its
//! read and its start has to note it too. The consent is to the value that's
//! run, so a file written again while its picker or prompt is open changes
//! nothing.
//!
//! A record is keyed by the folder's canonical path. A consent file that
//! can't be read counts as a record with no grants, and isn't written over.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs, io,
    path::{Path, PathBuf},
    sync::{LazyLock, Mutex, PoisonError},
};

use gpui::{
    AnyWindowHandle, App, BorrowAppContext as _, Context, EntityId, Global, WeakEntity, Window,
    WindowId,
};
use kiln::core::trust::canonical;
use kiln_l10n::tr;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{
    RootChanged, RootClosed, TrustChanged, Workbench,
    launch_defs::{self, AdapterRef, Cwd, LaunchConfig, PreLaunch, Program, Request},
    lsp_consent::{ConsentStore, Decision, consent_file},
    task_commands::Files,
    task_defs::{self, TASKS_FILE, TaskCommand},
    workbench::toast::Toast,
};

/// What an entry runs: the consent is to this.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub(crate) struct Runs {
    /// A task's line for the shell.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) shell: Option<String>,
    /// The program a task runs directly, or a configuration debugs, as
    /// written.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) program: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) args: Vec<String>,
    /// The folder it runs in, from the root (empty for the root itself), or
    /// as written, with the variables a start expands.
    #[serde(default)]
    pub(crate) cwd: String,
    /// A configuration's adapter, as written.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) adapter: Option<String>,
    /// Whether a configuration attaches to a process.
    #[serde(default)]
    pub(crate) attach: bool,
    /// The task a configuration runs first, by its label.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) pre_launch_task: Option<String>,
    /// What a configuration passes to its adapter as written, as JSON with
    /// its keys in order.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) adapter_args: Option<String>,
    /// What it adds to the environment. Last, being a table.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) env: BTreeMap<String, String>,
}

/// The decisions on one entry.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct RunEntry {
    /// Its file, from the folder.
    pub(crate) file: String,
    /// Its label or name.
    pub(crate) name: String,
    /// What it was last allowed to run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) granted: Option<Runs>,
    /// What the user last refused it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) declined: Option<Runs>,
}

/// A folder, seen trusted, and the decisions on its entries. Its being here
/// at all says its entries were consented to when it was trusted: one added
/// after asks.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct FolderRecord {
    /// Canonical.
    pub(crate) folder: PathBuf,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) entry: Vec<RunEntry>,
}

impl FolderRecord {
    fn find(&self, file: &str, name: &str) -> Option<&RunEntry> {
        self.entry
            .iter()
            .find(|entry| entry.file == file && entry.name == name)
    }

    /// This, with each decision `later` holds over this one's on the same
    /// thing.
    pub(crate) fn lay_over(&mut self, later: FolderRecord) {
        for new in later.entry {
            let old = self
                .entry
                .iter_mut()
                .find(|old| old.file == new.file && old.name == new.name);
            match old {
                Some(old) => {
                    if new.granted.is_some() {
                        old.granted = new.granted;
                        old.declined = None;
                    }
                    if new.declined.is_some() {
                        old.declined = new.declined;
                    }
                }
                None => self.entry.push(new),
            }
        }
        self.entry
            .sort_by(|a, b| (&a.file, &a.name).cmp(&(&b.file, &b.name)));
    }
}

/// An entry about to run.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Subject {
    /// Its file, from the folder.
    pub(crate) file: &'static str,
    pub(crate) name: String,
    pub(crate) runs: Runs,
}

/// What the user is asked: whether an entry of a folder may run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Question {
    /// Canonical.
    pub(crate) folder: PathBuf,
    pub(crate) subject: Subject,
    /// What it was allowed to run before.
    pub(crate) previous: Option<Runs>,
}

impl Question {
    /// Its file's path and its entry's name, as the prompt keys what it
    /// asks about.
    pub(crate) fn key(&self) -> (PathBuf, String) {
        (
            self.folder.join(self.subject.file),
            self.subject.name.clone(),
        )
    }
}

/// What has been read from folders' files this process, by the folder as the
/// read was given it: only these are gated.
static READ: LazyLock<Mutex<HashSet<(PathBuf, Subject)>>> = LazyLock::new(Mutex::default);

fn note(root: &Path, subjects: impl Iterator<Item = Subject>) {
    let mut read = READ.lock().unwrap_or_else(PoisonError::into_inner);
    read.extend(subjects.map(|subject| (root.to_owned(), subject)));
}

/// Notes the tasks file's entries among `tasks`, read from the folder
/// `root`, as every read of it does.
pub(crate) fn note_tasks(root: &Path, tasks: &[task_defs::Task]) {
    let file = tasks
        .iter()
        .filter(|task| task.source == task_defs::Source::File);
    note(root, file.map(|task| tasks_entry(task, &[root])));
}

/// Notes the launch files' configurations among `configs`, read from the
/// folder `root`, as every read of them does.
pub(crate) fn note_launches(root: &Path, configs: &[LaunchConfig]) {
    let entries = configs
        .iter()
        .filter_map(|config| Some(launch_entry(launch_file(config)?, config, &[root])));
    note(root, entries);
}

/// `subject`, if it was read from the files of a folder known as `roots`.
fn read_from(roots: &[&Path], subject: Subject) -> Option<Subject> {
    let read = READ.lock().unwrap_or_else(PoisonError::into_inner);
    let mut entry = (PathBuf::new(), subject);
    roots
        .iter()
        .any(|root| {
            entry.0 = root.to_path_buf();
            read.contains(&entry)
        })
        .then_some(entry.1)
}

/// `path` from the first of `roots` it's under, else as it is.
fn from_root(path: &Path, roots: &[&Path]) -> String {
    roots
        .iter()
        .find_map(|root| path.strip_prefix(root).ok())
        .unwrap_or(path)
        .to_string_lossy()
        .into_owned()
}

/// What `task`, run in a folder known as `roots`, is to be consented to as:
/// `None` unless it's that folder's tasks file's.
pub(crate) fn task_subject(task: &task_defs::Task, roots: &[&Path]) -> Option<Subject> {
    if task.source != task_defs::Source::File {
        return None;
    }
    read_from(roots, tasks_entry(task, roots))
}

fn tasks_entry(task: &task_defs::Task, roots: &[&Path]) -> Subject {
    let (shell, program, args) = match &task.command {
        TaskCommand::Shell(line) => (Some(line.clone()), None, Vec::new()),
        TaskCommand::Argv(argv) => (
            None,
            argv.first().cloned(),
            argv.iter().skip(1).cloned().collect(),
        ),
    };
    Subject {
        file: TASKS_FILE,
        name: task.label.clone(),
        runs: Runs {
            shell,
            program,
            args,
            cwd: from_root(&task.cwd, roots),
            env: task.env.clone(),
            ..Runs::default()
        },
    }
}

/// The launch file `config` came from, if one.
fn launch_file(config: &LaunchConfig) -> Option<&'static str> {
    match config.source {
        launch_defs::Source::File => Some(launch_defs::LAUNCH_FILE),
        launch_defs::Source::LaunchJson => Some(launch_defs::LAUNCH_JSON),
        launch_defs::Source::Detected => None,
    }
}

/// What `config`, started in a folder known as `roots`, is to be consented
/// to as: `None` unless it's from that folder's launch files. `config` is as
/// read, without the arguments a start adds.
pub(crate) fn launch_subject(config: &LaunchConfig, roots: &[&Path]) -> Option<Subject> {
    let file = launch_file(config)?;
    read_from(roots, launch_entry(file, config, roots))
}

fn launch_entry(file: &'static str, config: &LaunchConfig, roots: &[&Path]) -> Subject {
    let adapter = match &config.adapter {
        AdapterRef::Named { written, .. } => written,
        AdapterRef::DefaultFor(language) => language,
    };
    let program = config.program.as_ref().map(|program| match program {
        Program::Written(written) => written.clone(),
        Program::CargoArtifact { bin } => bin.clone(),
    });
    let cwd = match &config.cwd {
        Cwd::At(path) => from_root(path, roots),
        Cwd::Expand(written) => written.clone(),
    };
    let pre_launch_task = config.pre_launch.as_ref().map(|first| match first {
        PreLaunch::Task(label) => label.clone(),
        PreLaunch::CargoBuild(argv) => argv.join(" "),
    });
    let adapter_args = (!config.adapter_args.is_empty())
        .then(|| in_order(&Value::Object(config.adapter_args.clone())).to_string());
    Subject {
        file,
        name: config.name.clone(),
        runs: Runs {
            shell: None,
            program,
            args: config.args.clone(),
            cwd,
            adapter: Some(adapter.clone()),
            attach: matches!(config.request, Request::Attach(_)),
            pre_launch_task,
            adapter_args,
            env: config.env.clone(),
        },
    }
}

/// `value` with every object's keys in order, so that two that differ only
/// in their order read the same.
fn in_order(value: &Value) -> Value {
    match value {
        Value::Object(map) => {
            let sorted: BTreeMap<&String, Value> = map
                .iter()
                .map(|(key, value)| (key, in_order(value)))
                .collect();
            Value::Object(
                sorted
                    .into_iter()
                    .map(|(key, value)| (key.clone(), value))
                    .collect(),
            )
        }
        Value::Array(items) => Value::Array(items.iter().map(in_order).collect()),
        other => other.clone(),
    }
}

/// What hears the answer to a held start: whether it was allowed.
type Then = Box<dyn FnOnce(&mut Workbench, bool, &mut Window, &mut Context<Workbench>)>;

/// A held start waiting for the user's answer.
struct Ask {
    window: AnyWindowHandle,
    workbench: WeakEntity<Workbench>,
    question: Question,
    then: Then,
}

/// The folders' records and the starts waiting on the user. Changes with
/// each, so a view can observe it.
#[derive(Default)]
pub(crate) struct RunConsent {
    /// Each folder's record, as read, with this session's decisions.
    folders: HashMap<PathBuf, FolderRecord>,
    asks: Vec<Ask>,
    /// Bumped with each decision.
    decisions: u64,
}

impl Global for RunConsent {}

/// Has each window's root read into its record as it becomes trusted, and
/// the window's held starts given up as its root or its trust goes.
pub(crate) fn init(cx: &mut App) {
    cx.observe_new(|_: &mut Workbench, _, cx| {
        cx.subscribe_self(|workbench, TrustChanged(trusted), cx| {
            match workbench.root().filter(|_| *trusted) {
                // Now, not later: see the module's docs.
                Some(root) => load(&canonical(root), cx),
                None => give_up_window(cx.entity_id(), cx),
            }
        })
        .detach();
        cx.subscribe_self(|_, _: &RootChanged, cx| give_up_window(cx.entity_id(), cx))
            .detach();
        cx.subscribe_self(|_, _: &RootClosed, cx| give_up_window(cx.entity_id(), cx))
            .detach();
    })
    .detach();
}

/// What the files are read through: under test, the fake files a test
/// gives, and none where it gives none.
fn files(cx: &App) -> Option<Files> {
    #[cfg(test)]
    return (cx.try_global::<crate::task_commands::TestFiles>()).map(|files| files.0.clone());
    #[cfg(not(test))]
    Some(crate::task_commands::project_files(cx))
}

/// The most of a task or launch file that's read for a record.
const MAX_FILE: u64 = 4 * 1024 * 1024;

/// Project files read on the main thread: only a regular file, up to
/// [`MAX_FILE`], so that no file a folder holds can stall it.
struct Bounded(Files);

impl task_defs::ProjectFiles for Bounded {
    fn read_to_string(&self, path: &Path) -> io::Result<String> {
        match fs::metadata(path) {
            Ok(found) if !found.is_file() || found.len() > MAX_FILE => {
                Err(io::ErrorKind::InvalidData.into())
            }
            _ => self.0.read_to_string(path),
        }
    }

    fn exists(&self, path: &Path) -> bool {
        self.0.exists(path)
    }
}

/// Reads `folder`'s record into the session, if it's trusted and not read
/// yet: from the consent file, or, with none there, made of what the
/// folder's files hold now. Blocks on those reads (see the module's docs).
fn load(folder: &Path, cx: &mut App) {
    let loaded = cx
        .try_global::<RunConsent>()
        .is_some_and(|state| state.folders.contains_key(folder));
    if loaded || kiln_shell::trust::decided(folder, cx) != Some(true) {
        return;
    }
    let Some(files) = files(cx) else {
        return;
    };
    let consent = consent_file(cx).map(ConsentStore::new);
    let on_disk = match &consent {
        Some(consent) => consent.folder(folder),
        None => Ok(None),
    };
    let empty = FolderRecord {
        folder: folder.to_owned(),
        entry: Vec::new(),
    };
    let record = match on_disk {
        Ok(Some(record)) => record,
        // Only a folder with no record has what's there consented to, and
        // only one the user trusted itself.
        Ok(None) => {
            let mut first = empty;
            if kiln_shell::trust::decided_itself(folder, cx) == Some(true) {
                let registry = crate::debug_session::launch_registry(cx);
                first.lay_over(FolderRecord {
                    folder: folder.to_owned(),
                    entry: there(&Bounded(files), folder, &registry),
                });
            }
            match &consent {
                Some(consent) => consent.first_folder(first.clone()).unwrap_or_else(|error| {
                    log::error!(
                        "can't record {}'s tasks and launch configurations: {error}",
                        folder.display()
                    );
                    first
                }),
                None => first,
            }
        }
        Err(error) => {
            log::warn!("{error}; asking about the project's tasks again");
            empty
        }
    };
    cx.default_global::<RunConsent>()
        .folders
        .insert(folder.to_owned(), record);
}

/// Every entry of `folder`'s task and launch files, granted.
fn there(
    files: &dyn task_defs::ProjectFiles,
    folder: &Path,
    registry: &fe_dap::Registry,
) -> Vec<RunEntry> {
    let tasks = task_defs::file_entries(files, folder);
    let configs = launch_defs::file_entries(files, folder, registry);
    let tasks = tasks.iter().map(|task| tasks_entry(task, &[folder]));
    let configs = configs
        .iter()
        .filter_map(|config| Some(launch_entry(launch_file(config)?, config, &[folder])));
    tasks
        .chain(configs)
        .map(|subject| RunEntry {
            file: subject.file.to_owned(),
            name: subject.name,
            granted: Some(subject.runs),
            declined: None,
        })
        .collect()
}

/// What a start refused for its entry `name` says.
pub(crate) fn refused_toast(name: &str) -> Toast {
    Toast::warning(tr!(
        "workbench-extensions-run-consent-declined",
        name = name
    ))
}

/// Whether a start may go ahead.
pub(crate) enum Gate {
    Run,
    /// The user refused this entry as it is now.
    Refused(String),
    /// Not until the user answers: [`Question::hold`] asks. Dropped, nothing
    /// is asked.
    Ask(Box<Question>),
}

/// Whether `subjects`, of the trusted canonical `folder`, may all run now:
/// if not, why the first that may not can't. Asks nothing itself.
pub(crate) fn gate(folder: &Path, subjects: &[Subject], cx: &mut App) -> Gate {
    if subjects.is_empty() {
        return Gate::Run;
    }
    // Read as the folder became trusted, unless the records were replaced
    // since.
    load(folder, cx);
    // With nothing to read it through, nothing is granted.
    let record = cx
        .try_global::<RunConsent>()
        .and_then(|state| state.folders.get(folder));
    for subject in subjects {
        let entry = record.and_then(|record| record.find(subject.file, &subject.name));
        let granted = entry.and_then(|entry| entry.granted.as_ref());
        if granted == Some(&subject.runs) {
            continue;
        }
        if entry.and_then(|entry| entry.declined.as_ref()) == Some(&subject.runs) {
            return Gate::Refused(subject.name.clone());
        }
        return Gate::Ask(Box::new(Question {
            folder: folder.to_owned(),
            subject: subject.clone(),
            previous: granted.cloned(),
        }));
    }
    Gate::Run
}

impl Question {
    /// Holds a start in `window` until this is answered, then calls `then`:
    /// with `true` once it's allowed, to try the start again, which gates it
    /// again, or `false` once it's refused, or given up for a newer one.
    pub(crate) fn hold(
        self,
        window: &mut Window,
        cx: &mut Context<Workbench>,
        then: impl FnOnce(&mut Workbench, bool, &mut Window, &mut Context<Workbench>) + 'static,
    ) {
        let ask = Ask {
            window: window.window_handle(),
            workbench: cx.weak_entity(),
            question: self,
            then: Box::new(then),
        };
        cx.default_global::<RunConsent>();
        let again = cx.update_global::<RunConsent, _>(|state, _| {
            let same = |old: &Ask| {
                old.window == ask.window && old.question.subject == ask.question.subject
            };
            let (again, kept) = std::mem::take(&mut state.asks)
                .into_iter()
                .partition::<Vec<_>, _>(same);
            state.asks = kept;
            state.asks.push(ask);
            again
        });
        for old in again {
            answer(old, false, cx);
        }
    }
}

/// Tells `ask` its answer, once the current update is done.
fn answer(ask: Ask, allowed: bool, cx: &mut App) {
    cx.defer(move |cx| {
        let Ask {
            window,
            workbench,
            then,
            ..
        } = ask;
        window
            .update(cx, |_, window, cx| {
                workbench
                    .update(cx, |workbench, cx| then(workbench, allowed, window, cx))
                    .ok();
            })
            .ok();
    });
}

/// Takes the asks `leaving` picks, telling each it's refused.
fn give_up(leaving: impl Fn(&Ask) -> bool, cx: &mut App) {
    let any = cx
        .try_global::<RunConsent>()
        .is_some_and(|state| state.asks.iter().any(&leaving));
    if !any {
        return;
    }
    let left = cx.update_global::<RunConsent, _>(|state, _| {
        let (left, kept) = std::mem::take(&mut state.asks)
            .into_iter()
            .partition::<Vec<_>, _>(&leaving);
        state.asks = kept;
        left
    });
    for ask in left {
        answer(ask, false, cx);
    }
}

fn give_up_window(workbench: EntityId, cx: &mut App) {
    give_up(|ask| ask.workbench.entity_id() == workbench, cx);
}

/// The first question `window` waits on that isn't among `asked`, by key.
pub(crate) fn waiting(
    window: WindowId,
    asked: &HashSet<(PathBuf, String)>,
    cx: &App,
) -> Option<Question> {
    cx.try_global::<RunConsent>()?
        .asks
        .iter()
        .filter(|ask| ask.window.window_id() == window)
        .map(|ask| &ask.question)
        .find(|question| !asked.contains(&question.key()))
        .cloned()
}

/// Records the user's answer to `question`, then tells every start waiting
/// on the same thing, in any window. Written to the consent file before this
/// returns, and holds for the session even if that write fails, which is
/// returned. Nothing for a folder forgotten since it was asked.
pub(crate) fn decide(cx: &mut App, question: &Question, allowed: bool) -> io::Result<()> {
    let Question {
        folder, subject, ..
    } = question;
    let decision = if allowed {
        Decision::Granted
    } else {
        Decision::Declined
    };
    let runs = Some(subject.runs.clone());
    let changes = FolderRecord {
        folder: folder.clone(),
        entry: vec![RunEntry {
            file: subject.file.to_owned(),
            name: subject.name.clone(),
            granted: runs.clone().filter(|_| decision == Decision::Granted),
            declined: runs.filter(|_| decision == Decision::Declined),
        }],
    };
    cx.default_global::<RunConsent>();
    let kept = cx.update_global::<RunConsent, _>(|state, _| {
        let Some(record) = state.folders.get_mut(folder) else {
            return false;
        };
        record.lay_over(changes.clone());
        state.decisions += 1;
        true
    });
    let written = match consent_file(cx).filter(|_| kept) {
        Some(consent) => ConsentStore::new(&consent)
            .record_folder(changes)
            .inspect_err(|error| {
                log::error!(
                    "can't record the decision on {}'s {} in {}: {error}",
                    folder.display(),
                    subject.name,
                    consent.display()
                );
            }),
        None => Ok(()),
    };
    let answered = cx.update_global::<RunConsent, _>(|state, _| {
        let (answered, waiting) = std::mem::take(&mut state.asks)
            .into_iter()
            .partition::<Vec<_>, _>(|ask| {
                ask.question.folder == *folder && ask.question.subject == *subject
            });
        state.asks = waiting;
        answered
    });
    for ask in answered {
        answer(ask, allowed && kept, cx);
    }
    written
}

/// How many decisions have been made.
pub(crate) fn decisions(cx: &App) -> u64 {
    cx.try_global::<RunConsent>()
        .map_or(0, |state| state.decisions)
}

/// Forgets the records, here and in the consent file, and the held starts,
/// of the folders `untrusted` picks.
pub(crate) fn forget_untrusted(untrusted: &dyn Fn(&Path) -> bool, cx: &mut App) {
    if cx.has_global::<RunConsent>() {
        cx.update_global::<RunConsent, _>(|state, _| {
            state.folders.retain(|folder, _| !untrusted(folder));
        });
        give_up(|ask| untrusted(&ask.question.folder), cx);
    }
    if let Some(consent) = consent_file(cx)
        && let Err(error) = ConsentStore::new(&consent).forget_folders(untrusted)
    {
        log::error!(
            "can't forget untrusted folders' tasks in {}: {error}",
            consent.display()
        );
    }
}

/// Forgets this session's records, as the consent file is replaced.
pub(crate) fn reset(cx: &mut App) {
    if cx.has_global::<RunConsent>() {
        cx.update_global::<RunConsent, _>(|state, _| state.folders.clear());
        give_up(|_| true, cx);
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn runs(program: &str) -> Runs {
        Runs {
            program: Some(program.to_owned()),
            ..Runs::default()
        }
    }

    fn record(granted: Option<&str>, declined: Option<&str>) -> FolderRecord {
        FolderRecord {
            folder: "/p".into(),
            entry: vec![RunEntry {
                file: TASKS_FILE.to_owned(),
                name: "build".to_owned(),
                granted: granted.map(runs),
                declined: declined.map(runs),
            }],
        }
    }

    #[test]
    fn a_refusal_keeps_the_grant_and_a_grant_clears_the_refusal() {
        let mut kept = record(Some("a"), None);
        kept.lay_over(record(None, Some("b")));
        assert_eq!(kept, record(Some("a"), Some("b")));
        kept.lay_over(record(Some("b"), None));
        assert_eq!(kept, record(Some("b"), None));
    }

    #[test]
    fn a_folders_first_record_is_never_written_over_and_reads_back() {
        let dir = tempfile::tempdir().unwrap();
        let store = ConsentStore::new(dir.path().join("consent.toml"));
        let mut first = record(Some("a"), None);
        let entry = &mut first.entry[0];
        entry.granted.as_mut().unwrap().env = [("A".to_owned(), "1".to_owned())].into();
        assert_eq!(store.first_folder(first.clone()).unwrap(), first);
        let later = record(Some("b"), None);
        assert_eq!(store.first_folder(later).unwrap(), first);
        assert_eq!(store.folder(Path::new("/p")).unwrap(), Some(first));
        store.forget_folders(|_| true).unwrap();
        assert_eq!(store.folder(Path::new("/p")).unwrap(), None);
    }

    /// Reads any file that's asked for.
    struct Anything;

    impl task_defs::ProjectFiles for Anything {
        fn read_to_string(&self, _: &Path) -> io::Result<String> {
            Ok(String::new())
        }

        fn exists(&self, _: &Path) -> bool {
            true
        }
    }

    #[test]
    fn a_record_reads_no_folder_or_oversized_file() {
        use task_defs::ProjectFiles as _;
        let dir = tempfile::tempdir().unwrap();
        let files = Bounded(std::sync::Arc::new(Anything));
        let large = dir.path().join("large");
        fs::File::create(&large)
            .unwrap()
            .set_len(MAX_FILE + 1)
            .unwrap();
        for path in [dir.path(), &large] {
            let read = files.read_to_string(path).map_err(|error| error.kind());
            assert_eq!(read, Err(io::ErrorKind::InvalidData), "{path:?}");
        }
    }

    #[test]
    fn adapter_settings_in_another_order_are_the_same() {
        let one = json!({"b": [{"d": 1, "c": 2}], "a": 3});
        let other = json!({"a": 3, "b": [{"c": 2, "d": 1}]});
        assert_eq!(in_order(&one).to_string(), in_order(&other).to_string());
        assert_eq!(in_order(&one).to_string(), r#"{"a":3,"b":[{"c":2,"d":1}]}"#);
    }
}
