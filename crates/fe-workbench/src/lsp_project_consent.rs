//! Consent for the language servers a project's settings file runs
//! (security review F2): a `[lsp.servers.<name>]` table in a trusted root's
//! `.tenmoku/settings.toml` whose `command`, `args` or `env` makes what the
//! server runs other than the user's settings and the built-ins would.
//!
//! - **Trusting the folder consents to what's there.** The first trusted
//!   read of a project file that has no record in the consent file
//!   ([`super::CONSENT_FILE`]) grants each of its servers what it runs then,
//!   and makes the file's record, even with no servers. A folder is first
//!   trusted with no record: one the user decides isn't trusted, or under
//!   a folder they decide isn't, loses its record as the decision is made
//!   or as a window next opens a root ([`forget_untrusted`]), so trusting
//!   it again consents again. A folder trusted before records were kept
//!   gets one on its first read. Reopening a folder that stayed trusted
//!   compares with its record.
//! - **A new or changed one waits.** A later read (the watcher, a reload,
//!   a later session) of a file with a record doesn't hand the manager a
//!   server whose command, arguments or environment has no grant: it keeps
//!   what was granted, or doesn't run if nothing was, and is
//!   [pending](pending_project_consents), asked about in the root's windows
//!   ([`crate::lsp_consent_prompt`]). Allowing it grants that and starts it;
//!   Don't Allow keeps it from running, unasked until it changes again.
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
    collections::{BTreeMap, HashMap, HashSet},
    io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

use fe_config::{
    project_settings_path,
    settings::{LspServerSettings, LspSettings},
};
use fe_lsp::ServerSpec;
use gpui::{App, BorrowAppContext as _, Global};

use super::{ConsentStore, Decision, Invocation, ProjectEntry, ProjectInvocation, consent_file};

/// A project file's server waiting for the user's decision.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct PendingProjectConsent {
    /// The project settings file, as the record is keyed.
    pub(crate) file: PathBuf,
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
    /// The user declined this very invocation: it isn't asked about again.
    pub(crate) declined: bool,
}

impl PendingProjectConsent {
    /// Its file and server, as the prompt keys what it asks about.
    pub(crate) fn key(&self) -> (PathBuf, String) {
        (self.file.clone(), self.server.clone())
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

/// A project file's record as a read found it in the consent file.
pub(crate) type Loaded = Result<Option<Vec<ProjectEntry>>, String>;

/// Reads `project`'s record from the consent file, if there's one: blocking,
/// so off the main thread.
pub(crate) fn load(consent: Option<&Path>, project: &Path) -> Loaded {
    let Some(consent) = consent else {
        return Ok(None);
    };
    ConsentStore::new(consent)
        .project(project)
        .map(|record| record.map(|record| record.server))
}

/// This session's project records and decisions, over the consent file's,
/// and the servers waiting. Changes with each, so a view can observe it.
#[derive(Default)]
pub(crate) struct ProjectConsent {
    /// Each project file's record this session: its servers' decisions by
    /// name, over the file's. A file here has a record.
    session: HashMap<PathBuf, BTreeMap<String, ProjectEntry>>,
    /// The project files seen with a record this session: one whose record
    /// then goes from the consent file still has one.
    seen: HashSet<PathBuf>,
    pending: Vec<PendingProjectConsent>,
    /// Bumped with each decision, so the workbenches apply them.
    decisions: u64,
    /// [`forget_untrusted`] is to run once the current update is done.
    forget_due: bool,
    approved: Approved,
}

/// What each trusted project file's settings consented to make its
/// servers run, by file and server, as the settings set it: shared with
/// the launch gates ([`approves`]).
pub(crate) type Approved = Arc<Mutex<HashMap<PathBuf, BTreeMap<String, ProjectInvocation>>>>;

/// The project files' consents the launch gates check against.
pub(crate) fn approved(cx: &mut App) -> Approved {
    cx.default_global::<ProjectConsent>().approved.clone()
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
    lock(&state.approved).clear();
    state.decisions += 1;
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
/// `user`, the user's alone), with each server the project file makes run
/// something not granted withheld: run as granted, or not at all. `loaded`
/// is the file's record as read. A file with no record has its servers
/// granted, each whose command, arguments or environment it sets even if
/// the user's set the same, and gets one. Lists the withheld servers as
/// pending, in place of the file's last, and what the others run as
/// [approved](approves).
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
    let on_disk = loaded.unwrap_or_else(|error| {
        log::warn!("{error}; asking about the project's language servers again");
        Some(Vec::new())
    });
    let seen = on_disk.is_some() || state.session.contains_key(file) || state.seen.contains(file);
    state.seen.insert(file.to_owned());
    let session = state.session.get(file);
    let mut entries: BTreeMap<String, ProjectEntry> = on_disk
        .into_iter()
        .flatten()
        .map(|entry| (entry.name.clone(), entry))
        .collect();
    entries.extend(
        session
            .into_iter()
            .flatten()
            .map(|(name, entry)| (name.clone(), entry.clone())),
    );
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
    let approved = state.approved.clone();
    let mut consented: BTreeMap<String, ProjectInvocation> = BTreeMap::new();
    if !seen {
        let granted: Vec<ProjectEntry> = ours
            .into_iter()
            .filter(|(name, ours)| *ours != theirs(name) || sets(name))
            .inspect(|(name, ours)| {
                consented.insert(name.clone(), ours.clone());
            })
            .map(|(name, invocation)| ProjectEntry {
                name,
                decision: Decision::Granted,
                invocation,
            })
            .collect();
        state.session.insert(
            file.to_owned(),
            granted
                .iter()
                .map(|entry| (entry.name.clone(), entry.clone()))
                .collect(),
        );
        state.pending.retain(|pending| pending.file != file);
        if let Some(consent) = consent
            && let Err(error) = ConsentStore::new(&consent).record_project(file, granted)
        {
            log::error!(
                "can't record {}'s language servers in {}: {error}",
                file.display(),
                consent.display()
            );
        }
        lock(&approved).insert(file.to_owned(), consented);
        cx.update_global::<ProjectConsent, _>(|_, _| {});
        return merged;
    }
    // What runs as granted holds for the launches, asked about or not.
    for (name, ours) in &ours {
        if entries
            .get(name)
            .is_some_and(|entry| entry.decision == Decision::Granted && entry.invocation == *ours)
        {
            consented.insert(name.clone(), ours.clone());
        }
    }
    // Later, only a server the project file makes run other than the
    // user's settings would is asked about.
    let project: Vec<(String, ProjectInvocation)> = ours
        .into_iter()
        .filter(|(name, ours)| *ours != theirs(name))
        .collect();
    let mut pending = Vec::new();
    for (name, ours) in project {
        let ask = |previous: Option<ProjectInvocation>, declined: bool| PendingProjectConsent {
            file: file.to_owned(),
            server: name.clone(),
            invocation: ours.clone(),
            runs: ours.over(&name, &extensions),
            ran: previous
                .as_ref()
                .map(|previous| previous.over(&name, &extensions)),
            previous,
            declined,
        };
        let server = merged.servers.get_mut(&name).expect("listed");
        match entries.get(&name) {
            Some(entry) if entry.invocation == ours && entry.decision == Decision::Granted => {}
            Some(entry) if entry.decision == Decision::Granted => {
                pending.push(ask(Some(entry.invocation.clone()), false));
                entry.invocation.set(server);
                consented.insert(name.clone(), entry.invocation.clone());
            }
            entry => {
                let declined = entry.is_some_and(|entry| {
                    entry.invocation == ours && entry.decision == Decision::Declined
                });
                pending.push(ask(None, declined));
                theirs(&name).set(server);
                server.enabled = false;
            }
        }
    }
    lock(&approved).insert(file.to_owned(), consented);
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
/// to what its servers run then.
pub(crate) fn forget_untrusted(cx: &mut App) {
    cx.default_global::<ProjectConsent>().forget_due = false;
    let decided = kiln_shell::trust::decisions(cx);
    let untrusted = move |file: &Path| {
        file.ancestors()
            .find(|root| project_settings_path(root) == file)
            .is_some_and(|root| decided(root) == Some(false))
    };
    let consent = consent_file(cx);
    let state = cx.default_global::<ProjectConsent>();
    state.session.retain(|file, _| !untrusted(file));
    state.seen.retain(|file| !untrusted(file));
    lock(&state.approved).retain(|file, _| !untrusted(file));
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
}

/// Lets `pending`'s server run exactly what it shows, from now on and in
/// later sessions; the workbenches then start it. Written to the consent
/// file before this returns, and holds for the session even if that write
/// fails, which is returned.
pub(crate) fn grant_project_server(
    cx: &mut App,
    pending: &PendingProjectConsent,
) -> io::Result<()> {
    decide(cx, pending, Decision::Granted)
}

/// Keeps `pending`'s server from running what it shows, and from being
/// asked about again until that changes. Written as
/// [`grant_project_server`] writes.
pub(crate) fn decline_project_server(
    cx: &mut App,
    pending: &PendingProjectConsent,
) -> io::Result<()> {
    decide(cx, pending, Decision::Declined)
}

fn decide(cx: &mut App, pending: &PendingProjectConsent, decision: Decision) -> io::Result<()> {
    let entry = ProjectEntry {
        name: pending.server.clone(),
        decision,
        invocation: pending.invocation.clone(),
    };
    let consent = consent_file(cx);
    cx.update_global::<ProjectConsent, _>(|state, _| {
        state
            .session
            .entry(pending.file.clone())
            .or_default()
            .insert(entry.name.clone(), entry.clone());
        state.pending.retain(|other| other.key() != pending.key());
        state.decisions += 1;
    });
    match consent {
        Some(consent) => ConsentStore::new(&consent)
            .record_project(&pending.file, vec![entry])
            .inspect_err(|error| {
                log::error!(
                    "can't record the decision on {}'s language server {} in {}: {error}",
                    pending.file.display(),
                    pending.server,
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

    use super::{PendingProjectConsent, ProjectInvocation, pending_project_consents};
    use crate::{
        CONSENT_FILE, lsp::hand_extension_servers, lsp_consent::ConsentStore,
        lsp_consent_prompt::project_prompt_text, set_extension_consent_file, tests::lsp::Lsp,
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
                server: "rust-analyzer".into(),
                invocation: runs("ra-planted"),
                previous: Some(runs("ra-project")),
                runs: in_all("ra-planted"),
                ran: Some(in_all("ra-project")),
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
        assert_eq!(pending(&mut s)[0].previous, Some(runs("ra-project")));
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
                .record_project(&other, Vec::new())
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
        assert_eq!(pending(&mut s)[0].invocation, runs("ra-next"));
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
            assert_eq!(waiting[0].runs.command.as_deref(), Some("node"));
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
                .is_some_and(|p| p.invocation.env.is_some())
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
