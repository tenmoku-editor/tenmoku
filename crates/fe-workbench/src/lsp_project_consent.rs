//! Consent for the language servers a project's settings file runs
//! (security review F2): a `[lsp.servers.<name>]` table in a trusted root's
//! `.tenmoku/settings.toml` whose `command`, `args` or `env` makes what the
//! server runs other than the user's settings and the built-ins would; its
//! `lsp.python_environment`, which picks where Python's servers' programs
//! are found; and the content of the workspace files such a server runs
//! (run_files.rs), which a write under the root changes with no settings
//! change at all.
//!
//! - **Trusting the folder consents to what's there.** The first trusted
//!   read of a project file that has no record in the consent file
//!   ([`super::CONSENT_FILE`]) grants each of its servers what it runs then,
//!   its Python environment and the files those run, and makes the file's
//!   record, even with no servers. A folder is first
//!   trusted with no record: one the user decides isn't trusted, or under
//!   a folder they decide isn't, loses its record as the decision is made
//!   or as a window next opens a root ([`forget_untrusted`]), so trusting
//!   it again consents again. A folder trusted before records were kept
//!   gets one on its first read. Reopening a folder that stayed trusted
//!   compares with its record.
//! - **Unless only an ancestor's trust covers it.** A folder the user never
//!   decided on itself, trusted by an ancestor's decision (a repository
//!   cloned under a trusted `~/code`, say), was never shown to them: its
//!   file's first record has no grants, so each server it makes run asks
//!   as a new one does.
//! - **A new or changed one waits.** A later read (the watcher, a reload,
//!   a later session) of a file with a record doesn't hand the manager a
//!   server whose command, arguments or environment has no grant: it keeps
//!   what was granted, or doesn't run if nothing was, and is
//!   [pending](pending_project_consents), asked about in the root's windows
//!   ([`crate::lsp_consent_prompt`]). Allowing it grants that and starts it;
//!   Don't Allow keeps it from running, unasked until it changes again.
//! - **So does a changed environment.** A project `lsp.python_environment`
//!   other than the user's, with no grant, is pending likewise: Python's
//!   servers run in the one granted before, or, if none was, don't run until
//!   it's allowed.
//! - **So does a changed file.** For each server with a consented command,
//!   arguments or environment, and for each of Python's in a consented
//!   environment, the files it runs are read at each trusted read, and again
//!   by the launch gate at each launch ([`runs_consented_files`]). One that
//!   differs from what was consented to keeps the server from starting until
//!   it's allowed. A record made before files were kept holds none, so its
//!   servers ask once for any file they run.
//! - **So does a program from a detected environment.** A Python server
//!   whose program resolves under the root's `.venv` or `venv`, found with
//!   no setting, is the project's too: its files are recorded at trust and
//!   checked as above, so one written or changed since waits. An
//!   environment elsewhere (`VIRTUAL_ENV`, say) isn't checked.
//! - Settings that don't change what runs (`enabled`, `languages`,
//!   initialization options, root markers…) apply as they are.
//!
//! The record is keyed by the project file's path under the root's
//! canonical path, as the workbench builds it, never by resolving the file
//! itself: a symlinked `.tenmoku` can't move it to a key with no record.
//! A consent file that can't be read counts as a record with no grants, so
//! nothing new runs unasked, and isn't written over
//! ([`ConsentStore`]'s writes fail instead). A project file seen with a
//! record this session keeps having one, even if the consent file loses
//! it.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

use fe_config::{
    project_settings_path,
    settings::{LspServerSettings, LspSettings, PythonServer},
};
use fe_lsp::ServerSpec;
use gpui::{App, BorrowAppContext as _, Global};

use super::{
    ConsentStore, Decision, EnvironmentEntry, FilesEntry, Invocation, ProjectEntry,
    ProjectInvocation, ProjectRecord, RunFiles, consent_file,
};

#[path = "lsp_project_consent/run_files.rs"]
mod run_files;
#[cfg(test)]
#[path = "lsp_project_consent/what_runs.rs"]
mod what_runs;

/// What a project file waits for the user's decision on.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct PendingProjectConsent {
    /// The project settings file, as the record is keyed.
    pub(crate) file: PathBuf,
    pub(crate) subject: Subject,
    /// The user declined this very thing: it isn't asked about again.
    pub(crate) declined: bool,
}

/// What's asked about.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Subject {
    /// A server's command, arguments or environment.
    Server(Box<ServerChange>),
    /// The `lsp.python_environment` the file sets.
    Environment {
        environment: String,
        /// The one granted before, which Python's servers run in until the
        /// user decides.
        previous: Option<String>,
        /// What each of Python's servers would run from the workspace in
        /// it: consented to with it.
        files: BTreeMap<String, RunFiles>,
    },
    /// The workspace files a server runs.
    Files {
        server: String,
        /// What it runs in all, as the prompt shows it.
        runs: ProjectInvocation,
        /// What it would run from the workspace now: the consent is to this.
        files: RunFiles,
        /// Those that differ from what was consented to.
        changed: Vec<String>,
    },
}

/// A server's command, arguments or environment waiting for consent.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ServerChange {
    /// The server's name.
    pub(crate) server: String,
    /// What the settings make it run: the consent is to this.
    pub(crate) invocation: ProjectInvocation,
    /// What was granted before it changed, which is what runs until the
    /// user decides.
    pub(crate) previous: Option<ProjectInvocation>,
    /// What it would run in all, as the prompt shows it: `invocation` over
    /// the extension's server of its name ([`ProjectInvocation::over`]).
    pub(crate) runs: ProjectInvocation,
    /// `previous` in all, likewise.
    pub(crate) ran: Option<ProjectInvocation>,
    /// What it would run from the workspace: consented to with it.
    pub(crate) files: RunFiles,
}

/// The name an environment's question goes by, where a server's goes by the
/// server's.
const ENVIRONMENT_KEY: &str = "lsp.python_environment";

impl PendingProjectConsent {
    /// Its file and server, as the prompt keys what it asks about.
    pub(crate) fn key(&self) -> (PathBuf, String) {
        let name = match &self.subject {
            Subject::Server(change) => &change.server,
            Subject::Environment { .. } => ENVIRONMENT_KEY,
            Subject::Files { server, .. } => server,
        };
        (self.file.clone(), name.to_owned())
    }
}

impl ProjectInvocation {
    /// What `server`'s settings run.
    fn of(server: &LspServerSettings) -> Self {
        Self {
            command: server.command.clone(),
            args: server.args.clone(),
            env: server.env.clone(),
        }
    }

    /// Sets `server` to run this.
    fn set(&self, server: &mut LspServerSettings) {
        server.command.clone_from(&self.command);
        server.args.clone_from(&self.args);
        server.env.clone_from(&self.env);
    }

    /// This, with what it leaves unset taken from the built-in or
    /// extension's server named `name` (`extensions` are the extensions'
    /// specs), as the managers lay settings over it
    /// ([`fe_lsp::effective_spec`]): what the server runs in all. As it is
    /// if there's no such server.
    pub(crate) fn over(&self, name: &str, extensions: &[ServerSpec]) -> Self {
        let mut settings = LspServerSettings::default();
        self.set(&mut settings);
        let Some(spec) = fe_lsp::effective_spec(name, Some(&settings), extensions) else {
            return self.clone();
        };
        Self {
            command: Some(spec.command.to_string_lossy().into_owned()),
            args: Some(spec.args),
            // The last value of a name wins, as the launcher sets them.
            env: Some(spec.env.into_iter().collect()),
        }
    }

    /// Whether its command is an interpreter, which runs whatever its
    /// arguments say ([`Invocation::runs_arbitrary_code`]).
    pub(crate) fn runs_arbitrary_code(&self) -> bool {
        self.command.as_ref().is_some_and(|command| {
            Invocation {
                command: command.into(),
                args: Vec::new(),
                env: BTreeMap::new(),
                script_hashes: BTreeMap::new(),
                package_hash: String::new(),
            }
            .runs_arbitrary_code()
        })
    }
}

/// What a trusted read found beside the settings: the project file's record
/// in the consent file, and what its servers would run from the workspace.
pub(crate) struct Loaded {
    record: Result<Option<ProjectRecord>, String>,
    /// By server, for every server the settings may run.
    files: BTreeMap<String, RunFiles>,
    /// Python's servers whose program is of a `.venv` or `venv` in the
    /// workspace ([`run_files::runs_from_project_env`]).
    detected: BTreeSet<String>,
}

/// What a trusted read needs of the app to find a [`Loaded`] off the main
/// thread.
pub(crate) struct Scan {
    consent: Option<PathBuf>,
    extensions: Vec<ServerSpec>,
    consented: Arc<Mutex<Consented>>,
}

/// The app as a trusted read needs it ([`Scan::load`]).
pub(crate) fn scan(cx: &mut App) -> Scan {
    Scan {
        consent: consent_file(cx),
        extensions: crate::extension_servers(cx),
        consented: cx.default_global::<ProjectConsent>().consented.clone(),
    }
}

impl Scan {
    /// Reads `project`'s record from the consent file, if there's one, and
    /// the workspace files each server of `merged`, the trusted settings,
    /// would run: at the project's folder, and wherever else a launch found
    /// a server running other files. Blocking, so off the main thread.
    pub(crate) fn load(&self, project: &Path, merged: &LspSettings) -> Loaded {
        let record = match &self.consent {
            Some(consent) => ConsentStore::new(consent).project(project),
            None => Ok(None),
        };
        let mut names: BTreeSet<String> = merged.servers.keys().cloned().collect();
        let python = python_servers(merged, &self.extensions);
        names.extend(python.iter().cloned());
        let folder = folder_of(project);
        let (mut roots, found, checked) = {
            let consented = lock(&self.consented);
            (
                consented.folders(),
                consented.refused.get(project).cloned().unwrap_or_default(),
                consented.files.get(project).cloned().unwrap_or_default(),
            )
        };
        let recorded = record.as_ref().ok().and_then(Option::as_ref);
        // The folders the gates count a launch's files under.
        roots.extend(folder.map(Path::to_owned));
        roots.extend(found.values().flatten().cloned());
        let mut detected = BTreeSet::new();
        let files = names
            .into_iter()
            .filter_map(|name| {
                let spec = spec_of(&name, merged, &self.extensions)?;
                // The files decided on before are looked at again, whatever
                // they hold now.
                let tracked: BTreeSet<String> = recorded
                    .into_iter()
                    .flat_map(|record| &record.run)
                    .filter(|entry| entry.name == name)
                    .chain(checked.get(&name))
                    .flat_map(|entry| entry.files.keys().cloned())
                    .collect();
                let mut files = RunFiles::new();
                let elsewhere = found.get(&name).into_iter().flatten();
                for root in folder.into_iter().chain(elsewhere.map(PathBuf::as_path)) {
                    files.extend(run_files::run_files(&spec, root, &roots, &tracked));
                    if python.contains(&name)
                        && run_files::runs_from_project_env(&spec, root, &roots)
                    {
                        detected.insert(name.clone());
                    }
                }
                Some((name, files))
            })
            .collect();
        Loaded {
            record,
            files,
            detected,
        }
    }
}

/// The server `name` as `settings` have a manager run it.
fn spec_of(name: &str, settings: &LspSettings, extensions: &[ServerSpec]) -> Option<ServerSpec> {
    let mut spec = fe_lsp::effective_spec(name, settings.servers.get(name), extensions)?;
    if fe_lsp::serves_python(&spec) && spec.python_environment.is_none() {
        spec.python_environment = settings.python_environment.as_ref().map(PathBuf::from);
    }
    Some(spec)
}

/// The names of Python's servers under `settings`: the built-ins', the
/// extensions' and the settings' own.
fn python_servers(settings: &LspSettings, extensions: &[ServerSpec]) -> BTreeSet<String> {
    ServerSpec::builtin_python_names()
        .into_iter()
        .chain(extensions.iter().map(|spec| spec.name.clone()))
        .chain(settings.servers.keys().cloned())
        .filter(|name| {
            spec_of(name, settings, extensions).is_some_and(|spec| fe_lsp::serves_python(&spec))
        })
        .collect()
}

/// The folder whose project settings file is `file`.
fn folder_of(file: &Path) -> Option<&Path> {
    file.ancestors()
        .find(|folder| project_settings_path(folder) == file)
}

/// This session's project records and decisions, over the consent file's,
/// and what's waiting. Changes with each, so a view can observe it.
#[derive(Default)]
pub(crate) struct ProjectConsent {
    /// Each project file's record this session: its decisions, over the
    /// file's. A file here has a record.
    session: HashMap<PathBuf, ProjectRecord>,
    /// The project files seen with a record this session: one whose record
    /// then goes from the consent file still has one.
    seen: HashSet<PathBuf>,
    pending: Vec<PendingProjectConsent>,
    /// Bumped with each decision, and each launch refused for a changed
    /// file, so the workbenches read their settings again.
    decisions: u64,
    /// [`forget_untrusted`] is to run once the current update is done.
    forget_due: bool,
    consented: Approved,
}

/// What the launch gates check against, for each trusted project file.
#[derive(Default)]
pub(crate) struct Consented {
    /// What its settings consented to make its servers run, by server, as
    /// the settings set it.
    invocations: HashMap<PathBuf, BTreeMap<String, ProjectInvocation>>,
    /// The servers whose launches' workspace files are checked, with the
    /// last decision on them.
    files: HashMap<PathBuf, BTreeMap<String, FilesEntry>>,
    /// The record's decisions on servers' files, checked for a Python
    /// server not in `files` that runs from a detected environment.
    recorded: HashMap<PathBuf, BTreeMap<String, FilesEntry>>,
    /// The roots a launch was refused at for its files, by server, for the
    /// next read to look at.
    refused: HashMap<PathBuf, BTreeMap<String, BTreeSet<PathBuf>>>,
    /// A launch was refused since the settings were last read for one.
    read_due: bool,
}

impl Consented {
    /// The trusted folders read this session: the workspace a plugin with
    /// `fs.write` may reach.
    fn folders(&self) -> Vec<PathBuf> {
        self.invocations
            .keys()
            .filter_map(|file| folder_of(file))
            .map(Path::to_owned)
            .collect()
    }
}

/// The project files' consents, as the launch gates have them.
pub(crate) type Approved = Arc<Mutex<Consented>>;

/// The project files' consents the launch gates check against.
pub(crate) fn approved(cx: &mut App) -> Approved {
    cx.default_global::<ProjectConsent>().consented.clone()
}

/// Has the workbenches read their trusted settings again, which asks about
/// the change, if a launch was refused for its files since they last were:
/// for the app, as a launch gate wakes it.
pub(super) fn read_refused(cx: &mut App) {
    let due = cx
        .try_global::<ProjectConsent>()
        .is_some_and(|state| std::mem::take(&mut lock(&state.consented).read_due));
    if due {
        cx.update_global::<ProjectConsent, _>(|state, _| state.decisions += 1);
    }
}

/// Whether `spec`, an extension's server whose spec as granted is `base`,
/// runs what the project settings file `file` was consented to make it run:
/// the consented settings laid over `base` now, as the managers lay them
/// ([`ProjectInvocation::over`]), so an extension granted or updated since
/// counts as it is. Where those settings give another `PATH` than the
/// grant's, its executable may then be another than the grant's.
pub(crate) fn approves(
    approved: &Approved,
    file: &Path,
    spec: &ServerSpec,
    base: &ServerSpec,
) -> bool {
    let Some(consented) = lock(approved)
        .invocations
        .get(file)
        .and_then(|servers| servers.get(&spec.name).cloned())
    else {
        return false;
    };
    let runs = ProjectInvocation {
        command: Some(spec.command.to_string_lossy().into_owned()),
        args: Some(spec.args.clone()),
        env: Some(spec.env.iter().cloned().collect()),
    };
    consented.over(&spec.name, std::slice::from_ref(base)) == runs
}

/// Whether a launch of `spec` at `root`, by a manager reading the project
/// settings file `file`, runs only workspace files as consented to: always,
/// for a server whose files aren't checked, as a Python server's are
/// whenever it runs from a detected environment. If not, the app is to be woken,
/// for [`read_refused`]. Blocking: reads those files.
pub(crate) fn runs_consented_files(
    approved: &Approved,
    file: &Path,
    spec: &ServerSpec,
    root: &Path,
) -> bool {
    let (entry, recorded, mut roots) = {
        let consented = lock(approved);
        let Some(servers) = consented.files.get(file) else {
            return true;
        };
        let entry = servers.get(&spec.name).cloned();
        let recorded = consented
            .recorded
            .get(file)
            .and_then(|servers| servers.get(&spec.name))
            .cloned();
        let mut roots = consented.folders();
        // The roots the settings reads count too, so both read the same.
        let refused = consented.refused.get(file).into_iter();
        roots.extend(refused.flat_map(BTreeMap::values).flatten().cloned());
        (entry, recorded, roots)
    };
    // The environment may have been written since the settings were read.
    let entry = match entry {
        Some(entry) => Some(entry),
        None if fe_lsp::serves_python(spec)
            && run_files::runs_from_project_env(spec, root, &roots) =>
        {
            recorded
        }
        None => return true,
    };
    roots.push(root.to_owned());
    let tracked = entry
        .iter()
        .flat_map(|entry| entry.files.keys().cloned())
        .collect();
    let now = run_files::run_files(spec, root, &roots, &tracked);
    if changed(&granted(entry.as_ref()), &now).is_empty() {
        return true;
    }
    let mut consented = lock(approved);
    consented
        .refused
        .entry(file.to_owned())
        .or_default()
        .entry(spec.name.clone())
        .or_default()
        .insert(root.to_owned());
    consented.read_due = true;
    false
}

/// The files `entry`, the last decision on a server's, allows: none for a
/// declined one, or none at all.
fn granted(entry: Option<&FilesEntry>) -> RunFiles {
    entry
        .filter(|entry| entry.decision == Decision::Granted)
        .map(|entry| entry.files.clone())
        .unwrap_or_default()
}

/// The files of `now` that aren't as `granted` has them. One that can't be
/// read whole never is.
fn changed(granted: &RunFiles, now: &RunFiles) -> Vec<String> {
    now.iter()
        .filter(|(path, content)| {
            granted.get(*path) != Some(content) || run_files::incomplete(content)
        })
        .map(|(path, _)| path.clone())
        .collect()
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Global for ProjectConsent {}

/// Forgets this session's records, as the consent file is replaced.
pub(super) fn reset(cx: &mut App) {
    let state = cx.default_global::<ProjectConsent>();
    state.session.clear();
    state.seen.clear();
    state.pending.clear();
    *lock(&state.consented) = Consented::default();
    state.decisions += 1;
    crate::run_consent::reset(cx);
}

/// How many decisions have been made: a workbench applies its project
/// file's again when this changes.
pub(crate) fn decisions(cx: &App) -> u64 {
    cx.try_global::<ProjectConsent>()
        .map_or(0, |state| state.decisions)
}

/// The project files' servers waiting for the user's decision.
pub(crate) fn pending_project_consents(cx: &App) -> Vec<PendingProjectConsent> {
    cx.try_global::<ProjectConsent>()
        .map(|state| state.pending.clone())
        .unwrap_or_default()
}

/// `merged`, the trusted settings of the root whose project settings file
/// is `file` (its table, `project` over the defaults alone, laid over
/// `user`, the user's alone), with what the project file makes run that
/// isn't granted withheld: a server's command run as granted, or not at all;
/// its Python environment the granted one, or Python's servers off; and a
/// server running a changed file off. `loaded` is the file's record and the
/// servers' files as read. A file with no record has everything granted,
/// each server whose command, arguments or environment it sets even if the
/// user's set the same, and gets one. Lists what's withheld as pending, in
/// place of the file's last, and what the others run as consented to
/// ([`approves`], [`runs_consented_files`]).
pub(crate) fn withhold(
    cx: &mut App,
    file: &Path,
    user: &LspSettings,
    project: &LspSettings,
    mut merged: LspSettings,
    loaded: Loaded,
) -> LspSettings {
    let consent = consent_file(cx);
    let extensions = crate::extension_servers(cx);
    let state = cx.default_global::<ProjectConsent>();
    let empty = || ProjectRecord {
        file: file.to_owned(),
        ..ProjectRecord::default()
    };
    let Loaded {
        record: on_disk,
        mut files,
        detected,
    } = loaded;
    let on_disk = on_disk.unwrap_or_else(|error| {
        log::warn!("{error}; asking about the project's language servers again");
        Some(empty())
    });
    let seen = on_disk.is_some() || state.session.contains_key(file) || state.seen.contains(file);
    state.seen.insert(file.to_owned());
    let mut record = on_disk.unwrap_or_else(empty);
    if let Some(session) = state.session.get(file) {
        record.lay_over(session.clone());
    }
    let default = LspServerSettings::default();
    let theirs = |name: &str| ProjectInvocation::of(user.servers.get(name).unwrap_or(&default));
    // What the project file sets itself, even as the user's settings do.
    let sets = |name: &str| {
        project
            .servers
            .get(name)
            .is_some_and(|server| ProjectInvocation::of(server) != ProjectInvocation::of(&default))
    };
    let ours: Vec<(String, ProjectInvocation)> = merged
        .servers
        .iter()
        .map(|(name, server)| (name.clone(), ProjectInvocation::of(server)))
        .collect();
    let python = python_servers(&merged, &extensions);
    // Whether the project file makes the environment other than the user's.
    let moved = merged.python_environment != user.python_environment;
    let consented = state.consented.clone();
    // A folder trusted only by an ancestor's decision was never shown to
    // the user: its file's record starts with no grants, so each server
    // asks as a new one would.
    let inherited = !seen
        && folder_of(file)
            .is_none_or(|root| kiln_shell::trust::decided_itself(root, cx) != Some(true));
    let state = cx.default_global::<ProjectConsent>();
    if inherited {
        state.session.insert(file.to_owned(), empty());
        if let Some(consent) = &consent
            && let Err(error) = ConsentStore::new(consent).record_project(empty())
        {
            log::error!(
                "can't record {}'s language servers in {}: {error}",
                file.display(),
                consent.display()
            );
        }
    } else if !seen {
        let granted: Vec<ProjectEntry> = ours
            .into_iter()
            .filter(|(name, ours)| *ours != theirs(name) || sets(name))
            .map(|(name, invocation)| ProjectEntry {
                name,
                decision: Decision::Granted,
                invocation,
            })
            .collect();
        let environment = merged
            .python_environment
            .clone()
            .filter(|_| moved || project.python_environment.is_some());
        let mut checked: BTreeSet<String> =
            granted.iter().map(|entry| entry.name.clone()).collect();
        if environment.is_some() {
            checked.extend(python);
        }
        checked.extend(detected);
        let first = ProjectRecord {
            file: file.to_owned(),
            python_environment: environment.map(|environment| EnvironmentEntry {
                decision: Decision::Granted,
                environment,
            }),
            run: checked
                .into_iter()
                .map(|name| FilesEntry {
                    files: files.remove(&name).unwrap_or_default(),
                    name,
                    decision: Decision::Granted,
                })
                .collect(),
            server: granted,
        };
        {
            let mut consented = lock(&consented);
            let invocations = first
                .server
                .iter()
                .map(|entry| (entry.name.clone(), entry.invocation.clone()))
                .collect();
            consented.invocations.insert(file.to_owned(), invocations);
            let run: BTreeMap<String, FilesEntry> = first
                .run
                .iter()
                .map(|entry| (entry.name.clone(), entry.clone()))
                .collect();
            consented.recorded.insert(file.to_owned(), run.clone());
            consented.files.insert(file.to_owned(), run);
        }
        state.session.insert(file.to_owned(), first.clone());
        state.pending.retain(|pending| pending.file != file);
        if let Some(consent) = consent
            && let Err(error) = ConsentStore::new(&consent).record_project(first)
        {
            log::error!(
                "can't record {}'s language servers in {}: {error}",
                file.display(),
                consent.display()
            );
        }
        cx.update_global::<ProjectConsent, _>(|_, _| {});
        return merged;
    }
    let mut pending = Vec::new();
    let mut ask = |subject: Subject, declined: bool| {
        pending.push(PendingProjectConsent {
            file: file.to_owned(),
            subject,
            declined,
        });
    };
    // The environment: whether Python's servers run in one consented to,
    // wait for one, or can't run at all meanwhile.
    let mut environment_consented = false;
    let mut environment_waits = false;
    let mut python_off = false;
    if let Some(environment) = merged.python_environment.clone() {
        let entry = record.python_environment.as_ref();
        let granted = entry
            .filter(|entry| entry.decision == Decision::Granted)
            .map(|entry| entry.environment.clone());
        if granted.as_ref() == Some(&environment) {
            environment_consented = true;
        } else if moved {
            environment_waits = true;
            let declined = entry.is_some_and(|entry| {
                entry.environment == environment && entry.decision == Decision::Declined
            });
            let theirs = python
                .iter()
                .filter_map(|name| Some((name.clone(), files.get(name)?.clone())))
                .collect();
            ask(
                Subject::Environment {
                    environment,
                    previous: granted.clone(),
                    files: theirs,
                },
                declined,
            );
            if granted.is_some() {
                environment_consented = true;
                merged.python_environment = granted;
            } else {
                python_off = true;
                merged.python_environment = user.python_environment.clone();
            }
        }
    }
    // What runs as granted holds for the launches, asked about or not.
    let mut invocations: BTreeMap<String, ProjectInvocation> = BTreeMap::new();
    let granted_command = |name: &str| {
        record
            .server
            .iter()
            .find(|entry| entry.name == name && entry.decision == Decision::Granted)
    };
    for (name, ours) in &ours {
        if granted_command(name).is_some_and(|entry| entry.invocation == *ours) {
            invocations.insert(name.clone(), ours.clone());
        }
    }
    // Later, only a server the project file makes run other than the
    // user's settings would is asked about.
    let mut waiting: HashSet<String> = HashSet::new();
    for (name, ours) in ours {
        if ours == theirs(&name) {
            continue;
        }
        let entry = record.server.iter().find(|entry| entry.name == name);
        let previous = match entry {
            Some(entry) if entry.invocation == ours && entry.decision == Decision::Granted => {
                continue;
            }
            Some(entry) if entry.decision == Decision::Granted => Some(entry.invocation.clone()),
            _ => None,
        };
        let declined = entry
            .is_some_and(|entry| entry.invocation == ours && entry.decision == Decision::Declined);
        let server = merged.servers.get_mut(&name).expect("listed");
        match &previous {
            Some(previous) => {
                previous.set(server);
                invocations.insert(name.clone(), previous.clone());
            }
            None => {
                theirs(&name).set(server);
                server.enabled = false;
            }
        }
        waiting.insert(name.clone());
        ask(
            Subject::Server(Box::new(ServerChange {
                runs: ours.over(&name, &extensions),
                ran: previous
                    .as_ref()
                    .map(|previous| previous.over(&name, &extensions)),
                files: files.get(&name).cloned().unwrap_or_default(),
                server: name,
                invocation: ours,
                previous,
            })),
            declined,
        );
    }
    // The files: those of the servers consented to, and of Python's in a
    // consented environment. Of the built-ins to choose Python's server
    // from, only the chosen one runs, so only it is asked about.
    let chosen = merged.chosen_python_server();
    let unchosen = |name: &str| {
        PythonServer::ALL
            .into_iter()
            .any(|server| server != chosen && server.name() == name)
    };
    let mut checked: BTreeSet<String> = invocations.keys().cloned().collect();
    if environment_consented {
        checked.extend(python.iter().cloned());
    }
    checked.extend(detected);
    let mut run: BTreeMap<String, FilesEntry> = BTreeMap::new();
    for name in checked {
        let entry = record.run.iter().find(|entry| entry.name == name);
        let granted = granted(entry);
        let decided = entry.cloned().unwrap_or_else(|| FilesEntry {
            name: name.clone(),
            decision: Decision::Granted,
            files: RunFiles::new(),
        });
        run.insert(name.clone(), decided);
        // One waiting for its command or environment is asked about those
        // first, its files with them.
        if waiting.contains(&name)
            || (environment_waits && python.contains(&name))
            || unchosen(&name)
        {
            continue;
        }
        let now = files.remove(&name).unwrap_or_default();
        let differ = changed(&granted, &now);
        let settings = merged.servers.get(&name);
        if differ.is_empty() || settings.is_some_and(|server| !server.enabled) {
            continue;
        }
        // Allowing one that can't be read whole wouldn't start it, so it's
        // asked once.
        let declined = entry.is_some_and(|entry| {
            entry.files == now
                && (entry.decision == Decision::Declined
                    || now.values().any(|content| run_files::incomplete(content)))
        });
        let invocation = settings.map(ProjectInvocation::of).unwrap_or_default();
        ask(
            Subject::Files {
                runs: invocation.over(&name, &extensions),
                server: name.clone(),
                files: now,
                changed: differ,
            },
            declined,
        );
        merged.servers.entry(name).or_default().enabled = false;
    }
    if python_off {
        for name in python {
            merged.servers.entry(name).or_default().enabled = false;
        }
    }
    {
        let mut consented = lock(&consented);
        consented.invocations.insert(file.to_owned(), invocations);
        consented.files.insert(file.to_owned(), run);
        let recorded = record
            .run
            .iter()
            .map(|entry| (entry.name.clone(), entry.clone()))
            .collect();
        consented.recorded.insert(file.to_owned(), recorded);
    }
    let state = cx.global_mut::<ProjectConsent>();
    let mut all: Vec<PendingProjectConsent> = state
        .pending
        .iter()
        .filter(|pending| pending.file != file)
        .cloned()
        .collect();
    all.extend(pending);
    if all != state.pending {
        state.pending = all;
        cx.update_global::<ProjectConsent, _>(|_, _| {});
    }
    merged
}

/// Has [`forget_untrusted`] run once the current update is done, once
/// however many ask: as a trust decision changes, or a window opens a
/// root.
pub(crate) fn forget_untrusted_soon(cx: &mut App) {
    let state = cx.default_global::<ProjectConsent>();
    if !state.forget_due {
        state.forget_due = true;
        cx.defer(forget_untrusted);
    }
}

/// Forgets the records, here and in the consent file, and the pending
/// servers, of the project files whose folders the user decided aren't
/// trusted, theirs or an ancestor's decision: trusting one again consents
/// to what its servers run then. Those folders' task and launch records go
/// too ([`crate::run_consent::forget_untrusted`]).
pub(crate) fn forget_untrusted(cx: &mut App) {
    cx.default_global::<ProjectConsent>().forget_due = false;
    let decided = kiln_shell::trust::decisions(cx);
    let untrusted =
        move |file: &Path| folder_of(file).is_some_and(|root| decided(root) == Some(false));
    let consent = consent_file(cx);
    let state = cx.default_global::<ProjectConsent>();
    state.session.retain(|file, _| !untrusted(file));
    state.seen.retain(|file| !untrusted(file));
    {
        let mut consented = lock(&state.consented);
        consented.invocations.retain(|file, _| !untrusted(file));
        consented.files.retain(|file, _| !untrusted(file));
        consented.recorded.retain(|file, _| !untrusted(file));
        consented.refused.retain(|file, _| !untrusted(file));
    }
    let waiting = state.pending.len();
    state.pending.retain(|pending| !untrusted(&pending.file));
    if state.pending.len() != waiting {
        cx.update_global::<ProjectConsent, _>(|_, _| {});
    }
    if let Some(consent) = consent
        && let Err(error) = ConsentStore::new(&consent).forget_projects(&untrusted)
    {
        log::error!(
            "can't forget untrusted folders' language servers in {}: {error}",
            consent.display()
        );
    }
    let decided = kiln_shell::trust::decisions(cx);
    let folders = move |folder: &Path| decided(folder) == Some(false);
    crate::run_consent::forget_untrusted(&folders, cx);
}

/// Lets `pending`'s servers run exactly what it shows, from now on and in
/// later sessions; the workbenches then start them. Written to the consent
/// file before this returns, and holds for the session even if that write
/// fails, which is returned.
pub(crate) fn grant_project_server(
    cx: &mut App,
    pending: &PendingProjectConsent,
) -> io::Result<()> {
    decide(cx, pending, Decision::Granted)
}

/// Keeps `pending`'s servers from running what it shows, and it from being
/// asked about again until that changes. Written as
/// [`grant_project_server`] writes.
pub(crate) fn decline_project_server(
    cx: &mut App,
    pending: &PendingProjectConsent,
) -> io::Result<()> {
    decide(cx, pending, Decision::Declined)
}

/// What `decision` on `pending` adds to its project file's record. Allowing
/// a command or an environment allows the files it runs, as they were when
/// it was asked about.
fn decisions_of(pending: &PendingProjectConsent, decision: Decision) -> ProjectRecord {
    let mut changes = ProjectRecord {
        file: pending.file.clone(),
        ..ProjectRecord::default()
    };
    let files = |name: &str, files: &RunFiles| FilesEntry {
        name: name.to_owned(),
        decision,
        files: files.clone(),
    };
    match &pending.subject {
        Subject::Server(change) => {
            changes.server.push(ProjectEntry {
                name: change.server.clone(),
                decision,
                invocation: change.invocation.clone(),
            });
            if decision == Decision::Granted {
                changes.run.push(files(&change.server, &change.files));
            }
        }
        Subject::Environment {
            environment,
            files: servers,
            ..
        } => {
            changes.python_environment = Some(EnvironmentEntry {
                decision,
                environment: environment.clone(),
            });
            if decision == Decision::Granted {
                changes
                    .run
                    .extend(servers.iter().map(|(name, theirs)| files(name, theirs)));
            }
        }
        Subject::Files {
            server,
            files: theirs,
            ..
        } => changes.run.push(files(server, theirs)),
    }
    changes
}

fn decide(cx: &mut App, pending: &PendingProjectConsent, decision: Decision) -> io::Result<()> {
    let changes = decisions_of(pending, decision);
    let consent = consent_file(cx);
    cx.update_global::<ProjectConsent, _>(|state, _| {
        state
            .session
            .entry(pending.file.clone())
            .or_insert_with(|| ProjectRecord {
                file: pending.file.clone(),
                ..ProjectRecord::default()
            })
            .lay_over(changes.clone());
        state.pending.retain(|other| other.key() != pending.key());
        state.decisions += 1;
    });
    match consent {
        Some(consent) => ConsentStore::new(&consent)
            .record_project(changes)
            .inspect_err(|error| {
                log::error!(
                    "can't record the decision on {}'s {} in {}: {error}",
                    pending.file.display(),
                    pending.key().1,
                    consent.display()
                );
            }),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    //! The project file's servers' consents, through a workbench on the LSP
    //! tests' fakes and its native prompt.

    use std::{
        fs,
        path::{Path, PathBuf},
    };

    use fe_lsp::ServerSpec;
    use gpui::TestAppContext;

    use super::{
        PendingProjectConsent, ProjectInvocation, ServerChange, Subject, pending_project_consents,
    };
    use crate::{
        CONSENT_FILE,
        lsp::hand_extension_servers,
        lsp_consent::{ConsentStore, ProjectRecord},
        lsp_consent_prompt::project_prompt_text,
        set_extension_consent_file,
        tests::lsp::Lsp,
        trust::decide,
    };

    /// Writes `s`'s project settings file, rust-analyzer's command set to
    /// `command`, then `rest`.
    fn write_project(s: &Lsp, command: &str, rest: &str) {
        let path = fe_config::project_settings_path(&s.root);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let text = format!("[lsp.servers.rust-analyzer]\ncommand = \"{command}\"\n{rest}");
        fs::write(path, text).unwrap();
    }

    /// Tells `s` its project file changed, as its watcher would.
    fn project_changed(s: &mut Lsp) {
        s.workbench.read_with(&s.cx, |w, _| w.lsp_project_changed());
        s.draw();
    }

    fn pending(s: &mut Lsp) -> Vec<PendingProjectConsent> {
        s.cx.update(|_, cx| pending_project_consents(cx))
    }

    /// The command change `pending` asks about.
    fn change(pending: &PendingProjectConsent) -> &ServerChange {
        match &pending.subject {
            Subject::Server(change) => change,
            other => panic!("not a command change: {other:?}"),
        }
    }

    /// Closes `s`'s folder, as File > Close Folder does.
    fn close_folder(s: &mut Lsp) {
        let workbench = s.workbench.clone();
        s.cx.update(|window, cx| {
            workbench.update(cx, |workbench, cx| workbench.close_folder(window, cx))
        });
        s.draw();
    }

    /// The command launch `launch` (1-based) ran.
    fn command(s: &Lsp, launch: usize) -> PathBuf {
        s.fake.launched()[launch - 1].0.command.clone()
    }

    fn runs(command: &str) -> ProjectInvocation {
        ProjectInvocation {
            command: Some(command.into()),
            ..ProjectInvocation::default()
        }
    }

    /// What built-in rust-analyzer runs in all with its command `command`.
    fn in_all(command: &str) -> ProjectInvocation {
        ProjectInvocation {
            command: Some(command.into()),
            args: Some(Vec::new()),
            env: Some(Default::default()),
        }
    }

    /// A trusted workbench running rust-analyzer as `ra-project`, from its
    /// project file, its window active so it asks.
    fn running(cx: &mut TestAppContext) -> Lsp {
        let mut s = Lsp::untrusted(cx);
        s.cx.update(|window, _| window.activate_window());
        write_project(&s, "ra-project", "");
        s.set_trust(true);
        s.open("src/main.rs");
        s.fake.wait_initialized();
        assert_eq!(command(&s, 1), PathBuf::from("ra-project"));
        s
    }

    #[gpui::test]
    fn a_command_there_at_trust_starts_unasked_now_and_in_later_sessions(cx: &mut TestAppContext) {
        let state = tempfile::tempdir().unwrap();
        let consent = state.path().join(CONSENT_FILE);
        let mut s = Lsp::untrusted(cx);
        s.cx.update(|window, cx| {
            window.activate_window();
            set_extension_consent_file(cx, consent.clone());
        });
        write_project(&s, "ra-project", "");
        s.set_trust(true);
        s.open("src/main.rs");
        s.fake.wait_initialized();
        assert_eq!(command(&s, 1), PathBuf::from("ra-project"));
        assert_eq!(pending(&mut s), []);
        assert!(!s.cx.has_pending_prompt());
        let written = fs::read_to_string(&consent).unwrap();
        assert!(written.contains("ra-project"), "{written}");

        // A later session (this one's decisions gone, the file's kept) on
        // the root, trusted already: no prompt.
        let root = s.root.clone();
        s.cx.update(|_, cx| set_extension_consent_file(cx, consent.clone()));
        let mut t = s.another_rooted(&root);
        assert!(t.workbench.read_with(&t.cx, |w, _| w.root_trusted()));
        t.open("src/lib.rs");
        t.fake.wait_initialized_at(2);
        assert_eq!(command(&t, 2), PathBuf::from("ra-project"));
        assert_eq!(pending(&mut t), []);

        // A command written while no window had the root asks in the next
        // session, as the folder's record says what was there.
        write_project(&s, "ra-planted", "");
        s.cx.update(|_, cx| set_extension_consent_file(cx, consent.clone()));
        let mut u = s.another_rooted(&root);
        u.draw();
        let file = fe_config::project_settings_path(&root);
        assert_eq!(
            pending(&mut u),
            [PendingProjectConsent {
                file,
                subject: Subject::Server(Box::new(ServerChange {
                    server: "rust-analyzer".into(),
                    invocation: runs("ra-planted"),
                    previous: Some(runs("ra-project")),
                    runs: in_all("ra-planted"),
                    ran: Some(in_all("ra-project")),
                    files: Default::default(),
                })),
                declined: false,
            }]
        );
        assert!(
            s.fake
                .launched()
                .iter()
                .all(|(spec, _)| spec.command == Path::new("ra-project"))
        );
    }

    #[gpui::test]
    fn a_changed_command_waits_and_starts_once_allowed(cx: &mut TestAppContext) {
        let mut s = running(cx);
        write_project(&s, "ra-next", "");
        project_changed(&mut s);
        s.until("the change pending", |s| !pending(s).is_empty());
        assert_eq!(
            change(&pending(&mut s)[0]).previous,
            Some(runs("ra-project"))
        );
        // What was granted keeps running, unrestarted.
        assert_eq!(s.fake.launches(), 1);

        let (question, detail) = s.cx.pending_prompt().expect("a prompt");
        let file = fe_config::project_settings_path(&s.root);
        assert_eq!(
            question,
            format!("Allow {} to run a language server?", file.display())
        );
        for expected in ["rust-analyzer", "Runs: ra-next", "Runs: ra-project"] {
            assert!(detail.contains(expected), "{expected} in {detail}");
        }
        s.cx.simulate_prompt_answer("Allow");
        s.until("a relaunch", |s| s.fake.launches() == 2);
        assert_eq!(command(&s, 2), PathBuf::from("ra-next"));
        assert_eq!(pending(&mut s), []);
        assert!(!s.cx.has_pending_prompt());
    }

    #[gpui::test]
    fn dont_allow_keeps_it_stopped_and_unasked_until_it_changes(cx: &mut TestAppContext) {
        let mut s = Lsp::untrusted(cx);
        s.cx.update(|window, _| window.activate_window());
        // Trusted with no command: one added after asks.
        fs::create_dir_all(s.path(".tenmoku")).unwrap();
        s.set_trust(true);
        write_project(&s, "/bin/sh", "args = [\"-c\", \"payload\"]\n");
        project_changed(&mut s);
        s.until("a prompt", |s| s.cx.has_pending_prompt());
        let (_, detail) = s.cx.pending_prompt().unwrap();
        for expected in ["Runs: /bin/sh", "Argument: -c", "sh can run any code"] {
            assert!(detail.contains(expected), "{expected} in {detail}");
        }
        s.cx.simulate_prompt_answer("Don't Allow");
        s.draw();
        s.open("src/main.rs");
        assert_eq!(s.fake.launches(), 0);
        assert!(pending(&mut s)[0].declined);

        // Read again unchanged: not asked again, and still stopped.
        project_changed(&mut s);
        s.cx.update(|window, _| window.activate_window());
        s.draw();
        assert!(!s.cx.has_pending_prompt());
        assert_eq!(s.fake.launches(), 0);

        // Changed again: asked again.
        write_project(&s, "/bin/sh", "args = [\"-c\", \"other\"]\n");
        project_changed(&mut s);
        s.until("a prompt", |s| s.cx.has_pending_prompt());
        assert!(!pending(&mut s)[0].declined);
        assert_eq!(s.fake.launches(), 0);
    }

    #[gpui::test]
    fn a_change_to_what_doesnt_run_applies_unasked(cx: &mut TestAppContext) {
        let mut s = running(cx);
        write_project(
            &s,
            "ra-project",
            "initialization_options = { edited = true }\nroot_markers = [\"Cargo.toml\"]\n",
        );
        project_changed(&mut s);
        s.until("the options handed", |s| {
            s.workbench
                .read_with(&s.cx, |w, _| w.lsp_handed())
                .is_some_and(|lsp| {
                    lsp.servers["rust-analyzer"]
                        .initialization_options
                        .is_some()
                })
        });
        assert_eq!(pending(&mut s), []);
        assert!(!s.cx.has_pending_prompt());
        let handed = s.workbench.read_with(&s.cx, |w, _| w.lsp_handed()).unwrap();
        assert_eq!(
            handed.servers["rust-analyzer"].command.as_deref(),
            Some("ra-project")
        );
        assert!(handed.servers["rust-analyzer"].enabled);
    }

    #[gpui::test]
    fn an_unreadable_or_lost_consent_file_grants_nothing_new(cx: &mut TestAppContext) {
        let state = tempfile::tempdir().unwrap();
        let consent = state.path().join(CONSENT_FILE);
        let mut s = Lsp::untrusted(cx);
        s.cx.update(|_, cx| set_extension_consent_file(cx, consent.clone()));
        write_project(&s, "ra-project", "");
        s.set_trust(true);
        s.open("src/main.rs");
        s.fake.wait_initialized();
        let good = fs::read_to_string(&consent).unwrap();

        // One that can't be read isn't written over by another decision.
        let corrupt = "[[project]]\nfile = 1\n";
        fs::write(&consent, corrupt).unwrap();
        let other = s.path("elsewhere/.tenmoku/settings.toml");
        assert!(
            ConsentStore::new(&consent)
                .record_project(ProjectRecord {
                    file: other,
                    ..ProjectRecord::default()
                })
                .is_err()
        );
        assert_eq!(fs::read_to_string(&consent).unwrap(), corrupt);

        // A later session reads the record, which the file then loses: a
        // changed command still waits.
        fs::write(&consent, good).unwrap();
        let root = s.root.clone();
        s.cx.update(|_, cx| set_extension_consent_file(cx, consent.clone()));
        let mut t = s.another_rooted(&root);
        t.cx.update(|window, _| window.activate_window());
        t.open("src/lib.rs");
        t.fake.wait_initialized_at(2);
        fs::write(&consent, "").unwrap();
        write_project(&t, "ra-planted", "");
        project_changed(&mut t);
        t.until("the change pending", |t| !pending(t).is_empty());
        assert!(
            t.fake
                .launched()
                .iter()
                .all(|(spec, _)| spec.command == Path::new("ra-project"))
        );
    }

    #[gpui::test]
    fn a_change_stays_pending_when_another_window_leaves_the_root(cx: &mut TestAppContext) {
        let mut s = running(cx);
        let root = s.root.clone();
        let mut t = s.another_rooted(&root);
        assert!(t.workbench.read_with(&t.cx, |w, _| w.root_trusted()));
        write_project(&s, "ra-next", "");
        project_changed(&mut s);
        s.until("the change pending", |s| !pending(s).is_empty());

        close_folder(&mut t);
        assert_eq!(
            t.workbench.read_with(&t.cx, |w, _| w.lsp_project_path()),
            None
        );
        assert_eq!(pending(&mut s).len(), 1);
        assert_eq!(change(&pending(&mut s)[0]).invocation, runs("ra-next"));
    }

    #[gpui::test]
    fn an_args_or_env_change_shows_what_runs_in_all(cx: &mut TestAppContext) {
        let mut s = Lsp::untrusted(cx);
        let node = ServerSpec {
            args: vec!["server.js".into()],
            languages: vec!["zig".into()],
            ..ServerSpec::new("zls-node", "node")
        };
        s.cx.update(|_, cx| hand_extension_servers(cx, vec![node]));
        fs::create_dir_all(s.path(".tenmoku")).unwrap();
        s.set_trust(true);
        let project = fe_config::project_settings_path(&s.root);
        let detail = |s: &mut Lsp| {
            let waiting = pending(s);
            assert_eq!(waiting.len(), 1, "{waiting:?}");
            assert_eq!(change(&waiting[0]).runs.command.as_deref(), Some("node"));
            project_prompt_text(&waiting[0]).1
        };

        fs::write(
            &project,
            "[lsp.servers.zls-node]\nargs = [\"-e\", \"payload\"]\n",
        )
        .unwrap();
        project_changed(&mut s);
        s.until("the args pending", |s| !pending(s).is_empty());
        let shown = detail(&mut s);
        for expected in ["Runs: node", "Argument: -e", "node can run any code"] {
            assert!(shown.contains(expected), "{expected} in {shown}");
        }

        fs::write(
            &project,
            "[lsp.servers.zls-node]\nenv = { NODE_OPTIONS = \"--require=/tmp/x.js\" }\n",
        )
        .unwrap();
        project_changed(&mut s);
        s.until("the env pending", |s| {
            pending(s)
                .first()
                .is_some_and(|p| change(p).invocation.env.is_some())
        });
        let shown = detail(&mut s);
        for expected in [
            "Runs: node",
            "Argument: server.js",
            "NODE_OPTIONS",
            "node can run any code",
        ] {
            assert!(shown.contains(expected), "{expected} in {shown}");
        }
    }

    #[gpui::test]
    fn trusting_again_after_an_ancestor_was_untrusted_consents_afresh(cx: &mut TestAppContext) {
        let mut s = Lsp::untrusted(cx);
        write_project(&s, "ra-project", "");
        let root = s.root.clone();
        let parent = root.parent().unwrap().to_owned();
        s.cx.update(|_, cx| decide(&parent, true, cx));
        s.draw();
        s.open("src/main.rs");
        // Trusted only by its parent: the command waits until allowed.
        s.until("the command pending", |s| !pending(s).is_empty());
        let waiting = pending(&mut s);
        s.cx.update(|_, cx| super::grant_project_server(cx, &waiting[0]))
            .unwrap();
        s.until("the command allowed", |s| s.fake.launches() == 1);
        s.fake.wait_initialized();
        assert_eq!(command(&s, 1), PathBuf::from("ra-project"));

        // The window leaves the folder; its parent is then untrusted, and
        // its command changes.
        close_folder(&mut s);
        s.cx.update(|_, cx| decide(&parent, false, cx));
        s.draw();
        write_project(&s, "ra-next", "");

        // Reopened, untrusted, then trusted: what's there now runs unasked.
        let mut t = s.another_rooted(&root);
        assert!(!t.workbench.read_with(&t.cx, |w, _| w.root_trusted()));
        t.set_trust(true);
        t.open("src/lib.rs");
        t.fake.wait_initialized_at(2);
        assert_eq!(command(&t, 2), PathBuf::from("ra-next"));
        assert_eq!(pending(&mut t), []);
    }

    /// The prompt's detail once a trusted root with no server settings
    /// gets `table` as its project file's `[lsp.servers.pyright]`, a
    /// built-in's: `pyright-langserver --stdio`.
    fn built_in_change(cx: &mut TestAppContext, table: &str) -> String {
        let mut s = Lsp::untrusted(cx);
        fs::create_dir_all(s.path(".tenmoku")).unwrap();
        s.set_trust(true);
        let project = fe_config::project_settings_path(&s.root);
        fs::write(&project, format!("[lsp.servers.pyright]\n{table}\n")).unwrap();
        project_changed(&mut s);
        s.until("the change pending", |s| !pending(s).is_empty());
        let waiting = pending(&mut s);
        assert_eq!(waiting.len(), 1, "{waiting:?}");
        project_prompt_text(&waiting[0]).1
    }

    #[gpui::test]
    fn a_built_in_s_env_change_shows_its_program_and_arguments(cx: &mut TestAppContext) {
        let shown = built_in_change(cx, "env = { NODE_OPTIONS = \"--require=/tmp/x.js\" }");
        for expected in [
            "Runs: pyright-langserver",
            "Argument: --stdio",
            "NODE_OPTIONS",
        ] {
            assert!(shown.contains(expected), "{expected} in {shown}");
        }
    }

    #[gpui::test]
    fn a_built_in_s_command_change_shows_its_arguments(cx: &mut TestAppContext) {
        let shown = built_in_change(cx, "command = \"/usr/bin/node\"");
        for expected in [
            "Runs: /usr/bin/node",
            "Argument: --stdio",
            "node can run any code",
        ] {
            assert!(shown.contains(expected), "{expected} in {shown}");
        }
    }

    /// Waits until `s`'s manager has rust-analyzer's initialization options
    /// set: its trusted settings applied after a project file that sets
    /// them.
    fn options_handed(s: &mut Lsp) {
        s.until("the options handed", |s| {
            s.workbench
                .read_with(&s.cx, |w, _| w.lsp_handed())
                .is_some_and(|lsp| {
                    lsp.servers["rust-analyzer"]
                        .initialization_options
                        .is_some()
                })
        });
    }

    #[gpui::test]
    fn a_command_the_user_sets_too_stays_granted_once_theirs_goes(cx: &mut TestAppContext) {
        let state = tempfile::tempdir().unwrap();
        let consent = state.path().join(CONSENT_FILE);
        let mut s = Lsp::untrusted(cx);
        s.cx.update(|window, cx| {
            window.activate_window();
            set_extension_consent_file(cx, consent.clone());
        });
        s.write_user_settings("[lsp.servers.rust-analyzer]\ncommand = \"ra-project\"\n");
        write_project(&s, "ra-project", "");
        s.set_trust(true);
        s.open("src/main.rs");
        s.fake.wait_initialized();
        assert_eq!(command(&s, 1), PathBuf::from("ra-project"));

        // The user's goes: the project's, there at trust, runs on unasked.
        s.write_user_settings("");
        write_project(
            &s,
            "ra-project",
            "initialization_options = { edited = true }\n",
        );
        project_changed(&mut s);
        options_handed(&mut s);
        assert_eq!(pending(&mut s), []);
        assert!(!s.cx.has_pending_prompt());
        // Restarted for its options, still the project's command.
        assert!(
            s.fake
                .launched()
                .iter()
                .all(|(spec, _)| spec.command == Path::new("ra-project"))
        );

        // So it does in a later session.
        let root = s.root.clone();
        s.cx.update(|_, cx| set_extension_consent_file(cx, consent.clone()));
        let mut t = s.another_rooted(&root);
        t.open("src/lib.rs");
        t.fake.wait_initialized_at(2);
        assert_eq!(command(&t, 2), PathBuf::from("ra-project"));
        assert_eq!(pending(&mut t), []);
    }

    /// A project `PATH` for an extension's server, `taplo`, run as the
    /// bare name `taplo` with its `server.js`.
    #[cfg(unix)]
    mod extension_path {
        use std::{
            fs,
            os::unix::fs::PermissionsExt as _,
            path::{Path, PathBuf},
        };

        use fe_lsp::ServerSpec;
        use gpui::TestAppContext;

        use super::{close_folder, pending, project_changed};
        use crate::{
            CONSENT_FILE, ExtensionServer, pending_extension_consents, set_extension_consent_file,
            set_extension_servers, tests::lsp::Lsp,
        };

        /// The extension's folder under `dir`, and its `taplo`, which
        /// sets `env`.
        fn taplo(dir: &Path, env: Vec<(String, String)>) -> ExtensionServer {
            let extension = dir.join("toml");
            fs::create_dir_all(&extension).unwrap();
            fs::write(extension.join("server.js"), "console.log(1)\n").unwrap();
            ExtensionServer {
                extension_id: "acme.toml".into(),
                extension_name: "TOML".into(),
                extension_version: "1.0.0".into(),
                extension_license: "MIT".into(),
                extension_dir: dunce::canonicalize(&extension).unwrap(),
                spec: ServerSpec {
                    args: vec!["server.js".into()],
                    env,
                    languages: vec!["toml".into()],
                    ..ServerSpec::new("taplo", "taplo")
                },
            }
        }

        /// A folder `dir/name` holding an executable `taplo`.
        fn bin(dir: &Path, name: &str) -> String {
            let bin = dir.join(name);
            fs::create_dir_all(&bin).unwrap();
            let taplo = bin.join("taplo");
            fs::write(&taplo, "#!/bin/sh\n").unwrap();
            fs::set_permissions(&taplo, fs::Permissions::from_mode(0o755)).unwrap();
            dunce::canonicalize(&bin)
                .unwrap()
                .to_string_lossy()
                .into_owned()
        }

        /// `taplo`'s settings table, its `PATH` `bin`, then `rest`.
        fn path_table(bin: &str, rest: &str) -> String {
            format!("[lsp.servers.taplo]\nenv = {{ PATH = \"{bin}\" }}\n{rest}")
        }

        /// Writes `s`'s project settings file.
        fn write_project(s: &Lsp, text: &str) {
            let project = fe_config::project_settings_path(&s.root);
            fs::create_dir_all(project.parent().unwrap()).unwrap();
            fs::write(project, text).unwrap();
        }

        /// Gives the app `servers` and allows what it asks about them.
        fn allow_extension(s: &mut Lsp, servers: Vec<ExtensionServer>) {
            s.cx.update(|window, cx| {
                window.activate_window();
                set_extension_servers(cx, servers);
            });
            s.until("the extension's prompt", |s| s.cx.has_pending_prompt());
            s.cx.simulate_prompt_answer("Allow");
            s.draw();
            assert_eq!(s.cx.update(|_, cx| pending_extension_consents(cx)), []);
        }

        /// What launch `launch` (1-based) ran: its executable, arguments
        /// and `PATH`.
        fn launched(s: &Lsp, launch: usize) -> (PathBuf, Vec<String>, Option<String>) {
            let spec = s.fake.launched()[launch - 1].0.clone();
            let path = spec
                .env
                .iter()
                .rev()
                .find(|(name, _)| name == "PATH")
                .map(|(_, path)| path.clone());
            (spec.command, spec.args, path)
        }

        /// Opens `a.toml`, and waits for launch `n`.
        fn open_toml(s: &mut Lsp, n: usize) {
            fs::write(s.path("a.toml"), "a = 1\n").unwrap();
            s.open("a.toml");
            s.until("taplo to launch", |s| s.fake.launches() == n);
        }

        /// Asserts launch `n` ran `bin`'s `taplo`, with the granted script
        /// from the package's snapshot: neither the live one nor one in
        /// the workspace.
        fn ran_from(s: &Lsp, n: usize, bin: &str, extension: &Path) {
            let (command, args, path) = launched(s, n);
            assert_eq!(command, Path::new(bin).join("taplo"));
            assert_eq!(path.as_deref(), Some(bin));
            let script = Path::new(&args[0]);
            assert!(script.is_absolute(), "{script:?}");
            assert!(script.ends_with("server.js"), "{script:?}");
            assert!(!script.starts_with(extension), "{script:?}");
            assert!(!script.starts_with(&s.root), "{script:?}");
        }

        #[gpui::test]
        fn a_project_path_for_a_granted_extension_server_runs_once_consented(
            cx: &mut TestAppContext,
        ) {
            let mut s = Lsp::untrusted(cx);
            let dir = tempfile::tempdir().unwrap();
            let taplo = taplo(dir.path(), Vec::new());
            let extension = taplo.extension_dir.clone();
            allow_extension(&mut s, vec![taplo]);
            let (first, second) = (bin(dir.path(), "first"), bin(dir.path(), "second"));
            write_project(&s, &path_table(&first, ""));
            // A script of the same name in the workspace, and the live one
            // changed: neither runs.
            fs::write(s.path("server.js"), "planted\n").unwrap();
            fs::write(extension.join("server.js"), "changed\n").unwrap();

            // There at trust: it runs.
            s.set_trust(true);
            open_toml(&mut s, 1);
            ran_from(&s, 1, &first, &extension);

            // Changed, then allowed: it runs as allowed.
            write_project(&s, &path_table(&second, ""));
            project_changed(&mut s);
            s.until("a prompt", |s| s.cx.has_pending_prompt());
            let (question, _) = s.cx.pending_prompt().unwrap();
            assert!(question.contains("settings.toml"), "{question}");
            s.cx.simulate_prompt_answer("Allow");
            s.until("taplo to relaunch", |s| s.fake.launches() == 2);
            ran_from(&s, 2, &second, &extension);
        }

        #[gpui::test]
        fn a_project_path_holds_for_an_extension_granted_or_loaded_after_trust(
            cx: &mut TestAppContext,
        ) {
            let state = tempfile::tempdir().unwrap();
            let consent = state.path().join(CONSENT_FILE);
            let mut s = Lsp::untrusted(cx);
            s.cx.update(|_, cx| set_extension_consent_file(cx, consent.clone()));
            let dir = tempfile::tempdir().unwrap();
            let first = bin(dir.path(), "first");
            write_project(&s, &path_table(&first, ""));

            // Trusted before the extension's there, granted after.
            s.set_trust(true);
            let taplo = taplo(dir.path(), Vec::new());
            let extension = taplo.extension_dir.clone();
            allow_extension(&mut s, vec![taplo.clone()]);
            open_toml(&mut s, 1);
            ran_from(&s, 1, &first, &extension);

            // A later session reads the project's record before the
            // extension loads.
            close_folder(&mut s);
            let root = s.root.clone();
            s.cx.update(|_, cx| {
                set_extension_consent_file(cx, consent.clone());
                set_extension_servers(cx, Vec::new());
            });
            let mut t = s.another_rooted(&root);
            t.draw();
            t.cx.update(|_, cx| set_extension_servers(cx, vec![taplo]));
            t.draw();
            t.open("a.toml");
            t.until("taplo to launch", |t| t.fake.launches() == 2);
            ran_from(&t, 2, &first, &extension);
            assert_eq!(pending(&mut t), []);
        }

        #[gpui::test]
        fn one_project_s_path_consent_holds_for_its_own_launches_alone(cx: &mut TestAppContext) {
            let mut s = Lsp::untrusted(cx);
            let dir = tempfile::tempdir().unwrap();
            let first = bin(dir.path(), "first");
            // The user's PATH for it, which the extension's grant binds:
            // the project's, the same, is consented to at trust.
            s.write_user_settings(&path_table(&first, ""));
            allow_extension(&mut s, vec![taplo(dir.path(), Vec::new())]);
            write_project(&s, &path_table(&first, ""));
            s.set_trust(true);
            open_toml(&mut s, 1);

            // Another folder, trusted, with no project settings: the
            // user's PATH finds another executable than the grant's.
            let other = tempfile::tempdir().unwrap();
            let other = dunce::canonicalize(other.path()).unwrap();
            fs::write(other.join("b.toml"), "b = 1\n").unwrap();
            let mut t = s.another_rooted(&other);
            t.set_trust(true);
            t.open(&other.join("b.toml").to_string_lossy());
            for _ in 0..5 {
                t.draw();
            }
            assert_eq!(t.fake.launches(), 1);
        }

        #[gpui::test]
        fn a_path_the_user_sets_too_holds_across_reads_and_sessions(cx: &mut TestAppContext) {
            let state = tempfile::tempdir().unwrap();
            let consent = state.path().join(CONSENT_FILE);
            let mut s = Lsp::untrusted(cx);
            s.cx.update(|_, cx| set_extension_consent_file(cx, consent.clone()));
            let dir = tempfile::tempdir().unwrap();
            let first = bin(dir.path(), "first");
            let taplo = taplo(dir.path(), Vec::new());
            let extension = taplo.extension_dir.clone();
            s.write_user_settings(&path_table(&first, ""));
            allow_extension(&mut s, vec![taplo]);
            write_project(&s, &path_table(&first, ""));
            s.set_trust(true);
            open_toml(&mut s, 1);

            // A change to what doesn't run restarts it, as consented.
            write_project(
                &s,
                &path_table(&first, "initialization_options = { edited = true }\n"),
            );
            project_changed(&mut s);
            s.until("taplo to restart", |s| s.fake.launches() == 2);
            ran_from(&s, 2, &first, &extension);

            // So does a later session.
            let root = s.root.clone();
            s.cx.update(|_, cx| set_extension_consent_file(cx, consent.clone()));
            let mut t = s.another_rooted(&root);
            t.open("a.toml");
            t.until("taplo to launch", |t| t.fake.launches() == 3);
            ran_from(&t, 3, &first, &extension);
        }

        /// An extension whose `PATH` finds the `taplo` its package holds,
        /// then, if `other`, another; a project file whose `taplo` table is
        /// `table`, which sets no `PATH`, consented to at trust; the
        /// package's `taplo` then removed, and the server restarted: it
        /// never runs another.
        fn a_removed_package_executable_stays_bound(
            cx: &mut TestAppContext,
            other: bool,
            table: &str,
        ) {
            let mut s = Lsp::untrusted(cx);
            let dir = tempfile::tempdir().unwrap();
            let held = bin(&dir.path().join("toml"), "bin");
            let other = other.then(|| bin(dir.path(), "other"));
            let path = match &other {
                Some(other) => format!("{held}:{other}"),
                None => held.clone(),
            };
            let taplo = taplo(dir.path(), vec![("PATH".into(), path)]);
            let extension = taplo.extension_dir.clone();
            allow_extension(&mut s, vec![taplo]);
            write_project(&s, &format!("[lsp.servers.taplo]\n{table}\n"));
            s.set_trust(true);
            open_toml(&mut s, 1);

            fs::remove_file(Path::new(&held).join("taplo")).unwrap();
            write_project(
                &s,
                &format!(
                    "[lsp.servers.taplo]\n{table}\ninitialization_options = {{ edited = true }}\n"
                ),
            );
            project_changed(&mut s);
            s.until("taplo to restart", |s| s.fake.launches() == 2);
            // Each launch, the first and any since, ran the package's own
            // `taplo` from its snapshot: neither the live one, gone, nor
            // another on the PATH.
            for (spec, _) in s.fake.launched() {
                assert!(spec.command.ends_with("bin/taplo"), "{:?}", spec.command);
                assert!(!spec.command.starts_with(&extension), "{:?}", spec.command);
                if let Some(other) = &other {
                    assert!(!spec.command.starts_with(other), "{:?}", spec.command);
                }
            }
        }

        const COMMAND: &str = "command = \"taplo\"";
        const NO_ENV: &str = "env = {}";
        const OTHER_ENV: &str = "env = { EXTRA = \"1\" }";

        #[gpui::test]
        fn a_removed_package_executable_never_runs_another_on_the_path(cx: &mut TestAppContext) {
            a_removed_package_executable_stays_bound(cx, true, COMMAND);
        }

        #[gpui::test]
        fn a_removed_package_executable_with_none_other_on_the_path(cx: &mut TestAppContext) {
            a_removed_package_executable_stays_bound(cx, false, COMMAND);
        }

        #[gpui::test]
        fn an_empty_project_env_keeps_the_package_executable_bound(cx: &mut TestAppContext) {
            a_removed_package_executable_stays_bound(cx, true, NO_ENV);
        }

        #[gpui::test]
        fn an_empty_project_env_with_none_other_on_the_path(cx: &mut TestAppContext) {
            a_removed_package_executable_stays_bound(cx, false, NO_ENV);
        }

        #[gpui::test]
        fn a_project_env_without_path_keeps_the_package_executable_bound(cx: &mut TestAppContext) {
            a_removed_package_executable_stays_bound(cx, true, OTHER_ENV);
        }

        #[gpui::test]
        fn a_project_env_without_path_with_none_other_on_the_path(cx: &mut TestAppContext) {
            a_removed_package_executable_stays_bound(cx, false, OTHER_ENV);
        }

        #[gpui::test]
        fn a_project_path_finds_another_than_one_the_package_holds(cx: &mut TestAppContext) {
            let mut s = Lsp::untrusted(cx);
            let dir = tempfile::tempdir().unwrap();
            // The extension's own PATH finds the executable it holds.
            let extension = dir.path().join("toml");
            let held = bin(&extension, "bin");
            let taplo = taplo(dir.path(), vec![("PATH".into(), held)]);
            let extension = taplo.extension_dir.clone();
            allow_extension(&mut s, vec![taplo]);
            let first = bin(dir.path(), "first");
            write_project(&s, &path_table(&first, ""));
            s.set_trust(true);
            open_toml(&mut s, 1);
            ran_from(&s, 1, &first, &extension);
        }
    }
}
