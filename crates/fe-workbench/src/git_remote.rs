//! Talking to a remote: `git.fetch`, `git.pull`, `git.push` and
//! `git.push_force_with_lease`, as VS Code's Git: Fetch, Pull, Push and Push
//! (Force with Lease), and `git.update_project`, as JetBrains' Update
//! Project, routed here by `git_commands`.
//!
//! - **Fetch** leaves pruning to the repository's `fetch.prune`.
//! - **Update Project** fetches the upstream's remote, never pruning whatever
//!   the repository's config says, then fast-forwards HEAD's branch to its
//!   upstream, as a pull does. A branch that has diverged from its upstream
//!   says it can't fast-forward, and offers no merge or rebase; one with no
//!   upstream fetches nothing.
//! - **Pull** only fast-forwards, so the editor never starts a merge or
//!   rebase unasked. It, and Update Project, changes the index and the working tree, so it takes
//!   its turn among the work that changes a repository (`git_stage`'s queue);
//!   fetches and pushes touch neither, and don't hold that work up for as long
//!   as the network takes. Once it's run, the open files are checked against
//!   disk, reloading those it changed.
//! - **Push** goes to the upstream, never with a lease. With none, it
//!   publishes the branch to `origin`, or the only remote, and says the
//!   upstream was set; with several remotes and no `origin`, it asks for one
//!   to be set by hand.
//! - **Push (Force with Lease)** is its own command, and asks first, naming
//!   the branch and upstream. A yes holds for those and the branch's commit
//!   alone: if any has changed by then, nothing is pushed, and what's pushed is
//!   that commit to that destination, whatever HEAD does meanwhile. It doesn't
//!   publish.
//!
//! A remote that wants credentials git can't find asks for them in the
//! window, when the app has set up the helper (`git_askpass`); such a
//! command runs on a thread of its own while it may wait on the user.
//!
//! One runs at a time in a repository: another asked for meanwhile answers
//! [`ALREADY_RUNNING`], in any window into it, by any path or linked worktree,
//! so finding the repository comes first, in the background. Each runs git in
//! the background, with a toast saying it's going and one saying how it went.
//! The Changes panel's header buttons run them too, and are off while one
//! runs ([`is_busy`]), told as one starts and once it's done. A background
//! fetch (`git_auto_fetch`) isn't one of them: a command asked for while one
//! runs waits for it to end, then runs, and once it's run the next background
//! fetch is an interval later.
//! How it went is said even if the root's changed or the window's closed by
//! then, as nothing else would tell of a push that failed. A pull's open files
//! are checked whatever the root is by then, as a new root keeps the tabs but
//! not the watcher that would have noticed; the git state is only read again
//! if the root's still the one it ran in.

use std::{
    ffi::OsStr,
    io,
    path::{Path, PathBuf},
    process::Output,
    rc::{Rc, Weak},
};

use fe_git::{Askpass, GitError, Grant, Head, PullMode, RemoteError, Repo};
use fe_host::{ErrPipe, LocalProcess, Pipe, ProcSpec, ProcStdio, ProcessHost, ProcessIo};
use gpui::{App, AppContext as _, AsyncApp, Context, EntityId, Global, SharedString, Window};
use kiln_l10n::{tr, verbatim};

use super::{
    super::{
        git_stage,
        toast::{self, Toast},
    },
    GitCommand, GitOp, git_auto_fetch, git_untrusted,
};
use crate::{Workbench, git_askpass};

/// What a command answers outside a repository.
fn no_repo() -> SharedString {
    tr!("workbench-git-not-a-repository")
}

/// What a command answers while another's running in its repository.
pub(crate) fn already_running() -> SharedString {
    tr!("workbench-git-remote-already-running")
}

/// What force-pushing says under its question.
fn force_detail() -> SharedString {
    tr!("workbench-git-remote-force-detail")
}

/// What a force-push answers when a yes no longer holds.
pub(crate) fn target_changed() -> SharedString {
    tr!("workbench-git-remote-target-changed")
}

/// What a push answers on a branch with nothing to push.
fn no_commits() -> SharedString {
    tr!("workbench-git-remote-no-commits")
}

/// Runs `op`, a remote command, once its repository's been found in the
/// background.
pub(super) fn run(
    workbench: &mut Workbench,
    op: GitOp,
    window: &mut Window,
    cx: &mut Context<Workbench>,
) {
    let Some(root) = workbench.root().map(Path::to_owned) else {
        return workbench.fail_git_op(&op, no_repo().into(), cx);
    };
    let Some(grant) = workbench.git_trust(cx) else {
        return workbench.fail_git_op(&op, git_untrusted(), cx);
    };
    let origin = Origin {
        root,
        git: workbench.git.entity_id(),
        grant,
    };
    let (root, command, grant) = (origin.root.clone(), op.command, origin.grant.clone());
    let host = workbench.hosts.process.clone();
    let found = cx.background_spawn(async move { find(&*host, &root, command, &grant) });
    cx.spawn_in(window, async move |workbench, cx| {
        let found = found.await;
        workbench
            .update_in(cx, |workbench, window, cx| {
                workbench.remote_found(origin, op, found, window, cx)
            })
            .ok();
    })
    .detach();
}

/// The root a command started in, the git state that root's, which a new
/// root replaces, and the root's grant as it started, which all its git
/// runs under, a force-push's yes given later included.
#[derive(Clone, Debug)]
struct Origin {
    root: PathBuf,
    git: EntityId,
    grant: Grant,
}

/// What a force-push does, as its question is asked about.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Target {
    branch: String,
    /// The branch's commit, what's pushed.
    commit: String,
    remote: String,
    /// The full name of the branch replaced there.
    merge: String,
}

impl Target {
    /// Where it's pushed, as `origin/main`.
    fn upstream(&self) -> String {
        let merge = self.merge.strip_prefix("refs/heads/");
        format!("{}/{}", self.remote, merge.unwrap_or(&self.merge))
    }
}

/// What a command found before it starts.
#[derive(Debug)]
struct Found {
    /// The repository's shared git directory, the same by any path into it
    /// and from any of its linked worktrees.
    repository: PathBuf,
    /// For a force-push, what it would replace, or why it can't. An answer
    /// only once nothing's running, which is the answer otherwise.
    target: Result<Option<Target>, RemoteError>,
}

/// How a command went.
#[derive(Debug)]
enum Outcome {
    /// It ran; what its toast says.
    Done(String),
    NoRepo,
    /// The root was untrusted before it ran: nothing ran.
    Untrusted,
    Failed(RemoteError),
}

/// The repositories a command's running in, each until its claim's gone.
/// Observers hear each claim made, and each command done.
#[derive(Default)]
pub(crate) struct Running(Vec<(PathBuf, Weak<()>)>);

impl Global for Running {}

/// Whether a command's running in `repository`.
fn is_running(repository: &Path, cx: &mut App) -> bool {
    forget_done(cx);
    let running = &cx.default_global::<Running>().0;
    running.iter().any(|(busy, _)| busy == repository)
}

/// Forgets the commands done, telling [`Running`]'s observers.
fn forget_done(cx: &mut App) {
    let running = &mut cx.default_global::<Running>().0;
    running.retain(|(_, claim)| claim.strong_count() > 0);
}

/// Whether a command's running in `repository`, as found by [`repository`],
/// without telling [`Running`]'s observers, so a view may ask as it draws.
pub(crate) fn is_busy(repository: &Path, cx: &App) -> bool {
    (cx.try_global::<Running>()).is_some_and(|running| {
        (running.0.iter()).any(|(busy, claim)| busy == repository && claim.strong_count() > 0)
    })
}

/// Marks a command as running in `repository` for as long as what's returned
/// lives, which a task going with its window can't outlast; none if one
/// already is.
fn claim(repository: &Path, cx: &mut App) -> Option<Rc<()>> {
    if is_running(repository, cx) {
        return None;
    }
    let claim = Rc::new(());
    let running = &mut cx.default_global::<Running>().0;
    running.push((repository.to_owned(), Rc::downgrade(&claim)));
    Some(claim)
}

impl Workbench {
    /// `op`'s repository has been looked for: answers, asks or starts, unless
    /// the root's changed since.
    fn remote_found(
        &mut self,
        origin: Origin,
        op: GitOp,
        found: Result<Option<Found>, RemoteError>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.git.entity_id() != origin.git {
            return log::info!("not running {:?}: the root changed", op.command);
        }
        let Found { repository, target } = match found {
            Ok(Some(found)) => found,
            Ok(None) => return self.fail_git_op(&op, no_repo().into(), cx),
            Err(error) => return toast::show(cx, failure(op.command, error, &origin.root)),
        };
        if is_running(&repository, cx) {
            return toast::show(cx, Toast::info(already_running()));
        }
        match target {
            Err(error) => toast::show(cx, failure(op.command, error, &origin.root)),
            Ok(Some(target)) => self.ask_force_push(origin, repository, target, window, cx),
            Ok(None) => self.start_remote(origin, repository, None, op.command, window, cx),
        }
    }

    /// Asks whether to force-push to `target`, then does on a yes. Nothing is
    /// running meanwhile, so a question left unanswered holds nothing up.
    fn ask_force_push(
        &mut self,
        origin: Origin,
        repository: PathBuf,
        target: Target,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (answer, answered) = futures::channel::oneshot::channel();
        let titles = vec![
            tr!("workbench-git-yes").into(),
            tr!("workbench-git-no").into(),
        ];
        let question = (Toast::warning(force_question(&target)).detail(force_detail())).choices(
            titles,
            move |choice| {
                answer.send(choice).ok();
            },
        );
        toast::show(cx, question);
        cx.spawn_in(window, async move |workbench, cx| {
            if answered.await != Ok(Some(0)) {
                return;
            }
            workbench
                .update_in(cx, |workbench, window, cx| {
                    let command = GitCommand::PushForceWithLease;
                    workbench.start_remote(origin, repository, Some(target), command, window, cx)
                })
                .ok();
        })
        .detach();
    }

    /// Runs `command` in `origin`'s repository in the background, unless the
    /// root's changed or one's running there already. Not if the root isn't
    /// trusted now (a force-push confirmed after it was untrusted) nor once
    /// a background fetch it waits for is done, if it isn't by then: it says
    /// so.
    fn start_remote(
        &mut self,
        origin: Origin,
        repository: PathBuf,
        confirmed: Option<Target>,
        command: GitCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.git.entity_id() != origin.git {
            return log::info!("not running {command:?}: the root changed");
        }
        let trust = origin.grant.clone();
        if !trust.is_live() {
            return toast::show(cx, Toast::info(git_untrusted()));
        }
        let Some(claim) = claim(&repository, cx) else {
            return toast::show(cx, Toast::info(already_running()));
        };
        let going = Toast::info(progress(command));
        let going = self.toasts.update(cx, |layer, cx| layer.push(going, cx));
        let workbench = cx.weak_entity();
        let window = window.window_handle();
        let host = self.hosts.process.clone();
        let start = move |cx: &mut App| {
            #[cfg(test)]
            let gate = git_stage::test_gate(cx);
            let root = origin.root.clone();
            let askpass = git_askpass::askpass(workbench.clone(), window, cx);
            let background = git_auto_fetch::in_flight(&repository, cx);
            let outcome = cx.background_spawn(async move {
                // A background fetch running in the repository goes first.
                background.await;
                #[cfg(test)]
                gate.await;
                if !trust.is_live() {
                    return Outcome::Untrusted;
                }
                let Some(askpass) = askpass else {
                    return run_remote(&*host, &root, command, confirmed.as_ref(), None, &trust);
                };
                // It may wait on the user for as long as they take, which
                // a thread of the background pool shouldn't.
                let (done, outcome) = futures::channel::oneshot::channel();
                let ran = std::thread::Builder::new()
                    .name(format!("git {}", verb(command)))
                    .spawn(move || {
                        let outcome = run_remote(
                            &*host,
                            &root,
                            command,
                            confirmed.as_ref(),
                            Some(askpass),
                            &trust,
                        );
                        done.send(outcome).ok();
                    });
                match ran {
                    Ok(_) => outcome.await.unwrap_or_else(|_| {
                        Outcome::Failed(failed(&tr!("workbench-git-remote-failed")))
                    }),
                    Err(error) => Outcome::Failed(failed(&error.to_string())),
                }
            });
            cx.spawn(async move |cx: &mut AsyncApp| {
                let outcome = outcome.await;
                (cx.update_window(window, |_, window, cx| {
                    (workbench.update(cx, |workbench, cx| {
                        workbench.toasts.update(cx, |layer, cx| {
                            layer.dismiss(going, cx);
                        });
                        workbench.remote_ran(&origin, command, window, cx)
                    }))
                    .ok();
                }))
                .ok();
                let succeeded = matches!(outcome, Outcome::Done(_));
                let told = told(command, outcome, &origin.root);
                cx.update(|cx| toast::show(cx, told));
                drop(claim);
                cx.update(forget_done);
                cx.update(|cx| git_auto_fetch::remote_ran(&repository, succeeded, cx));
            })
        };
        match command {
            GitCommand::Pull | GitCommand::UpdateProject => git_stage::mutate(cx, start),
            _ => start(cx).detach(),
        }
    }

    /// `command`, from `origin`, has run: reads git again, unless the root's
    /// changed since, and after a pull or an update (conflicts change files too) checks the
    /// open files, which a new root keeps.
    fn remote_ran(
        &mut self,
        origin: &Origin,
        command: GitCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.git.entity_id() == origin.git {
            self.git.update(cx, |git, cx| git.refresh(cx));
        }
        if matches!(command, GitCommand::Pull | GitCommand::UpdateProject) {
            self.check_open_files(window, cx);
        }
    }
}

/// The repository containing `root`, if there's one, and what `command` needs
/// to know of it before it starts, git run on `host` under `grant`. Runs on
/// the background executor, and blocks until git exits.
fn find(
    host: &dyn ProcessHost,
    root: &Path,
    command: GitCommand,
    grant: &Grant,
) -> Result<Option<Found>, RemoteError> {
    let Some(repo) = Repo::discover_with(root, grant)? else {
        return Ok(None);
    };
    let repository = repository_on(host, &repo)?;
    let target = match command {
        GitCommand::PushForceWithLease => force_target(host, &repo).map(Some),
        _ => Ok(None),
    };
    Ok(Some(Found { repository, target }))
}

/// [`repository_on`] this machine.
pub(crate) fn repository(repo: &Repo) -> Result<PathBuf, RemoteError> {
    repository_on(&LocalProcess::default(), repo)
}

/// `repo`'s shared git directory, the same by any path into it and from any
/// of its linked worktrees, which a command running in it is known by, git
/// run on `host`. Blocks until git exits.
fn repository_on(host: &dyn ProcessHost, repo: &Repo) -> Result<PathBuf, RemoteError> {
    let shared = git_read_on(host, repo, &["rev-parse", "--git-common-dir"])?;
    (dunce::canonicalize(repo.workdir().join(shared))).map_err(|error| {
        failed(&tr!(
            "workbench-git-remote-git-directory",
            error = error.to_string()
        ))
    })
}

/// What a force-push from HEAD would do, as [`Repo::push`] finds it.
fn force_target(host: &dyn ProcessHost, repo: &Repo) -> Result<Target, RemoteError> {
    let branch = match repo.current_branch()? {
        Head::Branch(branch) => branch,
        Head::Unborn(_) => return Err(failed(&no_commits())),
        Head::Detached(_) => return Err(RemoteError::Detached),
    };
    let (remote, merge) = upstream_config(host, repo, &branch)?.ok_or(RemoteError::NoUpstream)?;
    let name = format!("refs/heads/{branch}^{{commit}}");
    let commit = git_read_on(host, repo, &["rev-parse", "--verify", &name])?;
    Ok(Target {
        branch,
        commit,
        remote,
        merge,
    })
}

/// `branch`'s configured upstream: its remote and the full name of the
/// branch on it, if it has both.
fn upstream_config(
    host: &dyn ProcessHost,
    repo: &Repo,
    branch: &str,
) -> Result<Option<(String, String)>, RemoteError> {
    let config = |key: &str| {
        let key = format!("branch.{branch}.{key}");
        git_read_on(host, repo, &["config", "--default", "", "--get", &key])
    };
    let (remote, merge) = (config("remote")?, config("merge")?);
    Ok((!remote.is_empty() && !merge.is_empty()).then_some((remote, merge)))
}

/// What force-pushing to `target` asks first.
fn force_question(target: &Target) -> String {
    let (branch, upstream) = (&target.branch, target.upstream());
    tr!(
        "workbench-git-remote-force-question",
        branch = branch.as_str(),
        upstream = upstream.as_str()
    )
    .into()
}

/// Force-pushes what was `confirmed`, if it's still what a force-push from
/// HEAD would do; what its toast says.
fn force_push(
    host: &dyn ProcessHost,
    repo: &Repo,
    confirmed: Option<&Target>,
) -> Result<String, RemoteError> {
    let target = force_target(host, repo)?;
    if confirmed != Some(&target) {
        return Err(failed(&target_changed()));
    }
    #[cfg(test)]
    after_force_check(repo.workdir());
    repo.force_push_commit(&target.commit, &target.remote, &target.merge)?;
    let (branch, upstream) = (&target.branch, target.upstream());
    Ok(tr!(
        "workbench-git-remote-force-pushed",
        branch = branch.as_str(),
        upstream = upstream.as_str()
    )
    .into())
}

/// What a test has happen in a working tree once a force-push's checks have
/// passed.
#[cfg(test)]
static AFTER_FORCE_CHECK: std::sync::Mutex<Vec<(PathBuf, ForceCheckHook)>> =
    std::sync::Mutex::new(Vec::new());

#[cfg(test)]
pub(crate) type ForceCheckHook = Box<dyn FnOnce() + Send>;

#[cfg(test)]
fn after_force_check(workdir: &Path) {
    let mut waiting = AFTER_FORCE_CHECK.lock().unwrap();
    let hook = (waiting.iter()).position(|(dir, _)| dir == workdir);
    let hook = hook.map(|ix| waiting.remove(ix).1);
    drop(waiting);
    if let Some(hook) = hook {
        hook();
    }
}

/// Runs `command` in the repository containing `root`, asking for
/// credentials through `askpass` if there's one, the git CLI run on `host`.
/// Runs off the main thread, and blocks until git exits.
fn run_remote(
    host: &dyn ProcessHost,
    root: &Path,
    command: GitCommand,
    confirmed: Option<&Target>,
    askpass: Option<Askpass>,
    grant: &Grant,
) -> Outcome {
    let mut repo = match Repo::discover_with(root, grant) {
        Ok(Some(repo)) => repo,
        Ok(None) => return Outcome::NoRepo,
        Err(GitError::Revoked) => return Outcome::Untrusted,
        Err(error) => return Outcome::Failed(error.into()),
    };
    repo.set_askpass(askpass);
    let ran = match command {
        GitCommand::Fetch => {
            (repo.fetch(false)).map(|()| tr!("workbench-git-remote-fetched").into())
        }
        GitCommand::Pull => (repo.pull(PullMode::FastForwardOnly))
            .map(|()| tr!("workbench-git-remote-pulled").into()),
        GitCommand::PushForceWithLease => force_push(host, &repo, confirmed),
        GitCommand::UpdateProject => update_project(host, &repo),
        _ => match repo.push(false) {
            Err(RemoteError::NoUpstream) => publish(host, &repo),
            pushed => pushed.map(|()| tr!("workbench-git-remote-pushed").into()),
        },
    };
    match ran {
        Ok(done) => Outcome::Done(done),
        // Revoked between two of its git runs: the rest didn't run.
        Err(RemoteError::Git(GitError::Revoked)) => Outcome::Untrusted,
        Err(error) => Outcome::Failed(error),
    }
}

/// Fetches the remote of HEAD's branch's upstream, never pruning, then
/// fast-forwards the branch to its upstream; what its toast says. Both are
/// pinned before the fetch: if HEAD's moved to another branch or the
/// upstream's changed by the time it's fetched, nothing is merged.
fn update_project(host: &dyn ProcessHost, repo: &Repo) -> Result<String, RemoteError> {
    let branch = head_branch(repo)?;
    let (remote, _) = upstream_config(host, repo, &branch)?.ok_or(RemoteError::NoUpstream)?;
    let (upstream, shown) = tracked(host, repo, &branch)?.ok_or(RemoteError::NoUpstream)?;
    // A branch tracking another local one (`branch.<name>.remote` is `.`)
    // has nothing to fetch.
    if remote != "." {
        git_remote(
            host,
            repo,
            &[
                "fetch",
                "-q",
                "--no-write-fetch-head",
                "--no-prune",
                "--",
                &remote,
            ],
        )?;
    }
    #[cfg(test)]
    after_update_fetch(repo.workdir());
    let still = head_branch(repo).ok().as_ref() == Some(&branch)
        && tracked(host, repo, &branch)?.is_some_and(|(now, _)| now == upstream);
    if !still {
        return Err(failed(&tr!("workbench-git-remote-update-moved")));
    }
    let before = git_read_on(host, repo, &["rev-parse", "HEAD"])?;
    // `--ff-only` never makes a commit, so never signs one; nor does it
    // stash, whatever `merge.autoStash` says.
    let merged = git_run(
        host,
        repo,
        &["merge", "-q", "--ff-only", "--no-autostash", &upstream],
        &[],
    )?;
    if !merged.status.success() {
        let stderr = String::from_utf8_lossy(&merged.stderr);
        if stderr.contains("Not possible to fast-forward") {
            return Err(RemoteError::NotFastForward);
        }
        return Err(failed(&output_text(&merged)));
    }
    let after = git_read_on(host, repo, &["rev-parse", "HEAD"])?;
    let (branch, upstream) = (branch.as_str(), shown.as_str());
    Ok(if before == after {
        tr!(
            "workbench-git-remote-up-to-date",
            branch = branch,
            upstream = upstream
        )
    } else {
        tr!(
            "workbench-git-remote-updated",
            branch = branch,
            upstream = upstream
        )
    }
    .into())
}

/// HEAD's branch, if it's on one with commits.
fn head_branch(repo: &Repo) -> Result<String, RemoteError> {
    match repo.current_branch()? {
        Head::Branch(branch) => Ok(branch),
        Head::Unborn(_) => Err(failed(&no_commits())),
        Head::Detached(_) => Err(RemoteError::Detached),
    }
}

/// The full and short names of the ref `branch`'s upstream is fetched to,
/// `refs/remotes/origin/main` and `origin/main`, if it has one. Blocks until
/// git exits.
fn tracked(
    host: &dyn ProcessHost,
    repo: &Repo,
    branch: &str,
) -> Result<Option<(String, String)>, RemoteError> {
    let full = format!("refs/heads/{branch}");
    let format = verbatim!("--format=%(upstream) %(upstream:short)");
    let line = git_read_on(host, repo, &["for-each-ref", format, &full])?;
    Ok((line.split_once(' '))
        .filter(|(upstream, _)| !upstream.is_empty())
        .map(|(upstream, shown)| (upstream.to_owned(), shown.to_owned())))
}

/// What a test has happen in a working tree once an update has fetched.
#[cfg(test)]
pub(crate) static AFTER_UPDATE_FETCH: std::sync::Mutex<Vec<(PathBuf, ForceCheckHook)>> =
    std::sync::Mutex::new(Vec::new());

#[cfg(test)]
fn after_update_fetch(workdir: &Path) {
    let mut waiting = AFTER_UPDATE_FETCH.lock().unwrap();
    let hook = (waiting.iter()).position(|(dir, _)| dir == workdir);
    let hook = hook.map(|ix| waiting.remove(ix).1);
    drop(waiting);
    if let Some(hook) = hook {
        hook();
    }
}

/// What git's own messages say when a remote wants credentials it can't
/// ask for here, as fe-git reads them.
const AUTH_MARKERS: &[&str] = &[
    verbatim!("Authentication failed"),
    verbatim!("could not read Username"),
    verbatim!("could not read Password"),
    verbatim!("Permission denied ("),
];

/// Runs `git args` against a remote in `repo`'s working tree, never asking
/// for credentials, as fe-git's fetch does. Blocks until git exits.
fn git_remote(host: &dyn ProcessHost, repo: &Repo, args: &[&str]) -> Result<(), RemoteError> {
    // An empty GIT_ASKPASS also keeps git from falling back to SSH_ASKPASS;
    // Git Credential Manager has its own switch.
    let mut envs = vec![("GIT_ASKPASS", ""), ("GCM_INTERACTIVE", "never")];
    let own_ssh = ["GIT_SSH_COMMAND", "GIT_SSH"]
        .iter()
        .any(|var| std::env::var_os(var).is_some())
        || !git_read_on(
            host,
            repo,
            &["config", "--default", "", "--get", "core.sshCommand"],
        )?
        .is_empty();
    if !own_ssh {
        envs.push(("GIT_SSH_COMMAND", verbatim!("ssh -o BatchMode=yes")));
    }
    let output = git_run(host, repo, args, &envs)?;
    if output.status.success() {
        return Ok(());
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    let output = output_text(&output);
    Err(
        if stderr.contains("[rejected]") || stderr.contains("[remote rejected]") {
            RemoteError::Rejected { output }
        } else if AUTH_MARKERS.iter().any(|marker| stderr.contains(marker)) {
            RemoteError::Auth { output }
        } else {
            RemoteError::Failed { output }
        },
    )
}

/// Runs `git args` on `host` in `repo`'s working tree with `envs` too, in
/// the C locale, never prompting; whatever its exit status. Blocks until git
/// exits.
fn git_run(
    host: &dyn ProcessHost,
    repo: &Repo,
    args: &[&str],
    envs: &[(&str, &str)],
) -> Result<Output, RemoteError> {
    // Nothing once the grant the repository was opened with is revoked.
    repo.check_grant()?;
    let quiet = [("GIT_TERMINAL_PROMPT", "0"), ("LC_ALL", "C")];
    git_cli(host, repo.workdir(), args, &[&quiet[..], envs].concat())
        .map_err(|error| failed(&tr!("workbench-git-error", error = error.to_string())))
}

/// Runs `git args` on `host` in `workdir`, with `envs` set too, to its end
/// as [`std::process::Command::output`] does: stdin closed, and stdout and
/// stderr read. Blocks until git exits.
pub(crate) fn git_cli(
    host: &dyn ProcessHost,
    workdir: &Path,
    args: &[impl AsRef<OsStr>],
    envs: &[(&str, &str)],
) -> io::Result<Output> {
    let spec = ProcSpec {
        program: "git".into(),
        args: args.iter().map(|arg| arg.as_ref().to_owned()).collect(),
        env: (envs.iter())
            .map(|&(name, value)| (name.into(), value.into()))
            .collect(),
        cwd: workdir.to_owned(),
        stdio: ProcStdio {
            stdin: Pipe::Null,
            stdout: Pipe::Piped,
            stderr: ErrPipe::Piped,
        },
    };
    host.spawn(spec).and_then(ProcessIo::output)
}

/// All a git run printed, trimmed.
fn output_text(output: &Output) -> String {
    let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
    text.push_str(&String::from_utf8_lossy(&output.stderr));
    text.trim().to_owned()
}

/// Publishes HEAD's branch, which has no upstream, to the remote to use; what
/// its toast says.
fn publish(host: &dyn ProcessHost, repo: &Repo) -> Result<String, RemoteError> {
    let branch = match repo.current_branch()? {
        Head::Branch(branch) => branch,
        Head::Unborn(_) => return Err(failed(&no_commits())),
        Head::Detached(_) => return Err(RemoteError::Detached),
    };
    let remote = publish_remote(host, repo)?;
    repo.publish(&remote)?;
    Ok(tr!(
        "workbench-git-remote-published",
        branch = branch.as_str(),
        remote = remote.as_str()
    )
    .into())
}

/// `origin`, else the only remote.
fn publish_remote(host: &dyn ProcessHost, repo: &Repo) -> Result<String, RemoteError> {
    let listed = git_read_on(host, repo, &["remote"])?;
    let remotes: Vec<&str> = listed.lines().collect();
    match remotes.as_slice() {
        [] => Err(RemoteError::NoRemote),
        [only] => Ok((*only).to_owned()),
        _ if remotes.contains(&"origin") => Ok("origin".to_owned()),
        _ => Err(failed(&tr!("workbench-git-remote-several-remotes"))),
    }
}

/// [`git_read_on`] this machine.
pub(crate) fn git_read(repo: &Repo, args: &[&str]) -> Result<String, RemoteError> {
    git_read_on(&LocalProcess::default(), repo, args)
}

/// What `git args`, run on `host`, prints in `repo`'s working tree, trimmed,
/// for what fe-git doesn't offer; nothing once the grant the repository was
/// opened with is revoked. Blocks until `git` exits.
fn git_read_on(host: &dyn ProcessHost, repo: &Repo, args: &[&str]) -> Result<String, RemoteError> {
    repo.check_grant()?;
    let output = git_cli(host, repo.workdir(), args, &[])
        .map_err(|error| failed(&tr!("workbench-git-error", error = error.to_string())))?;
    if !output.status.success() {
        return Err(failed(&String::from_utf8_lossy(&output.stderr)));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

fn failed(output: &str) -> RemoteError {
    RemoteError::Failed {
        output: output.to_owned(),
    }
}

/// What `command` says while it runs.
fn progress(command: GitCommand) -> SharedString {
    match command {
        GitCommand::Fetch => tr!("workbench-git-remote-fetching"),
        GitCommand::Pull => tr!("workbench-git-remote-pulling"),
        GitCommand::PushForceWithLease => tr!("workbench-git-remote-force-pushing"),
        GitCommand::UpdateProject => tr!("workbench-git-remote-updating"),
        _ => tr!("workbench-git-remote-pushing"),
    }
}

/// Which of `git.ftl`'s `-git-remote-verb` forms `command` selects.
fn verb(command: GitCommand) -> &'static str {
    match command {
        GitCommand::Fetch => "fetch",
        GitCommand::Pull => "pull",
        GitCommand::PushForceWithLease => "force-push",
        GitCommand::UpdateProject => "update",
        _ => "push",
    }
}

/// The toast saying how `command`, run in `root`, went.
fn told(command: GitCommand, outcome: Outcome, root: &Path) -> Toast {
    match outcome {
        Outcome::Done(done) => Toast::info(done),
        Outcome::NoRepo => Toast::info(no_repo()),
        Outcome::Untrusted => Toast::info(git_untrusted()),
        Outcome::Failed(error) => failure(command, error, root),
    }
}

/// The toast for `command`, run in `root`, failing with `error`: one sentence
/// on the cause and what to do, under it anything git said.
pub(crate) fn failure(command: GitCommand, error: RemoteError, root: &Path) -> Toast {
    let verb = verb(command);
    let (sentence, detail) = match error {
        RemoteError::NoRemote => (tr!("workbench-git-remote-no-remote", verb = verb), None),
        RemoteError::NoUpstream => (tr!("workbench-git-remote-no-upstream", verb = verb), None),
        RemoteError::Detached => (tr!("workbench-git-remote-detached", verb = verb), None),
        RemoteError::Conflicts { paths } => {
            let detail = (paths.iter())
                .map(|path| {
                    path.strip_prefix(root)
                        .unwrap_or(path)
                        .display()
                        .to_string()
                })
                .collect::<Vec<_>>()
                .join("\n");
            let count = paths.len();
            (
                tr!("workbench-git-remote-conflicts", verb = verb, count = count),
                Some(detail),
            )
        }
        RemoteError::NotFastForward => (tr!("workbench-git-remote-diverged", verb = verb), None),
        RemoteError::Rejected { output } if command == GitCommand::PushForceWithLease => (
            tr!("workbench-git-remote-lease-rejected", verb = verb),
            Some(output),
        ),
        RemoteError::Rejected { output } => (
            tr!("workbench-git-remote-rejected", verb = verb),
            Some(output),
        ),
        RemoteError::Auth { output } => {
            (tr!("workbench-git-remote-auth", verb = verb), Some(output))
        }
        // Git's own first line, the cause when it's signing refused or a
        // local change in the way: it says what to do too.
        RemoteError::Failed { output } => {
            let git_failed = tr!("workbench-git-remote-failed");
            let first = (output.lines())
                .map(str::trim)
                .find(|line| !line.is_empty())
                .unwrap_or(&git_failed);
            let first = (first.strip_prefix("error: "))
                .or_else(|| first.strip_prefix("fatal: "))
                .unwrap_or(first);
            let sentence = tr!("workbench-git-remote-cant", verb = verb, cause = first);
            let detail = (output.trim().lines().count() > 1).then_some(output);
            (sentence, detail)
        }
        RemoteError::Git(error) => (
            tr!(
                "workbench-git-remote-cant",
                verb = verb,
                cause = error.to_string()
            ),
            None,
        ),
    };
    match detail {
        Some(detail) => Toast::error(sentence).detail(detail),
        None => Toast::error(sentence),
    }
}

#[cfg(test)]
#[path = "git_remote_tests.rs"]
mod git_remote_tests;
