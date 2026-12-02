//! Fetching in the background every few minutes (`git.auto_fetch`, every
//! `git.auto_fetch_minutes`), as JetBrains' and VS Code's Git do, so the
//! title bar's, the branches menu's and the Changes panel's ahead and behind
//! counts stay current without a `git.fetch`.
//!
//! - **One loop per repository**, by its shared git directory as
//!   `git_remote` knows a command running in it, whatever windows, paths or
//!   linked worktrees it's open through. Each [`GitState`] whose refresh finds
//!   a repository holds a [`Watch`] on its loop, given up when the root's
//!   replaced or the window's closed; a loop with none left stops once a
//!   fetch it's running has landed. Each tick fetches every remote its
//!   worktrees' branches track (what `git.fetch` in each would), each once.
//! - **Settings.** Each window's own, as its root's settings say, given it
//!   with the rest ([`settings_given`]); a window not yet given any has the
//!   app's. A repository open in several windows fetches if one of them says
//!   to, at the shortest interval of those that do.
//! - **When.** The first fetch is an interval after the loop starts, then an
//!   interval after the last one ended, counting the machine's time asleep:
//!   what's due is looked at again at least every [`CHECK_EVERY`], so a
//!   fetch that came due while it slept runs soon after it wakes. It fetches
//!   only while the app is active (one of its windows has the system's
//!   focus): a fetch that comes due while it isn't waits, and any of its
//!   windows becoming active again fetches once, however long it was away or
//!   asleep, not once for each interval missed.
//! - **Silent.** It runs `fe_git`'s fetch with no askpass, so neither git
//!   nor ssh prompts, and shows no toast, Run or dialog. Pruning is left to
//!   the repository's `fetch.prune`. A repository with no remote to fetch is
//!   left alone until the next interval.
//! - **Backing off.** A failed fetch, offline among them, doubles the wait,
//!   from the interval up to [`MAX_WAIT`] (or the interval, if that's longer),
//!   and a success resets it; one failure is logged for each wait they set,
//!   whatever its error says. A remote that wants credentials
//!   ([`RemoteError::Auth`]) stops the loop until a manual fetch, pull or push
//!   succeeds in the repository.
//! - **Never in the way.** A tick due while a manual remote command runs in
//!   the repository ([`git_remote::is_busy`]) skips, and the next is an
//!   interval after that command ends. A background fetch isn't one of
//!   `git_remote`'s commands, so it never answers `ALREADY_RUNNING` and the
//!   Changes panel's buttons stay on: a manual command asked for while one
//!   runs waits for it to end and land ([`in_flight`]), then runs.
//! - **Afterwards.** A fetch that succeeds has each window into the
//!   repository read git again, as a manual fetch does.

use std::{
    collections::{HashMap, HashSet},
    future::Future,
    path::{Path, PathBuf},
    rc::{Rc, Weak},
    time::{Duration, Instant, SystemTime},
};

use fe_git::{GitError, RemoteError, Repo};
use futures::{FutureExt as _, channel::oneshot, future::Shared};
use gpui::{
    App, AppContext as _, AsyncApp, Entity, Global, Subscription, Task, WeakEntity, WindowId,
};

use super::git_remote;
use crate::{
    Workbench,
    git::{GitState, GitTrust},
};

/// The longest a failing fetch waits before the next, unless the interval
/// is longer.
pub(crate) const MAX_WAIT: Duration = Duration::from_secs(30 * 60);

/// The longest a loop goes without looking at whether its fetch is due: the
/// app's clock may stop while the machine sleeps, and its timers with it.
pub(crate) const CHECK_EVERY: Duration = Duration::from_secs(60);

/// A [`GitState`]'s hold on its repository's loop: the loop fetches for as
/// long as one lives.
pub(crate) struct Watch {
    repository: PathBuf,
    /// The root git's read in, which the fetch runs in.
    root: PathBuf,
    /// The root's trust: a fetch scheduled before it was revoked skips it.
    trust: GitTrust,
    git: WeakEntity<GitState>,
    /// Whose settings it follows.
    workbench: WeakEntity<Workbench>,
}

impl Watch {
    /// The repository it holds the loop of.
    pub(crate) fn repository(&self) -> &Path {
        &self.repository
    }
}

/// The loops, by repository.
#[derive(Default)]
struct AutoFetch {
    loops: HashMap<PathBuf, Loop>,
    /// The last fetch started's number.
    serial: u64,
    /// Each window's `git.auto_fetch` and `git.auto_fetch_minutes`, as last
    /// given it.
    given: Vec<(WeakEntity<Workbench>, bool, u32)>,
    /// To the app's settings changing, and to new workbenches.
    follows: Vec<Subscription>,
    /// The windows whose activation wakes the loops.
    observed: HashSet<WindowId>,
    /// Under test, how much longer the machine has slept than the app's
    /// clock shows.
    #[cfg(test)]
    slept: Duration,
}

impl Global for AutoFetch {}

/// One repository's loop.
struct Loop {
    watches: Vec<Weak<Watch>>,
    /// When the last fetch or manual remote command ended, or the loop
    /// started: the next fetch is a wait after it.
    since: Instant,
    /// The same, on the wall clock, which goes on while the machine sleeps.
    since_wall: SystemTime,
    /// The failures since the last success, each doubling the wait.
    failures: u32,
    /// A remote that wants credentials stopped it.
    stopped: bool,
    /// Runs out when the next fetch is due, or it's time to look again.
    timer: Option<Task<()>>,
    /// The fetch running, by its number, done once it's landed.
    fetching: Option<(u64, Shared<oneshot::Receiver<()>>)>,
    /// The wait the last failure logged set.
    logged: Option<Duration>,
    #[cfg(test)]
    fetches: usize,
    #[cfg(test)]
    logs: usize,
}

/// What a background fetch found, from least to most to say.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum Outcome {
    /// No repository, or no remote to fetch.
    Nothing,
    Done,
    Failed,
    Auth,
}

/// What a background fetch found, the error it failed with, and whether
/// any remote was fetched (one may have been though another failed).
type Fetched = (Outcome, Option<RemoteError>, bool);

/// Has `git`'s loop for `repository`, the one its refresh found `root` in,
/// fetch while what's returned lives, as `workbench`'s settings say.
pub(crate) fn watch(
    repository: PathBuf,
    root: PathBuf,
    trust: GitTrust,
    git: WeakEntity<GitState>,
    workbench: WeakEntity<Workbench>,
    cx: &mut App,
) -> Rc<Watch> {
    follow(cx);
    observe_windows(cx);
    let watch = Rc::new(Watch {
        repository: repository.clone(),
        root,
        trust,
        git,
        workbench,
    });
    let (now, wall) = (cx.background_executor().now(), wall_now(cx));
    let fetch = cx.default_global::<AutoFetch>();
    let repo_loop = (fetch.loops.entry(repository.clone())).or_insert_with(|| Loop {
        watches: Vec::new(),
        since: now,
        since_wall: wall,
        failures: 0,
        stopped: false,
        timer: None,
        fetching: None,
        logged: None,
        #[cfg(test)]
        fetches: 0,
        #[cfg(test)]
        logs: 0,
    });
    repo_loop.watches.push(Rc::downgrade(&watch));
    schedule(&repository, cx);
    watch
}

/// `workbench`'s window was given `settings`: its loops follow their
/// `git.auto_fetch` and `git.auto_fetch_minutes` from now on.
pub(crate) fn settings_given(
    workbench: WeakEntity<Workbench>,
    settings: &fe_config::Settings,
    cx: &mut App,
) {
    let (on, minutes) = (settings.git.auto_fetch, settings.git.auto_fetch_minutes);
    let given = &mut cx.default_global::<AutoFetch>().given;
    given.retain(|(other, ..)| other.upgrade().is_some() && *other != workbench);
    given.push((workbench, on, minutes));
    wake(cx);
}

/// Has every loop follow the app's settings as they change, and every
/// workbench's window wake them as it becomes active, once.
fn follow(cx: &mut App) {
    if !cx.default_global::<AutoFetch>().follows.is_empty() {
        return;
    }
    let settings = cx.observe_global::<kiln::GlobalSettings<fe_config::Settings>>(wake);
    let windows = cx.observe_new::<Workbench>(|_, window, cx| {
        if let Some(window) = window {
            let id = window.window_handle().window_id();
            cx.observe_window_activation(window, |_, window, cx| {
                if window.is_window_active() {
                    wake(cx);
                }
            })
            .detach();
            cx.default_global::<AutoFetch>().observed.insert(id);
        }
    });
    cx.global_mut::<AutoFetch>().follows = vec![settings, windows];
}

/// Has each workbench window open before the loops began wake them as it
/// becomes active; one being updated now is left for the next call.
fn observe_windows(cx: &mut App) {
    let windows = cx.windows();
    let observed = &mut cx.default_global::<AutoFetch>().observed;
    observed.retain(|id| windows.iter().any(|handle| handle.window_id() == *id));
    let new: Vec<_> = (windows.into_iter())
        .filter(|handle| !observed.contains(&handle.window_id()))
        .filter_map(|handle| handle.downcast::<Workbench>())
        .collect();
    for handle in new {
        let observing = handle.update(cx, |_, window, cx| {
            cx.observe_window_activation(window, |_, window, cx| {
                if window.is_window_active() {
                    wake(cx);
                }
            })
            .detach();
        });
        if observing.is_ok() {
            (cx.global_mut::<AutoFetch>().observed).insert(handle.window_id());
        }
    }
}

/// Has every loop look again at whether it's due.
fn wake(cx: &mut App) {
    let repositories: Vec<PathBuf> = (cx.try_global::<AutoFetch>())
        .map(|fetch| fetch.loops.keys().cloned().collect())
        .unwrap_or_default();
    for repository in repositories {
        schedule(&repository, cx);
    }
}

/// The app's `git.auto_fetch` and `git.auto_fetch_minutes`.
fn app_settings(cx: &App) -> (bool, u32) {
    let settings = kiln::platform::config::settings::<fe_config::Settings>(cx);
    (settings.git.auto_fetch, settings.git.auto_fetch_minutes)
}

/// `workbench`'s `git.auto_fetch` and `git.auto_fetch_minutes` as last
/// given its window, if they have been.
pub(crate) fn given(workbench: &WeakEntity<Workbench>, cx: &App) -> Option<(bool, u32)> {
    let fetch = cx.try_global::<AutoFetch>()?;
    let &(_, on, minutes) = fetch.given.iter().find(|(other, ..)| other == workbench)?;
    Some((on, minutes))
}

/// `workbench`'s `git.auto_fetch` and `git.auto_fetch_minutes`: as last
/// given its window, else the app's.
fn settings_of(workbench: &WeakEntity<Workbench>, cx: &App) -> (bool, u32) {
    given(workbench, cx).unwrap_or_else(|| app_settings(cx))
}

/// Whether `repository`'s loop fetches and how often: if one of its windows
/// says to, at the shortest interval of those; with none left, as the app's
/// settings say.
fn loop_settings(repository: &Path, cx: &App) -> (bool, u32) {
    let workbenches: Vec<WeakEntity<Workbench>> = (cx.try_global::<AutoFetch>())
        .and_then(|fetch| fetch.loops.get(repository))
        .map(|repo_loop| {
            (repo_loop.watches.iter())
                .filter_map(Weak::upgrade)
                .map(|watch| watch.workbench.clone())
                .collect()
        })
        .unwrap_or_default();
    if workbenches.is_empty() {
        return app_settings(cx);
    }
    let minutes = (workbenches.iter())
        .map(|workbench| settings_of(workbench, cx))
        .filter_map(|(on, minutes)| on.then_some(minutes))
        .min();
    (minutes.is_some(), minutes.unwrap_or(1))
}

/// How long `failures` in a row have a loop wait, with `minutes` its
/// interval.
pub(crate) fn wait(minutes: u32, failures: u32) -> Duration {
    let interval = Duration::from_secs(u64::from(minutes.max(1)) * 60);
    let doubled = interval.saturating_mul(1 << failures.min(16));
    doubled.min(MAX_WAIT.max(interval))
}

/// The wall clock: under test, moved on by the sleeps simulated.
fn wall_now(cx: &App) -> SystemTime {
    #[cfg(test)]
    let slept = cx
        .try_global::<AutoFetch>()
        .map_or(Duration::ZERO, |f| f.slept);
    #[cfg(not(test))]
    let (_, slept) = (cx, Duration::ZERO);
    SystemTime::now() + slept
}

/// How long since `repo_loop`'s last fetch or manual command: by the app's
/// clock, or the wall clock if it says longer, as after a sleep.
fn elapsed(repo_loop: &Loop, now: Instant, wall: SystemTime) -> Duration {
    let awake = now.saturating_duration_since(repo_loop.since);
    let wall = wall
        .duration_since(repo_loop.since_wall)
        .unwrap_or_default();
    awake.max(wall)
}

/// Whether the app's active: one of its windows has the system's focus.
/// Not `App::active_window`, which on macOS is the main window, kept while
/// another app is in front.
fn app_active(cx: &mut App) -> bool {
    (cx.windows().into_iter()).any(|handle| {
        (cx.update_window(handle, |_, window, _| window.is_window_active())).unwrap_or(false)
    })
}

/// `repository`'s loop, forgetting the watches gone, and the loop if none's
/// left and it isn't fetching.
fn live_loop<'a>(repository: &Path, cx: &'a mut App) -> Option<&'a mut Loop> {
    if !cx.has_global::<AutoFetch>() {
        return None;
    }
    let loops = &mut cx.global_mut::<AutoFetch>().loops;
    let repo_loop = loops.get_mut(repository)?;
    repo_loop.watches.retain(|watch| watch.strong_count() > 0);
    if repo_loop.watches.is_empty() && repo_loop.fetching.is_none() {
        loops.remove(repository);
        return None;
    }
    loops.get_mut(repository)
}

/// Whether `repo_loop` has nothing to fetch for now: unwatched, stopped or
/// fetching already.
fn idle(repo_loop: &Loop) -> bool {
    repo_loop.watches.is_empty() || repo_loop.stopped || repo_loop.fetching.is_some()
}

/// Starts `repository`'s next fetch soon if it's due, or times a look at it
/// for when it will be; off or idle, nothing.
fn schedule(repository: &Path, cx: &mut App) {
    let (on, minutes) = loop_settings(repository, cx);
    let (now, wall) = (cx.background_executor().now(), wall_now(cx));
    let Some(repo_loop) = live_loop(repository, cx) else {
        return;
    };
    repo_loop.timer = None;
    if !on || idle(repo_loop) {
        return;
    }
    let left = wait(minutes, repo_loop.failures).saturating_sub(elapsed(repo_loop, now, wall));
    let at = repository.to_owned();
    if left.is_zero() {
        // Outside whatever window is being updated now, so `app_active` can
        // look at each.
        return cx.defer(move |cx| tick(&at, cx));
    }
    let timer = cx.background_executor().timer(left.min(CHECK_EVERY));
    let timer = cx.spawn(async move |cx: &mut AsyncApp| {
        timer.await;
        cx.update(|cx| schedule(&at, cx));
    });
    if let Some(repo_loop) = live_loop(repository, cx) {
        repo_loop.timer = Some(timer);
    }
}

/// `repository`'s fetch is due: runs it, unless the app's inactive, when it
/// waits for a window to become active, or a manual command's running there,
/// when it waits for that to end.
fn tick(repository: &Path, cx: &mut App) {
    observe_windows(cx);
    let (on, minutes) = loop_settings(repository, cx);
    let busy = git_remote::is_busy(repository, cx);
    let active = app_active(cx);
    let (now, wall) = (cx.background_executor().now(), wall_now(cx));
    let serial = cx.default_global::<AutoFetch>().serial + 1;
    let Some(repo_loop) = live_loop(repository, cx) else {
        return;
    };
    let due = elapsed(repo_loop, now, wall) >= wait(minutes, repo_loop.failures);
    if !on || idle(repo_loop) || !due || busy || !active {
        return;
    }
    repo_loop.timer = None;
    // Each worktree's: they may track different remotes.
    // Each root once, with every live watch's trust in it: it's fetched
    // while any of them holds.
    let mut roots: Vec<(PathBuf, Vec<GitTrust>)> = Vec::new();
    for watch in repo_loop.watches.iter().filter_map(Weak::upgrade) {
        if !watch.trust.is_live() {
            continue;
        }
        match roots.iter_mut().find(|(root, _)| *root == watch.root) {
            Some((_, trusts)) => trusts.push(watch.trust.clone()),
            None => roots.push((watch.root.clone(), vec![watch.trust.clone()])),
        }
    }
    let (done, fetching) = oneshot::channel();
    repo_loop.fetching = Some((serial, fetching.shared()));
    #[cfg(test)]
    {
        repo_loop.fetches += 1;
    }
    cx.global_mut::<AutoFetch>().serial = serial;
    #[cfg(test)]
    let gate = super::super::git_stage::test_gate(cx);
    let fetched = cx.background_spawn(async move {
        #[cfg(test)]
        gate.await;
        fetch(&roots)
    });
    let repository = repository.to_owned();
    cx.spawn(async move |cx: &mut AsyncApp| {
        let fetched = fetched.await;
        cx.update(|cx| landed(&repository, serial, fetched, cx));
        // Only now does a manual command waiting for it go on, so what that
        // sets comes after what this did.
        done.send(()).ok();
    })
    .detach();
}

/// Fetches, never prompting, each remote that `git.fetch` in one of `roots`
/// would, each once: what the one with the most to say found, and whether
/// any was fetched. Blocks until git exits. A root none of whose trusts
/// still holds is skipped, checked as it comes to its turn and again just
/// before each git command in it.
fn fetch(roots: &[(PathBuf, Vec<GitTrust>)]) -> Fetched {
    let mut remotes: Vec<String> = Vec::new();
    let found: Vec<(Outcome, Option<RemoteError>)> = (roots.iter())
        .map(|(root, trusts)| fetch_in(root, trusts, &mut remotes, || ()))
        .collect();
    let any = found.iter().any(|(outcome, _)| *outcome == Outcome::Done);
    let (outcome, error) = (found.into_iter())
        .max_by(|a, b| a.0.cmp(&b.0))
        .unwrap_or((Outcome::Nothing, None));
    (outcome, error, any)
}

/// Fetches the remote `git.fetch` in `root` would, unless it's among
/// `remotes`, those fetched already, which it's then added to; nothing
/// unless one of `trusts` holds. `found` is called once the remote is found,
/// before it's fetched. The repository's opened with one trust that holds,
/// which fe-git checks before each git command; if that one's revoked on the
/// way (its window closed, say), it starts over with another that holds.
fn fetch_in(
    root: &Path,
    trusts: &[GitTrust],
    remotes: &mut Vec<String>,
    mut found: impl FnMut(),
) -> (Outcome, Option<RemoteError>) {
    // Each turn ends it, or leaves one trust fewer that holds.
    while let Some(grant) = trusts.iter().find(|trust| trust.is_live()) {
        let fetched = match fetch_under(root, grant, remotes, &mut found) {
            Err(RemoteError::Git(GitError::Revoked)) => continue,
            fetched => fetched,
        };
        return match fetched {
            Ok(outcome) => (outcome, None),
            Err(RemoteError::NoRemote) => (Outcome::Nothing, None),
            Err(error @ RemoteError::Auth { .. }) => (Outcome::Auth, Some(error)),
            Err(error) => (Outcome::Failed, Some(error)),
        };
    }
    (Outcome::Nothing, None)
}

/// [`fetch_in`], under `grant`: `GitError::Revoked` once it's revoked, the
/// remote not added to `remotes` then.
fn fetch_under(
    root: &Path,
    grant: &GitTrust,
    remotes: &mut Vec<String>,
    found: &mut impl FnMut(),
) -> Result<Outcome, RemoteError> {
    let Some(mut repo) = Repo::discover_with(root, grant)? else {
        return Ok(Outcome::Nothing);
    };
    repo.set_askpass(None);
    let Some(remote) = repo
        .fetch_remote()?
        .filter(|remote| !remotes.contains(remote))
    else {
        return Ok(Outcome::Nothing);
    };
    found();
    let fetched = repo.fetch(false);
    if !matches!(fetched, Err(RemoteError::Git(GitError::Revoked))) {
        remotes.push(remote);
    }
    fetched.map(|()| Outcome::Done)
}

/// `repository`'s background fetch number `serial` has run: reads git again
/// in each window into it if a remote was fetched, backs off or stops after
/// a failure, then times the next. One the loop isn't running is dropped.
fn landed(repository: &Path, serial: u64, (outcome, error, any): Fetched, cx: &mut App) {
    let (_, minutes) = loop_settings(repository, cx);
    let (now, wall) = (cx.background_executor().now(), wall_now(cx));
    let Some(repo_loop) = live_loop(repository, cx) else {
        return;
    };
    if repo_loop.fetching.as_ref().map(|(at, _)| *at) != Some(serial) {
        return;
    }
    repo_loop.fetching = None;
    repo_loop.since = now;
    repo_loop.since_wall = wall;
    let error = error.map(|error| error.to_string()).unwrap_or_default();
    // What was fetched shows, whatever else failed.
    let refresh: Vec<Entity<GitState>> = (repo_loop.watches.iter())
        .filter(|_| any)
        .filter_map(|watch| watch.upgrade()?.git.upgrade())
        .collect();
    match outcome {
        Outcome::Done => {
            repo_loop.failures = 0;
            repo_loop.logged = None;
        }
        Outcome::Nothing => {}
        Outcome::Auth => {
            repo_loop.stopped = true;
            #[cfg(test)]
            {
                repo_loop.logs += 1;
            }
            log::warn!(
                "background fetch in {} stopped until a fetch, pull or push succeeds there: {error}",
                repository.display()
            );
        }
        Outcome::Failed => {
            repo_loop.failures = repo_loop.failures.saturating_add(1);
            let wait = wait(minutes, repo_loop.failures);
            if repo_loop.logged != Some(wait) {
                #[cfg(test)]
                {
                    repo_loop.logs += 1;
                }
                log::warn!(
                    "background fetch in {} failed, trying again in {}s: {error}",
                    repository.display(),
                    wait.as_secs()
                );
                repo_loop.logged = Some(wait);
            }
        }
    }
    for git in refresh {
        git.update(cx, |git, cx| git.refresh(cx));
    }
    schedule(repository, cx);
}

/// Waits for the background fetch running in `repository`, if one is, to
/// end and land: what a manual remote command awaits before it runs.
pub(crate) fn in_flight(repository: &Path, cx: &App) -> impl Future<Output = ()> + Send + use<> {
    let fetching = (cx.try_global::<AutoFetch>())
        .and_then(|fetch| fetch.loops.get(repository))
        .and_then(|repo_loop| repo_loop.fetching.as_ref())
        .map(|(_, fetching)| fetching.clone());
    async move {
        if let Some(fetching) = fetching {
            fetching.await.ok();
        }
    }
}

/// A manual remote command has run in `repository`: the next background
/// fetch is an interval after it and, if it `succeeded`, a stopped loop
/// starts again and a backed-off one waits the interval.
pub(crate) fn remote_ran(repository: &Path, succeeded: bool, cx: &mut App) {
    let (now, wall) = (cx.background_executor().now(), wall_now(cx));
    let Some(repo_loop) = live_loop(repository, cx) else {
        return;
    };
    repo_loop.since = now;
    repo_loop.since_wall = wall;
    if succeeded {
        repo_loop.stopped = false;
        repo_loop.failures = 0;
        repo_loop.logged = None;
    }
    schedule(repository, cx);
}

/// Under test: how `repository`'s loop stands, as (fetches started,
/// failures in a row, stopped); none with no loop.
#[cfg(test)]
pub(crate) fn test_state(repository: &Path, cx: &mut App) -> Option<(usize, u32, bool)> {
    let repo_loop = live_loop(repository, cx)?;
    Some((repo_loop.fetches, repo_loop.failures, repo_loop.stopped))
}

/// Under test: how many windows hold `repository`'s loop.
#[cfg(test)]
pub(crate) fn test_watches(repository: &Path, cx: &mut App) -> usize {
    live_loop(repository, cx).map_or(0, |repo_loop| repo_loop.watches.len())
}

/// Under test: how many failures `repository`'s loop has logged.
#[cfg(test)]
pub(crate) fn test_logs(repository: &Path, cx: &mut App) -> usize {
    live_loop(repository, cx).map_or(0, |repo_loop| repo_loop.logs)
}

/// Under test: the machine sleeps for `by`, the wall clock going on and the
/// app's not.
#[cfg(test)]
pub(crate) fn test_sleep(by: Duration, cx: &mut App) {
    cx.default_global::<AutoFetch>().slept += by;
}

#[cfg(test)]
#[path = "tests/git_auto_fetch.rs"]
mod git_auto_fetch_tests;

#[cfg(test)]
mod grant_tests {
    use std::fs;

    use super::{GitTrust, Outcome, fetch_in, git_auto_fetch_tests::git};

    #[test]
    fn a_grant_revoked_as_it_fetches_leaves_another_to_fetch_under() {
        let dir = tempfile::tempdir().unwrap();
        let base = dunce::canonicalize(dir.path()).unwrap();
        let (up, work) = (base.join("up"), base.join("work"));
        fs::create_dir(&up).unwrap();
        git(&up, &["init", "-q"]);
        fs::write(up.join("a.txt"), "one\n").unwrap();
        git(&up, &["add", "."]);
        git(&up, &["commit", "-q", "-m", "a"]);
        git(&base, &["clone", "-q", "up", "work"]);
        git(&up, &["commit", "-q", "--allow-empty", "-m", "b"]);
        let tip = git(&up, &["rev-parse", "HEAD"]);
        let tracked = || git(&work, &["rev-parse", "@{upstream}"]);
        assert_ne!(tracked(), tip);

        // Both revoked once the remote's found: nothing is fetched, and the
        // remote isn't taken as fetched.
        let trusts = [GitTrust::new(), GitTrust::new()];
        let mut remotes = Vec::new();
        let (outcome, error) = fetch_in(&work, &trusts, &mut remotes, || {
            trusts.iter().for_each(GitTrust::revoke)
        });
        assert!(outcome == Outcome::Nothing && error.is_none(), "{error:?}");
        assert!(remotes.is_empty(), "{remotes:?}");
        assert_ne!(tracked(), tip);

        // The first revoked then: it's fetched under the second.
        let trusts = [GitTrust::new(), GitTrust::new()];
        let mut found = 0;
        let (outcome, error) = fetch_in(&work, &trusts, &mut remotes, || {
            found += 1;
            trusts[0].revoke();
        });
        assert!(outcome == Outcome::Done && error.is_none(), "{error:?}");
        assert_eq!((found, remotes.len()), (2, 1));
        assert_eq!(tracked(), tip);
    }
}
