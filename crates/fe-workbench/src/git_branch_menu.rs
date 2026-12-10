//! The branches menu, `git.branches_menu`, which the title bar's branch
//! widget runs, as JetBrains' Git branches popup: drawn under the widget (at
//! the top of the window with no title bar), over everything, as
//! [`Palette::Branch`].
//!
//! - **Search.** Its first row, the `Search branches and actions` field,
//!   has focus and takes what's typed, composed or pasted, with a text
//!   field's editing keys. Everything below keeps only what holds the
//!   text, ignoring case: the actions by title, the branches and tags by
//!   name, in folded groups too.
//! - **Actions.** Update Project (`git.update_project`: fetch, then
//!   fast-forward), Commit… (the Changes panel and its message box), Push
//!   (Publish Branch with no upstream) and Fetch; then New Branch…, which
//!   asks for the name of a branch to make at HEAD and switch to, and
//!   Checkout Tag or Revision…, which asks for a revision (a tag, a branch,
//!   a hash, `HEAD~2`) in the same prompt, checks it out detached and says
//!   so, or shows git's refusal in the prompt. Each has its icon, and,
//!   right-aligned, the key that runs its command in the workbench, read
//!   from the keymap as it's drawn ([`KeyHints`]).
//! - **Branches.** Recent, the last five local branches checked out (from
//!   the reflog), newest first; Local, newest tip first; and Remote, under
//!   each remote's name. Each row shows the branch's name, a check on the
//!   one checked out, how far a local branch is from its upstream as the
//!   title bar draws it ([`crate::git::sync_arrows`]), its tip's summary,
//!   a local branch's upstream, its tip's age, and a chevron. Then Tags,
//!   newest commit first: each with a tag icon, its name, its commit's
//!   summary and age, and a chevron.
//! - **Groups.** Recent, Local, Remote, each remote's name and Tags fold and
//!   unfold by a click, Enter, or Left and Right on them; what's folded is
//!   remembered for the session, a window's own ([`Folded`]). While
//!   something's typed, every group shows what holds it.
//! - **Branch actions.** A click on a branch, Enter or Right on it, or the
//!   pointer resting on its chevron, opens its actions beside it: Checkout,
//!   New Branch from 'x'… (asks for a name, then makes it at x's tip and
//!   switches to it), Merge 'x' into 'y' (while HEAD is on a branch),
//!   Rename… (a local branch: asks for the new name, the old one to start
//!   with) and Delete (a local branch but the current one: a branch that
//!   isn't fully merged asks first). The current branch has New Branch
//!   from, Rename, Push, Pull and Update instead; a remote-tracking one
//!   Checkout (a local branch tracking it), New Branch from and Merge; a
//!   tag Checkout (detached), New Branch from and Merge. Left or Escape
//!   closes them.
//!
//! The widget's click, or `git.branches_menu` from a key, closes it while
//! it shows. Up and Down move the highlight, wrapping, over the actions and the
//! branches, or the open branch's actions; Enter chooses it ([`PopupMenu`],
//! one for the rows and one for a branch's actions). Escape, a press
//! outside it or focus leaving closes the menu; so does a new root. Each
//! action closes it, then runs; how it went is a toast, and git is read
//! again after each.

use std::{cell::Cell, collections::HashSet, path::Path, rc::Rc};

use fe_git::{Branch, BranchError, BranchRef, Grant, MergeError, Repo, Tag, Upstream};
use fe_ui::{
    ActiveTheme as _, Icon, MenuEntry, MenuInput, MenuModifiers, PopupMenu, Role, States,
    TextInput, TextInputEvent,
};
use gpui::{
    AnyElement, App, AppContext as _, Bounds, Context, DismissEvent, Entity, EventEmitter,
    FocusHandle, Focusable, FontWeight, Global, InteractiveElement as _, IntoElement, KeyDownEvent,
    ListAlignment, ListOffset, ListState, ParentElement as _, Pixels, Point, PromptButton,
    PromptLevel, Render, ScrollHandle, SharedString, StatefulInteractiveElement as _, Styled as _,
    Subscription, WeakEntity, Window, anchored, canvas, deferred, div, list, point,
    prelude::FluentBuilder as _, px, svg,
};
use kiln_l10n::{text, tr, verbatim};
use kiln_shell::{KeyHints, ModalView};

use super::{
    NameFor, Origin, Palette, RootChanged, Switch, Target, Workbench, ago, branch_ref, now,
    toast::{self, Toast},
};
use fe_gpui::commands::RunCommand;

use crate::{
    dock::DockOp,
    picker::{self, PaletteOp},
    workbench::git_commands::{GitCommand, git_remote::git_read},
};

/// The menu's key context: no binding names it, so the keys it takes reach
/// it.
const KEY_CONTEXT: &str = verbatim!("git_branches_menu");

/// How wide the menu is.
const WIDTH: Pixels = px(460.);

/// How tall its rows get before they scroll.
const MAX_ROWS_HEIGHT: Pixels = px(480.);

/// How tall an item's row is, and a group's title.
const ITEM_HEIGHT: Pixels = px(24.);
const TITLE_HEIGHT: Pixels = px(22.);

/// With more rows than this, only those in view are built. So many overflow
/// [`MAX_ROWS_HEIGHT`] at any height they're drawn at.
const VIRTUAL_ROWS: usize = 40;

/// How far past the rows in view they're measured.
const OVERDRAW: Pixels = px(120.);

/// How many recent branches it lists.
const RECENT: usize = 5;

/// How many reflog entries are read for them.
const REFLOG_DEPTH: &str = "500";

/// The local branches checked out last, newest first, as indices into
/// `branches`: from HEAD's reflog, each `checkout: moving from a to b` naming
/// b, then a. Runs on the background executor, and blocks until git exits.
pub(super) fn recent_branches(repo: &Repo, branches: &[Branch]) -> Vec<usize> {
    let args = [
        "reflog",
        "show",
        "--format=%gs",
        "-n",
        REFLOG_DEPTH,
        "HEAD",
        "--",
    ];
    // A repository with no commits has no reflog.
    let Ok(log) = git_read(repo, &args) else {
        return Vec::new();
    };
    let mut recent = Vec::new();
    for line in log.lines() {
        let Some(moved) = line.strip_prefix("checkout: moving from ") else {
            continue;
        };
        let Some((from, to)) = moved.rsplit_once(verbatim!(" to ")) else {
            continue;
        };
        for name in [to, from] {
            let local = (branches.iter()).position(|b| b.remote.is_none() && b.name == name);
            if let Some(ix) = local
                && !recent.contains(&ix)
            {
                recent.push(ix);
                if recent.len() == RECENT {
                    return recent;
                }
            }
        }
    }
    recent
}

/// A row of the menu.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Row {
    Action(Action),
    Separator,
    Title(Section),
    /// A remote's name, over its branches.
    Remote(String),
    /// A branch in a section, by its index in the listing.
    Branch(Section, usize),
    /// A tag, under Tags, by its index in theirs.
    Tag(usize),
    /// What shows when nothing holds the search.
    NoMatch,
}

impl Row {
    /// Whether the highlight stops on it.
    fn is_item(&self) -> bool {
        matches!(
            self,
            Row::Action(_) | Row::Title(_) | Row::Remote(_) | Row::Branch(..) | Row::Tag(_)
        )
    }

    /// The group it's the title of, which folds.
    fn group(&self) -> Option<Group> {
        match self {
            Row::Title(section) => Some(Group::Section(*section)),
            Row::Remote(remote) => Some(Group::Remote(remote.clone())),
            _ => None,
        }
    }
}

/// A group of rows that folds under its title.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Group {
    Section(Section),
    /// A remote's branches, under Remote.
    Remote(String),
}

/// The groups folded in each window's branches menu, by the window's
/// workbench, for the session: a menu opens with its window's.
#[derive(Default)]
struct Folded(Vec<(WeakEntity<Workbench>, HashSet<Group>)>);

impl Global for Folded {}

impl Folded {
    /// The groups folded in `workbench`'s window.
    fn of(workbench: &WeakEntity<Workbench>, cx: &App) -> HashSet<Group> {
        (cx.try_global::<Folded>())
            .and_then(|folded| folded.0.iter().find(|(of, _)| of == workbench))
            .map(|(_, groups)| groups.clone())
            .unwrap_or_default()
    }

    /// Remembers `groups` as those folded in `workbench`'s window,
    /// forgetting closed windows'.
    fn remember(workbench: &WeakEntity<Workbench>, groups: HashSet<Group>, cx: &mut App) {
        let folded = &mut cx.default_global::<Folded>().0;
        folded.retain(|(of, _)| of != workbench && of.upgrade().is_some());
        folded.push((workbench.clone(), groups));
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Section {
    Recent,
    Local,
    Remote,
    Tags,
}

impl Section {
    fn title(self) -> SharedString {
        match self {
            Section::Recent => tr!("workbench-git-branches-recent"),
            Section::Local => tr!("workbench-git-branches-local"),
            Section::Remote => tr!("workbench-git-branches-remote"),
            Section::Tags => tr!("workbench-git-branches-tags"),
        }
    }
}

/// The actions over the branches.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    Update,
    Commit,
    Push,
    Fetch,
    NewBranch,
    CheckoutRevision,
}

impl Action {
    /// Its row's icon.
    fn icon(self) -> Icon {
        match self {
            Action::Update => Icon::ArrowDownLeft,
            Action::Commit => Icon::GitCommitVertical,
            Action::Push => Icon::ArrowUpRight,
            Action::Fetch => Icon::ArrowDownToDot,
            Action::NewBranch => Icon::Plus,
            Action::CheckoutRevision => Icon::Tag,
        }
    }

    /// The command that does what it does, whose key its row shows: none
    /// for Checkout Tag or Revision…, the menu's own.
    fn command(self) -> Option<&'static str> {
        Some(match self {
            Action::Update => GitCommand::UpdateProject.id(),
            Action::Commit => crate::dock::source_control::SIDEBAR.show_command,
            Action::Push => GitCommand::Push.id(),
            Action::Fetch => GitCommand::Fetch.id(),
            Action::NewBranch => GitCommand::CreateBranch.id(),
            Action::CheckoutRevision => return None,
        })
    }

    /// The key that runs its command in the workbench, as this platform
    /// prints it, read from the keymap now so it follows reloads.
    fn key(self, cx: &App) -> Option<SharedString> {
        let hints = KeyHints::in_contexts(&[crate::KEY_CONTEXT]);
        hints.label(self.command()?, cx).map(SharedString::from)
    }
}

/// A branch's actions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BranchAction {
    Checkout,
    NewBranchFrom,
    Merge,
    Rename,
    Delete,
    Push,
    Pull,
    Update,
}

/// A branch's actions, or a tag's, open beside its row.
struct Submenu {
    /// The branch's row, or the tag's.
    row: usize,
    items: Vec<BranchAction>,
    /// Their menu, drawn beside the row, its keys handed on by the
    /// branches menu.
    menu: PopupMenu,
    /// Where it was drawn last, which a press in doesn't close the menu.
    bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
}

/// The open branches menu, a modal of the workbench's.
pub(crate) struct BranchMenu {
    workbench: WeakEntity<Workbench>,
    /// The root it lists the branches of.
    origin: Origin,
    /// The search field, which has focus while it shows.
    input: Entity<TextInput>,
    /// Its top left corner, in the window.
    position: Point<Pixels>,
    /// Local branches then remote-tracking ones, as [`Repo::branches`]
    /// lists them.
    branches: Vec<Branch>,
    /// The recent branches, newest first, as indices into `branches`.
    recent: Vec<usize>,
    /// The tags, newest commit first, as [`Repo::tags`] lists them.
    tags: Vec<Tag>,
    /// When it opened, which the ages are from.
    now: i64,
    /// What's typed in the search field.
    query: String,
    /// The groups folded, as its window's are remembered ([`Folded`]).
    folded: HashSet<Group>,
    /// What it shows for `query`.
    rows: Vec<Row>,
    /// The rows' highlight, which Up and Down move, or the pointer does,
    /// and their keys and presses outside: the rows are drawn here.
    list: PopupMenu,
    submenu: Option<Submenu>,
    /// The rows' scrolling, up to [`VIRTUAL_ROWS`] of them.
    scroll: ScrollHandle,
    /// Past that, the rows' list, which builds those in view.
    long: ListState,
    /// Whether to scroll to the highlighted row once the rows are laid out,
    /// when it's known where they are.
    reveal: bool,
    /// Where focus goes back to once an action it runs is done with.
    back: Option<FocusHandle>,
    _root: Subscription,
    _input: Subscription,
}

impl EventEmitter<DismissEvent> for BranchMenu {}

impl Focusable for BranchMenu {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.input.focus_handle(cx)
    }
}

impl ModalView for BranchMenu {
    /// As Escape: see [`BranchMenu::close`].
    fn dismiss(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close(window, cx);
    }
}

impl Workbench {
    /// Shows the branches menu for `origin`'s `branches` and `tags`, under
    /// the title bar's branch widget if it's drawn, in place of any other
    /// palette.
    pub(super) fn show_branches_menu(
        &mut self,
        origin: Origin,
        branches: Vec<Branch>,
        recent: Vec<usize>,
        tags: Vec<Tag>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let position = match crate::title_bar::branch_anchor(window, cx) {
            Some(widget) => widget.bottom_left() + point(px(0.), px(2.)),
            None => {
                let width = window.viewport_size().width;
                point(((width - WIDTH) / 2.).max(px(0.)), px(48.))
            }
        };
        let back = self.return_focus(window, cx);
        let workbench = cx.entity();
        let menu = cx.new(|cx| {
            let root = cx.subscribe_in(
                &workbench,
                window,
                |menu: &mut BranchMenu, _, _: &RootChanged, window, cx| menu.close(window, cx),
            );
            let input = cx.new(|cx| {
                let placeholder = text!("workbench-git-branches-search");
                TextInput::new(placeholder, &fe_ui::ui_theme(cx), cx).search()
            });
            let typed = cx.subscribe(&input, |menu: &mut BranchMenu, input, event, cx| {
                if *event == TextInputEvent::Changed {
                    menu.query = input.read(cx).text().to_owned();
                    menu.requery(cx);
                }
            });
            let mut menu = BranchMenu {
                workbench: workbench.downgrade(),
                origin,
                input,
                position,
                branches,
                recent,
                tags,
                now: now(),
                query: String::new(),
                folded: Folded::of(&workbench.downgrade(), cx),
                rows: Vec::new(),
                list: PopupMenu::new(Vec::new()).modifiers(MenuModifiers::Shift),
                submenu: None,
                scroll: ScrollHandle::new(),
                long: ListState::new(0, ListAlignment::Top, OVERDRAW),
                reveal: false,
                back,
                _root: root,
                _input: typed,
            };
            menu.rows = menu.matching_rows();
            menu.long.reset(menu.rows.len());
            menu.list.set_entries(menu.row_entries(cx));
            menu
        });
        self.modals.update(cx, |layer, cx| {
            layer.show_modal(Palette::Branch.id(), menu, window, cx)
        });
        self.palette = Some(Palette::Branch);
        cx.notify();
    }

    /// Closes the branches menu if it shows: `git.branches_menu` while it
    /// does, as a second click on the widget. Whether it did.
    pub(super) fn close_branches_menu(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let view = self.modals.read(cx).modal_view().cloned();
        let Some(menu) = view.and_then(|view| view.downcast::<BranchMenu>().ok()) else {
            return false;
        };
        menu.update(cx, |menu, cx| menu.close(window, cx));
        true
    }

    /// Merges `source` into HEAD's branch in `origin`'s repository, in the
    /// background, in its turn among the work that changes it.
    fn start_merge(
        &mut self,
        origin: Origin,
        source: BranchRef,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.is_current(&origin) {
            return;
        }
        let (root, merged) = (origin.root.clone(), source.clone());
        self.queue_branch_work(
            origin.grant.clone(),
            move |grant| {
                let Some(repo) = Repo::discover_with(&root, grant)? else {
                    return Ok(None);
                };
                let into = repo.current_branch()?;
                repo.merge_into_current(&merged)?;
                Ok(Some(super::head_name(&into).to_owned()))
            },
            move |workbench, outcome, window, cx| {
                workbench.merged(&origin, &source, outcome, window, cx)
            },
            window,
            cx,
        );
    }

    /// A merge of `source` from `origin` landed: how it went is said, and
    /// the open files are checked, whatever the root is by then, as a new
    /// root keeps the tabs but not the watcher that would have noticed; git
    /// is only read again if the root's still the one it ran in.
    fn merged(
        &mut self,
        origin: &Origin,
        source: &BranchRef,
        outcome: Result<Option<String>, MergeError>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = Target::Ref(source.clone()).name();
        let toast = match outcome {
            Ok(Some(into)) => Toast::info(tr!(
                "workbench-git-branches-merged",
                name = name.as_str(),
                into = into
            )),
            Ok(None) => Toast::info(super::no_repo()),
            Err(MergeError::Conflicts { paths }) => Toast::error(tr!(
                "workbench-git-branches-merge-conflicts",
                count = paths.len()
            ))
            .detail(relative(&paths, &origin.root)),
            Err(MergeError::WouldOverwrite { paths }) => Toast::error(tr!(
                "workbench-git-branches-merge-overwrite",
                name = name.as_str()
            ))
            .detail(relative(&paths, &origin.root)),
            Err(error) => Toast::error(tr!(
                "workbench-git-branches-cant-merge",
                name = name.as_str()
            ))
            .detail(error.to_string()),
        };
        self.branches_changed(self.is_current(origin), true, window, cx);
        toast::show(cx, toast);
    }

    /// Renames local branch `old` to `new` in `origin`'s repository, in the
    /// background, in its turn among the work that changes it.
    pub(super) fn start_rename(
        &mut self,
        origin: Origin,
        old: String,
        new: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.is_current(&origin) {
            return;
        }
        let root = origin.root.clone();
        let (from, to) = (old.clone(), new.clone());
        self.queue_branch_work(
            origin.grant.clone(),
            move |grant| match Repo::discover_with(&root, grant)? {
                Some(repo) => repo.rename_branch(&from, &to).map(Some),
                None => Ok(None),
            },
            move |workbench, outcome, window, cx| {
                if !workbench.is_current(&origin) {
                    return log::info!("renaming {old} landed after the root changed");
                }
                let (old, new) = (old.as_str(), new.as_str());
                let toast = match outcome {
                    Ok(Some(())) => {
                        Toast::info(tr!("workbench-git-branches-renamed", old = old, name = new))
                    }
                    Ok(None) => Toast::info(super::no_repo()),
                    Err(error) => {
                        Toast::error(tr!("workbench-git-branches-cant-rename", old = old))
                            .detail(error.to_string())
                    }
                };
                workbench.branches_changed(true, false, window, cx);
                toast::show(cx, toast);
            },
            window,
            cx,
        );
    }

    /// Deletes local branch `name` in `origin`'s repository, in the
    /// background, in its turn among the work that changes it. One that
    /// isn't fully merged asks first; with `confirmed`, the tip a yes was
    /// given for, it's deleted all the same, unless its tip has moved since,
    /// which asks again.
    fn start_delete(
        &mut self,
        origin: Origin,
        name: String,
        confirmed: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.is_current(&origin) {
            return;
        }
        let (root, deleted) = (origin.root.clone(), name.clone());
        self.queue_branch_work(
            origin.grant.clone(),
            move |grant| run_delete(&root, &deleted, confirmed.as_deref(), grant),
            move |workbench, outcome, window, cx| {
                workbench.deleted(origin, name, outcome, window, cx)
            },
            window,
            cx,
        );
    }

    /// A delete of `name` from `origin` landed.
    fn deleted(
        &mut self,
        origin: Origin,
        name: String,
        outcome: Deleted,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.is_current(&origin) {
            return log::info!("deleting {name} landed after the root changed");
        }
        let toast = match outcome {
            Deleted::Done => {
                Toast::info(tr!("workbench-git-branches-deleted", name = name.as_str()))
            }
            Deleted::NoRepo => Toast::info(super::no_repo()),
            Deleted::NotMerged(tip) => {
                return self.ask_delete_unmerged(origin, name, tip, window, cx);
            }
            // As if asked for now: a question for its new tip, if it still
            // isn't merged.
            Deleted::Moved => return self.start_delete(origin, name, None, window, cx),
            Deleted::Failed(error) => Toast::error(tr!(
                "workbench-git-branches-cant-delete",
                name = name.as_str()
            ))
            .detail(error.to_string()),
        };
        self.branches_changed(true, false, window, cx);
        toast::show(cx, toast);
    }

    /// Asks whether to delete `name`, which isn't fully merged, at `tip`,
    /// then does on a yes, if that's still its tip.
    fn ask_delete_unmerged(
        &mut self,
        origin: Origin,
        name: String,
        tip: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let question = tr!("workbench-git-branches-not-merged", name = name.as_str());
        let detail = tr!("workbench-git-branches-not-merged-detail");
        let buttons = [
            PromptButton::Ok(tr!("workbench-git-branches-delete-anyway")),
            PromptButton::Cancel(tr!("workbench-git-branches-cancel")),
        ];
        let answer = window.prompt(PromptLevel::Warning, &question, Some(&detail), &buttons, cx);
        cx.spawn_in(window, async move |workbench, cx| {
            if answer.await != Ok(0) {
                return;
            }
            (workbench.update_in(cx, |workbench, window, cx| {
                workbench.start_delete(origin, name, Some(tip), window, cx)
            }))
            .ok();
        })
        .detach();
    }
}

/// How a delete went.
enum Deleted {
    Done,
    NoRepo,
    /// The branch isn't fully merged; its tip, which a yes is given for.
    NotMerged(String),
    /// Its tip isn't the one a yes was given for any more: nothing was
    /// deleted.
    Moved,
    Failed(BranchError),
}

/// Deletes local branch `name` in the repository containing `root`; with
/// `confirmed`, even if it isn't fully merged, if its tip is still that.
/// Runs on the background executor, and blocks until git exits.
fn run_delete(root: &Path, name: &str, confirmed: Option<&str>, grant: &Grant) -> Deleted {
    let repo = match Repo::discover_with(root, grant) {
        Ok(Some(repo)) => repo,
        Ok(None) => return Deleted::NoRepo,
        Err(error) => return Deleted::Failed(error.into()),
    };
    if let Some(confirmed) = confirmed
        && tip(&repo, name).as_deref() != Some(confirmed)
    {
        return Deleted::Moved;
    }
    match repo.delete_branch(name, confirmed.is_some()) {
        Ok(()) => Deleted::Done,
        Err(BranchError::NotMerged) => match tip(&repo, name) {
            Some(tip) => Deleted::NotMerged(tip),
            None => Deleted::Moved,
        },
        Err(error) => Deleted::Failed(error),
    }
}

/// Local branch `name`'s commit, if it has one. Blocks until git exits.
fn tip(repo: &Repo, name: &str) -> Option<String> {
    let full = format!("refs/heads/{name}^{{commit}}");
    let tip = git_read(repo, &["rev-parse", "--verify", "-q", &full]).ok()?;
    (!tip.is_empty()).then_some(tip)
}

/// `paths`, a line each, relative to `root` where they're in it.
fn relative(paths: &[std::path::PathBuf], root: &Path) -> String {
    (paths.iter())
        .map(|path| {
            let shown = path.strip_prefix(root).unwrap_or(path);
            shown.display().to_string()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

impl BranchMenu {
    /// Where focus goes back to once an action it runs is done with.
    pub(super) fn back(&self) -> Option<FocusHandle> {
        self.back.clone()
    }

    /// Closes it, focus going back to where it was as it opened, unless
    /// something else has taken it since.
    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.input.focus_handle(cx).contains_focused(window, cx)
            && let Some(back) = &self.back
        {
            window.focus(back, cx);
        }
        cx.emit(DismissEvent);
    }

    /// The branch checked out, if HEAD's on one.
    fn current(&self) -> Option<&Branch> {
        (self.branches.iter()).find(|branch| branch.is_current && branch.remote.is_none())
    }

    fn title(&self, action: Action) -> SharedString {
        match action {
            Action::Update => tr!("workbench-git-branches-update"),
            Action::Commit => tr!("workbench-git-branches-commit"),
            Action::Push if self.current().is_some_and(|b| b.upstream.is_none()) => {
                tr!("workbench-git-branches-publish")
            }
            Action::Push => tr!("workbench-git-branches-push"),
            Action::Fetch => tr!("workbench-git-branches-fetch"),
            Action::NewBranch => tr!("workbench-git-branches-new"),
            Action::CheckoutRevision => tr!("workbench-git-branches-checkout-revision"),
        }
    }

    /// Whether something's typed in the search field, which shows what
    /// holds it in folded groups too.
    fn searching(&self) -> bool {
        !self.query.trim().is_empty()
    }

    /// Whether `group`'s rows show: it isn't folded, or a search is on.
    fn is_open(&self, group: &Group) -> bool {
        self.searching() || !self.folded.contains(group)
    }

    /// The rows for the query: the actions whose title holds it, then each
    /// section's branches whose name does, and the tags whose name does,
    /// sections with none left out, and a folded group's title alone.
    fn matching_rows(&self) -> Vec<Row> {
        let query = self.query.trim().to_lowercase();
        let holds = |text: &str| text.to_lowercase().contains(&query);
        let mut rows = Vec::new();
        for action in [Action::Update, Action::Commit, Action::Push, Action::Fetch] {
            if holds(&self.title(action)) {
                rows.push(Row::Action(action));
            }
        }
        let made = [Action::NewBranch, Action::CheckoutRevision]
            .into_iter()
            .filter(|&action| holds(&self.title(action)));
        for (ix, action) in made.enumerate() {
            if ix == 0 && !rows.is_empty() {
                rows.push(Row::Separator);
            }
            rows.push(Row::Action(action));
        }
        let branch_matches = |ix: &usize| holds(&self.branches[*ix].name);
        let recent: Vec<usize> = self.recent.iter().copied().filter(branch_matches).collect();
        let local: Vec<usize> = (0..self.branches.len())
            .filter(|&ix| self.branches[ix].remote.is_none())
            .filter(branch_matches)
            .collect();
        let mut remotes: Vec<(&str, Vec<usize>)> = Vec::new();
        for ix in (0..self.branches.len()).filter(branch_matches) {
            let Some(remote) = self.branches[ix].remote.as_deref() else {
                continue;
            };
            match remotes.iter_mut().find(|(name, _)| *name == remote) {
                Some((_, branches)) => branches.push(ix),
                None => remotes.push((remote, vec![ix])),
            }
        }
        remotes.sort_by(|a, b| a.0.cmp(b.0));
        for (section, branches) in [(Section::Recent, recent), (Section::Local, local)] {
            if branches.is_empty() {
                continue;
            }
            if !rows.is_empty() {
                rows.push(Row::Separator);
            }
            rows.push(Row::Title(section));
            if self.is_open(&Group::Section(section)) {
                rows.extend(branches.into_iter().map(|ix| Row::Branch(section, ix)));
            }
        }
        if !remotes.is_empty() {
            if !rows.is_empty() {
                rows.push(Row::Separator);
            }
            rows.push(Row::Title(Section::Remote));
            let open = self.is_open(&Group::Section(Section::Remote));
            for (remote, branches) in remotes.into_iter().filter(|_| open) {
                rows.push(Row::Remote(remote.to_owned()));
                if self.is_open(&Group::Remote(remote.to_owned())) {
                    rows.extend(
                        branches
                            .into_iter()
                            .map(|ix| Row::Branch(Section::Remote, ix)),
                    );
                }
            }
        }
        let tags: Vec<usize> = (0..self.tags.len())
            .filter(|&ix| holds(&self.tags[ix].name))
            .collect();
        if !tags.is_empty() {
            if !rows.is_empty() {
                rows.push(Row::Separator);
            }
            rows.push(Row::Title(Section::Tags));
            if self.is_open(&Group::Section(Section::Tags)) {
                rows.extend(tags.into_iter().map(Row::Tag));
            }
        }
        if rows.is_empty() {
            rows.push(Row::NoMatch);
        }
        rows
    }

    /// What the rows' menu holds for them: each item by its title, an
    /// action with its key ([`Action::key`]), the rows the highlight
    /// passes over as separators.
    fn row_entries(&self, cx: &App) -> Vec<MenuEntry> {
        let item = |title: SharedString| MenuEntry::Item {
            title,
            shortcut: None,
        };
        (self.rows.iter())
            .map(|row| match row {
                Row::Action(action) => MenuEntry::Item {
                    title: self.title(*action),
                    shortcut: action.key(cx),
                },
                Row::Title(section) => item(section.title()),
                Row::Remote(remote) => item(remote.clone().into()),
                Row::Branch(_, branch) => item(self.branches[*branch].name.clone().into()),
                Row::Tag(tag) => item(self.tags[*tag].name.clone().into()),
                Row::Separator | Row::NoMatch => MenuEntry::Separator,
            })
            .collect()
    }

    /// The entries again, for keys the keymap has bound or unbound since,
    /// the highlight kept.
    fn refresh_keys(&mut self, cx: &App) {
        let entries = self.row_entries(cx);
        if entries.as_slice() != self.list.entries() {
            let highlighted = self.list.highlighted();
            self.list.set_entries(entries);
            self.list.set_highlighted(highlighted);
        }
    }

    /// Row `ix`'s key, as its entry holds it: an action's.
    fn key_of(&self, ix: usize) -> Option<SharedString> {
        match self.list.entries().get(ix)? {
            MenuEntry::Item { shortcut, .. } => shortcut.clone(),
            MenuEntry::Separator => None,
        }
    }

    /// Folds the group titled on `row`, or with `fold` false unfolds it;
    /// with `fold` `None`, either, as it isn't. Nothing while searching,
    /// which shows every group. Its title stays highlighted.
    fn fold(&mut self, row: usize, fold: Option<bool>, cx: &mut Context<Self>) {
        let Some(group) = self.rows.get(row).and_then(Row::group) else {
            return;
        };
        if self.searching() {
            return;
        }
        let fold = fold.unwrap_or(!self.folded.contains(&group));
        let changed = if fold {
            self.folded.insert(group)
        } else {
            self.folded.remove(&group)
        };
        if !changed {
            return;
        }
        Folded::remember(&self.workbench, self.folded.clone(), cx);
        let (old, was_long) = (self.rows.len(), self.is_long());
        self.rows = self.matching_rows();
        // The rows up to the title are as they were, and so is the scrolling.
        let after = row + 1;
        self.long.splice(after..old, self.rows.len() - after);
        if !was_long && self.is_long() {
            // It takes over where the short list was scrolled to.
            self.long.scroll_to(ListOffset {
                item_ix: self.scroll.top_item(),
                offset_in_item: px(0.),
            });
        }
        self.list.set_entries(self.row_entries(cx));
        self.list.set_highlighted(Some(row));
        self.submenu = None;
        self.reveal_highlighted();
        cx.notify();
    }

    /// Whether there are so many rows that only those in view are built.
    fn is_long(&self) -> bool {
        self.rows.len() > VIRTUAL_ROWS
    }

    /// Shows the rows for the query, the first branch or tag highlighted,
    /// else the first action, with no branch's actions open.
    fn requery(&mut self, cx: &mut Context<Self>) {
        self.rows = self.matching_rows();
        self.list.set_entries(self.row_entries(cx));
        self.submenu = None;
        let first_branch =
            (self.rows.iter()).position(|row| matches!(row, Row::Branch(..) | Row::Tag(_)));
        let first = first_branch.or_else(|| self.rows.iter().position(Row::is_item));
        self.list.set_highlighted(first);
        self.long.reset(self.rows.len());
        self.reveal_highlighted();
        cx.notify();
    }

    /// Scrolls to the highlighted row after the rows changed.
    fn reveal_highlighted(&mut self) {
        // The long list can't tell where its rows are until it's laid out,
        // nor the short one until it has been drawn once.
        self.reveal = true;
        if !self.is_long() {
            self.scroll_to_highlighted();
        }
    }

    /// What's done once the rows are laid out.
    fn after_layout(&mut self, cx: &mut Context<Self>) {
        // The long list's first layout forgets any height it was told: rows
        // it hasn't built are taken to be an item high, so that it can scroll
        // over and to them.
        if self.is_long() && self.long.is_scrolled_to_end().is_none() {
            // It changes the state it shares with `long`.
            let _ = self.long.clone().with_uniform_item_height(ITEM_HEIGHT);
        }
        if std::mem::take(&mut self.reveal) {
            self.scroll_to_highlighted();
            let this = cx.weak_entity();
            cx.defer(move |cx| {
                this.update(cx, |_, cx| cx.notify()).ok();
            });
        }
        // A branch's actions close once the long list no longer draws its
        // row, and them with it.
        if let Some(row) = self.submenu.as_ref().map(|submenu| submenu.row)
            && self.is_long()
        {
            let view = self.long.viewport_bounds();
            let shown = (self.long.bounds_for_item(row))
                .is_some_and(|row| row.bottom() > view.top() && row.top() < view.bottom());
            if !shown {
                self.submenu = None;
            }
        }
    }

    fn scroll_to_highlighted(&self) {
        if let Some(ix) = self.list.highlighted() {
            if self.is_long() {
                self.long.scroll_to_reveal_item(ix);
            } else {
                self.scroll.scroll_to_item(ix);
            }
        }
    }

    /// The search field's editing commands (`text_input.backspace`,
    /// `text_input.paste` and the like, which the input leaves to its
    /// host); others go on.
    fn on_input_command(&mut self, run: &RunCommand, _: &mut Window, cx: &mut Context<Self>) {
        let Some(edit) = picker::op(run, cx).and_then(PaletteOp::edit) else {
            return cx.propagate();
        };
        self.input.update(cx, edit);
    }

    /// The keys it takes: see the module docs; the open branch's actions'
    /// menu, else the rows', take Up, Down, Enter and Escape. Right opens
    /// a branch's actions, Left closes them; on a group's title, they
    /// unfold and fold it. Others, and any with a modifier but Shift, go on
    /// to the search field and the bindings.
    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(submenu) = &mut self.submenu {
            if let Some(input) = submenu.menu.key(event) {
                cx.stop_propagation();
                return self.on_actions_input(input, window, cx);
            }
        } else if let Some(input) = self.list.key(event) {
            cx.stop_propagation();
            return self.on_rows_input(input, window, cx);
        }
        let keystroke = &event.keystroke;
        if !MenuModifiers::Shift.allow(&keystroke.modifiers) {
            return;
        }
        let group = (self.list.highlighted())
            .filter(|&row| self.rows.get(row).and_then(Row::group).is_some());
        match (keystroke.key.as_str(), group) {
            ("right", Some(row)) => self.fold(row, Some(false), cx),
            ("right", None) => self.open_highlighted_submenu(cx),
            ("left", Some(row)) if self.submenu.is_none() => self.fold(row, Some(true), cx),
            ("left", _) => self.close_submenu(cx),
            // The rest is the search field's.
            _ => return,
        }
        cx.stop_propagation();
    }

    /// What the rows' keys and a press outside the menu ask.
    fn on_rows_input(&mut self, input: MenuInput, window: &mut Window, cx: &mut Context<Self>) {
        match input {
            MenuInput::Handled => {
                self.scroll_to_highlighted();
                cx.notify();
            }
            MenuInput::Chosen(ix) => self.choose(ix, window, cx),
            MenuInput::Escape => self.close(window, cx),
            MenuInput::PressedOutside(at) => self.pressed_outside(at, window, cx),
        }
    }

    /// What the open branch's actions' keys and pointer ask. A press
    /// outside them is the rows' to tell.
    fn on_actions_input(&mut self, input: MenuInput, window: &mut Window, cx: &mut Context<Self>) {
        match input {
            MenuInput::Handled => cx.notify(),
            MenuInput::Chosen(ix) => self.run_branch_action(ix, window, cx),
            MenuInput::Escape => self.close_submenu(cx),
            MenuInput::PressedOutside(_) => {}
        }
    }

    /// Opens the actions of the highlighted branch, the first highlighted.
    fn open_highlighted_submenu(&mut self, cx: &mut Context<Self>) {
        if let Some(row) = self.list.highlighted() {
            self.open_submenu(row, Some(0), cx);
        }
    }

    /// Opens the actions of the branch or tag on `row`, if it is one, with
    /// `highlighted` highlighted; nothing if they're open already.
    fn open_submenu(&mut self, row: usize, highlighted: Option<usize>, cx: &mut Context<Self>) {
        if self
            .submenu
            .as_ref()
            .is_some_and(|submenu| submenu.row == row)
        {
            return;
        }
        let Some((_, name)) = self.row_ref(row) else {
            return;
        };
        let items = match self.rows[row] {
            Row::Branch(_, branch) => self.branch_actions(&self.branches[branch]),
            _ => self.tag_actions(),
        };
        let entries = (items.iter())
            .map(|&action| MenuEntry::Item {
                title: self.branch_action_title(action, &name),
                shortcut: None,
            })
            .collect();
        let mut menu = PopupMenu::new(entries).modifiers(MenuModifiers::Shift);
        menu.set_highlighted(highlighted);
        self.list.set_highlighted(Some(row));
        self.submenu = Some(Submenu {
            row,
            items,
            menu,
            bounds: Rc::default(),
        });
        cx.notify();
    }

    fn close_submenu(&mut self, cx: &mut Context<Self>) {
        if self.submenu.take().is_some() {
            cx.notify();
        }
    }

    /// What `branch` offers: see the module docs.
    fn branch_actions(&self, branch: &Branch) -> Vec<BranchAction> {
        use BranchAction::*;
        let on_branch = self.current().is_some();
        if branch.remote.is_some() {
            let mut actions = vec![Checkout, NewBranchFrom];
            actions.extend(on_branch.then_some(Merge));
            return actions;
        }
        if branch.is_current {
            return vec![NewBranchFrom, Rename, Push, Pull, Update];
        }
        let mut actions = vec![Checkout, NewBranchFrom];
        actions.extend(on_branch.then_some(Merge));
        actions.extend([Rename, Delete]);
        actions
    }

    /// What a tag offers: see the module docs.
    fn tag_actions(&self) -> Vec<BranchAction> {
        let mut actions = vec![BranchAction::Checkout, BranchAction::NewBranchFrom];
        actions.extend(self.current().is_some().then_some(BranchAction::Merge));
        actions
    }

    /// The branch or tag on `row`, by the kind of ref it is, and its name.
    fn row_ref(&self, row: usize) -> Option<(BranchRef, String)> {
        match self.rows.get(row)? {
            Row::Branch(_, branch) => {
                let branch = &self.branches[*branch];
                Some((branch_ref(branch), branch.name.clone()))
            }
            Row::Tag(tag) => {
                let name = self.tags[*tag].name.clone();
                Some((BranchRef::Tag(name.clone()), name))
            }
            _ => None,
        }
    }

    /// Action `action`'s title for the branch or tag `name`.
    fn branch_action_title(&self, action: BranchAction, name: &str) -> SharedString {
        match action {
            BranchAction::Checkout => tr!("workbench-git-branches-checkout"),
            BranchAction::NewBranchFrom => tr!("workbench-git-branches-new-from", name = name),
            BranchAction::Merge => {
                let into = self.current().map_or("", |current| current.name.as_str());
                tr!("workbench-git-branches-merge", name = name, into = into)
            }
            BranchAction::Rename => tr!("workbench-git-branches-rename"),
            BranchAction::Delete => tr!("workbench-git-branches-delete"),
            BranchAction::Push => tr!("workbench-git-branches-push"),
            BranchAction::Pull => tr!("workbench-git-branches-pull"),
            BranchAction::Update => tr!("workbench-git-branches-update-branch"),
        }
    }

    /// Enter on row `ix`: runs its action, opens its branch's actions, the
    /// first highlighted, or folds or unfolds its group.
    fn choose(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        match self.rows.get(ix) {
            Some(Row::Action(action)) => self.run_action(*action, window, cx),
            Some(Row::Branch(..) | Row::Tag(_)) => self.open_highlighted_submenu(cx),
            Some(Row::Title(_) | Row::Remote(_)) => self.fold(ix, None, cx),
            _ => {}
        }
    }

    /// Closes the menu, then runs `action`.
    fn run_action(&mut self, action: Action, window: &mut Window, cx: &mut Context<Self>) {
        let (origin, back) = (self.origin.clone(), self.back.clone());
        self.then(window, cx, move |workbench, window, cx| match action {
            Action::Update => workbench.run_git_command(GitCommand::UpdateProject, window, cx),
            Action::Commit => workbench.run_dock_op(DockOp::ShowChanges, window, cx),
            Action::Push => workbench.run_git_command(GitCommand::Push, window, cx),
            Action::Fetch => workbench.run_git_command(GitCommand::Fetch, window, cx),
            Action::NewBranch => workbench.ask_branch_name(origin, NameFor::Head, back, window, cx),
            Action::CheckoutRevision => {
                workbench.ask_branch_name(origin, NameFor::Revision, back, window, cx)
            }
        });
    }

    /// Closes the menu, then runs the open branch's action `ix`.
    fn run_branch_action(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(submenu) = &self.submenu else {
            return;
        };
        let Some(&action) = submenu.items.get(ix) else {
            return;
        };
        let Some((target, name)) = self.row_ref(submenu.row) else {
            return;
        };
        let (origin, back) = (self.origin.clone(), self.back.clone());
        self.then(window, cx, move |workbench, window, cx| match action {
            BranchAction::Checkout => {
                let switch = Switch::To(Target::Ref(target));
                workbench.start_switch(origin, switch, None, window, cx)
            }
            BranchAction::NewBranchFrom => {
                workbench.ask_branch_name(origin, NameFor::From(target), back, window, cx)
            }
            BranchAction::Merge => workbench.start_merge(origin, target, window, cx),
            BranchAction::Rename => {
                workbench.ask_branch_name(origin, NameFor::Rename(name), back, window, cx)
            }
            BranchAction::Delete => workbench.start_delete(origin, name, None, window, cx),
            BranchAction::Push => workbench.run_git_command(GitCommand::Push, window, cx),
            BranchAction::Pull => workbench.run_git_command(GitCommand::Pull, window, cx),
            BranchAction::Update => {
                workbench.run_git_command(GitCommand::UpdateProject, window, cx)
            }
        });
    }

    /// Closes the menu, then, once it's gone and focus is back, runs `run`
    /// on the workbench.
    fn then(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        run: impl FnOnce(&mut Workbench, &mut Window, &mut Context<Workbench>) + 'static,
    ) {
        let workbench = self.workbench.clone();
        self.close(window, cx);
        window.defer(cx, move |window, cx| {
            (workbench.update(cx, |workbench, cx| run(workbench, window, cx))).ok();
        });
    }

    /// The pointer over row `ix`: highlights it, closing another branch's
    /// actions.
    fn hover(&mut self, ix: usize, cx: &mut Context<Self>) {
        if !self.list.hover(ix) {
            return;
        }
        if self
            .submenu
            .as_ref()
            .is_some_and(|submenu| submenu.row != ix)
        {
            self.submenu = None;
        }
        cx.notify();
    }

    /// A click on row `ix`: runs its action, opens its branch's actions,
    /// or folds or unfolds its group.
    fn click(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        match self.rows.get(ix) {
            Some(Row::Action(action)) => self.run_action(*action, window, cx),
            Some(Row::Branch(..) | Row::Tag(_)) => self.open_submenu(ix, None, cx),
            Some(Row::Title(_) | Row::Remote(_)) => self.fold(ix, None, cx),
            _ => {}
        }
    }

    /// A press outside the menu, which closes it, unless it's in the open
    /// branch's actions, drawn beside it, or on the branch widget, whose
    /// click closes it instead (`git.branches_menu` while it shows).
    fn pressed_outside(&mut self, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let in_submenu = (self.submenu.as_ref())
            .and_then(|submenu| submenu.bounds.get())
            .is_some_and(|bounds| bounds.contains(&at));
        let on_widget =
            crate::title_bar::branch_anchor(window, cx).is_some_and(|widget| widget.contains(&at));
        if !in_submenu && !on_widget {
            self.close(window, cx);
        }
    }

    /// The search field, over the rows.
    fn render_search(&self, cx: &App) -> impl IntoElement {
        let colors = &cx.theme().colors;
        div()
            .debug_selector(|| "git-branches-search".into())
            .pb_1()
            .mb_1()
            .border_b_1()
            .border_color(colors.border.default)
            .child(self.input.clone())
    }

    /// Row `ix`, an item: `leading`, a check's width, then `label`.
    fn item(
        &self,
        ix: usize,
        leading: gpui::Div,
        label: SharedString,
        cx: &Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let colors = cx.theme().colors;
        div()
            .id(("git-branches-row", ix))
            .debug_selector(move || format!("git-branches-row:{ix}"))
            .flex()
            .items_center()
            .gap_2()
            // In the long list a row is as high as its text, as rows
            // squeezed into the box are.
            .when(!self.is_long(), |row| row.h(ITEM_HEIGHT))
            .px_2()
            .rounded_sm()
            .when(self.list.highlighted() == Some(ix), |row| {
                row.bg(colors.list.row_selected)
                    .text_color(colors.tab.active_text)
            })
            .on_mouse_move(cx.listener(move |menu, _, _, cx| menu.hover(ix, cx)))
            .on_click(cx.listener(move |menu, _, window, cx| {
                cx.stop_propagation();
                menu.click(ix, window, cx)
            }))
            .child(leading.size(px(14.)).flex_none())
            .child(div().flex_none().max_w(px(220.)).truncate().child(label))
    }

    /// Row `ix`, the title of `group`: a chevron, down while its rows show,
    /// then `text`.
    fn render_group(
        &self,
        ix: usize,
        group: &Group,
        text: SharedString,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = cx.theme().colors;
        let open = self.is_open(group);
        let chevron = if open {
            Icon::ChevronDown
        } else {
            Icon::ChevronRight
        };
        let row = div()
            .id(("git-branches-row", ix))
            .debug_selector(move || format!("git-branches-row:{ix}"))
            .flex()
            .items_center()
            .gap_1()
            .when(!self.is_long(), |row| row.h(TITLE_HEIGHT))
            .px_2()
            .rounded_sm()
            .text_xs()
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(colors.text.muted)
            .when(self.list.highlighted() == Some(ix), |row| {
                row.bg(colors.list.row_selected)
                    .text_color(colors.tab.active_text)
            })
            .on_mouse_move(cx.listener(move |menu, _, _, cx| menu.hover(ix, cx)))
            .on_click(cx.listener(move |menu, _, window, cx| {
                cx.stop_propagation();
                menu.click(ix, window, cx)
            }))
            .child(
                svg()
                    .path(chevron.path())
                    .size(px(14.))
                    .flex_none()
                    .text_color(colors.list.chevron),
            )
            .child(text.clone());
        let states = States {
            expanded: Some(open),
            ..States::default()
        };
        fe_ui::node_with(row, window, cx, Role::MenuItem, text, states).into_any_element()
    }

    fn render_row(&self, ix: usize, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let colors = cx.theme().colors;
        let muted = colors.text.muted;
        match &self.rows[ix] {
            Row::Separator => div()
                .my_1()
                .h_px()
                .bg(colors.border.default)
                .into_any_element(),
            Row::Title(section) => {
                let group = Group::Section(*section);
                self.render_group(ix, &group, section.title(), window, cx)
            }
            Row::Remote(remote) => {
                let group = Group::Remote(remote.clone());
                self.render_group(ix, &group, remote.clone().into(), window, cx)
            }
            Row::NoMatch => div()
                .px_3()
                .h(ITEM_HEIGHT)
                .text_color(muted)
                .child(tr!("workbench-git-branches-no-match"))
                .into_any_element(),
            Row::Action(action) => {
                let title = self.title(*action);
                let icon = svg()
                    .path(action.icon().path())
                    .size(px(14.))
                    .text_color(colors.list.icon);
                let key = self.key_of(ix);
                let drawn = key.clone().map(|key| {
                    div()
                        .debug_selector(|| "git-branches-key".into())
                        .flex_none()
                        .text_color(colors.text.faint)
                        .child(key)
                });
                let row = (self.item(ix, div().child(icon), title.clone(), cx))
                    .child(div().flex_1())
                    .children(drawn);
                // Its key, as assistive technology is told it.
                let states = States {
                    description: key,
                    ..States::default()
                };
                fe_ui::node_with(row, window, cx, Role::MenuItem, title, states).into_any_element()
            }
            Row::Branch(section, branch) => {
                let branch = &self.branches[*branch];
                self.render_branch(ix, *section, branch, window, cx)
            }
            Row::Tag(tag) => self.render_tag(ix, &self.tags[*tag], window, cx),
        }
    }

    fn render_tag(
        &self,
        ix: usize,
        tag: &Tag,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = cx.theme().colors;
        let icon = div().child(
            svg()
                .path(Icon::Tag.path())
                .size(px(14.))
                .text_color(colors.list.icon),
        );
        let label = SharedString::from(tag.name.clone());
        let row = self.item(ix, icon, label.clone(), cx).relative();
        let (row, open) = self.ref_row_tail(ix, row, &tag.summary, None, tag.committed, cx);
        let states = States {
            expanded: Some(open),
            ..States::default()
        };
        fe_ui::node_with(row, window, cx, Role::MenuItem, label, states).into_any_element()
    }

    /// The rest of row `ix`, a branch's or a tag's, after its name: its
    /// tip's `summary`, `upstream` if it has one, its age from `committed`,
    /// the chevron that opens its actions, and those while they're open,
    /// with whether they are.
    fn ref_row_tail(
        &self,
        ix: usize,
        row: gpui::Stateful<gpui::Div>,
        summary: &str,
        upstream: Option<gpui::Div>,
        committed: i64,
        cx: &mut Context<Self>,
    ) -> (gpui::Stateful<gpui::Div>, bool) {
        let muted = cx.theme().colors.text.muted;
        let open = self.submenu.as_ref().filter(|submenu| submenu.row == ix);
        let chevron = div()
            .id(("git-branches-chevron", ix))
            .debug_selector(move || format!("git-branches-chevron:{ix}"))
            .flex_none()
            .on_mouse_move(cx.listener(move |menu, _, _, cx| menu.open_submenu(ix, None, cx)))
            .child(
                svg()
                    .path(Icon::ChevronRight.path())
                    .size(px(14.))
                    .text_color(muted),
            );
        let row = row
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(muted)
                    .child(SharedString::from(summary.to_owned())),
            )
            .children(upstream)
            .child(
                div()
                    .flex_none()
                    .text_color(muted)
                    .child(ago(self.now - committed)),
            )
            .child(chevron)
            .children(open.map(|submenu| self.render_submenu(submenu, cx)));
        (row, open.is_some())
    }

    fn render_branch(
        &self,
        ix: usize,
        section: Section,
        branch: &Branch,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = cx.theme().colors;
        let muted = colors.text.muted;
        // Under its remote's name, a remote-tracking branch by the branch on
        // it.
        let shown = match (&branch.remote, section) {
            (Some(remote), Section::Remote) => (branch.name.strip_prefix(remote.as_str()))
                .and_then(|rest| rest.strip_prefix('/'))
                .unwrap_or(&branch.name),
            _ => &branch.name,
        };
        let counts = branch_counts(branch);
        let arrows = (branch_sync(branch))
            .and_then(|(ahead, behind)| crate::git::sync_arrows(ahead, behind, cx));
        // A local branch's upstream; it gives way only once the summary has.
        let upstream = (branch.remote.is_none())
            .then_some(branch.upstream.as_ref())
            .flatten()
            .map(|upstream| {
                div()
                    .debug_selector(|| "git-branches-upstream".into())
                    .min_w_0()
                    .truncate()
                    .text_color(muted)
                    .child(SharedString::from(upstream.clone()))
            });
        let check = div().when(branch.is_current, |check| {
            check.child(
                svg()
                    .path(Icon::Check.path())
                    .size(px(14.))
                    .text_color(colors.text.primary),
            )
        });
        let row = (self.item(ix, check, SharedString::from(shown.to_owned()), cx))
            .relative()
            .children(arrows);
        let (row, open) =
            self.ref_row_tail(ix, row, &branch.summary, upstream, branch.committed, cx);
        let mut states = States {
            expanded: Some(open),
            ..States::default()
        };
        let current = branch
            .is_current
            .then(|| tr!("workbench-chrome-branch-current"));
        let description: Vec<SharedString> = [current, counts.map(SharedString::from)]
            .into_iter()
            .flatten()
            .collect();
        if !description.is_empty() {
            states.description = Some(kiln_shell::picker::joined_label(description));
        }
        let label = SharedString::from(branch.name.clone());
        fe_ui::node_with(row, window, cx, Role::MenuItem, label, states).into_any_element()
    }

    /// The open branch's actions, beside its row.
    fn render_submenu(&self, submenu: &Submenu, cx: &mut Context<Self>) -> AnyElement {
        let panel = submenu.menu.render(
            "git-branches-actions",
            cx,
            |menu| Some(&mut menu.submenu.as_mut()?.menu),
            Self::on_actions_input,
        );
        let bounds = submenu.bounds.clone();
        let panel = panel.relative().child(
            canvas(move |drawn, _, _| bounds.set(Some(drawn)), |_, _, _, _| {})
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
        );
        // At the row's top right corner, over the menu.
        div()
            .absolute()
            .top_0()
            .right_0()
            .child(
                deferred(
                    anchored()
                        .offset(point(px(4.), px(-4.)))
                        .snap_to_window()
                        .child(panel),
                )
                .with_priority(1),
            )
            .into_any_element()
    }
}

/// How many commits a local branch is ahead of its upstream and behind
/// it; nothing with none.
fn branch_sync(branch: &Branch) -> Option<(u32, u32)> {
    branch.upstream.as_ref()?;
    Some((branch.ahead?, branch.behind?))
}

/// How far a local branch is from its upstream, as the title bar says it
/// for assistive technology: `↑2 ↓1`; nothing for one level with it, or
/// with none.
fn branch_counts(branch: &Branch) -> Option<String> {
    let upstream = Upstream {
        name: branch.upstream.clone()?,
        ahead: branch.ahead?,
        behind: branch.behind?,
    };
    crate::git::sync_counts(Some(&upstream))
}

impl Render for BranchMenu {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.refresh_keys(cx);
        let colors = cx.theme().colors;
        let rows = if self.is_long() {
            // Each in a box the list's width, which holds a separator's
            // margins.
            let row = cx.processor(|menu, ix, window, cx| {
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .child(menu.render_row(ix, window, cx))
                    .into_any_element()
            });
            div()
                .id("git-branches-rows")
                .child(list(self.long.clone(), row).w_full().h(MAX_ROWS_HEIGHT))
        } else {
            let rows: Vec<AnyElement> = (0..self.rows.len())
                .map(|ix| self.render_row(ix, window, cx))
                .collect();
            div()
                .id("git-branches-rows")
                .flex()
                .flex_col()
                .max_h(MAX_ROWS_HEIGHT)
                .overflow_y_scroll()
                .track_scroll(&self.scroll)
                .children(rows)
        };
        let this = cx.weak_entity();
        let after = canvas(
            move |_, _, cx| {
                this.update(cx, |menu, cx| menu.after_layout(cx)).ok();
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_0();
        let panel = div()
            .id("git-branches-menu")
            .debug_selector(|| "git-branches-menu".into())
            .key_context(KEY_CONTEXT)
            .on_action(cx.listener(Self::on_input_command))
            .on_key_down(cx.listener(Self::on_key))
            .occlude()
            .w(WIDTH)
            .flex()
            .flex_col()
            .p_1()
            .bg(colors.surface.panel)
            .border_1()
            .border_color(colors.border.default)
            .rounded_md()
            .shadow_lg()
            .text_color(colors.text.primary)
            .child(self.render_search(cx))
            .child(rows)
            .child(after);
        let panel = (self.list).wire(panel, cx, |menu| Some(&mut menu.list), Self::on_rows_input);
        let panel = fe_ui::node(
            panel,
            window,
            cx,
            Role::Menu,
            tr!("workbench-git-branches-menu"),
        );
        anchored()
            .position(self.position)
            .snap_to_window()
            .child(panel)
    }
}

#[cfg(test)]
#[path = "git_branch_menu_shift_tests.rs"]
mod shift_tests;

#[cfg(test)]
impl Workbench {
    /// The rows of the branch name's picker, while it shows.
    pub(crate) fn branch_name_rows(&self, cx: &App) -> Option<Vec<String>> {
        let view = self.modals.read(cx).modal_view()?.clone();
        let picker = view
            .downcast::<crate::picker::Picker<super::NamePicker>>()
            .ok()?;
        Some(picker.read(cx).delegate.labels())
    }

    /// What's typed in the branch name's picker, and its status line,
    /// while it shows.
    pub(crate) fn branch_name_prompt(&self, cx: &App) -> Option<(String, Option<String>)> {
        use crate::picker::PickerDelegate as _;
        let view = self.modals.read(cx).modal_view()?.clone();
        let picker = view
            .downcast::<crate::picker::Picker<super::NamePicker>>()
            .ok()?;
        let picker = picker.read(cx);
        let typed = picker.input().read(cx).text().to_owned();
        Some((typed, picker.delegate.status().map(String::from)))
    }

    /// The branches menu, while it shows.
    pub(crate) fn branches_menu(&self, cx: &App) -> Option<gpui::Entity<BranchMenu>> {
        let view = self.modals.read(cx).modal_view()?.clone();
        view.downcast::<BranchMenu>().ok()
    }
}

#[cfg(test)]
impl BranchMenu {
    /// Its rows as text: an action's title; `-` for a separator; `# ` and a
    /// section's title; `## ` and a remote's name; a branch's name as shown,
    /// indented, then `*` if it's checked out and its counts; or the line
    /// saying nothing matches.
    pub(crate) fn lines(&self) -> Vec<String> {
        (0..self.rows.len()).map(|ix| self.line(ix)).collect()
    }

    fn line(&self, ix: usize) -> String {
        match &self.rows[ix] {
            Row::Action(action) => self.title(*action).to_string(),
            Row::Separator => "-".to_owned(),
            Row::Title(section) => format!("# {}", section.title()),
            Row::Remote(remote) => format!("## {remote}"),
            Row::NoMatch => tr!("workbench-git-branches-no-match").to_string(),
            Row::Tag(tag) => format!("  {}", self.tags[*tag].name),
            Row::Branch(section, branch) => {
                let branch = &self.branches[*branch];
                let name = match (&branch.remote, section) {
                    (Some(remote), Section::Remote) => (branch.name.strip_prefix(remote.as_str()))
                        .and_then(|rest| rest.strip_prefix('/'))
                        .unwrap_or(&branch.name),
                    _ => &branch.name,
                };
                let mut line = format!("  {name}");
                if branch.is_current {
                    line.push_str(" *");
                }
                if let Some(counts) = branch_counts(branch) {
                    line.push(' ');
                    line.push_str(&counts);
                }
                line
            }
        }
    }

    /// The action rows' titles, and the icons they're drawn with.
    pub(crate) fn action_icons(&self) -> Vec<(String, Icon)> {
        (self.rows.iter())
            .filter_map(|row| match row {
                Row::Action(action) => Some((self.title(*action).to_string(), action.icon())),
                _ => None,
            })
            .collect()
    }

    /// The key in the entry of the row [`Self::lines`] has as `line`, as
    /// assistive technology is told it.
    pub(crate) fn shortcut(&self, line: &str) -> Option<String> {
        let ix = (0..self.rows.len()).find(|&ix| self.line(ix) == line)?;
        self.key_of(ix).map(String::from)
    }

    /// What's in the search field.
    pub(crate) fn search_text(&self, cx: &App) -> String {
        self.input.read(cx).text().to_owned()
    }

    /// The highlighted row, as [`Self::lines`] has it.
    pub(crate) fn highlighted_line(&self) -> Option<String> {
        Some(self.line(self.list.highlighted()?))
    }

    /// The open branch's or tag's actions' titles, and the highlighted one's.
    pub(crate) fn actions(&self) -> Option<(Vec<String>, Option<String>)> {
        let submenu = self.submenu.as_ref()?;
        let (_, name) = self.row_ref(submenu.row)?;
        let titles: Vec<String> = (submenu.items.iter())
            .map(|&action| self.branch_action_title(action, &name).to_string())
            .collect();
        let highlighted = submenu.menu.highlighted().map(|ix| titles[ix].clone());
        Some((titles, highlighted))
    }

    /// The row a branch named `name` is shown on in `section`'s rows, as
    /// [`Self::lines`] indents it, after the section's title.
    pub(crate) fn row_of(&self, title: &str, name: &str) -> Option<usize> {
        let lines = self.lines();
        let start = lines
            .iter()
            .position(|line| line == &format!("# {title}"))?;
        (lines.iter().enumerate().skip(start + 1))
            .take_while(|(_, line)| !line.starts_with("# "))
            .find(|(_, line)| {
                let line = line.trim_start();
                line == name || line.starts_with(&format!("{name} "))
            })
            .map(|(ix, _)| ix)
    }
}
