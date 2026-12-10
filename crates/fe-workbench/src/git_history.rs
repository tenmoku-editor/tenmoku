//! The active file's git history, as fugitive's `:0Gclog` lists it:
//! `git.file_history` ("Git: File History"), typed as `:0Gclog`, `:Gclog %`
//! or `:Gclog -- %`, shows the History panel on the right dock with the
//! commits that changed the file, newest first, following renames
//! ([`Repo::file_log`], at most [`LIMIT`]), read on the background
//! executor. `:Gclog` with no range or argument, and `:Gclog --all`, are
//! the repository's log ([`git_log`]); its other forms answer `Not supported
//! yet: :<line>`.
//!
//! The list is a snapshot: running the command again reads it again, for
//! the file active then. Each row has the commit's short id and summary,
//! then its author and how long ago it was made, in the muted colour, and
//! for a rename the path it was renamed from.
//!
//! Opening a row (a click, Enter, or `o` with vim on) opens the commit's
//! change to the file in a [`DiffView`] tab, both sides read-only: the
//! file at the commit's parent (under its old name, for a rename; empty
//! for a root commit or one that added it) on the left, titled `<short>^`,
//! and at the commit on the right, titled `<short>` (empty for one that
//! deleted it). Opening it again shows that tab. The tab opens in the pane
//! active when it was asked for, and is shown and focused only if it's still
//! the last open asked for and nothing was navigated to meanwhile, as
//! `git_diff`'s diffs are. The sides' host commands (`:q`) are the diff
//! view's, as `git_diff` takes them.
//!
//! The rows are a kiln-ui [`List`], which takes their keys: up and down move
//! the selection and Enter opens; with vim on (the panel's key context then
//! has the `vim` flag), `j` and `k` move, `g g` and `G` go to the first and
//! last row and `o` opens. `q`, with vim on, hides the dock, focusing the
//! active editor.

use std::{
    collections::HashMap,
    ops::Range,
    path::{Path, PathBuf},
    sync::Arc,
};

use fe_buffer::Buffer;
use fe_editor::EditorModel;
use fe_git::{FileCommit, Grant, Repo};
use fe_gpui::{DiffSide, DiffView};
use fe_ui::{List, OwnedRows, ROW_HEIGHT, RowState, RowsOwner};
use gpui::{
    AnyElement, App, AppContext as _, Context, ElementId, Entity, EntityId, FocusHandle, Focusable,
    Global, InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, Render,
    ScrollStrategy, SharedString, Styled as _, WeakEntity, Window, div,
    prelude::FluentBuilder as _, px,
};
use kiln_l10n::tr;
use kiln_shell::PaneView as _;

use super::{GitCommand, GitOp, Owner, commit_rows, git_log, git_untrusted};
use crate::workbench::toast::{self, Toast};
use crate::{Pane, Workbench, dock::DockOp, git};

/// A file's git history in the sidebar: on the rail once it has shown; focused
/// when shown, as its rows take keys.
pub(crate) const SIDEBAR: crate::dock::SidebarPanel = crate::dock::SidebarPanel {
    panel: crate::DockPanel::new("history"),
    name: "History",
    icon: fe_ui::Icon::FileClock,
    show_command: "git.file_history",
    show_op: crate::dock::DockOp::ShowHistory,
    order: 70,
    always_on_rail: false,
    focus_on_show: true,
};

/// The most commits listed.
pub(crate) const LIMIT: usize = 1000;

/// The key context the panel's element sets.
const KEY_CONTEXT: &str = "history_panel";

/// Runs `op`, `git.file_history`: see the module docs.
pub(super) fn run(
    workbench: &mut Workbench,
    op: GitOp,
    window: &mut Window,
    cx: &mut Context<Workbench>,
) {
    if op.typed && !is_file_form(&op) {
        if let Some(command) = log_form(&op) {
            return git_log::run(workbench, GitOp { command, ..op }, window, cx);
        }
        let text = tr!(
            "workbench-git-not-supported-yet",
            what = format!(":{}", typed_line(&op))
        )
        .to_string();
        return workbench.fail_git_op(&op, text, cx);
    }
    workbench.show_file_history(op, window, cx);
}

/// Whether `op`, typed as `:Gclog`, is a form for the file: `:0Gclog`,
/// `:Gclog %` or `:Gclog -- %`.
fn is_file_form(op: &GitOp) -> bool {
    match &op.range {
        Some(range) => *range == (0..0) && op.args.is_empty(),
        None => op.args == "%" || op.args == "-- %",
    }
}

/// The log command `op`, typed as `:Gclog`, is a form of: `git.log` with no
/// range or argument, `git.log_all` for `:Gclog --all`.
fn log_form(op: &GitOp) -> Option<GitCommand> {
    match op.args.as_str() {
        _ if op.range.is_some() => None,
        "" => Some(GitCommand::Log),
        "--all" => Some(GitCommand::LogAll),
        _ => None,
    }
}

/// The line `op` was typed as, its range as rows from 1.
fn typed_line(op: &GitOp) -> String {
    let range = match &op.range {
        None => String::new(),
        Some(range) if range.is_empty() => range.start.to_string(),
        Some(Range { start, end }) if *end == start + 1 => end.to_string(),
        Some(Range { start, end }) => format!("{},{end}", start + 1),
    };
    let line = [&range, kiln_l10n::verbatim!("Gclog "), op.args.as_str()].concat();
    line.trim_end().to_owned()
}

/// The name a tab gives `path`.
fn file_name(path: &Path) -> String {
    (path.file_name()).map_or_else(
        || path.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    )
}

/// What reading a file's history found: its repository and the commits
/// that changed it, none outside a repository, or the error's message.
type Found = Result<Option<(Arc<Repo>, Vec<FileCommit>)>, String>;

/// The repository of the file at `path` and the commits that changed it,
/// or none outside a repository, its git run under `grant`, which the
/// repository keeps for the commits opened from it. Runs on the background
/// executor.
fn read_log(path: &Path, grant: &Grant) -> Found {
    let real = git::resolve(path);
    let Some(folder) = real.ancestors().skip(1).find(|folder| folder.is_dir()) else {
        return Ok(None);
    };
    let Some(repo) = Repo::discover_with(folder, grant).map_err(|error| error.to_string())? else {
        return Ok(None);
    };
    let commits = (repo.file_log(&real, LIMIT)).map_err(|error| error.to_string())?;
    Ok(Some((Arc::new(repo), commits)))
}

/// The texts of `commit`'s file at its parent and at it, empty where it
/// isn't there. Runs on the background executor.
fn read_change(repo: &Repo, commit: &FileCommit) -> Result<(String, String), String> {
    let id = &commit.commit.id;
    let parent = repo.parent(id).map_err(|error| error.to_string())?;
    let before = commit.from.as_deref().unwrap_or(&commit.path);
    let left = match parent {
        Some(parent) => repo.text_at(&parent, before),
        None => Ok(None),
    };
    let left = left.map_err(|error| error.to_string())?;
    let right = repo.text_at(id, &commit.path);
    let right = right.map_err(|error| error.to_string())?;
    Ok((left.unwrap_or_default(), right.unwrap_or_default()))
}

/// A read-only side titled `title` over `text`.
fn fixed_side(title: impl Into<SharedString>, text: &str) -> DiffSide {
    let buffer = Buffer::from_file_contents(text);
    DiffSide::new(title, EditorModel::new(buffer, None)).read_only()
}

/// The op of a click or key in the panel, answered in a toast.
fn clicked() -> GitOp {
    GitOp {
        command: GitCommand::FileHistory,
        args: String::new(),
        range: None,
        editor: None,
        typed: false,
    }
}

/// The commits' diff views opened, in any window, and each workbench's
/// opens asked for.
#[derive(Default)]
struct Opened {
    /// Each one's commit id, file and view.
    views: Vec<(String, PathBuf, WeakEntity<DiffView>)>,
    /// The opens asked for, by workbench: one window's don't cancel
    /// another's.
    asks: HashMap<EntityId, Asks>,
}

/// A workbench's opens asked for.
#[derive(Default)]
struct Asks {
    /// Bumped by each open asked for: only the last is shown as it lands.
    asked: u64,
    /// Numbers the reads started.
    requests: u64,
    /// The reads under way.
    reads: Vec<Read>,
}

/// A diff being read for one or more opens of it asked for in a pane in
/// one state: they share the read, and what the last asked for.
struct Read {
    request: u64,
    commit: String,
    path: PathBuf,
    pane: WeakEntity<Pane>,
    /// The pane's navigations and file opens when asked.
    navigations: u64,
    opens: u64,
    /// The last open of it asked for.
    asked: u64,
    /// Whether one of the opens was for the preview tab, whose place it
    /// takes.
    replace: bool,
    /// Whether one of the opens was to stay.
    keep: bool,
}

impl Global for Opened {}

impl Workbench {
    /// Lists the history of `op`'s editor's file in the History panel, made
    /// now if it hasn't been, and shows it.
    fn show_file_history(&mut self, op: GitOp, window: &mut Window, cx: &mut Context<Self>) {
        let path = (op.editor.as_ref())
            .and_then(|editor| editor.read(cx).model().path().map(Path::to_owned));
        let Some(path) = path else {
            return self.fail_git_op(&op, tr!("workbench-git-no-file-name").to_string(), cx);
        };
        let panel = match self.dock.read(cx).history().cloned() {
            Some(panel) => panel,
            None => {
                let workbench = cx.weak_entity();
                let panel = cx.new(|cx| HistoryPanel::new(workbench, cx));
                self.dock
                    .update(cx, |dock, cx| dock.set_history(panel.clone(), cx));
                panel
            }
        };
        let Some(grant) = self.git_trust(cx) else {
            return self.fail_git_op(&op, git_untrusted(), cx);
        };
        let root = self.root.clone();
        panel.update(cx, |panel, cx| panel.list(path, root, op, grant, cx));
        self.run_dock_op(DockOp::ShowHistory, window, cx);
    }

    /// The pane and tab of this window's diff view of `commit`'s change to
    /// its file, if one is open.
    fn commit_diff(&self, commit: &FileCommit, cx: &mut App) -> Option<(Entity<Pane>, usize)> {
        let opened = &mut cx.default_global::<Opened>().views;
        opened.retain(|(.., view)| view.upgrade().is_some());
        let views: Vec<Entity<DiffView>> = (opened.iter())
            .filter(|(id, path, _)| *id == commit.commit.id && *path == commit.path)
            .filter_map(|(.., view)| view.upgrade())
            .collect();
        views.into_iter().find_map(|view| {
            self.panes(cx).into_iter().find_map(|pane| {
                let tabs = pane.read(cx).tabs();
                let ix = (tabs.iter()).position(|tab| tab.item().downcast_ref() == Some(&view))?;
                Some((pane.clone(), ix))
            })
        })
    }

    /// Shows tab `ix` of `pane`, focused.
    fn show_tab(
        &mut self,
        pane: Entity<Pane>,
        ix: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.activate(pane.clone(), window, cx);
        pane.update(cx, |pane, cx| pane.activate(ix, window, cx));
    }

    /// Opens `commit`'s change to its file, read from `repo`, in a diff view
    /// tab of the active pane, or shows the one open: see the module docs.
    pub(super) fn open_commit(
        &mut self,
        repo: Arc<Repo>,
        commit: FileCommit,
        preview: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Read only while the root's trusted, git being its own program.
        let Some(trust) = self.git_trust(cx) else {
            return toast::show(cx, Toast::info(git_untrusted()));
        };
        let me = cx.entity_id();
        // Asked for, even if it's open: an open still being read is no
        // longer the last.
        let asks = (cx.default_global::<Opened>().asks).entry(me).or_default();
        asks.asked += 1;
        let asked = asks.asked;
        if let Some((pane, ix)) = self.commit_diff(&commit, cx) {
            if !preview {
                pane.update(cx, |pane, cx| pane.pin_item(ix, cx));
            }
            return self.show_tab(pane, ix, window, cx);
        }
        let pane = self.active.clone();
        let (navigations, opens) = {
            let state = pane.read(cx);
            (state.navigations(), state.open_serial())
        };
        let asks = (cx.default_global::<Opened>().asks).entry(me).or_default();
        // The same diff already being read for this pane as it is now: the
        // read is shared, and takes this open's place as the last.
        let shared = asks.reads.iter_mut().find(|read| {
            (read.commit == commit.commit.id && read.path == commit.path)
                && read.pane.upgrade().is_some_and(|other| other == pane)
                && (read.navigations, read.opens) == (navigations, opens)
        });
        if let Some(read) = shared {
            read.asked = asked;
            read.replace |= preview;
            read.keep |= !preview;
            return;
        }
        asks.requests += 1;
        let request = asks.requests;
        asks.reads.push(Read {
            request,
            commit: commit.commit.id.clone(),
            path: commit.path.clone(),
            pane: pane.downgrade(),
            navigations,
            opens,
            asked,
            replace: preview,
            keep: !preview,
        });
        let at = commit.clone();
        let read = cx.background_spawn(async move {
            if !trust.is_live() {
                return Err(git_untrusted());
            }
            read_change(&repo, &at)
        });
        cx.spawn_in(window, async move |workbench, cx| {
            let read = read.await;
            (workbench.update_in(cx, |workbench, window, cx| {
                workbench.land_commit(commit, read, request, window, cx)
            }))
            .ok();
        })
        .detach();
    }

    /// Whether the open `read` is of is to be shown as it lands: it's the
    /// last asked for in this workbench, its pane is still the active one,
    /// and nothing was navigated to or opened there meanwhile.
    fn may_show_commit(&self, read: &Read, cx: &mut App, me: EntityId) -> bool {
        let last = (cx.default_global::<Opened>().asks.get(&me))
            .is_some_and(|asks| asks.asked == read.asked);
        last && (read.pane.upgrade()).is_some_and(|pane| {
            let state = pane.read(cx);
            pane == self.active
                && state.navigations() == read.navigations
                && state.open_serial() == read.opens
        })
    }

    /// Opens the diff view of `commit`, its texts as `read` read them, in
    /// `landing`'s pane (or the active pane, if that's gone), shown if
    /// [`Workbench::may_show_commit`]; else it waits in its tab.
    fn land_commit(
        &mut self,
        commit: FileCommit,
        read: Result<(String, String), String>,
        request: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let me = cx.entity_id();
        let asks = (cx.default_global::<Opened>().asks).entry(me).or_default();
        let Some(at) = asks.reads.iter().position(|read| read.request == request) else {
            return;
        };
        let state = asks.reads.remove(at);
        let (left, right) = match read {
            Ok(texts) => texts,
            Err(answer) => return self.fail_git_op(&clicked(), answer, cx),
        };
        // Before its tab's added, which may count as a navigation.
        let show = self.may_show_commit(&state, cx, me);
        // Opened meanwhile.
        if let Some((pane, ix)) = self.commit_diff(&commit, cx) {
            if state.keep {
                pane.update(cx, |pane, cx| pane.pin_item(ix, cx));
            }
            if show {
                self.show_tab(pane, ix, window, cx);
            }
            return;
        }
        // A preview that's no longer the latest open is dropped: the one
        // that replaced it is the preview.
        if !state.keep && !show {
            return;
        }
        let short = &commit.commit.short;
        let left = fixed_side(
            tr!("workbench-git-log-parent-rev", short = short.as_str()),
            &left,
        );
        let right = fixed_side(short.clone(), &right);
        let name = file_name(&commit.path);
        let compared = commit.path.clone();
        let diff = cx.new(|cx| DiffView::new(name, left, right, cx).with_compared_path(compared));
        let sides = {
            let view = diff.read(cx);
            [view.left().clone(), view.right().clone()]
        };
        for side in &sides {
            self.own_editor(side, Owner::DiffView(diff.downgrade()));
        }
        let opened = &mut cx.default_global::<Opened>().views;
        opened.push((commit.commit.id.clone(), commit.path, diff.downgrade()));
        let pane = (state.pane.upgrade())
            .filter(|pane| self.panes(cx).contains(pane))
            .unwrap_or_else(|| self.active.clone());
        let ix = pane.update(cx, |pane, cx| {
            let ix = if show && state.replace {
                pane.replace_preview(Box::new(diff.clone()), cx)
            } else {
                pane.pane_mut().push(Box::new(diff.clone()), cx)
            };
            if show && state.replace && state.keep {
                pane.pin_item(ix, cx);
            }
            pane.items_changed(cx);
            cx.notify();
            ix
        });
        if show {
            self.show_tab(pane, ix, window, cx);
        }
    }
}

/// What the panel shows in place of the list, or the list.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Status {
    /// Nothing listed yet, or the list being read.
    Reading,
    NotARepository,
    /// The error's message.
    Failed(String),
    Listed,
}

/// The History panel: see the module docs.
pub(crate) struct HistoryPanel {
    workbench: WeakEntity<Workbench>,
    /// The file listed's name.
    name: Option<String>,
    /// What renamed-from paths show relative to, if they're under it.
    root: Option<PathBuf>,
    status: Status,
    /// The repository the list was read from.
    repo: Option<Arc<Repo>>,
    commits: Vec<FileCommit>,
    /// When the list landed, for how long ago each commit was.
    now: i64,
    /// The rows: their selection, keys and scrolling.
    list: Entity<List<OwnedRows<Self>>>,
    /// The last read started's number: only it lands.
    read: u64,
    /// The list's.
    focus: FocusHandle,
    /// The list's selection, for the tests.
    #[cfg(test)]
    selection: std::rc::Rc<dyn Fn() -> Option<usize>>,
}

impl HistoryPanel {
    fn new(workbench: WeakEntity<Workbench>, cx: &mut Context<Self>) -> Self {
        let rows = OwnedRows::new(cx.weak_entity()).confirm_on_click(true);
        let list = cx.new(|cx| List::new(rows, cx));
        let focus = list.focus_handle(cx);
        #[cfg(test)]
        let selection = list.read(cx).selection();
        Self {
            workbench,
            name: None,
            root: None,
            status: Status::Reading,
            repo: None,
            commits: Vec::new(),
            now: 0,
            list,
            read: 0,
            focus,
            #[cfg(test)]
            selection,
        }
    }

    /// The dock's title row: `History: <file name>`.
    pub(crate) fn title(&self, _: &App) -> SharedString {
        match &self.name {
            Some(name) => tr!("workbench-git-log-history-title-file", name = name.as_str()),
            None => tr!("workbench-git-log-history-title"),
        }
    }

    /// Reads the history of the file at `path` on the background executor,
    /// showing it loading until it lands; `op` is answered if it's outside
    /// a repository.
    fn list(
        &mut self,
        path: PathBuf,
        root: Option<PathBuf>,
        op: GitOp,
        grant: Grant,
        cx: &mut Context<Self>,
    ) {
        self.read += 1;
        let read = self.read;
        self.name = Some(file_name(&path));
        self.root = root;
        self.status = Status::Reading;
        self.repo = None;
        self.commits.clear();
        self.rows_changed(None, cx);
        let found = cx.background_spawn(async move { read_log(&path, &grant) });
        cx.spawn(async move |panel, cx| {
            let found = found.await;
            (panel.update(cx, |panel, cx| panel.land(read, found, op, cx))).ok();
        })
        .detach();
        cx.notify();
    }

    /// Shows the list read `read` found, unless a later read started.
    fn land(&mut self, read: u64, found: Found, op: GitOp, cx: &mut Context<Self>) {
        if read != self.read {
            return;
        }
        self.now = commit_rows::now();
        match found {
            Ok(Some((repo, commits))) => {
                self.status = Status::Listed;
                self.repo = Some(repo);
                let selected = (!commits.is_empty()).then_some(0);
                self.commits = commits;
                self.rows_changed(selected, cx);
                let list = self.list.read(cx);
                list.scroll_handle().scroll_to_item(0, ScrollStrategy::Top);
            }
            Ok(None) => {
                self.status = Status::NotARepository;
                if let Some(workbench) = self.workbench.upgrade() {
                    workbench.update(cx, |workbench, cx| {
                        workbench.fail_git_op(
                            &op,
                            tr!("workbench-git-not-a-repository").to_string(),
                            cx,
                        )
                    });
                }
            }
            Err(error) => self.status = Status::Failed(error),
        }
        cx.notify();
    }

    /// What shows in place of the list, if anything.
    fn message(&self) -> Option<String> {
        Some(match &self.status {
            Status::Reading => tr!("workbench-git-log-loading").to_string(),
            Status::NotARepository => tr!("workbench-git-not-a-repository").to_string(),
            Status::Failed(error) => error.clone(),
            Status::Listed if self.commits.is_empty() => tr!(
                "workbench-git-log-history-no-commits",
                name = self.name.as_deref().unwrap_or_default()
            )
            .to_string(),
            Status::Listed => return None,
        })
    }

    /// Whether the list stopped at [`LIMIT`], which its last row says.
    fn limited(&self) -> bool {
        self.commits.len() >= LIMIT
    }

    /// `path`, as a rename's row shows it: from the root, if it's under it,
    /// else from the repository's working tree.
    fn display_path(&self, path: &Path) -> String {
        let root = self.root.as_deref();
        let bases = [root.map(Path::to_owned), root.map(git::resolve)];
        let workdir = self.repo.as_deref().map(|repo| repo.workdir().to_owned());
        let relative = (bases.into_iter().chain([workdir]).flatten())
            .find_map(|base| Some(path.strip_prefix(base).ok()?.to_owned()));
        relative.as_deref().unwrap_or(path).display().to_string()
    }

    /// Row `ix`'s texts: `<short>  <summary>`, `<author>, <time ago>`, and
    /// for a rename `renamed from <old path>`; or the limit's row.
    fn row_texts(&self, ix: usize) -> Option<Vec<String>> {
        let Some(entry) = self.commits.get(ix) else {
            return (self.limited() && ix == self.commits.len()).then(|| {
                vec![tr!("workbench-git-log-history-limit", limit = LIMIT as u64).to_string()]
            });
        };
        let mut texts = commit_rows::texts(&entry.commit, self.now).to_vec();
        if let Some(from) = entry.from.as_deref().filter(|from| *from != entry.path) {
            texts.push(
                tr!(
                    "workbench-git-log-history-renamed-from",
                    path = self.display_path(from)
                )
                .to_string(),
            );
        }
        Some(texts)
    }

    /// Gives the list the rows, the commits and the limit's row (which
    /// can't be selected), with `selected` selected.
    fn rows_changed(&mut self, selected: Option<usize>, cx: &mut Context<Self>) {
        let (count, limited, read) = (self.commits.len(), self.limited(), self.read);
        // Each list read has its own IDs, so a row pressed before the list
        // changed isn't clicked as the row that replaced it.
        let id = SharedString::from(format!("{}{read}", kiln_l10n::verbatim!("history-")));
        self.list.update(cx, |list, cx| {
            let rows = list.delegate_mut();
            rows.set_rows(count, id, read);
            if limited {
                rows.push(false);
            }
            list.rows_changed(cx);
            list.keep_selected(selected, cx);
        });
    }

    /// Opens row `ix`'s commit's change to the file.
    fn open(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(commit), Some(repo)) = (self.commits.get(ix).cloned(), self.repo.clone()) else {
            return;
        };
        if let Some(workbench) = self.workbench.upgrade() {
            workbench.update(cx, |workbench, cx| {
                workbench.open_commit(repo, commit, false, window, cx)
            });
        }
    }

    /// Its keys besides the list's: `q`, with vim on, leaves.
    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        if keystroke.key == "q" && !keystroke.modifiers.modified() && fe_gpui::vim_enabled(cx) {
            commit_rows::leave(self.workbench.clone(), window, cx);
            cx.stop_propagation();
        }
    }
}

impl RowsOwner for HistoryPanel {
    fn render_list_row(
        &mut self,
        ix: usize,
        state: RowState,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let ui = fe_ui::ui_theme(cx);
        let selected_bg = if self.focus.contains_focused(window, cx) {
            ui.row_selected
        } else {
            ui.row_selected_inactive
        };
        let name = SharedString::from(format!("{}{}", kiln_l10n::verbatim!("history-"), self.read));
        Some(ix)
            .and_then(|ix| {
                let mut texts = self.row_texts(ix)?.into_iter();
                let first = texts.next()?;
                let row = div()
                    .id(ElementId::NamedInteger(name.clone(), ix as u64))
                    .h(ROW_HEIGHT * 2.)
                    .w_full()
                    .px_3()
                    .flex()
                    .flex_col()
                    .justify_center()
                    .overflow_hidden()
                    .whitespace_nowrap();
                if ix >= self.commits.len() {
                    return Some(
                        row.text_color(ui.muted_text)
                            .child(first)
                            .into_any_element(),
                    );
                }
                Some(
                    row.when(state.selected, |row| row.bg(selected_bg))
                        .hover(move |row| row.bg(ui.row_hover))
                        .child(div().overflow_hidden().text_ellipsis().child(first))
                        .child(
                            div()
                                .flex()
                                .gap_2()
                                .overflow_hidden()
                                .text_color(ui.muted_text)
                                .children(texts.map(|text| div().flex_none().child(text))),
                        )
                        .into_any_element(),
                )
            })
            .unwrap_or_else(|| div().into_any_element())
    }

    /// Opens row `ix`'s commit, if the list it was confirmed in is still
    /// the one shown.
    fn list_row_confirmed(
        &mut self,
        ix: usize,
        read: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if read == self.read {
            self.open(ix, window, cx);
        }
    }

    fn list_vim_keys(&self, cx: &App) -> bool {
        fe_gpui::vim_enabled(cx)
    }
}

impl Focusable for HistoryPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for HistoryPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let ui = fe_ui::ui_theme(cx);
        let error = matches!(self.status, Status::Failed(_));
        div()
            .key_context(commit_rows::key_context(KEY_CONTEXT, cx))
            .on_key_down(cx.listener(Self::on_key_down))
            .debug_selector(|| "sidebar-panel".into())
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .border_l_1()
            .border_color(ui.border)
            .bg(ui.panel_background)
            .text_color(ui.text)
            .text_size(px(12.))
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
            .child(div().flex_1().min_h_0().child(self.list.clone()))
    }
}

#[cfg(test)]
impl HistoryPanel {
    /// Each row's texts, as [`HistoryPanel::row_texts`] gives them.
    pub(crate) fn rows(&self) -> Vec<Vec<String>> {
        let rows = self.commits.len() + usize::from(self.limited());
        (0..rows).filter_map(|ix| self.row_texts(ix)).collect()
    }

    /// What shows in place of the list, if anything.
    pub(crate) fn shown_message(&self) -> Option<String> {
        self.message()
    }

    pub(crate) fn selected(&self) -> Option<usize> {
        (self.selection)()
    }
}

#[cfg(test)]
#[path = "git_history_tests.rs"]
mod git_history_tests;
