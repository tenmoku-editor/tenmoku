//! Keeps git's view of the project live: the Changes panel's list, and each
//! open editor's diff base, the file's text at HEAD that its changed rows
//! are found against.
//!
//! [`GitState`] is the workbench's, one per root, and the one thing that
//! reads the repository's status: as soon as the root's project tree opens
//! (unless something read it already), as the tree shows the Changes
//! panel's list too, so the status is read whether or not that panel's
//! ever drawn; for the Changes panel when it's first drawn if nothing has
//! run yet; on `git.refresh`; once a file's staged, unstaged or discarded
//! (`git_stage`); and as files change. Every batch from the project panel's
//! watcher, `.git/` paths and rescans included, schedules a refresh
//! [`DEBOUNCE`] after the last batch. A refresh reads the status, staged
//! and unstaged apart, and HEAD's id on the background executor, one run at
//! a time: a refresh asked for meanwhile runs once more after it lands, or,
//! if a batch's debounce is still running then, when that runs out. The Changes panel
//! numbers each run as it starts, so a run's result shows only if nothing
//! newer has. The refresh then reloads, in the background, the diff base of
//! each open editor whose file's status changed, or of every one if HEAD
//! moved.
//!
//! A refresh that finds the repository also has each open diff view's git
//! side read again (`git_diff`'s [`Workbench::refresh_git_diffs`]). A click on an editor's change bar opens its file's diff
//! against HEAD there.
//!
//! Each refresh that finds the repository also reads where HEAD points,
//! which the status bar's branch item shows (`git_branch`), with whether
//! anything changed, and how far HEAD's branch is from its upstream as of
//! the last fetch (no network), which the branch item and the Changes
//! panel's header show ([`Sync`]); one that finds none hides them. As
//! fetching, pulling, pushing, committing and switching branches each
//! refresh once they've run, the counts follow them.
//!
//! An editor opened gets its base when the workbench starts observing it:
//! its file's text at HEAD if it has one; else, as only the status tells
//! untracked from ignored and the last one may be older than the file,
//! from a refresh at once.
//!
//! An editor's base is its file's text at HEAD; an empty text if the file
//! is untracked or added, so every row shows as added; and none if the
//! file is outside the repository, ignored or binary. A base that can't be
//! read as an editor is opened has a refresh at once, as for a file not in
//! HEAD; one that can't be read then either leaves the editor's as it was,
//! and is read again at the next refresh.
//!
//! Nothing of this runs while the root isn't trusted
//! ([`Workbench::root_trusted`]): git there is the folder's own program to
//! run, as its `.git/config` may name filter drivers, an fsmonitor or an
//! ssh command. Until then no repository is looked for, no status or HEAD
//! read, no base read and no background fetch held, and a refresh asked for
//! (the tree opening, the panel drawn, `git.refresh`, a watcher batch, an
//! editor tracked) is only remembered. The Changes panel says git is off.
//! Trusting the root refreshes at once; untrusting it drops what was read,
//! as [`GitState::close`] does, and with it the Changes panel's list, the
//! tree's colours, the change bars, the branch item and the background
//! fetch. A root's trust resolves off the main thread, so even a trusted
//! folder's status is first read once it has.
//!
//! Known limit: when the repository's `.git` is outside the project root
//! (the root is a subdirectory of the working tree), its changes aren't
//! watched, so a commit, checkout or `git add` shows only after the next
//! change under the root or a `git.refresh`.

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    ffi::OsString,
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
    time::Duration,
};

use fe_git::{ChangeKind, GitError, Grant, Head, Repo, SplitStatus, Upstream};
use fe_gpui::{EditorView, commands::EditorViewEvent};
use fe_project::FsChange;
use gpui::{App, AppContext as _, Context, Entity, EntityId, Subscription, Task, WeakEntity};

#[path = "git_conflicts.rs"]
pub(crate) mod git_conflicts;

use git_conflicts::{ConflictBands, ConflictLenses};

use kiln_l10n::tr;

use crate::{
    GitPanel, Workbench,
    git_panel::{self, Located},
    workbench::git_commands::{git_auto_fetch, git_remote},
};

/// How long after the last watcher batch a refresh runs.
pub(crate) const DEBOUNCE: Duration = Duration::from_millis(300);

/// How far into a file git looks for a NUL byte to decide it's binary.
const BINARY_PROBE_LEN: usize = 8000;

/// How many symlinks a path's resolved through, at most.
const MAX_LINKS: usize = 40;

/// The repository the root is in.
struct Found {
    repo: Repo,
    /// Its working tree, through symlinks.
    resolved: PathBuf,
    /// Where the root is in it, for the Changes panel.
    located: Located,
    /// Its shared git directory, which `git_remote` knows a fetch, pull or
    /// push running in it by; none if it couldn't be read.
    repository: Option<PathBuf>,
}

/// What a refresh read: HEAD's id, where HEAD points, and the changed
/// files' statuses, their halves combined, by path from the working tree.
#[derive(Default)]
struct Snapshot {
    head: Option<String>,
    /// `None` if it couldn't be read.
    branch: Option<Head>,
    kinds: HashMap<PathBuf, ChangeKind>,
    /// A merge or rebase is in progress.
    merging: bool,
    /// HEAD's branch's upstream; none if there's none or it couldn't be
    /// read.
    upstream: Option<Upstream>,
}

/// What the Changes panel's header shows of syncing with the remote: how
/// far HEAD's branch is from its upstream, as of the last fetch.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Sync {
    /// HEAD is on a branch with commits, which a push without an upstream
    /// publishes.
    pub on_branch: bool,
    pub upstream: Option<Upstream>,
    /// The repository's shared git directory: see [`Found`].
    pub repository: Option<PathBuf>,
}

/// What a refresh's status run found: the repository the root is in, if
/// any, with its statuses, their halves apart, and what was read.
/// What the status bar's branch item marks, as VS Code's
/// `Repository.headLabel` does: `*` for working-tree or untracked changes,
/// `+` for staged ones, `!` while a merge or rebase is in progress.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Marks {
    pub working: bool,
    pub staged: bool,
    pub merging: bool,
}

impl Marks {
    /// The marks for `statuses`, with `merging` as a merge or rebase being
    /// in progress. A conflicted path sets neither `working` nor `staged`.
    pub(crate) fn of(statuses: &[SplitStatus], merging: bool) -> Self {
        let mut marks = Self {
            merging,
            ..Self::default()
        };
        for status in statuses {
            if status.staged != Some(ChangeKind::Conflicted)
                && status.unstaged != Some(ChangeKind::Conflicted)
            {
                marks.working |= status.unstaged.is_some();
                marks.staged |= status.staged.is_some();
            }
        }
        marks
    }
}

/// How far HEAD's branch is from `upstream`, as `↑2 ↓1`, each left out at 0;
/// none if it's level or there's no upstream. The branch widget's, and the
/// Changes panel header's.
pub(crate) fn sync_counts(upstream: Option<&Upstream>) -> Option<String> {
    let upstream = upstream?;
    let ahead = (upstream.ahead > 0)
        .then(|| tr!("workbench-git-sync-ahead", count = upstream.ahead).to_string());
    let behind = (upstream.behind > 0)
        .then(|| tr!("workbench-git-sync-behind", count = upstream.behind).to_string());
    let counts: Vec<String> = [ahead, behind].into_iter().flatten().collect();
    (!counts.is_empty()).then(|| counts.join(" "))
}

/// One of HEAD's branch's sync arrows, as [`sync_arrows`] draws it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SyncArrow {
    pub(crate) icon: fe_ui::Icon,
    /// The count as shown, `99+` past 99 ([`fe_ui::Badge::count_text`]).
    pub(crate) count: gpui::SharedString,
    pub(crate) color: gpui::Hsla,
    /// Its debug selector: `sync-ahead` or `sync-behind`.
    pub(crate) selector: &'static str,
}

/// The arrows for `ahead` and `behind` commits, in [`sync_counts`]' order:
/// outgoing, an up-right arrow in `vcs.added`, then incoming, a down-left
/// arrow in `vcs.modified`; each left out at 0.
pub(crate) fn sync_arrow_parts(
    ahead: u32,
    behind: u32,
    colors: &fe_ui::Tokens<gpui::Hsla>,
) -> Vec<SyncArrow> {
    use fe_ui::{Badge, Icon};
    [
        (ahead, Icon::ArrowUpRight, colors.vcs.added, "sync-ahead"),
        (
            behind,
            Icon::ArrowDownLeft,
            colors.vcs.modified,
            "sync-behind",
        ),
    ]
    .into_iter()
    .filter(|(count, ..)| *count > 0)
    .map(|(count, icon, color, selector)| SyncArrow {
        icon,
        count: Badge::count_text(count as usize),
        color,
        selector,
    })
    .collect()
}

/// How far HEAD's branch is from its upstream, drawn: [`sync_arrow_parts`],
/// each a 12 px icon and its count at UI small, 2 px apart, the pairs 6 px
/// apart; none if it's level. Only drawn: whoever shows it says the counts
/// in its accessible name ([`sync_counts`]). The branch widget's, and the
/// branches menu's.
pub(crate) fn sync_arrows(ahead: u32, behind: u32, cx: &App) -> Option<gpui::Div> {
    use fe_ui::{ActiveTheme as _, UI_SMALL};
    use gpui::{InteractiveElement as _, ParentElement as _, Styled as _, div, px, svg};
    let arrows = sync_arrow_parts(ahead, behind, &cx.theme().colors);
    (!arrows.is_empty()).then(|| {
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(6.))
            .whitespace_nowrap()
            .children(arrows.into_iter().map(|arrow| {
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(2.))
                    .text_size(UI_SMALL.size)
                    .line_height(UI_SMALL.line_height)
                    .text_color(arrow.color)
                    .debug_selector(move || arrow.selector.into())
                    .child(
                        svg()
                            .path(arrow.icon.path())
                            .size(px(12.))
                            .flex_none()
                            .text_color(arrow.color),
                    )
                    .child(arrow.count)
            }))
    })
}

type Statuses = Result<Option<(Arc<Found>, Vec<SplitStatus>, Snapshot)>, GitError>;

/// An open editor's file, for a background run.
struct Wanted {
    editor: EntityId,
    path: PathBuf,
    /// Whether it has no base for this path yet.
    new: bool,
}

/// What reading a file's base found.
enum Read {
    Base(Option<Arc<str>>),
    /// Not in HEAD or unreadable, and only a status read now tells what it is.
    Unlisted,
    /// HEAD's text couldn't be read.
    Failed,
}

/// A base for an editor's file: the editor, the path it's for, the base.
type Base = (EntityId, PathBuf, Read);

/// The root's trust, as git work taken up while it was trusted holds it
/// ([`GitState::trust`]): the [`Grant`] the root's repository is opened
/// with ([`Repo::discover_with`]), so fe-git checks it just before each git
/// it runs, on whichever thread. Revoked once the root's untrusted or
/// replaced, so work queued, waiting or scheduled meanwhile runs no git; a
/// new one is made each time it's trusted.
pub(crate) type GitTrust = Grant;

pub(crate) struct GitState {
    root: Option<PathBuf>,
    /// The root's Changes panel, which refreshes list in.
    changes: WeakEntity<GitPanel>,
    /// Whose open editors are given bases.
    workbench: WeakEntity<Workbench>,
    /// The repository, once found.
    repo: Option<Arc<Found>>,
    /// Whether a refresh has found the root is in no repository.
    no_repo: bool,
    /// What the last refresh read.
    snapshot: Option<Arc<Snapshot>>,
    /// The editors given a base, and the path it's for.
    based: HashMap<EntityId, PathBuf>,
    /// The editors whose base couldn't be read, and the path it's for: the
    /// next refresh reads it again.
    failed: HashMap<EntityId, PathBuf>,
    /// Hears each tracked editor's change bar clicked.
    bar_clicks: HashMap<EntityId, Subscription>,
    /// The editors given their conflict bands.
    banded: HashSet<EntityId>,
    /// The refresh due after the last watcher batch.
    debounce: Option<Task<()>>,
    /// Whether `debounce` is still to run out.
    due: bool,
    /// The run in flight: a refresh's status or bases, or new editors'
    /// bases.
    running: Option<Task<()>>,
    /// Whether a refresh was asked for while something ran.
    again: bool,
    /// Whether a refresh has started or been asked for.
    asked: bool,
    /// The branch picker's listings started, the last one the only one
    /// that may show (`git_branch`).
    branch_listings: u64,
    /// The repository's background fetches, which go on while it's held.
    auto_fetch: Option<Rc<git_auto_fetch::Watch>>,
    /// Whether the root is trusted, as the workbench last said: nothing
    /// reads or runs git until it is.
    trusted: bool,
    /// The trust git work taken up now holds, while the root's trusted.
    grant: Option<GitTrust>,
    /// Hears the workbench's root trusted or untrusted.
    _trust: Option<Subscription>,
    #[cfg(test)]
    test: std::rc::Rc<std::cell::RefCell<git_panel::TestHooks>>,
}

impl GitState {
    /// The state for `root`, listing in `changes` and giving `workbench`'s
    /// editors their bases, untrusted until [`Self::set_trusted`] says
    /// otherwise. Nothing runs until the root's trusted and a refresh is
    /// asked for (the workbench asks once the root's tree opens), the
    /// panel's drawn, an editor's tracked or a batch comes.
    pub(crate) fn new(
        root: Option<PathBuf>,
        changes: &Entity<GitPanel>,
        workbench: WeakEntity<Workbench>,
        #[allow(unused_variables)] cx: &App,
    ) -> Self {
        Self {
            root,
            changes: changes.downgrade(),
            workbench,
            repo: None,
            no_repo: false,
            snapshot: None,
            based: HashMap::new(),
            failed: HashMap::new(),
            bar_clicks: HashMap::new(),
            banded: HashSet::new(),
            debounce: None,
            due: false,
            running: None,
            again: false,
            asked: false,
            branch_listings: 0,
            auto_fetch: None,
            trusted: false,
            grant: None,
            _trust: None,
            #[cfg(test)]
            test: changes.read(cx).test_hooks(),
        }
    }

    /// Follows `trust`, the workbench's subscription that hands this state
    /// its root's trust ([`Self::set_trusted`]), for as long as it's held.
    pub(crate) fn follow_trust(&mut self, trust: Subscription) {
        self._trust = Some(trust);
    }

    /// The root has been trusted, or untrusted, `editors` open. Trusted,
    /// it's read at once (the changes listed, the editors' bases, the
    /// branch item and the background fetch, as set). Untrusted, what was
    /// read goes, as on [`Self::close`], the root kept: the repository
    /// found, the last snapshot, the editors' bases (their change bars),
    /// any run running or due and the background fetch's watch; the Changes
    /// panel says git is off and lists nothing, so the tree shows no
    /// statuses. Whether it dropped what was read, which the workbench,
    /// whose subscription calls this, then hides the branch item for.
    pub(crate) fn set_trusted(
        &mut self,
        trusted: bool,
        editors: &[Entity<EditorView>],
        cx: &mut Context<Self>,
    ) -> bool {
        if self.root.is_none() || trusted == self.trusted {
            return false;
        }
        self.trusted = trusted;
        if trusted {
            let grant = Grant::new();
            self.grant = Some(grant.clone());
            (self.changes)
                .update(cx, |changes, cx| {
                    changes.set_grant(Some(grant));
                    changes.set_untrusted(false, cx)
                })
                .ok();
            self.refresh(cx);
            return false;
        }
        self.drop_read(editors, cx);
        true
    }

    /// Drops what was read and cancels what runs or is due: see
    /// [`Self::set_trusted`].
    fn drop_read(&mut self, editors: &[Entity<EditorView>], cx: &mut Context<Self>) {
        self.revoke();
        self.debounce = None;
        self.due = false;
        self.running = None;
        self.again = false;
        self.asked = false;
        self.auto_fetch = None;
        self.repo = None;
        self.no_repo = false;
        self.snapshot = None;
        self.failed.clear();
        for (id, path) in std::mem::take(&mut self.based) {
            let editor = editors.iter().find(|editor| editor.entity_id() == id);
            let Some(editor) =
                editor.filter(|editor| editor.read(cx).model().path() == Some(&path))
            else {
                continue;
            };
            editor.update(cx, |editor, cx| {
                editor.model_mut().set_diff_base(None);
                cx.notify();
            });
        }
        (self.changes)
            .update(cx, |changes, cx| changes.set_untrusted(true, cx))
            .ok();
    }

    /// The root's replaced, `editors` open: what was read of it goes, the
    /// editors' bases included, and it stops for good ([`Self::close`]).
    pub(crate) fn replaced(&mut self, editors: &[Entity<EditorView>], cx: &mut Context<Self>) {
        self.drop_read(editors, cx);
        self.close();
    }

    /// Stops for good, the root replaced or the window gone: what's running
    /// or due is cancelled, and nothing runs again.
    pub(crate) fn close(&mut self) {
        self.revoke();
        self.root = None;
        self.debounce = None;
        self.due = false;
        self.running = None;
        self.again = false;
        self.auto_fetch = None;
    }

    /// The trust for git work taken up now to hold, checked again just
    /// before it runs git ([`GitTrust::is_live`]): none while the root isn't
    /// trusted.
    pub(crate) fn trust(&self) -> Option<GitTrust> {
        self.grant.clone()
    }

    /// Revokes the trust work taken up so far holds.
    fn revoke(&mut self) {
        if let Some(grant) = self.grant.take() {
            grant.revoke();
        }
    }

    /// The workbench whose editors are given bases.
    pub(crate) fn workbench(&self) -> WeakEntity<Workbench> {
        self.workbench.clone()
    }

    /// Whether `path` is in the root's repository's working tree (not in
    /// `.git`), as the last status read found the repository: false before
    /// one has, or outside every repository.
    pub(crate) fn in_repository(&self, path: &Path) -> bool {
        (self.repo.as_ref()).is_some_and(|repo| relative(repo, path).is_some())
    }

    /// Starts another branch listing, superseding those before: its number.
    pub(crate) fn start_branch_listing(&mut self) -> u64 {
        self.branch_listings += 1;
        self.branch_listings
    }

    /// Whether listing `number` is the last one started.
    pub(crate) fn is_last_branch_listing(&self, number: u64) -> bool {
        self.branch_listings == number
    }

    /// A batch from the watcher: refreshes [`DEBOUNCE`] after the last.
    pub(crate) fn fs_changed(&mut self, changes: &[FsChange], cx: &mut Context<Self>) {
        if self.root.is_none() || !self.trusted || changes.is_empty() {
            return;
        }
        // Replacing the timer cancels the one before.
        self.due = true;
        self.debounce = Some(cx.spawn(async move |git, cx| {
            cx.background_executor().timer(DEBOUNCE).await;
            git.update(cx, |git, cx| {
                git.due = false;
                git.refresh(cx);
            })
            .ok();
        }));
    }

    /// Reads the status again, in the background: now if nothing's
    /// running, else once more after it lands. Touches neither the panel
    /// nor the workbench until the run starts, so either may ask. While
    /// the root isn't trusted it reads nothing: trusting it refreshes.
    pub(crate) fn refresh(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.root.clone() else {
            return;
        };
        let Some(grant) = self.grant.clone().filter(|_| self.trusted) else {
            return;
        };
        self.asked = true;
        if self.running.is_some() {
            self.again = true;
            return;
        }
        let repo = self.repo.clone();
        let changes = self.changes.clone();
        #[cfg(test)]
        let (ran, gate) = self.test.borrow_mut().started(cx);
        self.running = Some(cx.spawn(async move |git, cx| {
            let seq = changes.update(cx, |changes, _| changes.begin()).ok();
            // The files open as the status is read, which it's fresh for.
            let Ok(files) = git.update(cx, |git, cx| git.open_files(cx)) else {
                return;
            };
            let statuses = cx.background_executor().spawn(async move {
                let statuses = read(&root, repo, &grant);
                #[cfg(test)]
                {
                    ran();
                    gate.await;
                }
                statuses
            });
            let statuses = statuses.await;
            git.update(cx, |git, cx| git.read_status(seq, statuses, &files, cx))
                .ok();
        }));
    }

    /// Refreshes unless a refresh has started or been asked for already, as
    /// for an editor opened first: what the root's tree opening asks, so
    /// the tree shows the status without reading it twice.
    pub(crate) fn refresh_once(&mut self, cx: &mut Context<Self>) {
        if !self.asked {
            self.refresh(cx);
        }
    }

    /// Gives the editors among `editors` that have no base for their file
    /// one, and forgets closed ones: from HEAD in the background, or a
    /// refresh now for files HEAD doesn't have. While something runs,
    /// they wait for it to land; one whose base failed waits for a
    /// refresh. Each one's change bar clicked opens its file's diff.
    pub(crate) fn track(&mut self, editors: &[Entity<EditorView>], cx: &mut Context<Self>) {
        let open: Vec<EntityId> = editors.iter().map(Entity::entity_id).collect();
        self.based.retain(|editor, _| open.contains(editor));
        self.failed.retain(|editor, _| open.contains(editor));
        self.bar_clicks.retain(|editor, _| open.contains(editor));
        self.banded.retain(|editor| open.contains(editor));
        for editor in editors {
            if self.banded.insert(editor.entity_id()) {
                let bands = Rc::new(RefCell::new(ConflictBands::default()));
                let lenses = Rc::new(RefCell::new(ConflictLenses::default()));
                editor.update(cx, |editor, _| {
                    editor.model_mut().add_decoration_provider(bands);
                    editor.add_lens_provider(lenses);
                });
            }
            if !self.bar_clicks.contains_key(&editor.entity_id()) {
                let clicks = self.hear_bar_clicks(editor, cx);
                self.bar_clicks.insert(editor.entity_id(), clicks);
            }
        }
        if self.root.is_none() || !self.trusted || self.running.is_some() {
            return;
        }
        let wanted = self.wanted(editors, true, cx);
        if wanted.is_empty() {
            return;
        }
        if self.no_repo {
            let bases = wanted
                .into_iter()
                .map(|w| (w.editor, w.path, Read::Base(None)));
            return self.set_bases(bases.collect(), editors, cx);
        }
        let (Some(repo), Some(snapshot)) = (self.repo.clone(), self.snapshot.clone()) else {
            return self.refresh(cx);
        };
        self.load_bases(cx, move || {
            let bases = wanted.into_iter().map(|wanted| {
                let relative = relative(&repo, &wanted.path);
                let base = base(&repo, &snapshot, false, relative.as_deref());
                (wanted.editor, wanted.path, base)
            });
            bases.collect()
        });
    }

    /// Opens `editor`'s file against HEAD as its change bar is clicked.
    fn hear_bar_clicks(&self, editor: &Entity<EditorView>, cx: &mut Context<Self>) -> Subscription {
        let workbench = self.workbench.clone();
        cx.subscribe(editor, move |_, editor, event: &EditorViewEvent, cx| {
            if let EditorViewEvent::ChangeBarClicked { rows } = event {
                Workbench::change_bar_clicked(workbench.clone(), editor, rows.clone(), cx);
            }
        })
    }

    /// `editors`' files, each marked new if it has no base for its path:
    /// only the new ones whose base hasn't failed if `only_new`.
    fn wanted(&self, editors: &[Entity<EditorView>], only_new: bool, cx: &App) -> Vec<Wanted> {
        editors
            .iter()
            .filter_map(|editor| {
                let path = editor.read(cx).model().path()?.to_owned();
                let id = editor.entity_id();
                let new = self.based.get(&id) != Some(&path);
                let wanted = match only_new {
                    true => new && self.failed.get(&id) != Some(&path),
                    false => true,
                };
                wanted.then_some(Wanted {
                    editor: id,
                    path,
                    new,
                })
            })
            .collect()
    }

    /// Takes in a refresh's status, read for the editors and paths in
    /// `files`: lists it in the panel as run `seq`, then reads the bases it
    /// changed. Editors opened on a file since are left to
    /// [`Self::track`], as the status may be older than the file.
    fn read_status(
        &mut self,
        seq: Option<u64>,
        statuses: Statuses,
        files: &[(EntityId, PathBuf)],
        cx: &mut Context<Self>,
    ) {
        let editors = self.open_editors(cx);
        let wanted = |git: &Self, only_new, cx: &App| {
            let mut wanted = git.wanted(&editors, only_new, cx);
            wanted.retain(|w| {
                files
                    .iter()
                    .any(|(id, path)| *id == w.editor && *path == w.path)
            });
            wanted
        };
        let (statuses, landed) = match statuses {
            Ok(Some((repo, statuses, snapshot))) => {
                if let Some(head) = snapshot.branch.clone() {
                    let marks = Marks::of(&statuses, snapshot.merging);
                    let upstream = snapshot.upstream.clone();
                    self.show_branch(Some((head, marks, upstream)), cx);
                }
                let sync = Sync {
                    on_branch: matches!(snapshot.branch, Some(Head::Branch(_))),
                    upstream: snapshot.upstream.clone(),
                    repository: repo.repository.clone(),
                };
                self.show_sync(Some(sync), cx);
                self.watch_remote(repo.repository.as_deref(), cx);
                let after = Arc::new(snapshot);
                let before = self.snapshot.replace(after.clone());
                self.repo = Some(repo.clone());
                self.no_repo = false;
                self.refresh_diffs(cx);
                let wanted = wanted(self, false, cx);
                let located = repo.located.clone();
                self.load_bases(cx, move || rebase(&repo, before, &after, wanted));
                (Ok(Some((located, statuses))), false)
            }
            Ok(None) => {
                self.show_branch(None, cx);
                self.show_sync(None, cx);
                self.watch_remote(None, cx);
                self.repo = None;
                self.no_repo = true;
                self.snapshot = None;
                let wanted = wanted(self, true, cx);
                let bases = wanted
                    .into_iter()
                    .map(|w| (w.editor, w.path, Read::Base(None)));
                self.set_bases(bases.collect(), &editors, cx);
                (Ok(None), true)
            }
            Err(error) => {
                log::warn!("can't read the git status: {error}");
                // Their bases stand until a refresh succeeds.
                for wanted in wanted(self, true, cx) {
                    self.failed.insert(wanted.editor, wanted.path);
                }
                (Err(error), true)
            }
        };
        if let Some(seq) = seq {
            (self.changes)
                .update(cx, |changes, cx| changes.landed(seq, statuses, cx))
                .ok();
        }
        if landed {
            self.finish(false, cx);
        }
    }

    /// Has `repository`'s background fetches go on, those of any other
    /// stop; none stops them.
    fn watch_remote(&mut self, repository: Option<&Path>, cx: &mut Context<Self>) {
        let held = (self.auto_fetch.as_deref()).map(git_auto_fetch::Watch::repository);
        if held == repository {
            return;
        }
        self.auto_fetch = None;
        if let (Some(repository), Some(root), Some(trust)) =
            (repository, self.root.clone(), self.grant.clone())
        {
            let (git, workbench) = (cx.weak_entity(), self.workbench.clone());
            let watch =
                git_auto_fetch::watch(repository.to_owned(), root, trust, git, workbench, cx);
            self.auto_fetch = Some(watch);
        }
    }

    /// Has the workbench read its diff views' git sides again: see the
    /// module docs.
    fn refresh_diffs(&self, cx: &mut App) {
        if let (Some(workbench), Some(trust)) = (self.workbench.upgrade(), self.grant.clone()) {
            workbench.update(cx, |workbench, cx| {
                workbench.refresh_git_diffs_holding(trust, cx)
            });
        }
    }

    /// Has the Changes panel's header show `sync`; none, outside a
    /// repository, hides it.
    fn show_sync(&self, sync: Option<Sync>, cx: &mut App) {
        (self.changes)
            .update(cx, |changes, cx| changes.set_sync(sync, cx))
            .ok();
    }

    /// Has the workbench's status bar show `branch`, where HEAD points, what
    /// changed and its upstream; none hides it.
    fn show_branch(&self, branch: Option<(Head, Marks, Option<Upstream>)>, cx: &mut App) {
        if let Some(workbench) = self.workbench.upgrade() {
            workbench.update(cx, |workbench, cx| workbench.set_branch_item(branch, cx));
        }
    }

    /// Reads bases with `load` in the background, then sets them.
    fn load_bases(
        &mut self,
        cx: &mut Context<Self>,
        load: impl FnOnce() -> Vec<Base> + Send + 'static,
    ) {
        let bases = cx.background_spawn(async move { load() });
        self.running = Some(cx.spawn(async move |git, cx| {
            let bases = bases.await;
            git.update(cx, |git, cx| {
                let unlisted = (bases.iter()).any(|(_, _, read)| matches!(read, Read::Unlisted));
                let editors = git.open_editors(cx);
                git.set_bases(bases, &editors, cx);
                git.finish(unlisted, cx);
            })
            .ok();
        }));
    }

    /// A run has landed: refreshes again if asked to meanwhile and no
    /// debounce is still to run out, or if a new editor's file needs it;
    /// else gives editors opened meanwhile their bases.
    fn finish(&mut self, unlisted: bool, cx: &mut Context<Self>) {
        self.running = None;
        let again = std::mem::take(&mut self.again) && !self.due;
        if again || unlisted {
            self.refresh(cx);
        } else {
            let editors = self.open_editors(cx);
            self.track(&editors, cx);
        }
    }

    /// Sets each base read on its editor, if it's still open on that path.
    /// One that failed is left as it was, to be read again.
    fn set_bases(&mut self, bases: Vec<Base>, editors: &[Entity<EditorView>], cx: &mut App) {
        for (id, path, read) in bases {
            let Some(editor) = editors.iter().find(|editor| editor.entity_id() == id) else {
                continue;
            };
            if editor.read(cx).model().path() != Some(&path) {
                continue;
            }
            let base = match read {
                Read::Base(base) => base,
                Read::Unlisted => continue,
                Read::Failed => {
                    self.based.remove(&id);
                    self.failed.insert(id, path);
                    continue;
                }
            };
            self.failed.remove(&id);
            self.based.insert(id, path);
            editor.update(cx, |editor, cx| {
                editor.model_mut().set_diff_base(base);
                cx.notify();
            });
        }
    }

    /// The open editors' files: each editor and its path.
    fn open_files(&self, cx: &App) -> Vec<(EntityId, PathBuf)> {
        (self.open_editors(cx).into_iter())
            .filter_map(|editor| {
                let path = editor.read(cx).model().path()?.to_owned();
                Some((editor.entity_id(), path))
            })
            .collect()
    }

    fn open_editors(&self, cx: &App) -> Vec<Entity<EditorView>> {
        (self.workbench.upgrade())
            .map(|workbench| workbench.read(cx).open_editors(cx))
            .unwrap_or_default()
    }
}

/// Finds the repository containing `root` unless `repo` is it, and reads
/// its status, staged and unstaged apart, and HEAD's id. Runs on the
/// background executor, git only while `grant` holds (one found earlier
/// was opened with it too).
fn read(root: &Path, repo: Option<Arc<Found>>, grant: &Grant) -> Statuses {
    let repo = match repo {
        Some(repo) => repo,
        None => {
            let Some(repo) = Repo::discover_with(root, grant)? else {
                return Ok(None);
            };
            let Some(located) = git_panel::locate(root, repo.workdir()) else {
                return Ok(None);
            };
            let resolved =
                (dunce::canonicalize(repo.workdir())).unwrap_or_else(|_| repo.workdir().to_owned());
            let repository = (git_remote::repository(&repo))
                .inspect_err(|error| log::warn!("can't find the git directory: {error}"))
                .ok();
            Arc::new(Found {
                repo,
                resolved,
                located,
                repository,
            })
        }
    };
    let statuses = repo.repo.status_split()?;
    let workdir = repo.repo.workdir();
    let snapshot = Snapshot {
        head: repo.repo.head_id(),
        branch: (repo.repo.current_branch())
            .inspect_err(|error| log::warn!("can't read where HEAD points: {error}"))
            .ok(),
        kinds: (statuses.iter())
            .filter_map(|status| {
                let relative = status.path.strip_prefix(workdir).ok()?;
                Some((relative.to_owned(), git_panel::combined(status)?))
            })
            .collect(),
        merging: repo.repo.merging(),
        upstream: (repo.repo.upstream_status())
            .inspect_err(|error| log::warn!("can't read HEAD's upstream: {error}"))
            .ok()
            .flatten(),
    };
    Ok(Some((repo, statuses, snapshot)))
}

/// The bases of the `wanted` files that are new, or whose status changed
/// from `before` to `after`, or all of them if HEAD moved. Runs on the
/// background executor.
fn rebase(
    repo: &Found,
    before: Option<Arc<Snapshot>>,
    after: &Snapshot,
    wanted: Vec<Wanted>,
) -> Vec<Base> {
    let moved = (before.as_ref()).is_none_or(|before| before.head != after.head);
    let before = before.unwrap_or_default();
    wanted
        .into_iter()
        .filter_map(|wanted| {
            let relative = relative(repo, &wanted.path);
            let changed = (relative.as_ref())
                .is_some_and(|relative| before.kinds.get(relative) != after.kinds.get(relative));
            (wanted.new || moved || changed).then(|| {
                let base = base(repo, after, true, relative.as_deref());
                (wanted.editor, wanted.path, base)
            })
        })
        .collect()
}

/// The base of the file at `relative` in `repo`'s working tree: its text
/// at HEAD; empty if it's untracked or added; none if it's outside the
/// working tree (`relative` is `None`), ignored or binary. Unlisted if it's
/// not in HEAD or can't be read, unless `snapshot` was read just now, when
/// a read that fails is failed.
fn base(repo: &Found, snapshot: &Snapshot, fresh: bool, relative: Option<&Path>) -> Read {
    let Some(relative) = relative else {
        return Read::Base(None);
    };
    let path = repo.repo.workdir().join(relative);
    match repo.repo.head_text(&path) {
        Ok(Some(text)) => Read::Base(Some(text.into())),
        Ok(None) if !fresh => Read::Unlisted,
        Ok(None) => match snapshot.kinds.get(relative) {
            Some(ChangeKind::Untracked | ChangeKind::Added) if !is_binary(&path) => {
                Read::Base(Some("".into()))
            }
            _ => Read::Base(None),
        },
        Err(error) => {
            log::warn!("can't read {} at HEAD: {error}", relative.display());
            // A read not from a fresh status is tried once more, by a
            // refresh, which reads it fresh and settles on failing.
            match fresh {
                true => Read::Failed,
                false => Read::Unlisted,
            }
        }
    }
}

/// Whether the file at `path` is binary, as git decides: a NUL byte in its
/// first 8000. A file that can't be read isn't.
fn is_binary(path: &Path) -> bool {
    use std::io::Read as _;
    let mut head = Vec::with_capacity(BINARY_PROBE_LEN);
    let read = std::fs::File::open(path)
        .and_then(|file| file.take(BINARY_PROBE_LEN as u64).read_to_end(&mut head));
    read.is_ok() && head.contains(&0)
}

/// `path` from `repo`'s working tree, through symlinks: `None` if it's
/// outside it, or in `.git`.
fn relative(repo: &Found, path: &Path) -> Option<PathBuf> {
    let relative = resolve(path).strip_prefix(&repo.resolved).ok()?.to_owned();
    let inside = relative.components().next()?.as_os_str() != ".git";
    inside.then_some(relative)
}

/// `path` through symlinks and `..`: its nearest existing ancestor's (the
/// file's own, if it exists), joined with the rest of it (a new or deleted
/// file, or directory). A symlink whose target is gone is followed to it
/// all the same. As given if that fails, or past [`MAX_LINKS`] symlinks.
pub(crate) fn resolve(path: &Path) -> PathBuf {
    let mut missing: Vec<OsString> = Vec::new();
    let mut at = path.to_owned();
    let mut links = 0;
    loop {
        if let Ok(resolved) = dunce::canonicalize(&at) {
            return missing
                .into_iter()
                .rev()
                .fold(resolved, |path, name| path.join(name));
        }
        if let Ok(target) = std::fs::read_link(&at)
            && links < MAX_LINKS
        {
            links += 1;
            at = match at.parent() {
                Some(parent) => parent.join(target),
                None => target,
            };
            continue;
        }
        let Some(name) = at.file_name().map(ToOwned::to_owned) else {
            return path.to_owned();
        };
        missing.push(name);
        if !at.pop() {
            return path.to_owned();
        }
    }
}

#[cfg(test)]
impl GitState {
    /// Holds the refreshes started from now until [`Self::release_runs`],
    /// once they've read the status.
    pub(crate) fn hold_runs(&mut self) {
        self.test.borrow_mut().hold();
    }

    /// Lets the held refreshes, and the ones started from now, land.
    pub(crate) fn release_runs(&mut self) {
        self.test.borrow_mut().release();
    }

    /// Refreshes started, and refreshes that read the status and of them
    /// those off the main thread.
    pub(crate) fn runs(&self) -> (usize, (usize, usize)) {
        self.test.borrow().runs()
    }

    pub(crate) fn is_running(&self) -> bool {
        self.running.is_some()
    }
}

#[cfg(test)]
#[path = "git_live_tests.rs"]
mod tests;
