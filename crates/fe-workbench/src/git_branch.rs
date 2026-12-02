//! Switching to a branch and creating one: `git.switch_branch` and
//! `git.create_branch`, with the branch typed after `:Git switch` in
//! [`GitOp::args`], routed here by `git_commands`; and what the title bar's
//! branch widget shows.
//!
//! - **Branch.** The title bar's branch widget (`title_bar.rs`) shows
//!   HEAD's branch, or its short id when detached, then as VS Code's status
//!   item does: `*` for working-tree or untracked changes, `+` for staged
//!   ones and `!` while a merge or rebase is in progress, in that order;
//!   then how far the branch is from its upstream as of the last fetch,
//!   `main ↑2 ↓1`: `↑` the commits to push, `↓` those to pull, each left
//!   out at 0, both with no upstream; nothing outside a repository. Its
//!   tooltip names the upstream. The git refresh ([`crate::git`]) sets it
//!   each time it reads the status, which fetching, pulling, pushing,
//!   committing and switching each have it do. A click runs
//!   `git.branches_menu`, the branches menu ([`git_branch_menu`]). The
//!   status bar shows no branch (the design's status bar row).
//! - **Picker.** `git.switch_branch`, or `:Git switch` and `:Git checkout`
//!   with no name, lists the branches in the background, then shows the
//!   shared picker (kiln-shell's: `ctrl-n`/`ctrl-p`, up and down move):
//!   `+ Create new branch…`, then the local branches, the current one
//!   marked, then the remote-tracking ones, each group newest commit first,
//!   each with its tip's summary and age. Typing filters by name. Enter
//!   switches to the row's ref, local or remote ([`BranchRef`]), however
//!   its short name reads; on a remote branch with no local one of its
//!   name, that makes a local one tracking it.
//! - **Create.** `git.create_branch`, or the picker's first row, asks for
//!   the name in a picker of its own ("Branch name"), whose one row
//!   creates the branch at HEAD and switches to it; a name git wouldn't
//!   take shows `Not a valid branch name` under the input, and Enter does
//!   nothing. `:Git switch -c {name}` and `:Git checkout -b {name}` create
//!   it at once.
//! - **Switch.** `:Git switch {name}` and `:Git checkout {name}` switch at
//!   once. Every switch runs git in the background; one that would
//!   overwrite local changes asks first, listing them, whether to stash
//!   them and switch, switch dropping them, or cancel. An unknown branch
//!   answers `Not found: <name>`, an invalid name `Not a valid branch
//!   name`, on the vim line the command was typed on, else in a toast; git
//!   failing otherwise is an error toast with its output. Once switched,
//!   git refreshes, rebasing the change bars on the new HEAD, and the open
//!   files are checked against disk, reloading those the switch changed.
//!
//! The pickers are the workbench's [`Palette::Branch`]: another palette
//! dismisses them before it shows, as they do it. A listing that lands
//! once a later listing has started, or any modal has shown since it
//! started, shows nothing.
//!
//! Each step holds to the root it started in ([`Origin`]): a new root
//! dismisses the pickers, and a pick, a switch landing or an answer to the
//! question from before it does nothing, so nothing done in one repository
//! was asked about in another.

use kiln_shell::picker::joined_label;
use std::{
    cell::Cell,
    path::{Path, PathBuf},
    rc::Rc,
};

use fe_git::{Branch, BranchRef, Grant, Head, Repo, SwitchError, Tag, Upstream};
use fe_ui::ui_theme;
use gpui::{
    AnyElement, App, AppContext as _, AsyncApp, Context, Entity, EntityId, FocusHandle,
    Focusable as _, IntoElement as _, ParentElement as _, PromptButton, PromptLevel, SharedString,
    Styled as _, Subscription, Task, WeakEntity, Window, div,
};
use kiln_l10n::{text, tr};
use kiln_shell::ModalEvent;

use super::{
    Palette, RootChanged, Workbench,
    git_commands::{GitCommand, GitOp, git_untrusted},
    git_stage,
    toast::{self, Toast},
};
use crate::{
    git::Marks,
    picker::{Picker, PickerDelegate},
    title_bar::Tracking,
};

/// The branch picker's first row, in en-US, for tests.
#[cfg(test)]
pub(crate) const CREATE_ROW: &str = "+ Create new branch…";

/// The overwrite question, in en-US, for tests.
#[cfg(test)]
pub(crate) const OVERWRITE: &str = "Your local changes would be overwritten by checkout.";

/// The branch picker's first row.
fn create_row() -> SharedString {
    tr!("workbench-chrome-branch-create-row")
}

/// What a command answers outside a repository.
fn no_repo() -> String {
    tr!("workbench-chrome-branch-not-a-repository").to_string()
}

/// What an invalid branch name answers.
fn invalid_name() -> SharedString {
    tr!("workbench-chrome-branch-invalid-name")
}

/// The overwrite question's buttons, VS Code's but for Migrate Changes.
fn overwrite_buttons() -> [PromptButton; 3] {
    [
        PromptButton::Ok(tr!("workbench-chrome-branch-stash-and-checkout")),
        PromptButton::Other(tr!("workbench-chrome-branch-force-checkout")),
        PromptButton::Cancel(tr!("workbench-chrome-branch-cancel")),
    ]
}

/// The answers to [`overwrite_buttons`]; anything else cancels.
const STASH: usize = 0;
const FORCE: usize = 1;

/// How many paths the question lists before `and N more`.
const MAX_PATHS: usize = 10;

/// Runs `op`, a branch command.
pub(super) fn run(
    workbench: &mut Workbench,
    op: GitOp,
    window: &mut Window,
    cx: &mut Context<Workbench>,
) {
    let Some(origin) = workbench.origin(cx) else {
        return workbench.fail_git_op(&op, no_repo(), cx);
    };
    let name = op.args.trim().to_owned();
    match (op.command, name.is_empty()) {
        (GitCommand::BranchesMenu, _) => {
            if !workbench.close_branches_menu(window, cx) {
                workbench.list_branches(origin, op, Shown::Menu, window, cx)
            }
        }
        (GitCommand::CreateBranch, true) => {
            let back = workbench.return_focus(window, cx);
            workbench.ask_branch_name(origin, NameFor::Head, back, window, cx);
        }
        (GitCommand::CreateBranch, false) => {
            workbench.start_switch(origin, Switch::Create(name), Some(op), window, cx)
        }
        (_, true) => workbench.list_branches(origin, op, Shown::Picker, window, cx),
        (_, false) => {
            let target = Target::Name(name);
            workbench.start_switch(origin, Switch::To(target), Some(op), window, cx)
        }
    }
}

/// A listing: none outside a repository; else the branches, and for the
/// menu the recent ones, as indices into them, and the tags.
type Listed = Result<Option<(Vec<Branch>, Vec<usize>, Vec<Tag>)>, fe_git::GitError>;

/// What a branch listing is shown in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shown {
    /// `git.switch_branch`'s picker.
    Picker,
    /// `git.branches_menu`'s menu.
    Menu,
}

/// The root a branch command started in, the git state that root's, which
/// a new root replaces, and the root's grant as it started, which all its
/// git runs under, whenever a picker, menu or prompt is answered.
#[derive(Clone, Debug)]
struct Origin {
    root: PathBuf,
    git: EntityId,
    grant: Grant,
}

/// The branch a switch goes to, or the commit it detaches at.
#[derive(Clone, Debug)]
enum Target {
    /// By the name typed, as git takes it: a local branch's, else a
    /// remote-tracking one's.
    Name(String),
    /// A picked branch, or tag, by the kind of ref it is.
    Ref(BranchRef),
    /// A revision typed for Checkout Tag or Revision…, as git takes it,
    /// checked out detached.
    Revision(String),
}

impl Target {
    fn name(&self) -> String {
        match self {
            Self::Name(name)
            | Self::Revision(name)
            | Self::Ref(BranchRef::Local(name) | BranchRef::Tag(name)) => name.clone(),
            Self::Ref(BranchRef::Remote { remote, branch }) => format!("{remote}/{branch}"),
        }
    }

    /// Whether switching to it leaves HEAD detached.
    fn detaches(&self) -> bool {
        matches!(self, Self::Revision(_) | Self::Ref(BranchRef::Tag(_)))
    }
}

/// A switch to run.
#[derive(Clone, Debug)]
enum Switch {
    To(Target),
    /// To a new branch at HEAD, by its name.
    Create(String),
    /// To a new branch, by its name, at a branch's tip, tracking it if it's
    /// a remote-tracking one.
    CreateFrom(String, BranchRef),
    /// Dropping the local changes in the way.
    Force(Target),
    /// Stashing the local changes first.
    Stash(Target),
}

impl Switch {
    fn name(&self) -> String {
        match self {
            Self::Create(name) | Self::CreateFrom(name, _) => name.clone(),
            Self::To(target) | Self::Force(target) | Self::Stash(target) => target.name(),
        }
    }

    /// The branch it goes to, if it's there already.
    fn target(&self) -> Option<&Target> {
        match self {
            Self::Create(_) | Self::CreateFrom(..) => None,
            Self::To(target) | Self::Force(target) | Self::Stash(target) => Some(target),
        }
    }
}

/// How a switch went.
enum Outcome {
    Done,
    NoRepo,
    /// Local changes to these paths, from the working tree, are in the way
    /// of switching to this branch, as resolved once for a typed name.
    Overwrite(Vec<String>, Option<BranchRef>),
    Failed(SwitchError),
}

impl Workbench {
    /// Shows `branch` in the title bar's branch widget: where HEAD points,
    /// what changed ([`Marks`]) and its upstream, if it has one. None,
    /// outside a repository, hides the widget.
    pub(crate) fn set_branch_item(
        &mut self,
        branch: Option<(Head, Marks, Option<Upstream>)>,
        cx: &mut Context<Self>,
    ) {
        let (shown, tracking) = match branch {
            Some((head, marks, upstream)) => {
                let tracking = match upstream {
                    Some(upstream) => Tracking::Upstream(upstream),
                    None if matches!(head, Head::Detached(_)) => Tracking::Detached,
                    None => Tracking::None,
                };
                (
                    Some(SharedString::from(branch_label(&head, marks))),
                    tracking,
                )
            }
            None => (None, Tracking::Detached),
        };
        if shown != self.title_branch || tracking != self.title_upstream {
            self.title_branch = shown;
            self.title_upstream = tracking;
            cx.notify();
        }
    }

    /// Lists the branches in the background, then shows them in `shown`.
    /// Shows nothing if the root's changed by then, another listing has
    /// started, or any modal has shown meanwhile.
    fn list_branches(
        &mut self,
        origin: Origin,
        op: GitOp,
        shown: Shown,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Superseded once any modal shows: another listing's picker, a
        // palette, the name's picker.
        let (superseded, watch) = self.watch_modals(cx);
        let listing = self.git.update(cx, |git, _| git.start_branch_listing());
        let (root, grant) = (origin.root.clone(), origin.grant.clone());
        let load = cx.background_spawn(async move {
            let Some(repo) = Repo::discover_with(&root, &grant)? else {
                return Ok(None);
            };
            let branches = repo.branches()?;
            let (recent, tags) = match shown {
                Shown::Picker => (Vec::new(), Vec::new()),
                Shown::Menu => (
                    git_branch_menu::recent_branches(&repo, &branches),
                    repo.tags()?,
                ),
            };
            Ok(Some((branches, recent, tags)))
        });
        cx.spawn_in(window, async move |workbench, cx| {
            let branches = load.await;
            drop(watch);
            workbench
                .update_in(cx, |workbench, window, cx| {
                    let last = (workbench.git.read(cx)).is_last_branch_listing(listing);
                    if superseded.get() || !workbench.is_current(&origin) || !last {
                        return;
                    }
                    workbench.branches_listed(origin, op, shown, branches, window, cx)
                })
                .ok();
        })
        .detach();
    }

    /// The branches listed for `op`, from `origin`, with the recent ones
    /// and the tags for the menu.
    fn branches_listed(
        &mut self,
        origin: Origin,
        op: GitOp,
        shown: Shown,
        branches: Listed,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match branches {
            Ok(Some((branches, ..))) if shown == Shown::Picker => {
                self.show_branch_picker(origin, branches, window, cx)
            }
            Ok(Some((branches, recent, tags))) => {
                self.show_branches_menu(origin, branches, recent, tags, window, cx)
            }
            Ok(None) => self.fail_git_op(&op, no_repo(), cx),
            Err(error) => {
                let toast = Toast::error(tr!("workbench-chrome-branch-cant-list"));
                toast::show(cx, toast.detail(error.to_string()));
            }
        }
    }

    fn show_branch_picker(
        &mut self,
        origin: Origin,
        branches: Vec<Branch>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let delegate = BranchPicker {
            workbench: cx.entity().downgrade(),
            origin,
            matches: (0..branches.len()).collect(),
            branches,
            now: now(),
            back: self.return_focus(window, cx),
            _root: None,
        };
        let picker = cx.new(|cx| {
            let ui = ui_theme(cx);
            Picker::new(
                delegate,
                text!("workbench-chrome-branch-pick-placeholder"),
                ui,
                cx,
            )
        });
        self.show_branch_modal(picker, window, cx);
    }

    /// Asks for a branch's name, then does what `purpose` says with it:
    /// creates it and switches to it, or renames a branch to it, the old
    /// name to start with; or asks for a revision, and checks it out
    /// detached. Focus goes back to `back` once it's answered or dismissed.
    fn ask_branch_name(
        &mut self,
        origin: Origin,
        purpose: NameFor,
        back: Option<FocusHandle>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let first = match &purpose {
            NameFor::Rename(old) => Some(old.clone()),
            _ => None,
        };
        self.ask_name(origin, purpose, first, None, back, window, cx);
    }

    /// Asks as [`Self::ask_branch_name`] does, `first` typed already, and
    /// `error` the status line until it's changed.
    #[allow(clippy::too_many_arguments)]
    fn ask_name(
        &mut self,
        origin: Origin,
        purpose: NameFor,
        first: Option<String>,
        error: Option<SharedString>,
        back: Option<FocusHandle>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let placeholder = match purpose {
            NameFor::Revision => text!("workbench-git-branches-revision-placeholder"),
            _ => text!("workbench-chrome-branch-name-placeholder"),
        };
        let delegate = NamePicker {
            workbench: cx.entity().downgrade(),
            origin,
            purpose,
            name: String::new(),
            valid: false,
            error: None,
            back,
            _root: None,
        };
        let picker = cx.new(|cx| {
            let ui = ui_theme(cx);
            Picker::new(delegate, placeholder, ui, cx)
        });
        self.show_branch_modal(picker.clone(), window, cx);
        if let Some(first) = first {
            let input = picker.read(cx).input().clone();
            input.update(cx, |input, cx| input.set_text(first.clone(), cx));
            picker.update(cx, |picker, cx| picker.delegate.update_matches(first, cx));
        }
        picker.update(cx, |picker, cx| {
            picker.delegate.error = error;
            cx.notify();
        });
    }

    /// Shows `picker`, focused, as [`Palette::Branch`], in place of any
    /// other palette, until it's picked from or dismissed, or the root
    /// changes.
    fn show_branch_modal<D: BranchModal>(
        &mut self,
        picker: Entity<Picker<D>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let workbench = cx.entity();
        picker.update(cx, |picker, cx| {
            let root_changed = cx.subscribe_in(
                &workbench,
                window,
                |picker, _, _: &RootChanged, window, cx| picker.dismiss(window, cx),
            );
            picker.delegate.follow_root(root_changed);
            picker.show(window, cx);
        });
        self.show_palette(Palette::Branch, picker, window, cx);
    }

    /// The root branch commands start in now, if there's one and it's
    /// trusted.
    fn origin(&self, cx: &App) -> Option<Origin> {
        Some(Origin {
            root: self.root()?.to_owned(),
            git: self.git.entity_id(),
            grant: self.git_trust(cx)?,
        })
    }

    /// Whether `origin` is still the root, and its grant still holds: a
    /// picker, menu or prompt kept open, or work queued, from before the
    /// root was untrusted (trusted again since or not) starts and shows
    /// nothing.
    fn is_current(&self, origin: &Origin) -> bool {
        self.git.entity_id() == origin.git && origin.grant.is_live()
    }

    /// Where focus goes back to once a branch picker shown now is done:
    /// where it is, or if a modal shows, where that would have sent it (one
    /// of these pickers'), else the active editor or the workbench.
    fn return_focus(&self, window: &mut Window, cx: &App) -> Option<FocusHandle> {
        let Some(view) = self.modals.read(cx).modal_view().cloned() else {
            return window.focused(cx);
        };
        if let Ok(picker) = view.clone().downcast::<Picker<BranchPicker>>() {
            return picker.read(cx).delegate.back.clone();
        }
        if let Ok(picker) = view.clone().downcast::<Picker<NamePicker>>() {
            return picker.read(cx).delegate.back.clone();
        }
        if let Ok(menu) = view.downcast::<BranchMenu>() {
            return menu.read(cx).back();
        }
        Some(match self.active_editor(cx) {
            Some(editor) => editor.focus_handle(cx),
            None => self.focus_handle(cx),
        })
    }

    /// Whether a modal has shown since, set by the subscription while it's
    /// kept.
    fn watch_modals(&self, cx: &mut Context<Self>) -> (Rc<Cell<bool>>, Subscription) {
        let superseded = Rc::new(Cell::new(false));
        let watch = cx.subscribe(&self.modals, {
            let superseded = superseded.clone();
            move |_, _, event: &ModalEvent, _| {
                if matches!(event, ModalEvent::Shown(_)) {
                    superseded.set(true);
                }
            }
        });
        (superseded, watch)
    }

    /// Runs `switch` in `origin`'s repository in the background, answering
    /// `op` if it fails (in a toast without one). Nothing if the root's
    /// changed since. A typed revision git refuses is asked for again, with
    /// what git said, unless a modal has shown meanwhile: a toast then says
    /// it, the newer modal kept.
    fn start_switch(
        &mut self,
        origin: Origin,
        switch: Switch,
        op: Option<GitOp>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !origin.grant.is_live() {
            return self.answer_branch(op.as_ref(), git_untrusted(), cx);
        }
        if !self.is_current(&origin) {
            return log::info!("not switching to {}: the root changed", switch.name());
        }
        let root = origin.root.clone();
        let run = switch.clone();
        // Superseded once any modal shows, as a listing is.
        let (superseded, watch) = self.watch_modals(cx);
        self.queue_branch_work(
            origin.grant.clone(),
            move |grant| run_switch(&root, &run, grant),
            move |workbench, outcome, window, cx| {
                drop(watch);
                let superseded = superseded.get();
                workbench.switched(origin, switch, op, outcome, superseded, window, cx)
            },
            window,
            cx,
        );
    }

    /// Runs `work`, which changes the repository, on the background
    /// executor once the work queued before it is done (`git_stage`'s
    /// queue, which pulls and commits take their turns in too), then
    /// `landed` with what it returned, in `window`, if it's still open; the
    /// work queued after it waits until then. It runs under `grant`, the
    /// root's as it was asked, which it opens the repository with, so fe-git
    /// checks it before each git: neither runs if it's revoked by its turn.
    fn queue_branch_work<T: Send + 'static>(
        &mut self,
        grant: Grant,
        work: impl FnOnce(&Grant) -> T + Send + 'static,
        landed: impl FnOnce(&mut Workbench, T, &mut Window, &mut Context<Workbench>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let workbench = cx.weak_entity();
        let window = window.window_handle();
        git_stage::mutate(cx, move |cx| {
            if !grant.is_live() {
                log::info!("not changing the branches: the root isn't trusted now");
                return Task::ready(());
            }
            #[cfg(test)]
            let gate = git_stage::test_gate(cx);
            let ran = cx.background_spawn(async move {
                #[cfg(test)]
                gate.await;
                work(&grant)
            });
            cx.spawn(async move |cx: &mut AsyncApp| {
                let ran = ran.await;
                (cx.update_window(window, |_, window, cx| {
                    (workbench.update(cx, |workbench, cx| landed(workbench, ran, window, cx))).ok();
                }))
                .ok();
            })
        });
    }

    /// A switch from `origin` landed: nothing more if the root's changed
    /// since. With `superseded`, a modal has shown since it started.
    #[allow(clippy::too_many_arguments)]
    fn switched(
        &mut self,
        origin: Origin,
        switch: Switch,
        op: Option<GitOp>,
        outcome: Outcome,
        superseded: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = switch.name();
        if !self.is_current(&origin) {
            return log::info!("switching to {name} landed after the root changed");
        }
        let error = match outcome {
            Outcome::Done if switch.target().is_some_and(Target::detaches) => {
                self.branches_changed(true, true, window, cx);
                let done = tr!("workbench-git-branches-detached", name = &name);
                return toast::show(cx, Toast::info(done));
            }
            Outcome::Done => return self.branches_changed(true, true, window, cx),
            Outcome::NoRepo => return self.answer_branch(op.as_ref(), no_repo(), cx),
            Outcome::Overwrite(paths, resolved) => match switch.target() {
                Some(target) => {
                    // Retries go to the ref the first attempt meant.
                    let target = resolved.map_or_else(|| target.clone(), Target::Ref);
                    return self.ask_overwrite(origin, target, paths, op, window, cx);
                }
                // Creating a branch at HEAD carries every change.
                None => SwitchError::Failed {
                    output: overwrite_detail(&paths),
                },
            },
            Outcome::Failed(error) => error,
        };
        // What git said of a typed revision, in its prompt again, unless
        // another modal has taken its place.
        if let Some(Target::Revision(rev)) = switch.target().filter(|_| !superseded) {
            let said = match error {
                SwitchError::Failed { output } => output,
                error => error.to_string(),
            };
            let back = self.return_focus(window, cx);
            let (first, said) = (Some(rev.clone()), Some(said.into()));
            return self.ask_name(origin, NameFor::Revision, first, said, back, window, cx);
        }
        let output = match error {
            SwitchError::InvalidName => {
                return self.answer_branch(op.as_ref(), invalid_name().to_string(), cx);
            }
            SwitchError::NotFound => {
                let answer = tr!("workbench-chrome-branch-not-found", name = &name);
                return self.answer_branch(op.as_ref(), answer.to_string(), cx);
            }
            SwitchError::Failed { output } => output,
            error => error.to_string(),
        };
        let message = match switch {
            Switch::Create(_) | Switch::CreateFrom(..) => {
                tr!("workbench-chrome-branch-cant-create", name = &name)
            }
            _ => tr!("workbench-chrome-branch-cant-switch", name = &name),
        };
        toast::show(cx, Toast::error(message).detail(output));
    }

    /// Asks whether to stash the local changes to `paths` and switch to
    /// `target`, switch dropping them, or cancel.
    fn ask_overwrite(
        &mut self,
        origin: Origin,
        target: Target,
        paths: Vec<String>,
        op: Option<GitOp>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let detail = overwrite_detail(&paths);
        let question = tr!("workbench-chrome-branch-overwrite");
        let answer = window.prompt(
            PromptLevel::Warning,
            &question,
            Some(&detail),
            &overwrite_buttons(),
            cx,
        );
        cx.spawn_in(window, async move |workbench, cx| {
            let switch = match answer.await {
                Ok(STASH) => Switch::Stash(target),
                Ok(FORCE) => Switch::Force(target),
                _ => return,
            };
            workbench
                .update_in(cx, |workbench, window, cx| {
                    workbench.start_switch(origin, switch, op, window, cx)
                })
                .ok();
        })
        .detach();
    }

    /// The branches changed: with `git`, reads git again, and with `files`,
    /// as after a switch or a merge, checks the open files against disk,
    /// reloading those it changed.
    fn branches_changed(
        &mut self,
        git: bool,
        files: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if git {
            self.git.update(cx, |git, cx| git.refresh(cx));
        }
        if files {
            self.check_open_files(window, cx);
        }
    }

    /// Answers `op` with the failure `text`, else shows it in a toast.
    fn answer_branch(&self, op: Option<&GitOp>, text: String, cx: &mut App) {
        match op {
            Some(op) => self.fail_git_op(op, text, cx),
            None => toast::show(cx, Toast::info(text)),
        }
    }
}

/// `head`'s name, with `*`, `+` and `!` as `marks` say. How far it is from
/// its upstream is the title bar's own element ([`crate::git::sync_counts`]).
fn branch_label(head: &Head, marks: Marks) -> String {
    let mut text = head_name(head).to_owned();
    for (set, mark) in [
        (marks.working, '*'),
        (marks.staged, '+'),
        (marks.merging, '!'),
    ] {
        if set {
            text.push(mark);
        }
    }
    text
}

/// HEAD's branch, or its short id when detached.
fn head_name(head: &Head) -> &str {
    match head {
        Head::Branch(name) | Head::Unborn(name) | Head::Detached(name) => name,
    }
}

/// Runs `switch` in the repository containing `root`. Runs on the
/// background executor, and blocks until git exits.
fn run_switch(root: &Path, switch: &Switch, grant: &Grant) -> Outcome {
    let repo = match Repo::discover_with(root, grant) {
        Ok(Some(repo)) => repo,
        Ok(None) => return Outcome::NoRepo,
        Err(error) => return Outcome::Failed(error.into()),
    };
    let resolve = |target: &Target| match target {
        Target::Name(name) => repo.resolve_branch(name),
        Target::Revision(_) => unreachable!("a revision is checked out detached, not resolved"),
        Target::Ref(target) => Ok(target.clone()),
    };
    let mut resolved = None;
    let ran = match switch {
        Switch::Create(name) => repo.create_branch(name),
        Switch::CreateFrom(name, start) => repo.create_branch_at(name, start, true),
        Switch::To(Target::Revision(rev)) => repo.checkout_detached(rev, false),
        Switch::Force(Target::Revision(rev)) => repo.checkout_detached(rev, true),
        Switch::Stash(Target::Revision(rev)) => repo.stash_and_checkout_detached(rev),
        Switch::To(target) | Switch::Force(target) | Switch::Stash(target) => resolve(target)
            .and_then(|branch| {
                let ran = match switch {
                    Switch::Force(_) => repo.switch_to(&branch, true),
                    Switch::Stash(_) => repo.stash_and_switch_to(&branch),
                    _ => repo.switch_to(&branch, false),
                };
                resolved = Some(branch);
                ran
            }),
    };
    match ran {
        Ok(()) => Outcome::Done,
        Err(SwitchError::WouldOverwrite { paths }) => {
            let paths = paths.iter().map(|path| {
                let relative = path.strip_prefix(repo.workdir()).unwrap_or(path);
                relative.display().to_string()
            });
            Outcome::Overwrite(paths.collect(), resolved)
        }
        Err(error) => Outcome::Failed(error),
    }
}

/// The question's detail: the first [`MAX_PATHS`] paths, a line each, then
/// `and N more`.
fn overwrite_detail(paths: &[String]) -> String {
    let mut lines: Vec<String> = paths.iter().take(MAX_PATHS).cloned().collect();
    if paths.len() > MAX_PATHS {
        let more = tr!(
            "workbench-chrome-branch-overwrite-more",
            count = paths.len() - MAX_PATHS
        );
        lines.push(more.to_string());
    }
    lines.join("\n")
}

/// Whether git would take `name` for a new branch, as
/// `git check-ref-format --branch` decides; `Repo::create_branch` asks git
/// itself all the same.
fn is_valid_name(name: &str) -> bool {
    let forbidden = |c: char| c.is_ascii_control() || " ~^:?*[\\".contains(c);
    !(name.is_empty()
        || name == "HEAD"
        || name.starts_with('-')
        || name.ends_with('.')
        || name.contains("..")
        || name.contains("@{")
        || name.chars().any(forbidden))
        && name
            .split('/')
            .all(|part| !part.is_empty() && !part.starts_with('.') && !part.ends_with(".lock"))
}

/// Seconds since the epoch.
fn now() -> i64 {
    let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    since.map_or(0, |since| since.as_secs() as i64)
}

/// How long ago `seconds` was: `just now`, `5 minutes ago`, `1 day ago`.
fn ago(seconds: i64) -> SharedString {
    const MINUTE: i64 = 60;
    const HOUR: i64 = 60 * MINUTE;
    const DAY: i64 = 24 * HOUR;
    let seconds = seconds.max(0);
    if seconds < MINUTE {
        tr!("workbench-chrome-branch-ago-now")
    } else if seconds < HOUR {
        tr!(
            "workbench-chrome-branch-ago-minutes",
            count = seconds / MINUTE
        )
    } else if seconds < DAY {
        tr!("workbench-chrome-branch-ago-hours", count = seconds / HOUR)
    } else if seconds < 14 * DAY {
        tr!("workbench-chrome-branch-ago-days", count = seconds / DAY)
    } else if seconds < 60 * DAY {
        tr!(
            "workbench-chrome-branch-ago-weeks",
            count = seconds / (7 * DAY)
        )
    } else if seconds < 365 * DAY {
        tr!(
            "workbench-chrome-branch-ago-months",
            count = seconds / (30 * DAY)
        )
    } else {
        tr!(
            "workbench-chrome-branch-ago-years",
            count = seconds / (365 * DAY)
        )
    }
}

/// `branch` by the kind of ref it is: a remote-tracking one by its
/// configured remote and the branch on it.
fn branch_ref(branch: &Branch) -> BranchRef {
    let Some(remote) = &branch.remote else {
        return BranchRef::Local(branch.name.clone());
    };
    let on_remote = (branch.name.strip_prefix(remote.as_str()))
        .and_then(|rest| rest.strip_prefix('/'))
        .unwrap_or(&branch.name);
    BranchRef::Remote {
        remote: remote.clone(),
        branch: on_remote.to_owned(),
    }
}

/// Focuses `back`, if there's one.
fn focus_back(back: Option<FocusHandle>, window: &mut Window, cx: &mut App) {
    if let Some(back) = back {
        window.focus(&back, cx);
    }
}

/// A branch picker: it follows the root, dismissed once it changes.
trait BranchModal: PickerDelegate {
    fn follow_root(&mut self, root_changed: Subscription);
}

/// `git.switch_branch`'s picker: [`CREATE_ROW`], then the branches
/// matching the query.
pub(crate) struct BranchPicker {
    workbench: WeakEntity<Workbench>,
    /// The root it lists the branches of.
    origin: Origin,
    /// Local branches then remote-tracking ones, each newest tip first, as
    /// [`Repo::branches`] lists them.
    branches: Vec<Branch>,
    /// The branches matching the query, as indices into `branches`: rows 1
    /// on.
    matches: Vec<usize>,
    /// When it opened, which the ages are from.
    now: i64,
    /// What had focus as it opened.
    back: Option<FocusHandle>,
    _root: Option<Subscription>,
}

impl BranchModal for BranchPicker {
    fn follow_root(&mut self, root_changed: Subscription) {
        self._root = Some(root_changed);
    }
}

impl BranchPicker {
    /// Row `ix`'s branch: none for the first.
    fn branch(&self, ix: usize) -> Option<&Branch> {
        let branch = *self.matches.get(ix.checked_sub(1)?)?;
        Some(&self.branches[branch])
    }
}

#[cfg(test)]
impl BranchPicker {
    /// Each row's label, with whether it's marked current.
    pub(crate) fn labels(&self) -> Vec<(String, bool)> {
        (0..self.match_count())
            .map(|ix| match self.branch(ix) {
                Some(branch) => (branch.name.clone(), branch.is_current),
                None => (create_row().to_string(), false),
            })
            .collect()
    }

    /// Each row's id.
    pub(crate) fn ids(&self) -> Vec<SharedString> {
        (0..self.match_count())
            .map(|ix| self.match_id(ix))
            .collect()
    }
}

impl PickerDelegate for BranchPicker {
    /// Branches whose name holds `query`, ignoring case.
    fn update_matches(&mut self, query: String, cx: &mut Context<Picker<Self>>) {
        let query = query.trim().to_lowercase();
        self.matches = (self.branches.iter().enumerate())
            .filter(|(_, branch)| branch.name.to_lowercase().contains(&query))
            .map(|(ix, _)| ix)
            .collect();
        cx.notify();
        let picker = cx.entity();
        // `Picker::matches_updated` borrows the picker, which is being
        // updated now.
        cx.defer(move |cx| picker.update(cx, |picker, cx| picker.matches_updated(true, cx)));
    }

    fn match_count(&self) -> usize {
        1 + self.matches.len()
    }

    /// The branch's full ref name, distinct for a local `origin/feat` and
    /// the remote one; `create` for the first row.
    fn match_id(&self, ix: usize) -> SharedString {
        match self.branch(ix) {
            Some(Branch {
                name, remote: None, ..
            }) => format!("refs/heads/{name}").into(),
            Some(branch) => format!("refs/remotes/{}", branch.name).into(),
            None => "create".into(),
        }
    }

    fn render_match(&self, ix: usize, _: bool, cx: &App) -> AnyElement {
        let muted = ui_theme(cx).muted_text;
        let Some(branch) = self.branch(ix) else {
            return div().child(create_row()).into_any_element();
        };
        let current = (branch.is_current).then(|| {
            div()
                .text_color(muted)
                .child(tr!("workbench-chrome-branch-current"))
        });
        div()
            .flex()
            .items_center()
            .gap_2()
            .child(div().flex_none().child(branch.name.clone()))
            .children(current)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(muted)
                    .child(branch.summary.clone()),
            )
            .child(
                div()
                    .flex_none()
                    .text_color(muted)
                    .child(ago(self.now - branch.committed)),
            )
            .into_any_element()
    }

    /// The branch's name, then current if it's checked out; the first row's
    /// text for the first row.
    fn match_label(&self, ix: usize, _: &App) -> SharedString {
        let Some(branch) = self.branch(ix) else {
            return create_row();
        };
        let current = branch
            .is_current
            .then(|| tr!("workbench-chrome-branch-current"));
        let name = SharedString::from(branch.name.clone());
        joined_label([Some(name), current].into_iter().flatten())
    }

    /// Switches to the row's branch, or asks for a new one's name.
    fn confirm(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Picker<Self>>) -> bool {
        let workbench = self.workbench.clone();
        let origin = self.origin.clone();
        let Some(branch) = self.branch(ix) else {
            // Once this picker's gone: the name's picker takes its place,
            // and focus goes back where this one would have sent it.
            let back = self.back.take();
            window.defer(cx, move |window, cx| {
                (workbench.update(cx, |workbench, cx| {
                    workbench.ask_branch_name(origin, NameFor::Head, back, window, cx)
                }))
                .ok();
            });
            return true;
        };
        let switch = Switch::To(Target::Ref(branch_ref(branch)));
        focus_back(self.back.take(), window, cx);
        window.defer(cx, move |window, cx| {
            (workbench.update(cx, |workbench, cx| {
                workbench.start_switch(origin, switch, None, window, cx)
            }))
            .ok();
        });
        true
    }

    fn dismissed(&mut self, window: &mut Window, cx: &mut Context<Picker<Self>>) {
        focus_back(self.back.take(), window, cx);
    }
}

/// What a branch name is asked for, or a revision.
#[derive(Clone, Debug)]
enum NameFor {
    /// A new branch at HEAD, switched to.
    Head,
    /// A new branch at this one's tip, or this tag's commit, switched to.
    From(BranchRef),
    /// This local branch's new name.
    Rename(String),
    /// A revision to check out detached, for Checkout Tag or Revision…:
    /// whatever's typed, which git judges.
    Revision,
}

/// `git.create_branch`'s picker, and the branches menu's New Branch from,
/// Rename and Checkout Tag or Revision…: the name typed, and a row that
/// creates the branch, renames one or checks the revision out, while git
/// would take it.
pub(crate) struct NamePicker {
    workbench: WeakEntity<Workbench>,
    /// The root it creates or renames the branch in.
    origin: Origin,
    purpose: NameFor,
    /// The query, trimmed.
    name: String,
    /// Whether it's a name git would take; for a revision, whether one's
    /// typed.
    valid: bool,
    /// What git said of the revision typed, which the status line shows
    /// until it's changed.
    error: Option<SharedString>,
    /// What had focus before it opened.
    back: Option<FocusHandle>,
    _root: Option<Subscription>,
}

impl BranchModal for NamePicker {
    fn follow_root(&mut self, root_changed: Subscription) {
        self._root = Some(root_changed);
    }
}

#[cfg(test)]
impl NamePicker {
    /// Its rows' labels.
    pub(crate) fn labels(&self) -> Vec<String> {
        (0..self.match_count()).map(|_| self.label()).collect()
    }
}

impl NamePicker {
    fn label(&self) -> String {
        let name = &self.name;
        match &self.purpose {
            NameFor::Head => tr!("workbench-chrome-branch-create", name = name),
            NameFor::From(start) => {
                let start = Target::Ref(start.clone()).name();
                tr!(
                    "workbench-git-branches-create-from",
                    name = name,
                    start = start
                )
            }
            NameFor::Rename(old) => {
                tr!(
                    "workbench-git-branches-rename-to",
                    old = old.as_str(),
                    name = name
                )
            }
            NameFor::Revision => tr!("workbench-git-branches-checkout-row", name = name),
        }
        .to_string()
    }
}

impl PickerDelegate for NamePicker {
    fn update_matches(&mut self, query: String, cx: &mut Context<Picker<Self>>) {
        let name = query.trim();
        if name != self.name {
            self.error = None;
        }
        self.name = name.to_owned();
        self.valid = match self.purpose {
            NameFor::Revision => !self.name.is_empty(),
            _ => is_valid_name(&self.name),
        };
        cx.notify();
        let picker = cx.entity();
        cx.defer(move |cx| picker.update(cx, |picker, cx| picker.matches_updated(true, cx)));
    }

    fn match_count(&self) -> usize {
        usize::from(self.valid)
    }

    fn match_id(&self, _: usize) -> SharedString {
        "create".into()
    }

    fn render_match(&self, _: usize, _: bool, _: &App) -> AnyElement {
        div().child(self.label()).into_any_element()
    }

    /// The row's text.
    fn match_label(&self, _: usize, _: &App) -> SharedString {
        self.label().into()
    }

    /// Creates the branch and switches to it, renames the branch, or checks
    /// the revision out.
    fn confirm(&mut self, _: usize, window: &mut Window, cx: &mut Context<Picker<Self>>) -> bool {
        let workbench = self.workbench.clone();
        let origin = self.origin.clone();
        let name = self.name.clone();
        let purpose = self.purpose.clone();
        focus_back(self.back.take(), window, cx);
        window.defer(cx, move |window, cx| {
            (workbench.update(cx, |workbench, cx| match purpose {
                NameFor::Head => {
                    workbench.start_switch(origin, Switch::Create(name), None, window, cx)
                }
                NameFor::From(start) => {
                    let switch = Switch::CreateFrom(name, start);
                    workbench.start_switch(origin, switch, None, window, cx)
                }
                NameFor::Rename(old) => workbench.start_rename(origin, old, name, window, cx),
                NameFor::Revision => {
                    let switch = Switch::To(Target::Revision(name));
                    workbench.start_switch(origin, switch, None, window, cx)
                }
            }))
            .ok();
        });
        true
    }

    fn dismissed(&mut self, window: &mut Window, cx: &mut Context<Picker<Self>>) {
        focus_back(self.back.take(), window, cx);
    }

    fn status(&self) -> Option<SharedString> {
        if let Some(error) = &self.error {
            return Some(error.clone());
        }
        (!self.name.is_empty() && !self.valid).then(invalid_name)
    }
}

#[path = "git_branch_menu.rs"]
mod git_branch_menu;
pub(crate) use git_branch_menu::BranchMenu;

#[cfg(test)]
#[path = "git_branch_tests.rs"]
mod git_branch_tests;
#[cfg(test)]
#[path = "git_branch_typed_tests.rs"]
mod git_branch_typed_tests;
