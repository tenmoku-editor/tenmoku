//! A pull request opened in the editor: [`OpenPullRequest`], what its
//! Files changed tab ([`Workbench::open_pull_request_diff`]) shows, one a
//! tab. It reads the pull request (its detail and review threads) through
//! fe-forge with the window's GitHub token, then fetches its head and base
//! into private refs ([`Repo::fetch_pull_request`]) from the remote the
//! Pull Requests panel found the repository by ([`PullOrigin`]), so long
//! as that remote's URL is still the one the panel read, with the window's
//! askpass ([`git_askpass::askpass`]) on a thread of its own, only while
//! the root's [`GitTrust`] holds. Nothing is checked out, so none of the
//! pull request's code runs, a fork's included.
//!
//! Its [`CommitDiff`] says `Fetching #123…` meanwhile, then shows the
//! merge base of base and head against the head, as GitHub shows Files
//! changed, or why it couldn't. A head that isn't the one GitHub gave is
//! fetched once more; still not, the tab says the pull request changed,
//! with Refresh ([`OpenPullRequest::refresh`]), which reads and fetches
//! again.
//!
//! The refs are a repository's, whichever window or worktree opened them
//! ([`RefHolders`]): fetches and deletions of a pull request's refs take
//! turns, each after the last has ended, whether it worked or not, and once
//! no open pull request holds them (its tab closed, in every window), they
//! are deleted ([`Repo::delete_pull_request_refs`]). A fetch whose pull
//! request closed while it waited its turn isn't run.
//!
//! [`Workbench::open_pull_request_diff`]: crate::Workbench::open_pull_request_diff

use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::Arc,
};

use fe_forge::{PullRequest, RepoId};
use fe_git::{Askpass, GitError, PullRefs, RemoteError, Repo};
use futures::{
    FutureExt as _,
    channel::oneshot,
    future::{BoxFuture, Shared},
};
use gpui::{
    AnyWindowHandle, App, AppContext as _, Context, Entity, EntityId, EventEmitter, Global, Task,
    WeakEntity,
};
use kiln_l10n::{tr, verbatim};

use super::super::commit_diff::CommitDiff;
use crate::{
    Workbench,
    git::GitTrust,
    git_askpass,
    pull_requests_panel::{ForgeTransport, GitHubRead, read_github},
    workbench::git_commands::{git_remote, git_untrusted},
};

/// Where a pull request is: its repository on GitHub, and the remote of the
/// root's repository the Pull Requests panel found it by, with the fetch
/// URL the panel read for it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PullOrigin {
    pub(crate) repo: RepoId,
    /// The remote's name.
    pub(crate) remote: String,
    pub(crate) url: String,
}

/// Where an open pull request is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum PullState {
    /// Reading it, or fetching its commits.
    Fetching,
    /// Fetched: its diff shows.
    Ready,
    /// Why it couldn't be read or fetched.
    Failed(String),
}

/// What an open pull request tells.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PullRequestEvent {
    /// Its detail was read, its review threads with it.
    Read,
}

/// A pull request's refs: its repository's shared git directory, and its
/// number.
type RefsKey = (PathBuf, u32);

/// Git work on a pull request's refs, which the next waits for.
type RefsWork = Shared<Task<()>>;

/// Who holds each pull request's refs, and the last git work on them: see
/// the module docs.
#[derive(Default)]
struct RefHolders(HashMap<RefsKey, Holders>);

impl Global for RefHolders {}

#[derive(Default)]
struct Holders {
    /// The open pull requests holding them.
    open: HashSet<EntityId>,
    last: Option<RefsWork>,
}

impl RefHolders {
    /// Notes that `holder` holds `key`'s refs.
    fn hold(key: &RefsKey, holder: EntityId, cx: &mut App) {
        let holders = cx.default_global::<Self>().0.entry(key.clone());
        holders.or_default().open.insert(holder);
    }

    /// Notes that `holder` no longer holds `key`'s refs: whether none
    /// does now.
    fn let_go(key: &RefsKey, holder: EntityId, cx: &mut App) -> bool {
        let holders = cx
            .default_global::<Self>()
            .0
            .entry(key.clone())
            .or_default();
        holders.open.remove(&holder);
        holders.open.is_empty()
    }

    /// Whether an open pull request holds `key`'s refs.
    fn held(key: &RefsKey, cx: &App) -> bool {
        let holders = cx
            .try_global::<Self>()
            .and_then(|holders| holders.0.get(key));
        holders.is_some_and(|holders| !holders.open.is_empty())
    }

    /// Queues `work` on `key`'s refs: it's given the last work queued,
    /// to wait for, and the next waits for it.
    fn queue(
        key: &RefsKey,
        cx: &mut App,
        work: impl FnOnce(Option<RefsWork>, &mut App) -> Task<()>,
    ) {
        let last = (cx
            .default_global::<Self>()
            .0
            .entry(key.clone())
            .or_default()
            .last)
            .take();
        let work = work(last, cx).shared();
        cx.default_global::<Self>()
            .0
            .entry(key.clone())
            .or_default()
            .last = Some(work);
    }
}

/// A pull request opened in the editor: see the module docs.
pub(crate) struct OpenPullRequest {
    origin: PullOrigin,
    number: u64,
    /// The root of the window it was opened in, whose repository fetches it.
    root: PathBuf,
    /// The title it was listed with, until its detail is read.
    title: Option<String>,
    pull: Option<PullRequest>,
    refs: Option<PullRefs>,
    state: PullState,
    /// Its head, fetched twice, still isn't the one GitHub gave.
    changed: bool,
    /// The root's trust as it opened: nothing is read or fetched without
    /// it, nor once it's revoked.
    trust: Option<GitTrust>,
    diff: Entity<CommitDiff>,
    window: AnyWindowHandle,
    workbench: WeakEntity<Workbench>,
    /// Its own id, for [`RefHolders`].
    id: EntityId,
    /// Its refs, once it has queued a fetch of them.
    key: Option<RefsKey>,
    task: Option<Task<()>>,
    /// How many fetches the last landed read made.
    #[cfg(test)]
    fetches: usize,
}

impl EventEmitter<PullRequestEvent> for OpenPullRequest {}

impl OpenPullRequest {
    /// Pull request `number` of `origin`, listed as `title` if it was,
    /// fetched into the repository of `root` while `trust` holds, read
    /// with `window`'s token: read and fetched now.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        origin: PullOrigin,
        number: u64,
        title: Option<String>,
        root: PathBuf,
        trust: Option<GitTrust>,
        workbench: WeakEntity<Workbench>,
        window: AnyWindowHandle,
        cx: &mut Context<Self>,
    ) -> Self {
        let shown = diff_title(number, title.as_deref());
        let waiting = fetching(number);
        let diff = cx.new(|cx| CommitDiff::range(shown, waiting, trust.clone(), cx));
        cx.on_release(|this, cx| this.let_go(cx)).detach();
        let mut this = Self {
            origin,
            number,
            root,
            title,
            pull: None,
            refs: None,
            state: PullState::Fetching,
            changed: false,
            trust,
            diff,
            window,
            workbench,
            id: cx.entity_id(),
            key: None,
            task: None,
            #[cfg(test)]
            fetches: 0,
        };
        this.start(cx);
        this
    }

    /// Whether it's pull request `number` of `repo`, fetched into the
    /// repository of `root`.
    pub(crate) fn is(&self, repo: &RepoId, number: u64, root: &Path) -> bool {
        self.origin.repo == *repo && self.number == number && self.root == root
    }

    /// The diff it shows.
    pub(crate) fn diff(&self) -> &Entity<CommitDiff> {
        &self.diff
    }

    #[cfg_attr(not(test), allow(dead_code, reason = "the tests read it"))]
    pub(crate) fn state(&self) -> &PullState {
        &self.state
    }

    /// Whether its head, fetched twice, still wasn't the one GitHub gave:
    /// the tab offers Refresh.
    pub(crate) fn changed(&self) -> bool {
        self.changed
    }

    /// Its detail and review threads, once read.
    #[cfg_attr(not(test), allow(dead_code, reason = "the tests read it"))]
    pub(crate) fn pull(&self) -> Option<&PullRequest> {
        self.pull.as_ref()
    }

    /// The commits fetched, once they are.
    #[cfg_attr(
        not(test),
        allow(dead_code, reason = "the review threads' card reads them")
    )]
    pub(crate) fn refs(&self) -> Option<&PullRefs> {
        self.refs.as_ref()
    }

    /// Reads it and fetches its commits again.
    pub(crate) fn refresh(&mut self, cx: &mut Context<Self>) {
        self.start(cx);
    }

    /// Reads it, then fetches its commits, in place of any read under way:
    /// nothing without the root's trust.
    fn start(&mut self, cx: &mut Context<Self>) {
        self.task = None;
        self.changed = false;
        let Some(trust) = self.trust.clone().filter(GitTrust::is_live) else {
            return self.fail(git_untrusted(), cx);
        };
        if u32::try_from(self.number).is_err() {
            return self.fail(fe_forge::ForgeError::NotFound.to_string(), cx);
        }
        self.state = PullState::Fetching;
        let waiting = fetching(self.number);
        (self.diff).update(cx, |diff, cx| diff.set_waiting(waiting, cx));
        let transport = ForgeTransport::of(cx);
        let (repo, number, window) = (self.origin.repo.clone(), self.number, self.window);
        let root = self.root.clone();
        self.task = Some(cx.spawn(async move |this, cx| {
            let read = read_github(transport, window.window_id(), cx, move |github| {
                let repo = repo.clone();
                Box::pin(async move { github.pull_request(&repo, number).await })
            });
            let pull = match read.await {
                Ok(pull) => pull,
                Err(error) => {
                    let error = read_error(error);
                    (this.update(cx, |this, cx| this.fail(error, cx))).ok();
                    return;
                }
            };
            let found = cx.background_spawn(async move { find(&root, &trust) });
            let found = found.await;
            let fetched = this.update(cx, |this, cx| {
                this.land_pull(pull.clone(), cx);
                match found {
                    Ok((repo, shared)) => Some(this.fetch(&pull, repo, shared, cx)),
                    Err(error) => {
                        this.fail(error, cx);
                        None
                    }
                }
            });
            let Ok(Some(fetched)) = fetched else {
                return;
            };
            let failed = || Err(tr!("workbench-git-remote-failed").to_string());
            let fetched = fetched.await.unwrap_or_else(|_| failed());
            (this.update(cx, |this, cx| this.land_fetch(fetched, cx))).ok();
        }));
        cx.notify();
    }

    /// Queues a fetch of `pull`'s commits into `repo`, whose shared git
    /// directory is `shared`, holding its refs: what it fetched lands
    /// through what's returned.
    fn fetch(
        &mut self,
        pull: &PullRequest,
        repo: Repo,
        shared: PathBuf,
        cx: &mut Context<Self>,
    ) -> oneshot::Receiver<Result<Fetched, String>> {
        let number = u32::try_from(self.number).expect("checked as it started");
        let key = (shared, number);
        RefHolders::hold(&key, self.id, cx);
        self.key = Some(key.clone());
        let askpass = git_askpass::askpass(self.workbench.clone(), self.window, cx);
        let fetch = Fetch {
            repo,
            remote: self.origin.remote.clone(),
            url: self.origin.url.clone(),
            number,
            base: pull.base_ref.clone(),
            head: pull.head_oid.clone(),
        };
        let (done, fetched) = oneshot::channel();
        let this = cx.weak_entity();
        RefHolders::queue(&key, cx, move |last, cx| {
            #[cfg(test)]
            let gates = [
                crate::workbench::git_stage::test_gate(cx),
                crate::workbench::git_stage::test_gate(cx),
            ];
            cx.spawn(async move |cx| {
                if let Some(last) = last {
                    last.await;
                }
                // Closed while it waited its turn.
                if this.upgrade().is_none() {
                    return;
                }
                let fetched = cx.background_spawn(async move {
                    #[cfg(test)]
                    let [first, again] = gates;
                    #[cfg(not(test))]
                    let [first, again] = [std::future::ready(()), std::future::ready(())];
                    fetch.run(askpass, first, again).await
                });
                done.send(fetched.await).ok();
            })
        });
        fetched
    }

    /// Notes its detail, read, its diff showing its review threads.
    fn land_pull(&mut self, pull: PullRequest, cx: &mut Context<Self>) {
        self.title = Some(pull.title.clone());
        self.pull = Some(pull);
        let title = diff_title(self.number, self.title.as_deref());
        let threads = self.pull.as_ref().map(|pull| pull.threads.clone());
        self.diff.update(cx, |diff, cx| {
            diff.set_title(title, cx);
            diff.set_threads(threads.unwrap_or_default(), cx);
        });
        cx.emit(PullRequestEvent::Read);
        cx.notify();
    }

    /// Shows its commits as fetched, or why they weren't.
    fn land_fetch(&mut self, fetched: Result<Fetched, String>, cx: &mut Context<Self>) {
        let fetched = match fetched {
            Ok(fetched) => fetched,
            Err(error) => return self.fail(error, cx),
        };
        #[cfg(test)]
        {
            self.fetches = fetched.fetches;
        }
        self.state = PullState::Ready;
        self.changed = fetched.changed;
        // No shared history: the two as they are.
        let left = (fetched.refs.merge_base.clone()).unwrap_or_else(|| fetched.refs.base.clone());
        let right = fetched.refs.head.clone();
        self.refs = Some(fetched.refs);
        (self.diff).update(cx, |diff, cx| {
            diff.set_range(fetched.repo, [left, right], cx)
        });
        cx.notify();
    }

    fn fail(&mut self, error: String, cx: &mut Context<Self>) {
        self.task = None;
        self.state = PullState::Failed(error.clone());
        self.diff.update(cx, |diff, cx| diff.set_failed(error, cx));
        cx.notify();
    }

    /// Released with its tab: lets go of its refs, which are deleted once
    /// the git work on them queued before has ended, if no open pull
    /// request holds them by then and the root's still trusted.
    fn let_go(&mut self, cx: &mut App) {
        let Some(key) = self.key.clone() else {
            return;
        };
        if !RefHolders::let_go(&key, self.id, cx) {
            return;
        }
        let (trust, root) = (self.trust.clone(), self.root.clone());
        let queued = key.clone();
        RefHolders::queue(&queued, cx, move |last, cx| {
            cx.spawn(async move |cx| {
                if let Some(last) = last {
                    last.await;
                }
                if cx.update(|cx| RefHolders::held(&key, cx)) {
                    return;
                }
                let Some(trust) = trust.filter(GitTrust::is_live) else {
                    return;
                };
                let number = key.1;
                let deleted = cx.background_spawn(async move {
                    match Repo::discover_with(&root, &trust) {
                        Ok(Some(repo)) => repo.delete_pull_request_refs(number).map(drop),
                        Ok(None) => Ok(()),
                        Err(error) => Err(error),
                    }
                });
                if let Err(error) = deleted.await {
                    log::warn!("couldn't delete pull request {number}'s refs: {error}");
                }
            })
        });
    }
}

/// What a pull request's tab says while it's read and fetched.
fn fetching(number: u64) -> String {
    tr!("workbench-pr-fetching", number = number).to_string()
}

/// A pull request's tab's title before its count of files: `#123 Title`,
/// or `#123` with no title known.
fn diff_title(number: u64, title: Option<&str>) -> String {
    match title {
        Some(title) => tr!("workbench-pr-diff-title", number = number, title = title),
        None => tr!("workbench-pr-number", number = number),
    }
    .to_string()
}

/// Why reading a pull request failed, as its tab says.
fn read_error(error: GitHubRead) -> String {
    match error {
        GitHubRead::SignedOut { refused: false } => tr!("workbench-pr-signed-out").to_string(),
        GitHubRead::SignedOut { refused: true } => tr!("workbench-pr-refused").to_string(),
        GitHubRead::Failed(error) => error.to_string(),
    }
}

/// The repository of `root`, opened under `trust`, and its shared git
/// directory. Blocks until git exits.
fn find(root: &Path, trust: &GitTrust) -> Result<(Repo, PathBuf), String> {
    let repo = match Repo::discover_with(root, trust) {
        Ok(Some(repo)) => repo,
        Ok(None) => return Err(tr!("workbench-pr-no-repository").to_string()),
        Err(error) => return Err(git_error(error)),
    };
    let shared = git_remote::repository(&repo).map_err(remote_error)?;
    Ok((repo, shared))
}

/// A fetch of a pull request's commits, run off the main thread.
struct Fetch {
    repo: Repo,
    /// The remote to fetch from, and the URL it had when the pull request
    /// was listed.
    remote: String,
    url: String,
    number: u32,
    /// Its base branch.
    base: String,
    /// Its head commit as GitHub gave it.
    head: String,
}

/// What a [`Fetch`] fetched.
struct Fetched {
    /// The repository it's in, to read the diff from.
    repo: Arc<Repo>,
    refs: PullRefs,
    /// The head fetched still isn't the one GitHub gave.
    changed: bool,
    /// How many fetches it took.
    #[cfg_attr(not(test), allow(dead_code))]
    fetches: usize,
}

impl Fetch {
    /// Fetches the pull request, asking for credentials through `askpass`
    /// if there's one, after `first`; once more, after `again`, if the
    /// head isn't the one GitHub gave. Each fetch blocks until git exits,
    /// on a thread of its own with an askpass.
    async fn run(
        mut self,
        askpass: Option<Askpass>,
        first: impl Future<Output = ()>,
        again: impl Future<Output = ()>,
    ) -> Result<Fetched, String> {
        let prompts = askpass.is_some();
        self.repo.set_askpass(askpass);
        let (head, mut repo) = (self.head.clone(), Arc::new(self.repo));
        let fetch = |repo: &Arc<Repo>| {
            let repo = repo.clone();
            let (remote, url, number, base) = (
                self.remote.clone(),
                self.url.clone(),
                self.number,
                self.base.clone(),
            );
            blocking(prompts, move || {
                // The remote now elsewhere: not the repository listed.
                if repo.remote_url(&remote).as_deref() != Some(url.as_str()) {
                    return Err(tr!("workbench-pr-remote-changed", remote = remote).to_string());
                }
                (repo.fetch_pull_request(&remote, number, &base)).map_err(remote_error)
            })
        };
        first.await;
        let mut fetches = 1;
        let mut refs = fetch(&repo).await?;
        // Pushed to since GitHub answered.
        if refs.head != head {
            again.await;
            fetches += 1;
            refs = fetch(&repo).await?;
        }
        if let Some(repo) = Arc::get_mut(&mut repo) {
            repo.set_askpass(None);
        }
        Ok(Fetched {
            changed: refs.head != head,
            repo,
            refs,
            fetches,
        })
    }
}

/// What `run` gives, run here, or on a thread of its own if it `prompts`:
/// one waiting on the user for as long as they take shouldn't hold a thread
/// of the background pool.
fn blocking<T: Send + 'static>(
    prompts: bool,
    run: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> BoxFuture<'static, Result<T, String>> {
    if !prompts {
        return futures::future::ready(run()).boxed();
    }
    let (done, ran) = oneshot::channel();
    let started = std::thread::Builder::new()
        .name(verbatim!("git fetch pull request").to_owned())
        .spawn(move || drop(done.send(run())));
    async move {
        started.map_err(|error| error.to_string())?;
        (ran.await).unwrap_or_else(|_| Err(tr!("workbench-git-remote-failed").to_string()))
    }
    .boxed()
}

/// `error` as the tab says it: an untrusted root's as the Changes panel
/// says it.
fn git_error(error: GitError) -> String {
    match error {
        GitError::Revoked => git_untrusted(),
        error => error.to_string(),
    }
}

fn remote_error(error: RemoteError) -> String {
    match error {
        RemoteError::Git(error) => git_error(error),
        error => error.to_string(),
    }
}

#[cfg(test)]
impl OpenPullRequest {
    /// How many fetches the last landed read made.
    pub(crate) fn fetches(&self) -> usize {
        self.fetches
    }
}
