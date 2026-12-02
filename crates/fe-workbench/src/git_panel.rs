//! The Changes panel, the Changes view of the right dock's Source Control
//! (`dock::source_control`), focused when shown: the project's files that
//! differ from git's HEAD in VS Code's groups, "Staged Changes" (how the index
//! differs from HEAD, shown only when there are any) and "Changes" (how the
//! working tree differs from the index, untracked files too, as `U`), each
//! header with its count. A file staged and changed again is in both. Each
//! row has a checkbox, its file's icon, name and directory, and a one-letter
//! status in its `vcs.*` colour, so hue is never the only cue, sorted by path
//! within its group. A conflicted file is only in "Merge Changes", above
//! both and shown only when it has rows, still lettered `C`.
//!
//! Clicking a row, or Enter on the selected one, opens its diff in the
//! active pane (`git_diff`): a Staged row's HEAD ↔ Index, a Changes row's
//! Index ↔ Working Tree; a Merge row opens the file itself, whose editor
//! has the conflicts' bands and actions. A deleted file's row is dimmed. Alt-Enter, or the
//! row's "Open File" button, opens the file itself, which a deleted one
//! can't.
//!
//! A row's checkbox is checked when it's staged: a Staged row's, checked,
//! unstages its file, and a Changes or Merge row's stages it. A header's
//! checks or unchecks its whole group the same way: Staged Changes'
//! unstages all, Changes' stages all, Merge Changes' stages every conflicted
//! file. The workbench runs them (`git_stage`), asking first about
//! conflicted files still holding markers. The selected row's buttons show,
//! and any row's under the pointer: "Open File" on a row whose file is
//! there, "Discard Changes" on a Changes row, and "Discard All Changes" on
//! the Changes header, which ask first.
//!
//! With vim on, the panel takes the keys of fugitive's `:Git` status
//! window: `j` and `k` move, `s` stages the selected file, `u` unstages it,
//! `-` stages a Changes or Merge row or unstages a Staged row, `X` discards
//! it (not a Merge row; `u` does nothing on one either),
//! and `o` opens its diff as Enter does. With vim off they do nothing,
//! and the palette's `git_panel.stage_row`, `git_panel.unstage_row` and
//! `git_panel.discard_row` do on the selected row what `s`, `u` and `X` do.
//!
//! The workbench's [`GitState`] reads the status of the repository
//! containing the project root, its staged and unstaged halves apart, on
//! the background executor, one run at a time: when the project tree opens,
//! when the panel's first drawn unless a run has started, on `git.refresh`,
//! after staging, and as files and `.git` change. Each run, and each list
//! given by [`GitPanel::set_statuses`], has a sequence number from the
//! panel, and a run's result shows only if nothing newer has. Only files
//! under the project root are listed: the repository may be larger. Where
//! the root is in the repository is found through symlinks and `..`, so a
//! list given before that's known is kept and listed again once it is.
//!
//! The list is also the project tree's, each file's halves combined into
//! one status as [`fe_git::Repo::status`] combines them: whenever it
//! changes the panel emits [`GitPanelEvent::Listed`], and the workbench
//! hands [`GitPanel::statuses`] to the root's project panel.
//!
//! At the top, in a repository, is the sync header: HEAD's branch's
//! upstream and how far apart they are as of the last fetch (`↑2 ↓1`, as
//! the title bar's branch widget shows them), then Pull, Push and Fetch
//! buttons, which run `git.pull`, `git.push` and `git.fetch` (`git_remote`:
//! a pull only fast-forwards, and how each went is a toast). With no
//! upstream, Push reads "Publish Branch", as a push then publishes the
//! branch. The buttons are off while a fetch, pull or push runs in the
//! repository, from any window.
//!
//! Above the list is the commit message box, an [`EditorView`] the
//! workbench gives the panel once it's first drawn (`git_commit`): not a
//! tab, so nothing saves, backs up or remembers it. It has no gutter,
//! soft-wraps at its width and grows from 3 to 10 rows with its text, as VS
//! Code's SCM input does from 1 to 10. While it's empty its placeholder,
//! "Message", shows over it in the UI font. Once it has text, one counter
//! at its lower right, `<n>/72`, counts the caret's row, as VS Code's input
//! validation does: faint, in the error colour once the row is over 72.
//! Below it are an "Amend" checkbox and the "Commit 1 file" button, with the
//! staged count and the key that commits from the box ("Commit" with
//! nothing staged, "Amend" while checked), and its split part "and push",
//! which pushes the branch (`git.push`) once the commit is made. They're
//! disabled while the message is blank and Amend isn't checked, and say
//! "Committing…" while a commit runs. Checking Amend into an empty box
//! fills it with HEAD's message; unchecking it while that's untouched
//! empties it again. `git.commit_box.commit` (a key in the box) commits as
//! the button does. Beside Amend, "Draft from diff" has the workbench ask
//! the chat for a message for the staged changes (`git_commit`): disabled,
//! its tooltip saying why, while nothing is staged, the folder isn't
//! trusted or the chat has no key, disabled while a commit runs, and
//! "Drafting…" while it's asked for. Starting a commit drops a draft.
//!
//! With vim on, the box edits in vim mode, starting in insert mode when
//! it's focused empty. The status bar's command line follows the tabs, so
//! the panel shows the box's own under it, and vim's messages there;
//! the host commands its line and keys leave (`:wq`, `ZZ`, `:q!`) go to the
//! workbench, which runs them in `git_commit`. `cc` in the panel focuses
//! the box, and `ca` does with Amend checked, as fugitive's keys do.
//!
//! Under the user's groups is one group per lane with pending work
//! (docs/designs/agent-lanes.md § Changes), from the window's
//! [`LaneStore::summaries`](crate::lanes::LaneStore::summaries), listed
//! again as the lanes change: its header, `lane 2 · claude-code`, and its
//! `Review` link, which runs `agent.review_lane` for the lane, in the
//! agent's colour (`agent.base`); its rows each a file with undecided
//! hunks, its turns' or its loose proposals', with the lines they add and
//! remove, as its open editor last showed them, and how many hunks are
//! undecided. A lane row has no checkbox and no buttons, and neither the
//! vim keys nor the palette's row commands stage, unstage or discard it, so
//! a lane's pending work can't reach a commit; Enter, `o`, Alt-Enter or a
//! click opens its file. What the user accepted is in their buffers and
//! shows in their own groups as any change does.

use std::{
    cell::Cell,
    collections::HashMap,
    ops::Range,
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
};

use fe_buffer::{HunkStatus, Origin, Version};
use fe_command::{ContextFrame, Invocation, Source, Value};
use fe_editor::lane::LaneId;
use fe_git::{ChangeKind, FileStatus, GitError, Grant, Repo, SplitStatus};
use fe_gpui::{EditorView, commands::RunCommand};
use fe_ui::{
    ActiveTheme as _, Button, Checkbox, FamilySlot, FontFamilies, Icon, IconButton, ROW_HEIGHT,
    TextInput, Tooltip, file_icon_ref,
};
use fe_vim::{CommandLineKind, Mode};
use gpui::{
    AnyElement, App, AppContext as _, Bounds, Context, CursorStyle, DragMoveEvent, ElementId,
    Entity, EventEmitter, FocusHandle, Focusable, Hsla, InteractiveElement as _, IntoElement,
    KeyContext, KeyDownEvent, Modifiers, ParentElement as _, Render, ScrollStrategy, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Task, UniformListScrollHandle,
    WeakEntity, Window, canvas, div, prelude::FluentBuilder as _, px, uniform_list,
};
use kiln::Cx;
use kiln_l10n::{Text, text, tr, verbatim};
use kiln_shell::KeyHints;

use crate::{
    Workbench,
    chat_panel::ChatPanel,
    git::{self, GitState, Sync},
    pane_toolbar,
    picker::{self, PaletteOp},
    pre_commit_checks::PreCommitChecks,
    workbench::git_commands::{GitCommand, git_remote},
};

/// The key context the panel's element sets.
pub(crate) const KEY_CONTEXT: &str = "git_panel";

/// The flag the panel's key context has while vim is on, which the window
/// keys leaving the panel need (`dock.focus_left` and the rest). The commit
/// box, an editor, keeps vim's own keys.
const VIM_FLAG: &str = "vim";

/// What commits from the box, as its button does.
pub(crate) const COMMIT_COMMAND: &str = "git.commit_box.commit";

/// How long a row of a message may be before its counter warns: VS Code's
/// `git.inputValidationLength`.
pub(crate) const LINE_LENGTH: usize = 72;

/// The fewest rows the box shows, room to start a message in.
const BOX_MIN_ROWS: u32 = 3;
/// The most rows the box grows to by itself, where a long message scrolls.
const BOX_ROWS: u32 = 10;
/// The least the file list keeps, however tall the box is made: dragging
/// the box's edge stops short of it, and a panel shorter than the box and
/// this scrolls as a whole.
const LIST_MIN_HEIGHT: f32 = 72.;
/// The grab area of the box's bottom edge, over the border.
const HANDLE_HEIGHT: f32 = 6.;

/// The ems the box's soft wrap leaves free, beyond its margin, so its text
/// stays clear of the counter in its corner: a gap and up to 7 characters.
pub(crate) const HINT_ROOM: f32 = 6.;

/// The key context of the box's command line, so the vim line's keys
/// apply there: Enter submits, Escape cancels.
const LINE_CONTEXT: &str = "vim_line";
/// What Escape runs in the line.
const LINE_CANCEL: &str = "vim_line.cancel";
/// What Enter runs in the line's input.
const LINE_SUBMIT: &str = "text_input.submit";

/// What the panel asks of the workbench.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GitPanelEvent {
    /// Alt-Enter was pressed on a row, or its "Open File" button clicked:
    /// open this file in the active pane.
    OpenFile(PathBuf),
    /// The files listed, or their statuses, changed: see
    /// [`GitPanel::statuses`].
    Listed,
}

/// A group of rows, as VS Code's Source Control groups them, then a
/// lane's, in this order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Group {
    /// Conflicted files, until they're staged.
    Merge,
    /// How the index differs from HEAD.
    Staged,
    /// How the working tree differs from the index, untracked files too.
    Changes,
    /// A lane's files with pending work, which can't be staged.
    Lane(LaneId),
}

impl Group {
    /// Whether its files are staged: what their checkboxes show.
    fn staged(self) -> bool {
        self == Group::Staged
    }
}

/// The command a lane group's Review runs, with the lane's number as
/// `lane`. Card 19 of the agent lanes design registers it; until then it's
/// dispatched to nothing.
pub(crate) const REVIEW_LANE_COMMAND: &str = "agent.review_lane";

/// One of a lane's files with undecided hunks, as its group lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
struct LaneFile {
    /// What a click opens.
    path: PathBuf,
    /// From the root, which the group is sorted by; the path as given
    /// for a file outside it.
    relative: PathBuf,
    /// Lines its undecided hunks add and remove, as its open editor last
    /// showed them.
    added: usize,
    removed: usize,
    /// Its undecided hunks: pending, and stale until rejected.
    pending: usize,
}

/// A lane with pending work, as its group lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
struct LaneGroup {
    id: LaneId,
    name: Arc<str>,
    files: Vec<LaneFile>,
}

/// Where the project root is in its repository, once found.
#[derive(Clone, Debug)]
pub(crate) struct Located {
    workdir: PathBuf,
    /// `workdir` through symlinks and `..`.
    resolved: PathBuf,
    /// The root, relative to `workdir`.
    prefix: PathBuf,
}

/// What the panel says in place of the list, or the list.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Status {
    /// Nothing has landed yet.
    Reading,
    NotARepository,
    /// The root isn't trusted, so git reads nothing in it.
    Untrusted,
    /// The error's message.
    Failed(String),
    Listed,
}

/// One changed file under the root, in one group.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Entry {
    /// What a click opens: the root joined with `relative`.
    path: PathBuf,
    /// From the root, which each group is sorted by.
    relative: PathBuf,
    /// Its status in its group.
    kind: ChangeKind,
    group: Group,
}

/// One file as the project tree shows it: its path from the root and as
/// opened, and its halves combined.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Changed {
    relative: PathBuf,
    path: PathBuf,
    kind: ChangeKind,
}

/// A row of the list: a group's header, a file, by its index in
/// `entries`, or a lane's file, by its index in its group.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Row {
    Header(Group),
    File(usize),
    LaneFile(LaneId, usize),
}

/// What a row's or a header's button, checkbox or link does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Action {
    OpenFile,
    Discard,
    Stage,
    Unstage,
    /// A lane group's Review: runs [`REVIEW_LANE_COMMAND`] for its lane.
    ReviewLane,
}

impl Action {
    /// Its tooltip and accessible name on `target`, a row or a header.
    fn tooltip(self, target: Row) -> SharedString {
        let header = matches!(target, Row::Header(_));
        match (self, header) {
            (Action::OpenFile, _) => tr!("workbench-changes-open-file"),
            (Action::Discard, false) => tr!("workbench-changes-discard"),
            (Action::Discard, true) => tr!("workbench-changes-discard-all"),
            (Action::Stage, false) => tr!("workbench-changes-stage"),
            (Action::Stage, true) if target == Row::Header(Group::Merge) => {
                tr!("workbench-changes-stage-all-merge")
            }
            (Action::Stage, true) => tr!("workbench-changes-stage-all"),
            (Action::Unstage, false) => tr!("workbench-changes-unstage"),
            (Action::Unstage, true) => tr!("workbench-changes-unstage-all"),
            (Action::ReviewLane, _) => tr!("workbench-changes-review-lane"),
        }
    }

    /// Its button's icon: the set has no undo arrow, so discarding is an
    /// arrow back. Staging is a checkbox, not a button.
    fn icon(self) -> Icon {
        match self {
            Action::OpenFile => Icon::File,
            Action::Discard => Icon::ArrowLeft,
            Action::Stage => Icon::Check,
            Action::Unstage => Icon::Minus,
            Action::ReviewLane => Icon::Eye,
        }
    }

    /// What a checkbox of `group`'s does: unstage if its files are
    /// staged, else stage.
    fn toggle(group: Group) -> Action {
        match group.staged() {
            true => Action::Unstage,
            false => Action::Stage,
        }
    }

    /// Its name in its button's ID.
    fn name(self) -> &'static str {
        match self {
            Action::OpenFile => "open",
            Action::Discard => "discard",
            Action::Stage => "stage",
            Action::Unstage => "unstage",
            Action::ReviewLane => "review",
        }
    }
}

/// The buttons a row of `group` has beside its checkbox, in order: "Open
/// File" only for a file that's there, "Discard Changes" only on a Changes
/// row, and none on a lane's, which has no checkbox either.
fn row_actions(group: Group, deleted: bool) -> &'static [Action] {
    match (group, deleted) {
        (Group::Changes, false) => &[Action::OpenFile, Action::Discard],
        (Group::Changes, true) => &[Action::Discard],
        (Group::Merge | Group::Staged, false) => &[Action::OpenFile],
        (Group::Merge | Group::Staged, true) => &[],
        (Group::Lane(_), _) => &[],
    }
}

/// The buttons a header of `group` has beside its checkbox; a lane's has
/// neither, only its Review link.
fn header_actions(group: Group) -> &'static [Action] {
    match group {
        Group::Changes => &[Action::Discard],
        Group::Merge | Group::Staged | Group::Lane(_) => &[],
    }
}

/// What a run found: where the root is in its repository and the
/// repository's status, its halves apart, or no repository.
pub(crate) type Found = Result<Option<(Located, Vec<SplitStatus>)>, GitError>;

/// `status`'s halves combined as [`fe_git::Repo::status`] combines them: a
/// conflict, else an addition (none if the file's gone from disk again), a
/// deletion, a modification, or an untracked file.
pub(crate) fn combined(status: &SplitStatus) -> Option<ChangeKind> {
    use ChangeKind::*;
    let has = |kind| status.staged == Some(kind) || status.unstaged == Some(kind);
    if has(Conflicted) {
        Some(Conflicted)
    } else if has(Added) {
        (status.unstaged != Some(Deleted)).then_some(Added)
    } else if has(Deleted) {
        Some(Deleted)
    } else if has(Modified) {
        Some(Modified)
    } else {
        status.unstaged.filter(|kind| *kind == Untracked)
    }
}

/// The commit message box and what goes with it.
struct CommitBox {
    editor: Entity<EditorView>,
    amend: bool,
    /// What the box held before checking Amend filled it, and what it was
    /// filled with: put back on unchecking if the text is still that.
    filled: Option<(String, String)>,
    /// HEAD-message reads started, the last the only one that may fill.
    fills: u64,
    /// The message being committed, and the box's version it was taken
    /// at, while a commit runs.
    committing: Option<(String, Version)>,
    /// The box's version when a commit was refused for an empty message,
    /// until it's edited.
    refused_at: Option<Version>,
    /// An explicit open (`git.commit`, `cc`) is to put the box in its
    /// opening mode once it's drawn.
    open_pending: bool,
    /// The next focus is the box's own command line handing it back, which
    /// leaves its mode be.
    line_refocus: bool,
    /// The box's vim command line's input, once made.
    line: Option<Entity<TextInput>>,
    /// The workbench's Draft from diff, while it's under way, with what
    /// drops it on the workbench's events.
    drafting: Option<(Task<()>, Vec<Subscription>)>,
    /// The open line's prefix (`:`, `/`, `?`), while it's open.
    line_open: Option<char>,
    _subscriptions: Vec<Subscription>,
}

/// Draft from diff's button as drawn: its label, whether it's enabled, and
/// the tooltip saying why it isn't.
#[cfg(test)]
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct DrawnDraft {
    pub(crate) label: SharedString,
    pub(crate) enabled: bool,
    pub(crate) reason: Option<SharedString>,
}

/// What the workbench commits: the box's message, in the repository
/// containing `root`, then pushing the branch if `push`.
pub(crate) struct CommitRequest {
    pub(crate) root: PathBuf,
    pub(crate) message: String,
    pub(crate) amend: bool,
    pub(crate) push: bool,
    /// The box's version the message was taken at.
    pub(crate) version: Version,
}

/// The box's counter: how many characters the caret's row has, and whether
/// that's over [`LINE_LENGTH`]. None while the box is empty.
fn counter(editor: &EditorView) -> Option<(usize, bool)> {
    let model = editor.model();
    let text = model.text();
    if text.is_empty() {
        return None;
    }
    let row = text.offset_to_point(pane_toolbar::caret(editor)).row;
    let start = text.row_start(row);
    let end = start + text.row_len(row) as usize;
    let chars = text.offset_to_char(end) - text.offset_to_char(start);
    Some((chars, chars > LINE_LENGTH))
}

/// The panel element's key context: [`KEY_CONTEXT`], with the `vim` flag
/// while vim is on.
fn key_context(cx: &App) -> KeyContext {
    let mut context = KeyContext::default();
    context.add(KEY_CONTEXT);
    if fe_gpui::vim_enabled(cx) {
        context.add(VIM_FLAG);
    }
    context
}

/// The kind of command line `editor`'s vim has open, if any.
fn open_line(editor: &EditorView) -> Option<CommandLineKind> {
    match editor.vim_state()?.mode() {
        Mode::CmdLine(kind) => Some(kind),
        _ => None,
    }
}

/// `editor`'s text.
fn box_text(editor: &EditorView) -> String {
    editor.model().text().to_string()
}

/// Replaces `editor`'s text with `text`, as an undo step of its own.
pub(crate) fn set_box_text(editor: &Entity<EditorView>, text: &str, cx: &mut App) {
    editor.update(cx, |view, cx| {
        let len = view.model().text().len();
        let mut buffer = view.model_mut().buffer_mut();
        buffer.with_transaction_aside(|buffer| buffer.edit([(0..len, text)], Origin::User));
        drop(buffer);
        cx.notify();
    });
}

pub struct GitPanel {
    root: Option<PathBuf>,
    /// What reads the status.
    git: WeakEntity<GitState>,
    /// The root's grant, as the git state last gave it, which the
    /// pre-commit checks' read of what's staged runs git under.
    grant: Option<Grant>,
    /// Where the root is in its repository, once found.
    located: Option<Located>,
    status: Status,
    /// The statuses `entries` were listed from, to list again once the
    /// root is located.
    listed: Vec<SplitStatus>,
    /// The Merge group's files, then the Staged group's, then the Changes
    /// group's.
    entries: Vec<Entry>,
    /// How many of `entries` are conflicted.
    merge: usize,
    /// How many of `entries` are staged.
    staged: usize,
    /// Each listed file as the project tree shows it, sorted by path.
    files: Vec<Changed>,
    /// Each lane with pending work, in order of number, below `entries`.
    lanes: Vec<LaneGroup>,
    /// Lines each lane's undecided hunks add and remove in each file, as
    /// last read from its open editor: a file closed keeps them.
    lane_lines: HashMap<(LaneId, PathBuf), (usize, usize)>,
    /// Lists the lanes again as they change, once the panel's drawn.
    lanes_followed: Option<Subscription>,
    /// The selected file's index in `entries`, or past them in the lanes'
    /// files, in order ([`GitPanel::lane_file`]).
    selected: Option<usize>,
    /// Whether a run has started or been asked for: the first is when the
    /// project tree opens, or when the panel's first drawn if that's
    /// sooner or files changed before.
    read: bool,
    /// The last run started's, or list given's, sequence number.
    started: u64,
    /// The sequence number of the list shown.
    shown: u64,
    /// The sequence number of the run started and not landed, if any.
    running: Option<u64>,
    scroll: UniformListScrollHandle,
    focus: FocusHandle,
    /// The commit message box, once the workbench has given it.
    commit: Option<CommitBox>,
    /// Whether the workbench has been asked for the box.
    box_asked: bool,
    /// With vim on, `c` was pressed: `c` or `a` follows.
    pending_c: bool,
    /// With vim on, `g` was pressed: `g` follows for the first row, and any
    /// other key drops it, as vim drops an unknown `g` sequence.
    pending_g: bool,
    /// Drops `pending_g` when focus leaves the panel, once it's drawn.
    focus_out: Option<Subscription>,
    /// What the sync header shows; none outside a repository or before the
    /// first status is read.
    sync: Option<Sync>,
    /// Draws the sync header's buttons again as a fetch, pull or push
    /// starts or ends anywhere, once the panel's drawn.
    remote_watch: Option<Subscription>,
    /// The rows the box was dragged to, if it was; this window's, and not
    /// kept past it.
    box_height: Option<u32>,
    /// Where the box's resize handle has focus, for the arrow keys.
    handle_focus: FocusHandle,
    /// Where the panel's parts were last drawn, which a drag of the box's
    /// edge measures against.
    layout: Rc<PanelLayout>,
    /// The pre-commit checks above the message box.
    pub(crate) pre_commit: PreCommitChecks,
    #[cfg(test)]
    test: std::rc::Rc<std::cell::RefCell<TestHooks>>,
    /// The placeholder last drawn over the box, and the family it was set
    /// in.
    #[cfg(test)]
    drawn_placeholder: std::cell::RefCell<Option<(SharedString, SharedString)>>,
    /// The counter last drawn in the box's corner, its colour and family.
    #[cfg(test)]
    drawn_counter: std::cell::RefCell<Option<(SharedString, Hsla, SharedString)>>,
    /// Draft from diff's button as last drawn.
    #[cfg(test)]
    drawn_draft: std::cell::RefCell<Option<DrawnDraft>>,
    /// The lane headers' titles and Review links the last frames drew, with
    /// their colours.
    #[cfg(test)]
    drawn_lane_text: std::cell::RefCell<Vec<(SharedString, Hsla)>>,
}

impl GitPanel {
    /// A panel for the repository containing `root`, if any. Nothing runs
    /// until it's drawn or refreshed, and nothing is read until the
    /// workbench connects its git state.
    pub fn new(root: Option<PathBuf>, cx: &mut App) -> Self {
        let status = match root {
            Some(_) => Status::Reading,
            None => Status::NotARepository,
        };
        Self {
            pre_commit: PreCommitChecks::new(root.clone()),
            grant: None,
            root,
            git: WeakEntity::new_invalid(),
            located: None,
            status,
            listed: Vec::new(),
            entries: Vec::new(),
            merge: 0,
            staged: 0,
            files: Vec::new(),
            lanes: Vec::new(),
            lane_lines: HashMap::new(),
            lanes_followed: None,
            selected: None,
            read: false,
            started: 0,
            shown: 0,
            running: None,
            scroll: UniformListScrollHandle::new(),
            focus: cx.focus_handle(),
            commit: None,
            box_asked: false,
            pending_c: false,
            pending_g: false,
            focus_out: None,
            sync: None,
            remote_watch: None,
            box_height: None,
            handle_focus: cx.focus_handle(),
            layout: Default::default(),
            #[cfg(test)]
            test: Default::default(),
            #[cfg(test)]
            drawn_placeholder: Default::default(),
            #[cfg(test)]
            drawn_counter: Default::default(),
            #[cfg(test)]
            drawn_draft: Default::default(),
            #[cfg(test)]
            drawn_lane_text: Default::default(),
        }
    }

    /// Reads through `git` from now on.
    pub(crate) fn connect(&mut self, git: WeakEntity<GitState>) {
        self.git = git;
    }

    /// Reads the status again, in the background: now if none is running,
    /// else once more after it lands. With no folder open there's nothing
    /// to read.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        if self.root.is_none() {
            return;
        }
        self.read = true;
        if let Some(git) = self.git.upgrade() {
            git.update(cx, GitState::refresh);
        }
    }

    /// Shows `sync` in the header; none hides it.
    pub(crate) fn set_sync(&mut self, sync: Option<Sync>, cx: &mut Context<Self>) {
        if sync != self.sync {
            self.sync = sync;
            cx.notify();
        }
    }

    /// Whether a fetch, pull or push is running in the repository.
    fn remote_busy(&self, cx: &App) -> bool {
        let repository = self
            .sync
            .as_ref()
            .and_then(|sync| sync.repository.as_deref());
        repository.is_some_and(|repository| git_remote::is_busy(repository, cx))
    }

    /// The sync header: the upstream and the counts, then Pull, Push (or
    /// Publish Branch) and Fetch. None outside a repository.
    fn render_sync(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.git_off() {
            return None;
        }
        let sync = self.sync.as_ref()?;
        let ui = fe_ui::ui_theme(cx);
        let busy = self.remote_busy(cx);
        let workbench = (self.git.upgrade()).map(|git| git.read(cx).workbench());
        let upstream = (sync.upstream.as_ref()).map(|upstream| upstream.name.clone());
        let counts = git::sync_counts(sync.upstream.as_ref());
        let buttons = sync_buttons(sync)
            .into_iter()
            .map(|(id, icon, name, command)| {
                let workbench = workbench.clone();
                let button = IconButton::new(id, icon, name, &ui)
                    .disabled(busy)
                    .on_click(move |_, window, cx| {
                        cx.stop_propagation();
                        let Some(workbench) = workbench.clone() else {
                            return;
                        };
                        (workbench.update(cx, |workbench, cx| {
                            workbench.run_git_command(command, window, cx)
                        }))
                        .ok();
                    });
                match pane_toolbar::shortcut(command.id(), cx) {
                    Some(key) => button.shortcut(key),
                    None => button,
                }
            });
        let element = div()
            .debug_selector(|| "changes-sync".into())
            .flex_none()
            .flex()
            .items_center()
            .gap_1()
            .pl_3()
            .pr_1()
            .py_1()
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .gap_1()
                    .items_center()
                    .text_color(ui.muted_text)
                    .children(upstream.map(|upstream| div().min_w_0().truncate().child(upstream)))
                    .children(counts.map(|counts| {
                        div()
                            .flex_none()
                            .debug_selector(|| "changes-sync-counts".into())
                            .text_color(ui.text)
                            .child(counts)
                    })),
            )
            .child(div().flex_none().flex().items_center().children(buttons));
        Some(element.into_any_element())
    }

    /// A run starts: its sequence number.
    pub(crate) fn begin(&mut self) -> u64 {
        self.read = true;
        self.started += 1;
        self.running = Some(self.started);
        self.started
    }

    /// Shows run `seq`'s result unless something newer has shown. Where
    /// it found the root is kept even so, and the newer list listed again
    /// where the root is in it.
    pub(crate) fn landed(&mut self, seq: u64, found: Found, cx: &mut Context<Self>) {
        self.follow_lanes(cx);
        self.running.take_if(|running| *running == seq);
        if seq <= self.shown {
            if let Ok(Some((located, _))) = found
                && self.located.is_none()
            {
                self.located = Some(located);
                if self.status == Status::Listed {
                    let listed = std::mem::take(&mut self.listed);
                    self.show(self.shown, listed, cx);
                    cx.notify();
                }
            }
            return;
        }
        match found {
            Ok(Some((located, statuses))) => {
                self.located = Some(located);
                self.show(seq, statuses, cx);
            }
            Ok(None) => {
                self.located = None;
                self.shown = seq;
                self.status = Status::NotARepository;
                self.clear(cx);
            }
            Err(error) => {
                self.shown = seq;
                self.status = Status::Failed(error.to_string());
                self.clear(cx);
            }
        }
        cx.notify();
    }

    /// Lists nothing, saying so if something was listed.
    fn clear(&mut self, cx: &mut Context<Self>) {
        self.listed.clear();
        self.selected = None;
        self.merge = 0;
        self.staged = 0;
        self.files.clear();
        if !self.entries.is_empty() {
            self.entries.clear();
            cx.emit(GitPanelEvent::Listed);
        }
        self.follow_staged(cx);
    }

    /// Hands the pre-commit checks the staged set as now listed: every
    /// file staged in the repository, with how.
    fn follow_staged(&mut self, cx: &mut Context<Self>) {
        let staged = (self.listed.iter())
            .filter_map(|status| Some((status.path.clone(), status.staged?)))
            .collect();
        self.pre_commit
            .staged(staged, self.git.clone(), self.grant.clone(), cx);
    }

    /// Replaces the list with `statuses`, the repository's, each a change
    /// not staged, as of now: a run in flight lands unshown, though the
    /// repository it finds is kept. Before the root is located, those of
    /// `statuses` under it as spelled are listed; the rest are once it is.
    pub fn set_statuses(&mut self, statuses: Vec<FileStatus>, cx: &mut Context<Self>) {
        let statuses = (statuses.into_iter())
            .map(|status| SplitStatus {
                path: status.path,
                staged: None,
                unstaged: Some(status.kind),
            })
            .collect();
        self.started += 1;
        self.show(self.started, statuses, cx);
        cx.notify();
    }

    /// Each listed file's path from the root, and its status, sorted by
    /// path.
    pub(crate) fn statuses(&self) -> impl Iterator<Item = (&Path, ChangeKind)> {
        (self.files.iter()).map(|file| (file.relative.as_path(), file.kind))
    }

    /// Each listed file's path as opened, and its status.
    pub(crate) fn changed_paths(&self) -> impl Iterator<Item = (&Path, ChangeKind)> {
        (self.files.iter()).map(|file| (file.path.as_path(), file.kind))
    }

    /// Lists those of `statuses` under the root in their groups, each
    /// sorted by path from it, and says so if that changed what's listed.
    /// The selected file stays selected if it's still in its group; else
    /// the row now where it was in its group is, as after staging it; else
    /// the file in its other group.
    fn show(&mut self, seq: u64, statuses: Vec<SplitStatus>, cx: &mut Context<Self>) {
        let selected = (self.selected).and_then(|ix| {
            let entry = self.entries.get(ix)?;
            let start = self.group_range(entry.group).start;
            Some((entry.path.clone(), entry.group, ix - start))
        });
        let lane_selected = self.selected_lane_file();
        self.shown = seq;
        let Some(root) = &self.root else {
            return;
        };
        self.status = Status::Listed;
        let located = self.located.as_ref();
        let (mut merge, mut staged, mut changes, mut files) =
            (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        for status in &statuses {
            let Some(relative) = relative_to(root, located, &status.path) else {
                continue;
            };
            let path = root.join(&relative);
            let entry = |kind, group| Entry {
                path: path.clone(),
                relative: relative.clone(),
                kind,
                group,
            };
            let combined = combined(status);
            match combined {
                Some(ChangeKind::Conflicted) => {
                    merge.push(entry(ChangeKind::Conflicted, Group::Merge))
                }
                _ => {
                    staged.extend(status.staged.map(|kind| entry(kind, Group::Staged)));
                    changes.extend(status.unstaged.map(|kind| entry(kind, Group::Changes)));
                }
            }
            if let Some(kind) = combined {
                files.push(Changed {
                    relative,
                    path,
                    kind,
                });
            }
        }
        merge.sort_by(|a, b| a.relative.cmp(&b.relative));
        staged.sort_by(|a, b| a.relative.cmp(&b.relative));
        changes.sort_by(|a, b| a.relative.cmp(&b.relative));
        files.sort_by(|a, b| a.relative.cmp(&b.relative));
        let changed = merge.len() + staged.len() + changes.len() != self.entries.len()
            || (merge.iter().chain(&staged).chain(&changes)).ne(&self.entries)
            || files != self.files;
        self.merge = merge.len();
        self.staged = staged.len();
        self.entries = (merge.into_iter().chain(staged).chain(changes)).collect();
        self.selected = selected.and_then(|(path, group, at)| {
            let range = self.group_range(group);
            let same = |entry: &Entry| entry.path == path;
            (self.entries[range.clone()].iter().position(same))
                .map(|ix| range.start + ix)
                .or_else(|| (!range.is_empty()).then(|| (range.start + at).min(range.end - 1)))
                .or_else(|| self.entries.iter().position(same))
        });
        if let Some(was) = lane_selected {
            self.selected = self.reselect_lane(was);
        }
        self.files = files;
        self.listed = statuses;
        if changed {
            cx.emit(GitPanelEvent::Listed);
        }
        self.follow_staged(cx);
    }

    /// Lists `lanes`, each with pending work, below the user's groups,
    /// keeping a lane file selected if it's still listed, else the one now
    /// at its place in its group.
    fn set_lanes(&mut self, lanes: Vec<LaneGroup>, cx: &mut Context<Self>) {
        if lanes == self.lanes {
            return;
        }
        let was = self.selected_lane_file();
        self.lanes = lanes;
        if let Some(was) = was {
            self.selected = self.reselect_lane(was);
        }
        cx.notify();
    }

    /// Starts following the window's lanes, once nothing's being updated,
    /// unless it has: on the first status landing, which the project
    /// opening reads, or the first draw, whichever is sooner, so each
    /// file's lines are read while its editor is open, the panel shown or
    /// not.
    fn follow_lanes(&mut self, cx: &mut Context<Self>) {
        if self.lanes_followed.is_some() {
            return;
        }
        let panel = cx.weak_entity();
        cx.defer(move |cx| {
            (panel.update(cx, |panel, cx| {
                if panel.lanes_followed.is_none() {
                    panel.list_lanes(cx);
                }
            }))
            .ok();
        });
    }

    /// Lists the window's lanes with pending work from its lane store,
    /// each file's lines from the open editors' proposals and, for a new
    /// file of the turn the AI Changes panel shows, its text, and follows
    /// the store from then on. Nothing without a workbench.
    fn list_lanes(&mut self, cx: &mut Context<Self>) {
        let Some(workbench) = self.workbench(cx) else {
            return;
        };
        let store = workbench.read(cx).lanes.clone();
        if self.lanes_followed.is_none() {
            self.lanes_followed = Some(cx.observe(&store, |panel, _, cx| panel.list_lanes(cx)));
        }
        let editors = workbench.read(cx).open_editors(cx);
        let read = lane_lines(store.read(cx), &editors, cx);
        self.lane_lines.extend(read);
        // A pending new file has no proposal: all its text is added.
        if let Some(shown) = workbench.read(cx).ai_changes.as_ref()
            && let Some(id) = shown.lane
        {
            let summaries = store.read(cx).summaries();
            let files = (summaries.iter())
                .filter(|summary| summary.id == id)
                .flat_map(|summary| &summary.files);
            for (path, counts) in files {
                if let Some(text) = shown.changeset.new_file_text(path)
                    && counts.pending > 0
                {
                    let lines = (text.lines().count(), 0);
                    self.lane_lines.insert((id, path.clone()), lines);
                }
            }
        }
        let root = self.root.clone();
        let located = self.located.as_ref();
        let lanes: Vec<LaneGroup> = (store.read(cx).summaries().into_iter())
            .filter_map(|summary| {
                let mut files: Vec<LaneFile> = (summary.files.into_iter())
                    .filter(|(_, counts)| counts.pending + counts.stale > 0)
                    .map(|(path, counts)| {
                        let relative = (root.as_deref())
                            .and_then(|root| relative_to(root, located, &path))
                            .unwrap_or_else(|| path.clone());
                        let lines = self.lane_lines.get(&(summary.id, path.clone()));
                        let (added, removed) = lines.copied().unwrap_or_default();
                        LaneFile {
                            path,
                            relative,
                            added,
                            removed,
                            pending: counts.pending + counts.stale,
                        }
                    })
                    .collect();
                files.sort_by(|a, b| a.relative.cmp(&b.relative));
                (!files.is_empty()).then_some(LaneGroup {
                    id: summary.id,
                    name: summary.name,
                    files,
                })
            })
            .collect();
        // Only the files listed keep their lines.
        let listed: std::collections::HashSet<(LaneId, &Path)> = (lanes.iter())
            .flat_map(|lane| (lane.files.iter()).map(|file| (lane.id, file.path.as_path())))
            .collect();
        (self.lane_lines).retain(|(id, path), _| listed.contains(&(*id, path.as_path())));
        self.set_lanes(lanes, cx);
    }

    /// How many files are listed: `entries`, then the lanes'.
    fn file_count(&self) -> usize {
        self.entries.len()
            + (self.lanes.iter())
                .map(|lane| lane.files.len())
                .sum::<usize>()
    }

    /// File `ix`, past `entries`, as a lane's: its lane and its index in
    /// its group.
    fn lane_file(&self, ix: usize) -> Option<(LaneId, usize)> {
        let mut at = ix.checked_sub(self.entries.len())?;
        for lane in &self.lanes {
            if at < lane.files.len() {
                return Some((lane.id, at));
            }
            at -= lane.files.len();
        }
        None
    }

    /// Lane `id`'s file `at` in its group.
    fn lane_file_entry(&self, id: LaneId, at: usize) -> Option<&LaneFile> {
        let lane = self.lanes.iter().find(|lane| lane.id == id)?;
        lane.files.get(at)
    }

    /// The selected file, if it's a lane's: its lane, its path and its
    /// index in its group.
    fn selected_lane_file(&self) -> Option<(LaneId, PathBuf, usize)> {
        let (id, at) = self.lane_file(self.selected?)?;
        Some((id, self.lane_file_entry(id, at)?.path.clone(), at))
    }

    /// The file to select in place of `was`, a lane's: the same lane's
    /// file at the same path, else the one now at its place in its group,
    /// else none.
    fn reselect_lane(&self, (id, path, at): (LaneId, PathBuf, usize)) -> Option<usize> {
        let range = self.group_range(Group::Lane(id));
        let lane = self.lanes.iter().find(|lane| lane.id == id)?;
        let same = lane.files.iter().position(|file| file.path == path);
        let at = same.unwrap_or(at.min(lane.files.len().checked_sub(1)?));
        Some(range.start + at)
    }

    /// The group file `ix` is in.
    fn group_of(&self, ix: usize) -> Group {
        match (self.entries.get(ix), self.lane_file(ix)) {
            (Some(entry), _) => entry.group,
            (None, Some((id, _))) => Group::Lane(id),
            (None, None) => Group::Changes,
        }
    }

    /// The indices of `group`'s files: in `entries`, or past them for a
    /// lane's.
    fn group_range(&self, group: Group) -> Range<usize> {
        match group {
            Group::Merge => 0..self.merge,
            Group::Staged => self.merge..self.merge + self.staged,
            Group::Changes => self.merge + self.staged..self.entries.len(),
            Group::Lane(id) => {
                let mut start = self.entries.len();
                for lane in &self.lanes {
                    if lane.id == id {
                        return start..start + lane.files.len();
                    }
                    start += lane.files.len();
                }
                start..start
            }
        }
    }

    /// The groups with a header, in order: Changes whenever the user has
    /// changes, the others only with rows, then each lane's.
    fn headed(&self) -> impl Iterator<Item = Group> + use<> {
        let (merge, staged) = (self.merge > 0, self.staged > 0);
        let any = !self.entries.is_empty();
        let lanes: Vec<Group> = (self.lanes.iter())
            .map(|lane| Group::Lane(lane.id))
            .collect();
        [
            (Group::Merge, merge),
            (Group::Staged, staged),
            (Group::Changes, any),
        ]
        .into_iter()
        .filter_map(|(group, shown)| shown.then_some(group))
        .chain(lanes)
    }

    /// How many rows the list has: each file's and each group's header,
    /// Staged Changes only if it has any, none if nothing's listed.
    fn row_count(&self) -> usize {
        self.file_count() + self.headed().count()
    }

    /// The list's row `at`.
    fn row(&self, at: usize) -> Option<Row> {
        if at >= self.row_count() {
            return None;
        }
        let mut at = at;
        for group in self.headed() {
            if at == 0 {
                return Some(Row::Header(group));
            }
            let range = self.group_range(group);
            if at <= range.len() {
                return Some(match group {
                    Group::Lane(id) => Row::LaneFile(id, at - 1),
                    _ => Row::File(range.start + at - 1),
                });
            }
            at -= range.len() + 1;
        }
        None
    }

    /// The list's row of file `ix`.
    fn row_of(&self, ix: usize) -> usize {
        let group = self.group_of(ix);
        ix + self.headed().take_while(|g| *g <= group).count()
    }

    /// Group `group`'s header's title: a lane's is its number and name.
    fn title(&self, group: Group) -> SharedString {
        match group {
            Group::Merge => tr!("workbench-changes-group-merge"),
            Group::Staged => tr!("workbench-changes-group-staged"),
            Group::Changes => tr!("workbench-changes-group-changes"),
            Group::Lane(id) => {
                let name = (self.lanes.iter())
                    .find(|lane| lane.id == id)
                    .map_or_else(String::new, |lane| lane.name.to_string());
                tr!("workbench-changes-group-lane", lane = id.get(), name = name)
            }
        }
    }

    fn selected_entry(&self) -> Option<&Entry> {
        self.entries.get(self.selected?)
    }

    /// If the panel has focus, its selected file, if any: what
    /// `git.stage_file`, `git.unstage_file` and `git.discard_file` act on
    /// then. `None` if it hasn't focus.
    pub(crate) fn focused_selection(&self, window: &Window, cx: &App) -> Option<Option<PathBuf>> {
        let focused = self.focus.contains_focused(window, cx) && !self.box_focused(window, cx);
        focused.then(|| self.selected_entry().map(|entry| entry.path.clone()))
    }

    /// Whether the commit box, or its command line, has focus.
    fn box_focused(&self, window: &Window, cx: &App) -> bool {
        self.commit.as_ref().is_some_and(|commit| {
            commit.editor.focus_handle(cx).contains_focused(window, cx)
                || (commit.line.as_ref())
                    .is_some_and(|line| line.focus_handle(cx).contains_focused(window, cx))
        })
    }

    /// What shows in place of the list, if anything.
    fn message(&self) -> Option<String> {
        Some(match &self.status {
            Status::Reading => return None,
            Status::NotARepository => tr!("workbench-changes-not-a-repository").into(),
            Status::Untrusted => tr!("workbench-changes-untrusted").into(),
            Status::Failed(message) => message.clone(),
            Status::Listed if self.entries.is_empty() && self.lanes.is_empty() => {
                tr!("workbench-changes-none").into()
            }
            Status::Listed => return None,
        })
    }

    fn select(&mut self, ix: usize, cx: &mut Context<Self>) {
        self.selected = Some(ix);
        self.scroll
            .scroll_to_item(self.row_of(ix), ScrollStrategy::Nearest);
        cx.notify();
    }

    /// The workbench the git state gives bases to, which runs what the
    /// rows ask.
    fn workbench(&self, cx: &App) -> Option<Entity<Workbench>> {
        self.git.upgrade()?.read(cx).workbench().upgrade()
    }

    /// Selects file `ix` and opens its diff: a staged file's HEAD ↔ Index,
    /// a changed one's Index ↔ Working Tree.
    fn open_diff(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        // A lane's file has no git diff of its pending work: it opens.
        if self.lane_file(ix).is_some() {
            return self.open_file(ix, cx);
        }
        let Some(entry) = self.entries.get(ix) else {
            return;
        };
        // Whether it's on disk is looked at as it opens: a staged deletion
        // may have left it there.
        let (path, staged) = (entry.path.clone(), entry.group == Group::Staged);
        if entry.group == Group::Merge {
            return self.open_file(ix, cx);
        }
        self.select(ix, cx);
        if let Some(workbench) = self.workbench(cx) {
            workbench.update(cx, |workbench, cx| {
                workbench.open_change_diff(path, staged, window, cx)
            });
        }
    }

    /// Selects file `ix` and opens it, unless it's deleted.
    fn open_file(&mut self, ix: usize, cx: &mut Context<Self>) {
        let lane = (self.lane_file(ix)).and_then(|(id, at)| self.lane_file_entry(id, at));
        let open = match (self.entries.get(ix), lane) {
            (Some(entry), _) => (entry.kind != ChangeKind::Deleted).then(|| entry.path.clone()),
            (None, Some(file)) => Some(file.path.clone()),
            (None, None) => return,
        };
        self.select(ix, cx);
        if let Some(path) = open {
            cx.emit(GitPanelEvent::OpenFile(path));
        }
    }

    /// Stages `paths`, or with `stage` false unstages them, through the
    /// workbench.
    fn stage(&mut self, paths: Vec<PathBuf>, stage: bool, cx: &mut Context<Self>) {
        if paths.is_empty() {
            return;
        }
        if let Some(workbench) = self.workbench(cx) {
            workbench.update(cx, |workbench, cx| workbench.stage_files(paths, stage, cx));
        }
    }

    /// Stages the conflicted `paths`, through the workbench, which asks
    /// first about those still holding conflict markers.
    fn stage_merge(&mut self, paths: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        if paths.is_empty() {
            return;
        }
        if let Some(workbench) = self.workbench(cx) {
            workbench.update(cx, |workbench, cx| {
                workbench.stage_merge_files(paths, window, cx)
            });
        }
    }

    /// Discards the changes to `paths`, through the workbench, which asks
    /// first.
    fn discard(&mut self, paths: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        if paths.is_empty() {
            return;
        }
        if let Some(workbench) = self.workbench(cx) {
            workbench.update(cx, |workbench, cx| {
                workbench.discard_files(paths, window, cx)
            });
        }
    }

    /// Runs `action` on file `ix`. A lane's file opens or has its lane
    /// reviewed, and nothing else: its pending work can't be staged or
    /// discarded.
    fn act(&mut self, ix: usize, action: Action, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((id, _)) = self.lane_file(ix) {
            return match action {
                Action::OpenFile => self.open_file(ix, cx),
                Action::ReviewLane => self.review_lane(id, window, cx),
                Action::Discard | Action::Stage | Action::Unstage => {}
            };
        }
        let Some(entry) = self.entries.get(ix) else {
            return;
        };
        let path = entry.path.clone();
        let merge = entry.group == Group::Merge;
        match action {
            Action::OpenFile => self.open_file(ix, cx),
            Action::ReviewLane => {}
            Action::Discard if merge => {}
            Action::Unstage if merge => {}
            Action::Discard => self.discard(vec![path], window, cx),
            Action::Stage if merge => self.stage_merge(vec![path], window, cx),
            Action::Stage => self.stage(vec![path], true, cx),
            Action::Unstage => self.stage(vec![path], false, cx),
        }
    }

    /// Runs `action` on every file of `group`.
    fn act_on_all(
        &mut self,
        group: Group,
        action: Action,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Group::Lane(id) = group {
            if action == Action::ReviewLane {
                self.review_lane(id, window, cx);
            }
            return;
        }
        let paths: Vec<PathBuf> = (self.entries[self.group_range(group)].iter())
            .map(|entry| entry.path.clone())
            .collect();
        match action {
            Action::OpenFile | Action::ReviewLane => {}
            Action::Discard | Action::Unstage if group == Group::Merge => {}
            Action::Discard => self.discard(paths, window, cx),
            Action::Stage if group == Group::Merge => self.stage_merge(paths, window, cx),
            Action::Stage => self.stage(paths, true, cx),
            Action::Unstage => self.stage(paths, false, cx),
        }
    }

    /// Up and down move the selection, the first press selecting the first
    /// row; Enter opens the selected row's diff, and Alt-Enter its file.
    /// With vim on, so do fugitive's keys: see the module docs. Keys typed
    /// in the commit box are the box's.
    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.box_focused(window, cx) {
            self.pending_g = false;
            return;
        }
        let keystroke = &event.keystroke;
        // Any key but a `g` drops the pending one, whatever vim or
        // modifiers say.
        let after_g = std::mem::take(&mut self.pending_g);
        if fe_gpui::vim_enabled(cx) && !keystroke.modifiers.modified() {
            let key = keystroke.key.as_str();
            if key == "g" {
                self.pending_c = false;
                if !after_g {
                    self.pending_g = true;
                } else if self.file_count() > 0 {
                    self.select(0, cx);
                }
                cx.stop_propagation();
                return;
            }
            if std::mem::take(&mut self.pending_c) && matches!(key, "c" | "a") {
                self.ask_to_focus_box(key == "a", window, cx);
                cx.stop_propagation();
                return;
            }
            if key == "c" {
                self.pending_c = true;
                cx.stop_propagation();
                return;
            }
        }
        if keystroke.key == "enter" && keystroke.modifiers == Modifiers::alt() {
            if let Some(ix) = self.selected {
                self.open_file(ix, cx);
                cx.stop_propagation();
            }
            return;
        }
        if self.file_count() == 0 {
            return;
        }
        let vim = fe_gpui::vim_enabled(cx);
        let key = match (keystroke.modifiers, keystroke.key.as_str()) {
            (modifiers, key) if !modifiers.modified() => key,
            (modifiers, "x") if vim && modifiers == Modifiers::shift() => "X",
            (modifiers, "g") if vim && modifiers == Modifiers::shift() => "G",
            _ => return,
        };
        let last = self.file_count() - 1;
        match key {
            "up" => {
                let ix = self.selected.map_or(0, |ix| ix.saturating_sub(1));
                self.select(ix, cx);
            }
            "down" => {
                let ix = self.selected.map_or(0, |ix| (ix + 1).min(last));
                self.select(ix, cx);
            }
            "enter" => match self.selected {
                Some(ix) => self.open_diff(ix, window, cx),
                None => return,
            },
            "k" if vim => {
                let ix = self.selected.map_or(0, |ix| ix.saturating_sub(1));
                self.select(ix, cx);
            }
            "j" if vim => {
                let ix = self.selected.map_or(0, |ix| (ix + 1).min(last));
                self.select(ix, cx);
            }
            "G" => self.select(last, cx),
            "o" | "s" | "u" | "-" | "X" if vim => {
                let Some(ix) = self.selected else {
                    return;
                };
                // On a lane's file only `o` does anything (`act`).
                let staged = self.group_of(ix) == Group::Staged;
                match key {
                    "o" => self.open_diff(ix, window, cx),
                    "s" => self.act(ix, Action::Stage, window, cx),
                    "u" => self.act(ix, Action::Unstage, window, cx),
                    "-" if staged => self.act(ix, Action::Unstage, window, cx),
                    "-" => self.act(ix, Action::Stage, window, cx),
                    _ => self.act(ix, Action::Discard, window, cx),
                }
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    /// Runs `action` on the selected row's file, as its button, its
    /// checkbox or vim's key does; nothing with no row selected or the
    /// commit box focused.
    fn act_on_selected(&mut self, action: Action, window: &mut Window, cx: &mut Context<Self>) {
        if self.box_focused(window, cx) {
            return;
        }
        if let Some(ix) = self.selected {
            self.act(ix, action, window, cx);
        }
    }

    /// The ID of a button for `action` on row `at` of the list shown.
    fn button_id(&self, at: usize, action: Action) -> String {
        format!("change-{}-{}-{at}", self.shown, action.name())
    }

    /// The ID of row `at`'s checkbox in the list shown.
    fn checkbox_id(&self, at: usize) -> String {
        format!("change-{}-check-{at}", self.shown)
    }

    /// `actions`' buttons on row `at`: on file `ix`'s, or on a header's.
    fn buttons(
        &self,
        at: usize,
        target: Row,
        actions: &[Action],
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let ui = fe_ui::ui_theme(cx);
        let panel = cx.weak_entity();
        div()
            .flex_none()
            .flex()
            .items_center()
            .children(actions.iter().map(|&action| {
                let panel = panel.clone();
                let tooltip = action.tooltip(target);
                IconButton::new(
                    self.button_id(at, action),
                    action.icon(),
                    tooltip.clone(),
                    &ui,
                )
                .tooltip(move |_, cx| {
                    cx.new(|_| Tooltip::new(tooltip.clone(), None::<&str>, &ui))
                        .into()
                })
                .on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    (panel.update(cx, |panel, cx| panel.run(target, action, window, cx))).ok();
                })
            }))
    }

    /// Row `at`'s checkbox, `target` a file's or a header's of `group`:
    /// checked if its files are staged, and toggling stages or unstages
    /// them.
    fn checkbox(&self, at: usize, target: Row, group: Group, cx: &mut Context<Self>) -> Checkbox {
        let ui = fe_ui::ui_theme(cx);
        let panel = cx.weak_entity();
        let action = Action::toggle(group);
        let tooltip = action.tooltip(target);
        let id = self.checkbox_id(at);
        let selector = checkbox_selector(&id);
        Checkbox::new(SharedString::from(id))
            .checked(group.staged())
            .name(tooltip.clone())
            .debug_selector(move || selector)
            .flex_none()
            .tooltip(move |_, cx| {
                cx.new(|_| Tooltip::new(tooltip.clone(), None::<&str>, &ui))
                    .into()
            })
            .on_change(move |_, window, cx| {
                // Not a click on the row, which opens its diff.
                cx.stop_propagation();
                (panel.update(cx, |panel, cx| panel.run(target, action, window, cx))).ok();
            })
    }

    /// Runs `action` on `target`: a file's row, or every file of a header's
    /// group.
    fn run(&mut self, target: Row, action: Action, window: &mut Window, cx: &mut Context<Self>) {
        match target {
            Row::File(ix) => self.act(ix, action, window, cx),
            Row::LaneFile(id, at) => {
                let ix = self.group_range(Group::Lane(id)).start + at;
                self.act(ix, action, window, cx)
            }
            Row::Header(group) => self.act_on_all(group, action, window, cx),
        }
    }

    /// Runs [`REVIEW_LANE_COMMAND`] for lane `id`, as a click does.
    fn review_lane(&mut self, id: LaneId, window: &mut Window, cx: &mut Context<Self>) {
        let invocation = Invocation::of(REVIEW_LANE_COMMAND)
            .expect("a valid command ID")
            .args(Value::from_iter([("lane", id.get())]))
            .source(Source::Mouse)
            .context(
                [ContextFrame::new(crate::KEY_CONTEXT)]
                    .into_iter()
                    .collect(),
            );
        window.dispatch_action(Box::new(RunCommand(invocation)), cx);
    }

    fn render_rows(
        &mut self,
        range: Range<usize>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let ui = fe_ui::ui_theme(cx);
        let selected_bg = if self.focus.contains_focused(window, cx) {
            ui.row_selected
        } else {
            ui.row_selected_inactive
        };
        // Each list shown has its own IDs, so a row pressed before the list
        // changed isn't clicked as the row that replaced it.
        let name = SharedString::from(format!("change-{}", self.shown));
        range
            .filter_map(|at| {
                let row = self.row(at)?;
                // Its buttons show under the pointer, and on the selected row.
                let hover = SharedString::from(format!("{name}-row-{at}"));
                let base = div()
                    .id(ElementId::NamedInteger(name.clone(), at as u64))
                    .group(hover.clone())
                    .h(ROW_HEIGHT)
                    .w_full()
                    .px_3()
                    .flex()
                    .items_center()
                    .gap_2()
                    .overflow_hidden()
                    .whitespace_nowrap();
                let element = match row {
                    Row::Header(Group::Lane(id)) => self.lane_header(at, id, base, cx),
                    Row::LaneFile(id, file) => {
                        let ix = self.group_range(Group::Lane(id)).start + file;
                        let selected = self.selected == Some(ix);
                        self.lane_row(base, id, file, cx)?
                            .when(selected, |row| row.bg(selected_bg))
                            .on_click(cx.listener(move |panel, _, window, cx| {
                                panel.open_diff(ix, window, cx)
                            }))
                    }
                    Row::Header(group) => {
                        let count = self.group_range(group).len();
                        let checkbox = self.checkbox(at, row, group, cx);
                        let buttons = self.buttons(at, row, header_actions(group), cx);
                        base.font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(checkbox)
                            .child(div().flex_1().min_w_0().child(self.title(group)))
                            .child(
                                div()
                                    .invisible()
                                    .group_hover(hover, |style| style.visible())
                                    .child(buttons),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .px_1()
                                    .rounded_md()
                                    .bg(ui.row_hover)
                                    .text_color(ui.muted_text)
                                    .child(count.to_string()),
                            )
                    }
                    Row::File(ix) => {
                        let entry = self.entries.get(ix)?;
                        let name_text = entry
                            .relative
                            .file_name()
                            .map(|name| name.to_string_lossy().into_owned())
                            .unwrap_or_default();
                        let directory = entry
                            .relative
                            .parent()
                            .map(|dir| dir.display().to_string())
                            .unwrap_or_default();
                        let deleted = entry.kind == ChangeKind::Deleted;
                        let selected = self.selected == Some(ix);
                        let (kind, group) = (entry.kind, entry.group);
                        let checkbox = self.checkbox(at, row, group, cx);
                        let buttons = self.buttons(at, row, row_actions(group, deleted), cx);
                        let icon = file_icon_ref(&name_text);
                        let path = icon.path();
                        let icon = div()
                            .size(px(14.))
                            .flex_none()
                            .debug_selector(|| format!("change-icon:{name_text}:{path}"))
                            .child(icon.element(px(14.), ui.icon));
                        base.when(deleted, |row| row.opacity(0.5))
                            .when(selected, |row| row.bg(selected_bg))
                            .hover(move |row| row.bg(ui.row_hover))
                            .on_click(cx.listener(move |panel, _, window, cx| {
                                panel.open_diff(ix, window, cx)
                            }))
                            .child(checkbox)
                            .child(icon)
                            // A long name ends in an ellipsis rather than
                            // pushing the letter out of the row.
                            .child(
                                div()
                                    .flex_shrink(1.)
                                    .min_w_0()
                                    .overflow_hidden()
                                    .text_ellipsis()
                                    .child(name_text),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .text_ellipsis()
                                    .text_color(ui.muted_text)
                                    .child(directory),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .when(!selected, |buttons| {
                                        buttons
                                            .invisible()
                                            .group_hover(hover, |style| style.visible())
                                    })
                                    .child(buttons),
                            )
                            // Its letter, in its colour: hue is never the
                            // only cue.
                            .child(
                                div()
                                    .debug_selector(move || format!("change-letter:{at}"))
                                    .flex_none()
                                    .w(px(10.))
                                    .text_color(letter_color(kind, cx))
                                    .child(letter(kind)),
                            )
                    }
                };
                Some(element.into_any_element())
            })
            .collect()
    }

    /// Row `at`, lane `id`'s header: `lane 2 · claude-code`, then its
    /// Review link at the right, both in the agent's colour. No checkbox
    /// and no buttons: the lane's work can't be staged.
    fn lane_header(
        &self,
        at: usize,
        id: LaneId,
        base: gpui::Stateful<gpui::Div>,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let agent = cx.theme().colors.agent.base;
        let title = self.title(Group::Lane(id));
        let review = tr!("workbench-changes-review");
        #[cfg(test)]
        (self.drawn_lane_text.borrow_mut())
            .extend([(title.clone(), agent), (review.clone(), agent)]);
        let target = Row::Header(Group::Lane(id));
        let tooltip = Action::ReviewLane.tooltip(target);
        let ui = fe_ui::ui_theme(cx);
        let link = div()
            .id(SharedString::from(self.button_id(at, Action::ReviewLane)))
            .debug_selector(move || review_selector(id))
            .flex_none()
            .cursor(CursorStyle::PointingHand)
            .text_color(agent)
            .hover(|link| link.underline())
            .tooltip(move |_, cx| {
                cx.new(|_| Tooltip::new(tooltip.clone(), None::<&str>, &ui))
                    .into()
            })
            .on_click(cx.listener(move |panel, _, window, cx| {
                cx.stop_propagation();
                panel.run(target, Action::ReviewLane, window, cx);
            }))
            .child(review);
        base.font_weight(gpui::FontWeight::SEMIBOLD)
            .child(
                div()
                    .debug_selector(move || format!("change-lane-title:{}", id.get()))
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .text_ellipsis()
                    .text_color(agent)
                    .child(title),
            )
            .child(link)
    }

    /// Lane `id`'s file `at`'s row: its icon, name and directory, the lines
    /// its undecided hunks add and remove in the added and removed hues,
    /// and how many are undecided. No checkbox and no buttons.
    fn lane_row(
        &self,
        base: gpui::Stateful<gpui::Div>,
        id: LaneId,
        at: usize,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Stateful<gpui::Div>> {
        let ui = fe_ui::ui_theme(cx);
        let vcs = cx.theme().colors.vcs;
        let file = self.lane_file_entry(id, at)?;
        let name_text = (file.relative.file_name())
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        let directory = (file.relative.parent())
            .map(|dir| dir.display().to_string())
            .unwrap_or_default();
        let icon = file_icon_ref(&name_text);
        let icon = div()
            .size(px(14.))
            .flex_none()
            .child(icon.element(px(14.), ui.icon));
        let count =
            |text: SharedString, color: Hsla| div().flex_none().text_color(color).child(text);
        Some(
            base.hover(move |row| row.bg(ui.row_hover))
                .child(icon)
                .child(
                    div()
                        .flex_shrink(1.)
                        .min_w_0()
                        .overflow_hidden()
                        .text_ellipsis()
                        .child(name_text),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .text_ellipsis()
                        .text_color(ui.muted_text)
                        .child(directory),
                )
                .child(count(
                    tr!("workbench-changes-lane-added", count = file.added),
                    vcs.added,
                ))
                .child(count(
                    tr!("workbench-changes-lane-removed", count = file.removed),
                    vcs.deleted,
                ))
                .child(count(
                    tr!("workbench-changes-lane-pending", count = file.pending),
                    ui.muted_text,
                )),
        )
    }
}

/// The debug selector of lane `id`'s Review link.
fn review_selector(id: LaneId) -> String {
    format!("change-review:{}", id.get())
}

/// Lines each lane's undecided hunks add and remove in each file `editors`
/// show, by the lane `store` gives their proposals' origins: each proposal
/// counted once, however many editors show it.
fn lane_lines(
    store: &crate::lanes::LaneStore,
    editors: &[Entity<EditorView>],
    cx: &App,
) -> HashMap<(LaneId, PathBuf), (usize, usize)> {
    let mut lines = HashMap::new();
    let mut seen = std::collections::HashSet::new();
    for editor in editors {
        let editor = editor.read(cx);
        let Some(path) = editor.model().path() else {
            continue;
        };
        let snapshot = editor.model().buffer().snapshot();
        for proposal in editor.proposals() {
            if !seen.insert(Rc::as_ptr(proposal)) {
                continue;
            }
            let proposal = proposal.borrow();
            let Some(id) = store.lane_of(proposal.origin()) else {
                continue;
            };
            let held = lines.entry((id, path.to_owned())).or_insert((0, 0));
            for hunk in proposal.hunks(&snapshot) {
                if matches!(hunk.status, HunkStatus::Pending | HunkStatus::Stale) {
                    held.0 += hunk.new_text.lines().count();
                    held.1 += hunk.old_text.lines().count();
                }
            }
        }
    }
    lines
}

/// The commit message box: see the module docs.
impl GitPanel {
    /// How many files a commit would take: those staged anywhere in the
    /// repository, not only under the root, as a commit takes the whole
    /// index. A conflicted file isn't counted; a commit refuses it.
    fn staged_in_repository(&self) -> usize {
        (self.listed.iter())
            .filter(|status| {
                status.staged.is_some() && combined(status) != Some(ChangeKind::Conflicted)
            })
            .count()
    }

    /// Whether the root's known not to be in a repository, or there's no
    /// root.
    pub(crate) fn not_a_repository(&self) -> bool {
        self.status == Status::NotARepository
    }

    /// Whether there's no git to show: outside a repository, or in an
    /// untrusted root.
    fn git_off(&self) -> bool {
        matches!(self.status, Status::NotARepository | Status::Untrusted)
    }

    /// Says git is off until the root's trusted, in place of the list,
    /// which goes, and of the sync header and the commit box; or, `false`,
    /// that it's being read again. A run in flight lands unshown.
    /// The root's grant, from the git state as the root's trusted: what
    /// the panel's own git reads run under.
    pub(crate) fn set_grant(&mut self, grant: Option<Grant>) {
        self.grant = grant;
    }

    pub(crate) fn set_untrusted(&mut self, untrusted: bool, cx: &mut Context<Self>) {
        if self.root.is_none() {
            return;
        }
        if !untrusted {
            if self.status == Status::Untrusted {
                self.status = Status::Reading;
                cx.notify();
            }
            return;
        }
        self.shown = self.started;
        self.running = None;
        self.located = None;
        self.sync = None;
        self.status = Status::Untrusted;
        self.clear(cx);
        cx.notify();
    }

    /// The commit message box, once the workbench has given it.
    pub(crate) fn commit_box(&self) -> Option<&Entity<EditorView>> {
        self.commit.as_ref().map(|commit| &commit.editor)
    }

    /// Takes `editor`, the commit box the workbench made, and shows it with
    /// its placeholder and counter, leaving room for the counter after its
    /// rows.
    pub(crate) fn set_commit_box(
        &mut self,
        editor: Entity<EditorView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        editor.update(cx, |editor, cx| editor.set_wrap_reserve(HINT_ROOM, cx));
        let focus = editor.focus_handle(cx);
        let subscriptions = vec![
            cx.observe_in(&editor, window, Self::box_changed),
            cx.on_focus(&focus, window, Self::box_focused_in),
        ];
        self.commit = Some(CommitBox {
            editor,
            amend: false,
            filled: None,
            fills: 0,
            committing: None,
            refused_at: None,
            open_pending: false,
            line_refocus: false,
            line: None,
            drafting: None,
            line_open: None,
            _subscriptions: subscriptions,
        });
        cx.notify();
    }

    /// Asks the workbench for the commit box, once: it makes the box with
    /// the editors' theme and runs what's typed in it.
    fn ask_for_box(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.commit.is_some() || self.box_asked || self.root.is_none() {
            return;
        }
        if self.workbench(cx).is_none() {
            return;
        }
        self.box_asked = true;
        let panel = cx.entity();
        self.with_workbench(window, cx, move |workbench, window, cx| {
            workbench.attach_commit_box(&panel, window, cx)
        });
    }

    /// Runs `run` on the workbench once the panel's update is over: the
    /// workbench reads the dock's panels as it runs.
    fn with_workbench(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
        run: impl FnOnce(&mut Workbench, &mut Window, &mut Context<Workbench>) + 'static,
    ) {
        let Some(workbench) = self.workbench(cx) else {
            return;
        };
        window.defer(cx, move |window, cx| {
            workbench.update(cx, |workbench, cx| run(workbench, window, cx));
        });
    }

    /// Has the workbench focus the box, with `amend` Amend checked: `cc`
    /// and `ca`.
    fn ask_to_focus_box(&mut self, amend: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.with_workbench(window, cx, move |workbench, window, cx| {
            workbench.focus_commit_box(amend, window, cx)
        });
    }

    /// Focuses the box in its opening mode: see [`Self::open_mode`]. One
    /// not drawn yet takes it once it's focused in the frame that draws it.
    pub(crate) fn focus_commit_box(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(commit) = &mut self.commit else {
            return;
        };
        commit.open_pending = true;
        window.focus(&commit.editor.focus_handle(cx), cx);
        self.open_mode(window, cx);
    }

    /// Redraws as `chat` changes, which may give it a key: Draft from
    /// diff's button needs one.
    pub(crate) fn watch_chat(&mut self, chat: &Entity<ChatPanel>, cx: &mut Context<Self>) {
        if let Some(commit) = &mut self.commit {
            (commit._subscriptions).push(cx.observe(chat, |_, _, cx| cx.notify()));
        }
    }

    /// Whether the workbench's Draft from diff is being asked for.
    pub(crate) fn drafting(&self) -> bool {
        (self.commit.as_ref()).is_some_and(|commit| commit.drafting.is_some())
    }

    /// Whether a commit is running.
    pub(crate) fn committing(&self) -> bool {
        (self.commit.as_ref()).is_some_and(|commit| commit.committing.is_some())
    }

    /// Holds `task`, the workbench's Draft from diff, until it ends or is
    /// dropped, with `watches`, which drop it on the workbench's events.
    pub(crate) fn set_drafting(
        &mut self,
        task: Task<()>,
        watches: Vec<Subscription>,
        cx: &mut Context<Self>,
    ) {
        if let Some(commit) = &mut self.commit {
            commit.drafting = Some((task, watches));
            cx.notify();
        }
    }

    /// The draft's task has ended: what's left of it, which is running
    /// this, may finish.
    pub(crate) fn end_draft(&mut self, cx: &mut Context<Self>) {
        if let Some((task, _)) = self
            .commit
            .as_mut()
            .and_then(|commit| commit.drafting.take())
        {
            task.detach();
            cx.notify();
        }
    }

    /// Drops the draft under way, cancelling its request, or what its
    /// question's answer would do.
    pub(crate) fn cancel_draft(&mut self, cx: &mut Context<Self>) {
        if let Some(commit) = &mut self.commit
            && commit.drafting.take().is_some()
        {
            cx.notify();
        }
    }

    /// Has the workbench draft a message from the staged diff: the box's
    /// Draft from diff.
    fn draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.with_workbench(window, cx, |workbench, window, cx| {
            workbench.draft_commit_message(window, cx)
        });
    }

    /// Has the workbench commit the box's message, then push the branch if
    /// `push`: the button, its "and push" and [`COMMIT_COMMAND`].
    fn commit(&mut self, push: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.with_workbench(window, cx, move |workbench, window, cx| {
            workbench.commit_from_box(push, window, cx)
        });
    }

    /// Where the repository is: see [`Self::repo_root`].
    pub(crate) fn repository_root(&self) -> Option<PathBuf> {
        self.repo_root()
    }

    /// Where the repository is: the working tree the root's in, once
    /// found, else the root.
    fn repo_root(&self) -> Option<PathBuf> {
        (self.located.as_ref())
            .map(|located| located.workdir.clone())
            .or_else(|| self.root.clone())
    }

    /// Starts committing the box's message, then pushing if `push`: what to
    /// commit, unless a commit is running or there's no box.
    pub(crate) fn begin_commit(
        &mut self,
        push: bool,
        cx: &mut Context<Self>,
    ) -> Option<CommitRequest> {
        let root = self.repo_root()?;
        let commit = self
            .commit
            .as_mut()
            .filter(|commit| commit.committing.is_none())?;
        let editor = commit.editor.read(cx);
        let message = box_text(editor);
        let version = editor.model().snapshot().version();
        commit.committing = Some((message.clone(), version));
        // A draft would be of what this commits.
        commit.drafting = None;
        cx.notify();
        Some(CommitRequest {
            root,
            message,
            amend: commit.amend,
            push,
            version,
        })
    }

    /// Commits `request` again, which was refused with nothing staged and
    /// is to stage everything first: whether it may, as no commit is
    /// running. What was typed since it was submitted stays once it's made.
    pub(crate) fn resume_commit(
        &mut self,
        request: &CommitRequest,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(commit) = self
            .commit
            .as_mut()
            .filter(|commit| commit.committing.is_none())
        else {
            return false;
        };
        commit.committing = Some((request.message.clone(), request.version));
        commit.drafting = None;
        cx.notify();
        true
    }

    /// The commit started has been made: Amend is unchecked, and the box
    /// empties unless it was edited meanwhile, which keeps what was typed.
    pub(crate) fn committed(&mut self, cx: &mut Context<Self>) {
        let Some(commit) = &mut self.commit else {
            return;
        };
        let committed = commit.committing.take();
        commit.refused_at = None;
        if committed.is_some_and(|(message, _)| message == box_text(commit.editor.read(cx))) {
            self.clear_box(cx);
        } else {
            commit.amend = false;
            commit.filled = None;
            commit.fills += 1;
            cx.notify();
        }
    }

    /// The commit started was refused, `empty` if for an empty message:
    /// unless the box was edited meanwhile, it then asks for one until it
    /// is. The message stays.
    pub(crate) fn commit_refused(&mut self, empty: bool, cx: &mut Context<Self>) {
        let Some(commit) = &mut self.commit else {
            return;
        };
        let submitted = commit.committing.take().map(|(_, version)| version);
        let version = commit.editor.read(cx).model().snapshot().version();
        if empty && submitted == Some(version) {
            commit.refused_at = Some(version);
        }
        cx.notify();
    }

    /// Empties the box and unchecks Amend: what a commit and fugitive's
    /// abort (`:q!`) do.
    pub(crate) fn clear_box(&mut self, cx: &mut Context<Self>) {
        let Some(commit) = &mut self.commit else {
            return;
        };
        commit.amend = false;
        commit.filled = None;
        commit.fills += 1;
        let editor = commit.editor.clone();
        set_box_text(&editor, "", cx);
        cx.notify();
    }

    /// Checks or unchecks Amend. Checking it into an empty box fills the
    /// box with HEAD's message, read in the background; unchecking it puts
    /// back what the box held if that's still untouched.
    pub(crate) fn set_amend(&mut self, amend: bool, window: &mut Window, cx: &mut Context<Self>) {
        let root = self.repo_root();
        let Some(commit) = &mut self.commit else {
            return;
        };
        if commit.amend == amend {
            return;
        }
        commit.amend = amend;
        commit.fills += 1;
        cx.notify();
        let editor = commit.editor.clone();
        let text = box_text(editor.read(cx));
        if !amend {
            if let Some((before, filled)) = commit.filled.take()
                && text == filled
            {
                set_box_text(&editor, &before, cx);
            }
            return;
        }
        let Some(root) = root.filter(|_| text.trim().is_empty()) else {
            return;
        };
        // The last commit's message is read only while the root's trusted.
        let Some(trust) = (self.git.upgrade()).and_then(|git| git.read(cx).trust()) else {
            return;
        };
        let fill = commit.fills;
        let read = cx.background_spawn(async move {
            let repo = Repo::discover_with(&root, &trust).ok().flatten()?;
            repo.head_message().ok().flatten()
        });
        cx.spawn_in(window, async move |panel, cx| {
            let Some(message) = read.await else {
                return;
            };
            (panel.update_in(cx, |panel, window, cx| {
                panel.fill(fill, message, window, cx)
            }))
            .ok();
        })
        .detach();
    }

    /// Fills the box with `message`, HEAD's, if Amend's still checked as
    /// fill `fill` was started and the box is still empty. A focused box
    /// then takes the mode a box with a message opens in.
    fn fill(&mut self, fill: u64, message: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(commit) = &mut self.commit else {
            return;
        };
        let before = box_text(commit.editor.read(cx));
        if commit.fills != fill || !commit.amend || !before.trim().is_empty() {
            return;
        }
        let message = message.trim_end().to_owned();
        let editor = commit.editor.clone();
        set_box_text(&editor, &message, cx);
        commit.filled = Some((before, message));
        if editor.focus_handle(cx).is_focused(window) {
            self.open_mode(window, cx);
        }
    }

    /// The box notified: a host command its vim left (`:wq`, `ZZ`) goes to
    /// the workbench, its command line opens or closes, a refused empty
    /// message is forgotten once the box is edited, and the panel redraws
    /// for its height and button.
    fn box_changed(
        &mut self,
        editor: Entity<EditorView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let command = editor.update(cx, |editor, _| editor.take_vim_host_command());
        if let Some(command) = command {
            let editor = editor.clone();
            self.with_workbench(window, cx, move |workbench, window, cx| {
                workbench.commit_box_host_command(editor, command, window, cx)
            });
        }
        self.sync_line(&editor, window, cx);
        let version = editor.read(cx).model().snapshot().version();
        if let Some(commit) = &mut self.commit
            && commit.refused_at.is_some_and(|at| at != version)
        {
            commit.refused_at = None;
        }
        cx.notify();
    }

    /// Focus is leaving the box for an editor (`:q!`, `:q`): the next focus
    /// isn't its command line's handing it back, whichever frame sees it.
    pub(crate) fn leave_box(&mut self) {
        if let Some(commit) = &mut self.commit {
            commit.line_refocus = false;
        }
    }

    /// The box has focus: it takes its opening mode, unless its own command
    /// line handed focus back.
    fn box_focused_in(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.pending_g = false;
        let Some(commit) = &mut self.commit else {
            return;
        };
        if std::mem::take(&mut commit.line_refocus) && !commit.open_pending {
            return;
        }
        commit.open_pending = true;
        self.open_mode(window, cx);
    }

    /// With vim on, puts the box in the mode it opens in: insert if it's
    /// empty, else normal. Pending until the box is drawn to take it.
    fn open_mode(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(commit) = &mut self.commit else {
            return;
        };
        let editor = commit.editor.read(cx);
        if !fe_gpui::vim_enabled(cx) || open_line(editor).is_some() {
            commit.open_pending = false;
            return;
        }
        let empty = editor.model().text().is_empty();
        let in_mode = |mode: Option<&str>| match empty {
            true => mode == Some("insert"),
            false => mode.is_none_or(|mode| mode == "normal"),
        };
        if in_mode(editor.vim_mode()) {
            commit.open_pending = false;
            return;
        }
        let invocation = match empty {
            true => Invocation::of("vim.insert")
                .expect("a valid command ID")
                .args(Value::from_iter([("at", "before")])),
            false => Invocation::of("vim.normal_mode").expect("a valid command ID"),
        };
        let focus = commit.editor.focus_handle(cx);
        // Nothing runs in a box the last frame didn't draw.
        focus.dispatch_action(&RunCommand(invocation), window, cx);
        commit.open_pending = !in_mode(commit.editor.read(cx).vim_mode());
    }

    /// Opens the box's command line when its vim has opened one, focusing
    /// it, and closes it when vim's has closed some other way.
    fn sync_line(
        &mut self,
        editor: &Entity<EditorView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let kind = open_line(editor.read(cx));
        let Some(commit) = &mut self.commit else {
            return;
        };
        match (kind, commit.line_open) {
            (Some(kind), None) => {
                let input = match &commit.line {
                    Some(input) => input.clone(),
                    None => {
                        let input =
                            cx.new(|cx| TextInput::new(Text::default(), &fe_ui::ui_theme(cx), cx));
                        let focus = input.focus_handle(cx);
                        (commit._subscriptions).push(cx.on_blur(
                            &focus,
                            window,
                            Self::line_blurred,
                        ));
                        commit.line = Some(input.clone());
                        input
                    }
                };
                let prefill = (editor.read(cx).vim_state())
                    .map_or("", |state| state.command_line_prefill())
                    .to_owned();
                input.update(cx, |input, cx| input.set_text(prefill, cx));
                commit.line_open = Some(match kind {
                    CommandLineKind::SearchForward => '/',
                    CommandLineKind::SearchBackward => '?',
                    CommandLineKind::Ex => ':',
                });
                window.focus(&input.focus_handle(cx), cx);
            }
            (None, Some(_)) => {
                commit.line_open = None;
                let focused = (commit.line.as_ref())
                    .is_some_and(|input| input.focus_handle(cx).is_focused(window));
                if focused {
                    window.focus(&editor.focus_handle(cx), cx);
                }
            }
            _ => {}
        }
    }

    /// Focus left the box's command line for something else: the line is
    /// cancelled, focus staying there. Not when the window goes inactive.
    fn line_blurred(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if window.is_window_active() {
            self.end_line(None, false, window, cx);
        }
    }

    /// Ends the box's command line: submits `text` in the box's vim, or
    /// cancels it with `None`, focusing the box again if `refocus`.
    fn end_line(
        &mut self,
        text: Option<String>,
        refocus: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(commit) = &mut self.commit else {
            return;
        };
        // Closed first, so neither the blur nor the box's notifying reads
        // it as open.
        if commit.line_open.take().is_none() {
            return;
        }
        let editor = commit.editor.clone();
        cx.notify();
        if refocus {
            commit.line_refocus = true;
            window.focus(&editor.focus_handle(cx), cx);
        }
        if open_line(editor.read(cx)).is_none() {
            return;
        }
        let invocation = match text {
            Some(text) => Invocation::of("vim.command_line_submit")
                .expect("a valid command ID")
                .args(Value::from_iter([("text", text)])),
            None => Invocation::of("vim.command_line_cancel").expect("a valid command ID"),
        };
        // Vim's registry takes it in the box, so it goes no further.
        let focus = editor.focus_handle(cx);
        focus.dispatch_action(&RunCommand(invocation), window, cx);
    }

    /// The box's command line's commands: Enter submits it, Escape, and a
    /// backspace on an empty line, cancel it, and the input's edits edit
    /// it. Others go on.
    fn on_line_command(&mut self, run: &RunCommand, window: &mut Window, cx: &mut Context<Self>) {
        let Some(input) = self.commit.as_ref().and_then(|commit| commit.line.clone()) else {
            return cx.propagate();
        };
        match run.0.command.as_str() {
            LINE_SUBMIT => {
                let text = input.read(cx).text().to_owned();
                return self.end_line(Some(text), true, window, cx);
            }
            LINE_CANCEL => return self.end_line(None, true, window, cx),
            _ => {}
        }
        let op = picker::op(run, cx);
        if op == Some(PaletteOp::Backspace) && input.read(cx).text().is_empty() {
            return self.end_line(None, true, window, cx);
        }
        let Some(edit) = op.and_then(PaletteOp::edit) else {
            return cx.propagate();
        };
        input.update(cx, edit);
    }

    /// [`COMMIT_COMMAND`] commits; others go on.
    fn on_run_command(&mut self, run: &RunCommand, window: &mut Window, cx: &mut Context<Self>) {
        if run.0.command.as_str() == COMMIT_COMMAND && self.commit.is_some() {
            self.commit(false, window, cx);
        } else {
            cx.propagate();
        }
    }

    /// The box with its placeholder or counter, its command line or vim's
    /// message, its Amend checkbox and its Commit button with "and push";
    /// nothing without a repository.
    fn render_commit_box(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.git_off() {
            return None;
        }
        let commit = self.commit.as_ref()?;
        let ui = fe_ui::ui_theme(cx);
        let colors = cx.theme().colors;
        let family = ui_family(cx);
        let editor = commit.editor.read(cx);
        let theme = editor.theme();
        let line_height = (theme.font_size * theme.line_height).round();
        // Where the box's text starts: half an em in, with no gutter.
        let text_left = theme.font_size * EM_PER_FONT_SIZE * NO_GUTTER_LEFT_EMS;
        let rows = editor.model().display().row_count().clamp(1, BOX_ROWS);
        let rows = match self.box_height {
            Some(rows) => rows.min(self.box_rows_limit(f32::from(line_height))) as f32,
            None => box_rows(rows),
        };
        let height = line_height * rows + px(1.);
        self.layout.rows.set(rows);
        let edge_rows = rows as usize;
        let message = (editor.vim_state())
            .and_then(|state| state.message())
            .map(str::to_owned);
        let placeholder = commit_placeholder(commit, cx).map(|(text, refused)| {
            let color = match refused {
                true => colors.status.warning,
                false => colors.text.faint,
            };
            #[cfg(test)]
            self.drawn_placeholder
                .replace(Some((text.clone(), family.clone())));
            div()
                .debug_selector(|| "commit-placeholder".into())
                .absolute()
                .top_0()
                .left(text_left)
                .h(line_height)
                .flex()
                .items_center()
                .font_family(family.clone())
                .text_color(color)
                .child(text)
        });
        let trailing: Option<AnyElement> = None;
        let counter = counter(editor).map(|(chars, over)| {
            let color = match over {
                true => colors.status.error,
                false => colors.text.faint,
            };
            let text = tr!(
                "workbench-changes-counter",
                count = chars,
                limit = LINE_LENGTH
            );
            #[cfg(test)]
            self.drawn_counter
                .replace(Some((text.clone(), color, family.clone())));
            div()
                .debug_selector(|| "commit-counter".into())
                .font_family(family.clone())
                .text_size(px(11.))
                .text_color(color)
                .child(text)
        });
        // The footer row in the box's corner: the counter, with room before
        // it for a button.
        let footer = div()
            .debug_selector(|| "commit-footer".into())
            .absolute()
            .bottom(px(2.))
            .right(px(6.))
            .flex()
            .items_center()
            .gap_1()
            .children(trailing)
            .children(counter);
        let button = commit_button(commit, self.staged_in_repository(), cx);
        let line = commit.line_open.zip(commit.line.clone());
        let (amend, committing) = (commit.amend, commit.committing.is_some());
        let (checkbox_panel, button_panel, push_panel) =
            (cx.weak_entity(), cx.weak_entity(), cx.weak_entity());
        let draft = self.render_draft_button(commit, cx);
        let below = match (line, message) {
            (Some((prefix, input)), _) => Some(
                div()
                    .key_context(LINE_CONTEXT)
                    .on_action(cx.listener(Self::on_line_command))
                    .debug_selector(|| "commit-line".into())
                    .flex()
                    .items_center()
                    .h(ROW_HEIGHT)
                    .child(div().flex_none().child(prefix.to_string()))
                    // The input pads its text; the line's follows the
                    // prefix, as Vim's does.
                    .child(div().flex_1().min_w_0().ml(px(-12.)).child(input))
                    .into_any_element(),
            ),
            (None, Some(message)) => {
                let error = message.starts_with('E');
                let color = if error { ui.error_text } else { ui.muted_text };
                Some(
                    div()
                        .debug_selector(|| "commit-message".into())
                        .text_color(color)
                        .child(message)
                        .into_any_element(),
                )
            }
            // Blanks or comments refused: wider than the room after a row.
            (None, None) => commit_warning(commit, cx).map(|warning| {
                div()
                    .debug_selector(|| "commit-message".into())
                    .text_color(colors.status.warning)
                    .child(warning)
                    .into_any_element()
            }),
        };
        let commit_button = Button::new("commit-button", button.text())
            .debug_selector(|| "commit-button".into())
            .name(button.label.resolve())
            .primary()
            .small()
            // In a narrow sidebar its label ends in an ellipsis; its
            // tooltip still has the key.
            .flex_shrink(1.)
            .min_w_0()
            .rounded_r_none()
            .disabled(!button.enabled)
            .on_click(move |_, window, cx| {
                (button_panel.update(cx, |panel, cx| panel.commit(false, window, cx))).ok();
            });
        let commit_button = match button.key.clone() {
            Some(key) => commit_button.shortcut(key),
            None => commit_button,
        };
        let handle = fe_ui::node_with(
            div().id("commit-box-edge"),
            window,
            cx,
            fe_ui::Role::Splitter,
            tr!("workbench-changes-resize-box"),
            fe_ui::States {
                value: Some(tr!("workbench-changes-resize-box-rows", rows = edge_rows)),
                ..fe_ui::States::default()
            },
        )
        .debug_selector(|| "commit-box-edge".into())
        .absolute()
        .left_0()
        .right_0()
        .bottom_0()
        .h(px(HANDLE_HEIGHT))
        .cursor(CursorStyle::ResizeUpDown)
        .track_focus(&self.handle_focus)
        .tab_stop(true)
        // Over the box for presses, but not during a drag, so drops still
        // reach what's under it.
        .when(!cx.has_active_drag(), |handle| handle.occlude())
        .on_drag(BoxEdgeDrag, |_, _, _, cx: &mut App| cx.new(|_| NoGhost))
        .on_key_down(cx.listener(move |panel, event: &KeyDownEvent, _, cx| {
            if panel.on_box_edge_key(event, cx) {
                cx.stop_propagation();
            }
        }));
        let checks = self.pre_commit.render(cx);
        let element = div()
            .relative()
            .flex_none()
            .flex()
            .flex_col()
            .gap_1()
            .px_2()
            .py_2()
            .border_b_1()
            .border_color(ui.border)
            .children(checks)
            .child(
                div()
                    .debug_selector(|| "commit-box".into())
                    .relative()
                    .w_full()
                    .h(height)
                    .overflow_hidden()
                    // The box's wheel is its own, once its editor has taken
                    // it: the panel around doesn't scroll as well.
                    .on_scroll_wheel(|_, _, cx| cx.stop_propagation())
                    .border_1()
                    .border_color(ui.border)
                    .child(commit.editor.clone())
                    .children(placeholder)
                    .child(footer)
                    .child(handle)
                    .child(measure(&self.layout.editor)),
            )
            .child(measure(&self.layout.area))
            .children(below)
            .child(
                // The buttons go under Amend where the sidebar is too narrow
                // for both.
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_x_2()
                    .gap_y_1()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                Checkbox::new("commit-amend")
                                    .checked(amend)
                                    .disabled(committing)
                                    .label(tr!("workbench-changes-amend"))
                                    .on_change(move |checked, window, cx| {
                                        (checkbox_panel.update(cx, |panel, cx| {
                                            panel.set_amend(*checked, window, cx)
                                        }))
                                        .ok();
                                    }),
                            )
                            .child(draft),
                    )
                    // The button and its split part, "and push".
                    .child(
                        div()
                            .flex()
                            .flex_auto()
                            .min_w_0()
                            .justify_end()
                            .items_center()
                            .gap(px(1.))
                            .child(commit_button)
                            .child(
                                Button::new("commit-and-push", text!("workbench-changes-and-push"))
                                    .debug_selector(|| "commit-and-push".into())
                                    .primary()
                                    .small()
                                    .rounded_l_none()
                                    .disabled(!button.enabled)
                                    .on_click(move |_, window, cx| {
                                        (push_panel.update(cx, |panel, cx| {
                                            panel.commit(true, window, cx)
                                        }))
                                        .ok();
                                    }),
                            ),
                    ),
            );
        Some(element.into_any_element())
    }
}

impl GitPanel {
    /// Draft from diff's button: disabled while the workbench says why it
    /// can't run, its tooltip saying so, or while a commit runs; and
    /// "Drafting…" while it's asked for.
    fn render_draft_button(&self, commit: &CommitBox, cx: &mut Context<Self>) -> Button {
        let ui = fe_ui::ui_theme(cx);
        let staged = self.staged_in_repository();
        let reason = (self.workbench(cx))
            .and_then(|workbench| workbench.read(cx).draft_unavailable(staged, cx));
        let drafting = commit.drafting.is_some();
        let label = match drafting {
            true => text!("workbench-changes-drafting"),
            false => text!("workbench-changes-draft"),
        };
        let enabled = reason.is_none() && !drafting && commit.committing.is_none();
        #[cfg(test)]
        self.drawn_draft.replace(Some(DrawnDraft {
            label: label.resolve(),
            enabled,
            reason: reason.clone(),
        }));
        let panel = cx.weak_entity();
        // An element id, not text.
        Button::new(verbatim!("commit-draft"), label)
            .debug_selector(|| "commit-draft".into())
            .ghost()
            .small()
            .disabled(!enabled)
            .when_some(reason, |button, reason| {
                button.tooltip(move |_, cx| {
                    cx.new(|_| Tooltip::new(reason.clone(), None::<&str>, &ui))
                        .into()
                })
            })
            .on_click(move |_, window, cx| {
                (panel.update(cx, |panel, cx| panel.draft(window, cx))).ok();
            })
    }
}

/// The sync header's buttons, each its id, icon, accessible name and
/// command: Push reads Publish Branch on a branch with no upstream, which a
/// push publishes.
fn sync_buttons(sync: &Sync) -> [(&'static str, Icon, SharedString, GitCommand); 3] {
    let push = match sync.on_branch && sync.upstream.is_none() {
        true => tr!("workbench-changes-publish"),
        false => tr!("workbench-changes-push"),
    };
    [
        (
            "changes-pull",
            Icon::ChevronDown,
            tr!("workbench-changes-pull"),
            GitCommand::Pull,
        ),
        ("changes-push", Icon::ChevronUp, push, GitCommand::Push),
        (
            "changes-fetch",
            Icon::RefreshCw,
            tr!("workbench-changes-fetch"),
            GitCommand::Fetch,
        ),
    ]
}

/// How many pixels an em of a monospace font is per pixel of its size, near
/// enough to place the placeholder where the box's text starts.
const EM_PER_FONT_SIZE: f32 = 0.6;

/// Where the box's text starts, in ems: an editor's with no gutter.
const NO_GUTTER_LEFT_EMS: f32 = 0.5;

/// The UI's font family, which the placeholder and counter are set in
/// rather than the box's editor font.
fn ui_family(cx: &App) -> SharedString {
    (cx.try_global::<FontFamilies>().cloned().unwrap_or_default()).family(FamilySlot::Ui, cx)
}

/// How many rows tall the box is to show `rows` of text unscrolled with
/// the caret on the last: an editor scrolls to keep its caret a third of
/// its height, or 3 rows if less, from the bottom edge.
/// At least [`BOX_MIN_ROWS`], and at most [`BOX_ROWS`], where a long
/// message scrolls.
fn box_rows(rows: u32) -> f32 {
    let rows = rows as f32;
    ((rows * 1.5).min(rows + 3.))
        .max(BOX_MIN_ROWS as f32)
        .min(BOX_ROWS as f32)
}

/// The empty box's placeholder, and whether it's the warning a commit
/// refused for an empty message leaves until the box is edited. None once
/// the box has text.
fn commit_placeholder(commit: &CommitBox, cx: &App) -> Option<(SharedString, bool)> {
    if !commit.editor.read(cx).model().text().is_empty() {
        return None;
    }
    Some(match commit.refused_at.is_some() {
        true => (tr!("workbench-changes-enter-a-message"), true),
        false => (tr!("workbench-changes-message"), false),
    })
}

/// The warning under the box after a commit was refused for a message of
/// only blanks or comments, until the box is edited; the warning for an
/// empty box is its placeholder.
fn commit_warning(commit: &CommitBox, cx: &App) -> Option<SharedString> {
    let empty = commit.editor.read(cx).model().text().is_empty();
    (commit.refused_at.is_some() && !empty).then(|| tr!("workbench-changes-enter-a-message"))
}

/// The Commit button as drawn: its label, the key that commits from the
/// box, if bound, and whether it's enabled.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct CommitButton {
    pub(crate) label: Text,
    pub(crate) key: Option<SharedString>,
    pub(crate) enabled: bool,
}

impl CommitButton {
    /// Its text: its label, and its key after it while it can commit.
    pub(crate) fn text(&self) -> Text {
        match (&self.key, self.enabled) {
            (Some(key), true) => text!(
                "workbench-changes-commit-with-key",
                label = self.label.resolve().to_string(),
                key = key.to_string()
            ),
            _ => self.label.clone(),
        }
    }
}

/// The Commit button with `staged` files staged in the repository:
/// "Commit 1 file" ("Commit" with none, as committing then asks to stage
/// everything; "Amend" while Amend is checked; "Committing…" while a commit
/// runs), with the key that commits from the box. Not enabled while the
/// message is blank and Amend isn't checked, nor while committing.
fn commit_button(commit: &CommitBox, staged: usize, cx: &App) -> CommitButton {
    let blank = box_text(commit.editor.read(cx)).trim().is_empty();
    let committing = commit.committing.is_some();
    let enabled = !committing && (commit.amend || !blank);
    let label = match (committing, commit.amend) {
        (true, _) => text!("workbench-changes-committing"),
        (false, true) => text!("workbench-changes-commit-amend"),
        (false, false) => text!("workbench-changes-commit", count = staged),
    };
    CommitButton {
        label,
        key: commit_key(cx).map(SharedString::from),
        enabled,
    }
}

/// The key that commits from the box, as this platform prints it: the
/// first single key the keymap binds to [`COMMIT_COMMAND`] in the box, read
/// now so it follows reloads.
fn commit_key(cx: &App) -> Option<String> {
    KeyHints::in_contexts(&[crate::KEY_CONTEXT, KEY_CONTEXT, fe_gpui::KEY_CONTEXT])
        .single(COMMIT_COMMAND, cx)
}

/// Where `root` is in the working tree at `workdir`, through symlinks and
/// `..`: `None` if it isn't in it. Spelled as given if either is gone.
pub(crate) fn locate(root: &Path, workdir: &Path) -> Option<Located> {
    let (prefix, resolved) = match (dunce::canonicalize(root), dunce::canonicalize(workdir)) {
        (Ok(root), Ok(resolved)) => (root.strip_prefix(&resolved).ok()?.to_owned(), resolved),
        _ => (
            root.strip_prefix(workdir).ok()?.to_owned(),
            workdir.to_owned(),
        ),
    };
    Some(Located {
        workdir: workdir.to_owned(),
        resolved,
        prefix,
    })
}

/// `path`, absolute, relative to `root`, if it's under it: directly, or
/// through the working tree `located` names, as found or resolved.
fn relative_to(root: &Path, located: Option<&Located>, path: &Path) -> Option<PathBuf> {
    if let Ok(relative) = path.strip_prefix(root) {
        return (!relative.as_os_str().is_empty()).then(|| relative.to_owned());
    }
    let located = located?;
    let relative = path
        .strip_prefix(&located.workdir)
        .or_else(|_| path.strip_prefix(&located.resolved))
        .ok()?
        .strip_prefix(&located.prefix)
        .ok()?;
    (!relative.as_os_str().is_empty()).then(|| relative.to_owned())
}

/// A status's letter in its row.
pub(crate) fn letter(kind: ChangeKind) -> &'static str {
    match kind {
        ChangeKind::Modified => "M",
        ChangeKind::Added => "A",
        ChangeKind::Deleted => "D",
        ChangeKind::Untracked => "U",
        ChangeKind::Conflicted => "C",
    }
}

/// A status letter's colour, the theme's `vcs.*` for its kind: never the
/// accent, which is selection and focus.
pub(crate) fn letter_color(kind: ChangeKind, cx: &App) -> Hsla {
    let vcs = cx.theme().colors.vcs;
    match kind {
        ChangeKind::Modified => vcs.modified,
        ChangeKind::Added => vcs.added,
        ChangeKind::Deleted => vcs.deleted,
        ChangeKind::Untracked => vcs.untracked,
        ChangeKind::Conflicted => vcs.conflict,
    }
}

/// The debug selector of the checkbox whose element ID is `id`.
fn checkbox_selector(id: &str) -> String {
    format!("change-checkbox:{id}")
}

/// The selected row's buttons and checkbox, by keyboard with vim off
/// (A11Y-16b): what fugitive's `s`, `u` and `X` do with vim on. A Merge
/// row stages as its checkbox does, asking about markers first; it can't
/// be unstaged or discarded. The header buttons' are `git.*` commands
/// already (`git.stage_all` and the rest).
#[kiln::command(context = "git_panel")]
impl GitPanel {
    /// Git: Stage Selected Row
    ///
    /// Stages the Changes panel's selected file, as its checkbox does.
    #[command(id = "git_panel.stage_row")]
    fn stage_row(&mut self, cx: &mut Cx<Self>) {
        self.act_on_selected(Action::Stage, cx.window, cx.cx);
    }

    /// Git: Unstage Selected Row
    ///
    /// Unstages the Changes panel's selected file, as its checkbox does.
    #[command(id = "git_panel.unstage_row")]
    fn unstage_row(&mut self, cx: &mut Cx<Self>) {
        self.act_on_selected(Action::Unstage, cx.window, cx.cx);
    }

    /// Git: Discard Selected Row
    ///
    /// Discards the changes to the Changes panel's selected file, as its
    /// Discard Changes button does, asking first.
    #[command(id = "git_panel.discard_row")]
    fn discard_row(&mut self, cx: &mut Cx<Self>) {
        self.act_on_selected(Action::Discard, cx.window, cx.cx);
    }
}

/// The bounds the panel's parts were last drawn at.
#[derive(Default)]
struct PanelLayout {
    /// The panel as shown: its viewport.
    panel: Rc<Cell<Bounds<gpui::Pixels>>>,
    /// All its content, which is taller than the panel where it scrolls.
    content: Rc<Cell<Bounds<gpui::Pixels>>>,
    /// The box with what's under it, down to its buttons.
    area: Rc<Cell<Bounds<gpui::Pixels>>>,
    /// The box itself.
    editor: Rc<Cell<Bounds<gpui::Pixels>>>,
    /// The rows the box was last drawn, clamped to what fits.
    rows: Cell<f32>,
}

/// An element that records its bounds in `cell` as it's laid out, to be
/// read by the next frame's drag.
fn measure(cell: &Rc<Cell<Bounds<gpui::Pixels>>>) -> AnyElement {
    let cell = cell.clone();
    canvas(move |bounds, _, _| cell.set(bounds), |_, _, _, _| {})
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .into_any_element()
}

/// The box's bottom edge, as dragged.
#[derive(Clone, Copy)]
struct BoxEdgeDrag;

/// A drag of the box's edge draws nothing at the pointer.
struct NoGhost;

impl Render for NoGhost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        gpui::Empty
    }
}

impl GitPanel {
    /// The most rows the box can be made, as the panel is drawn: the room
    /// it has less everything else the panel shows (the sync header, the
    /// commit area's padding and borders, the box's own edges, what's
    /// under it, a message over the list) and the list's least, and never
    /// less than [`BOX_MIN_ROWS`].
    fn box_rows_limit(&self, line_height: f32) -> u32 {
        let (panel, content) = (self.layout.panel.get(), self.layout.content.get());
        let (editor, drawn) = (self.layout.editor.get(), self.layout.rows.get());
        if panel.size.height <= px(0.) || editor.size.height <= px(0.) || drawn <= 0. {
            return BOX_ROWS;
        }
        let list = self.scroll.0.borrow().base_handle.bounds();
        // The content is the box, the list and the rest, in a column.
        let rest = f32::from(content.size.height - editor.size.height - list.size.height);
        // What the box measures beyond its rows: the extra pixel, less its
        // borders.
        let edges = f32::from(editor.size.height) - line_height * drawn;
        let room = f32::from(panel.size.height) - rest - edges - LIST_MIN_HEIGHT;
        ((room / line_height).floor().max(0.) as u32).max(BOX_MIN_ROWS)
    }

    /// Makes the box `rows` tall, as far as it can be.
    fn set_box_rows(&mut self, rows: u32, line_height: f32, cx: &mut Context<Self>) {
        let rows = rows.clamp(BOX_MIN_ROWS, self.box_rows_limit(line_height));
        if self.box_height != Some(rows) {
            self.box_height = Some(rows);
            cx.notify();
        }
    }

    fn on_box_edge_drag(
        &mut self,
        event: &DragMoveEvent<BoxEdgeDrag>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(line_height) = self.box_line_height(cx) else {
            return;
        };
        let top = self.layout.editor.get().top();
        let rows = f32::from(event.event.position.y - top) / line_height;
        self.set_box_rows(rows.round().max(0.) as u32, line_height, cx);
    }

    /// The box's rows now, drawn or not, and its line height.
    fn box_line_height(&self, cx: &App) -> Option<f32> {
        let theme = self.commit.as_ref()?.editor.read(cx).theme();
        Some(f32::from((theme.font_size * theme.line_height).round()))
    }

    /// Focuses the box's bottom edge, which the arrow keys then resize.
    #[cfg(test)]
    pub(crate) fn focus_box_edge(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.handle_focus.focus(window, cx);
    }

    /// The arrow keys, Home and End on the box's focused edge change its
    /// height by a row, to the least, or to the most.
    fn on_box_edge_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        let Some(line_height) = self.box_line_height(cx) else {
            return false;
        };
        // From the rows shown, which a shorter window may have clamped the
        // rows set to.
        let current = self.layout.rows.get().floor().max(0.) as u32;
        let rows = match event.keystroke.key.as_str() {
            "down" => current + 1,
            "up" => current.saturating_sub(1),
            "end" => u32::MAX,
            "home" => BOX_MIN_ROWS,
            _ => return false,
        };
        self.set_box_rows(rows, line_height, cx);
        true
    }
}

impl EventEmitter<GitPanelEvent> for GitPanel {}

impl Focusable for GitPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for GitPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Read when first shown, unless a run has started.
        if !self.read {
            self.refresh(cx);
        }
        self.ask_for_box(window, cx);
        if self.focus_out.is_none() {
            // Focus leaving the panel: a later `g` doesn't finish the `g`.
            self.focus_out = Some(cx.on_focus_out(&self.focus, window, |panel, _, _, _| {
                panel.pending_g = false;
            }));
        }
        if self.remote_watch.is_none() {
            self.remote_watch = Some(cx.observe_global::<git_remote::Running>(|_, cx| cx.notify()));
        }
        if self.lanes_followed.is_none() {
            self.list_lanes(cx);
        }
        let sync = self.render_sync(cx);
        let commit_box = self.render_commit_box(window, cx);
        let ui = fe_ui::ui_theme(cx);
        let list = uniform_list(
            "change-rows",
            self.row_count(),
            cx.processor(|panel, range, window, cx| panel.render_rows(range, window, cx)),
        )
        .track_scroll(&self.scroll)
        .debug_selector(|| "change-list".into())
        .flex_1()
        .min_h(px(LIST_MIN_HEIGHT));
        let error = matches!(self.status, Status::Failed(_));
        // The panel scrolls as a whole where the box and the list's least
        // don't fit in it.
        let content = div()
            .relative()
            .w_full()
            .min_h_full()
            .flex()
            .flex_col()
            .child(measure(&self.layout.content))
            .children(sync)
            .children(commit_box)
            .when_some(self.message(), |panel, message| {
                let color = if error { ui.error_text } else { ui.muted_text };
                panel.child(
                    div()
                        .flex_none()
                        .px_3()
                        .py_2()
                        .text_color(color)
                        .child(message),
                )
            })
            .child(list);
        <Self as kiln::ViewCommands>::attach(div().id("changes-panel").track_focus(&self.focus), cx)
            .key_context(key_context(cx))
            .on_key_down(cx.listener(Self::on_key_down))
            .on_action(cx.listener(Self::on_run_command))
            .on_drag_move(cx.listener(Self::on_box_edge_drag))
            .debug_selector(|| "sidebar-panel".into())
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_y_scroll()
            .border_l_1()
            .border_color(ui.border)
            .bg(ui.panel_background)
            .text_color(ui.text)
            .text_size(px(12.))
            .child(measure(&self.layout.panel))
            .child(content)
    }
}

/// What the sync header shows, for tests: see [`GitPanel::sync_header`].
#[cfg(test)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SyncHeader {
    pub upstream: Option<String>,
    pub counts: Option<String>,
    pub buttons: Vec<(&'static str, String, bool)>,
}

/// What the tests hold and count of [`GitState`]'s status runs, which the
/// Changes panel's tests see too.
#[cfg(test)]
#[derive(Default)]
pub(crate) struct TestHooks {
    /// Runs started.
    started: usize,
    /// Runs that read the status, and of them those that read it off the
    /// main thread.
    ran: std::sync::Arc<std::sync::Mutex<(usize, usize)>>,
    /// While set, runs that have read the status wait for
    /// [`GitPanel::release_runs`] before they land.
    held: Option<Vec<futures::channel::oneshot::Sender<()>>>,
}

#[cfg(test)]
impl TestHooks {
    /// Counts a run started, and returns what it calls once it has read the
    /// status, and the gate it then awaits.
    pub(crate) fn started(
        &mut self,
        cx: &App,
    ) -> (
        impl FnOnce() + Send + 'static,
        impl Future<Output = ()> + Send + 'static,
    ) {
        self.started += 1;
        let (release, gate) = futures::channel::oneshot::channel();
        match &mut self.held {
            Some(held) => held.push(release),
            None => drop(release.send(())),
        }
        let gate = async move {
            gate.await.ok();
        };
        let ran = self.ran.clone();
        let executor = cx.background_executor().clone();
        let ran = move || {
            let mut ran = ran.lock().unwrap();
            ran.0 += 1;
            ran.1 += usize::from(!executor.is_main_thread());
        };
        (ran, gate)
    }

    /// Holds the runs started from now until [`Self::release`], once
    /// they've read the status.
    pub(crate) fn hold(&mut self) {
        self.held.get_or_insert_default();
    }

    /// Lets the held runs, and the ones started from now, land.
    pub(crate) fn release(&mut self) {
        for release in self.held.take().unwrap_or_default() {
            release.send(()).ok();
        }
    }

    /// Runs started, and runs that read the status and of them those off
    /// the main thread.
    pub(crate) fn runs(&self) -> (usize, (usize, usize)) {
        (self.started, *self.ran.lock().unwrap())
    }
}

/// A group as shown: its title, its count, and its rows' letters and paths
/// from the root.
#[cfg(test)]
pub(crate) type ShownGroup = (String, usize, Vec<(&'static str, String)>);

/// A lane group as shown: its lane, its header's title and link, and its
/// rows' paths and counts.
#[cfg(test)]
pub(crate) type ShownLaneGroup = (LaneId, String, String, Vec<(String, String)>);

/// A row as shown: its letter, name and directory, and whether it's dimmed.
#[cfg(test)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ShownRow {
    pub letter: &'static str,
    pub name: String,
    pub directory: String,
    pub dimmed: bool,
}

#[cfg(test)]
impl GitPanel {
    /// Holds the runs started from now until [`Self::release_runs`], once
    /// they've read the status.
    pub(crate) fn hold_runs(&mut self) {
        self.test.borrow_mut().hold();
    }

    /// Lets the held runs, and the ones started from now, land.
    pub(crate) fn release_runs(&mut self) {
        self.test.borrow_mut().release();
    }

    /// Runs started.
    pub(crate) fn runs_started(&self) -> usize {
        self.test.borrow().runs().0
    }

    /// Runs that read the status, and of them those off the main thread.
    pub(crate) fn runs_ran(&self) -> (usize, usize) {
        self.test.borrow().runs().1
    }

    pub(crate) fn is_running(&self) -> bool {
        self.running.is_some()
    }

    /// What the tests hold and count, shared with the git state.
    pub(crate) fn test_hooks(&self) -> std::rc::Rc<std::cell::RefCell<TestHooks>> {
        self.test.clone()
    }

    pub(crate) fn shown_rows(&self) -> Vec<ShownRow> {
        self.entries
            .iter()
            .map(|entry| ShownRow {
                letter: letter(entry.kind),
                name: entry
                    .relative
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                directory: entry
                    .relative
                    .parent()
                    .map(|dir| crate::tests::slashed(dir.display().to_string()))
                    .unwrap_or_default(),
                dimmed: entry.kind == ChangeKind::Deleted,
            })
            .collect()
    }

    /// Each group shown, in order: its title, its count, and its rows'
    /// letters and paths from the root; a lane's rows have no letter.
    pub(crate) fn groups(&self) -> Vec<ShownGroup> {
        self.headed()
            .map(|group| {
                let range = self.group_range(group);
                let rows = match group {
                    Group::Lane(id) => (self.lanes.iter())
                        .filter(|lane| lane.id == id)
                        .flat_map(|lane| &lane.files)
                        .map(|file| {
                            let shown = file.relative.display().to_string();
                            ("", crate::tests::slashed(shown))
                        })
                        .collect(),
                    _ => (self.entries[range.clone()].iter())
                        .map(|entry| {
                            let shown = entry.relative.display().to_string();
                            (letter(entry.kind), crate::tests::slashed(shown))
                        })
                        .collect(),
                };
                (self.title(group).to_string(), range.len(), rows)
            })
            .collect()
    }

    /// Each lane group shown, in order: its lane, its header's title and
    /// link, and its rows' paths from the root, lines added and removed and
    /// undecided count, as their text shows them.
    pub(crate) fn lane_groups(&self) -> Vec<ShownLaneGroup> {
        (self.lanes.iter())
            .map(|lane| {
                let rows = (lane.files.iter())
                    .map(|file| {
                        let path = crate::tests::slashed(file.relative.display().to_string());
                        let added = tr!("workbench-changes-lane-added", count = file.added);
                        let removed = tr!("workbench-changes-lane-removed", count = file.removed);
                        let pending = tr!("workbench-changes-lane-pending", count = file.pending);
                        let shown = format!("{added} {removed} {pending}");
                        (path, shown)
                    })
                    .collect();
                let title = self.title(Group::Lane(lane.id)).to_string();
                let review = tr!("workbench-changes-review").to_string();
                (lane.id, title, review, rows)
            })
            .collect()
    }

    /// The index of lane `id`'s file `at` among the files, as
    /// [`Self::selected`] and [`Self::button_selector`] take it.
    pub(crate) fn lane_file_index(&self, id: LaneId, at: usize) -> usize {
        self.group_range(Group::Lane(id)).start + at
    }

    /// The debug selector of lane `id`'s Review link.
    pub(crate) fn review_link_selector(&self, id: LaneId) -> String {
        review_selector(id)
    }

    /// The lane headers' titles and Review links the last frames drew,
    /// with their colours; and forgets them.
    pub(crate) fn take_drawn_lane_text(&self) -> Vec<(SharedString, Hsla)> {
        self.drawn_lane_text.take()
    }

    /// The debug selector of the button for `action` on file `ix`'s row, or
    /// with `ix` `None` on `group`'s header: for staging or unstaging, the
    /// row's checkbox.
    pub(crate) fn button_selector(
        &self,
        ix: Option<usize>,
        group: Group,
        action: Action,
    ) -> String {
        let at = match ix {
            Some(ix) => self.row_of(ix),
            None => (0..self.row_count())
                .find(|at| self.row(*at) == Some(Row::Header(group)))
                .unwrap_or(usize::MAX),
        };
        match action {
            Action::Stage | Action::Unstage => checkbox_selector(&self.checkbox_id(at)),
            Action::OpenFile | Action::Discard => {
                format!("icon-button:{}", self.button_id(at, action))
            }
            Action::ReviewLane => match group {
                Group::Lane(id) => review_selector(id),
                _ => String::new(),
            },
        }
    }

    /// Whether file `ix`'s checkbox, or with `ix` `None` `group`'s header's,
    /// is checked.
    pub(crate) fn checked(&self, ix: Option<usize>, group: Group) -> bool {
        match ix {
            Some(ix) => (self.entries.get(ix)).is_some_and(|entry| entry.group.staged()),
            None => group.staged(),
        }
    }

    /// The buttons a row of file `ix`, or `group`'s header, has beside its
    /// checkbox.
    pub(crate) fn row_buttons(&self, ix: Option<usize>, group: Group) -> Vec<Action> {
        match ix.map(|ix| (ix, self.entries.get(ix))) {
            Some((_, Some(entry))) => {
                row_actions(entry.group, entry.kind == ChangeKind::Deleted).to_vec()
            }
            Some((ix, None)) => row_actions(self.group_of(ix), false).to_vec(),
            None => header_actions(group).to_vec(),
        }
    }

    /// The paths a row would open, in row order.
    pub(crate) fn paths(&self) -> Vec<PathBuf> {
        self.entries
            .iter()
            .map(|entry| entry.path.clone())
            .collect()
    }

    /// The box's placeholder, and whether it's the warning a refused empty
    /// message leaves, if it has one.
    pub(crate) fn commit_placeholder(&self, cx: &App) -> Option<(SharedString, bool)> {
        commit_placeholder(self.commit.as_ref()?, cx)
    }

    /// The placeholder last drawn over the box, and its font family; and
    /// forgets it, so the next draw's is seen.
    pub(crate) fn take_drawn_placeholder(&self) -> Option<(SharedString, SharedString)> {
        self.drawn_placeholder.take()
    }

    /// The counter last drawn in the box's corner, its colour and family;
    /// and forgets it, so the next draw's is seen.
    pub(crate) fn take_drawn_counter(&self) -> Option<(SharedString, Hsla, SharedString)> {
        self.drawn_counter.take()
    }

    /// Draft from diff's button as last drawn; and forgets it, so the next
    /// draw's is seen.
    #[cfg(test)]
    pub(crate) fn take_drawn_draft(&self) -> Option<DrawnDraft> {
        self.drawn_draft.take()
    }

    /// The box's counter: the caret row's characters, and whether that's
    /// over the limit.
    pub(crate) fn commit_counter(&self, cx: &App) -> Option<(usize, bool)> {
        counter(self.commit.as_ref()?.editor.read(cx))
    }

    /// The warning under the box, if any.
    pub(crate) fn commit_warning(&self, cx: &App) -> Option<SharedString> {
        commit_warning(self.commit.as_ref()?, cx)
    }

    /// Whether Amend is checked.
    pub(crate) fn amend_checked(&self) -> bool {
        self.commit.as_ref().is_some_and(|commit| commit.amend)
    }

    /// What the sync header shows: the upstream, the counts, and each
    /// button's id, accessible name and whether it's on. None while it's
    /// hidden.
    pub(crate) fn sync_header(&self, cx: &App) -> Option<SyncHeader> {
        if self.git_off() {
            return None;
        }
        let sync = self.sync.as_ref()?;
        let on = !self.remote_busy(cx);
        let buttons = (sync_buttons(sync).into_iter())
            .map(|(id, _, name, _)| (id, name.to_string(), on))
            .collect();
        Some(SyncHeader {
            upstream: (sync.upstream.as_ref()).map(|upstream| upstream.name.clone()),
            counts: git::sync_counts(sync.upstream.as_ref()),
            buttons,
        })
    }

    /// The Commit button's label and whether it's enabled.
    pub(crate) fn commit_button_state(&self, cx: &App) -> Option<(SharedString, bool)> {
        let button = self.commit_button(cx)?;
        Some((button.label.resolve(), button.enabled))
    }

    /// The Commit button as it's drawn.
    pub(crate) fn commit_button(&self, cx: &App) -> Option<CommitButton> {
        Some(commit_button(
            self.commit.as_ref()?,
            self.staged_in_repository(),
            cx,
        ))
    }

    /// Whether the box's command line is open.
    pub(crate) fn commit_line_open(&self) -> bool {
        (self.commit.as_ref()).is_some_and(|commit| commit.line_open.is_some())
    }

    /// The input of the box's open command line.
    pub(crate) fn commit_line_input(&self) -> Option<Entity<TextInput>> {
        let commit = self.commit.as_ref()?;
        commit.line_open.and(commit.line.clone())
    }

    /// What shows in place of the rows, if anything.
    pub(crate) fn message_text(&self) -> Option<String> {
        self.message()
    }

    pub(crate) fn selected(&self) -> Option<usize> {
        self.selected
    }

    /// The debug selector of file `ix`'s status letter.
    pub(crate) fn letter_selector(&self, ix: usize) -> String {
        format!("change-letter:{}", self.row_of(ix))
    }

    /// Where file `ix`'s row was laid out in the last frame, from the list's
    /// bounds, scroll offset and measured row height.
    pub(crate) fn row_bounds(&self, ix: usize) -> Option<gpui::Bounds<gpui::Pixels>> {
        self.list_row_bounds(self.row_of(ix))
    }

    /// The list's viewport in the last frame.
    pub(crate) fn list_viewport(&self) -> gpui::Bounds<gpui::Pixels> {
        self.scroll.0.borrow().base_handle.bounds()
    }

    /// The panel's own viewport in the last frame, which scrolls as a
    /// whole where the box and the list's least don't fit.
    pub(crate) fn panel_viewport(&self) -> gpui::Bounds<gpui::Pixels> {
        self.layout.panel.get()
    }

    /// Where the header of `group` was laid out in the last frame.
    pub(crate) fn header_bounds(&self, group: Group) -> Option<gpui::Bounds<gpui::Pixels>> {
        let at = (0..self.row_count()).find(|at| self.row(*at) == Some(Row::Header(group)))?;
        self.list_row_bounds(at)
    }

    /// Where row `at` of the list was laid out in the last frame.
    fn list_row_bounds(&self, at: usize) -> Option<gpui::Bounds<gpui::Pixels>> {
        let count = self.row_count();
        let state = self.scroll.0.borrow();
        let list = state.base_handle.bounds();
        let height = state.last_item_size?.contents.height / count as f32;
        let top = list.origin.y + state.base_handle.offset().y + height * at as f32;
        Some(gpui::Bounds::new(
            gpui::point(list.origin.x, top),
            gpui::size(list.size.width, height),
        ))
    }
}

#[cfg(test)]
#[path = "git_panel_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "git_panel_groups_tests.rs"]
mod git_panel_groups_tests;

#[cfg(test)]
#[path = "git_panel_vim_nav_tests.rs"]
mod git_panel_vim_nav_tests;
