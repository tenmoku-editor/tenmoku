//! The Undo Tree panel: the active editor's undo history as a tree, as
//! nvim's undotree plugin shows it (`Buffer::undo_tree`, T2387). Each
//! change made after an undo starts a branch, and the redos it would once
//! have discarded stay as another.
//!
//! - **Where.** In the sidebar, made the first time `undo_tree.show` or
//!   `undo_tree.toggle` runs, and on the rail from its first showing.
//!   Showing it focuses it; `undo_tree.toggle` hides it again, focusing
//!   the editor. With vim on, `:UndotreeToggle`, `:UndotreeShow`,
//!   `:UndotreeHide` and `:UndotreeFocus` do the same
//!   ([`Workbench::undotree_ex`]).
//! - **What.** One row per state, the newest change first and "Original",
//!   the text before the first change kept, last. A row has its lane in
//!   the tree ([`graph_rows`]: the git Graph's layout, drawn by its
//!   painter), its change number, how long ago it was made, the bytes it
//!   inserted and removed, a mark if it was saved, and a mark on the
//!   current state. The rows are a kiln-ui [`List`].
//! - **Previewing.** Under the list, the selected state's text diffed
//!   against the current text, which is the old side: `−` rows go to reach
//!   the state, `+` rows come. The rows are the commit diff's ([`Diffed`]),
//!   made on the background executor; at most [`PREVIEW_ROWS`], then how
//!   many more there are. The current state says so instead, and a state
//!   [`fe_buffer::Buffer::text_at`] can't reach shows its error.
//! - **Acting.** Confirming a row (Enter, a click, or `o` with vim on) goes
//!   to its state as nvim's `:undo N` does ([`EditorModel::undo_to`]), so
//!   undo then follows its branch; a walk that would clobber a later edit
//!   changes nothing and says so. Shift-Enter restores the state's text as
//!   one new edit. `q` with vim on, or Escape, hides the panel and focuses
//!   the editor.
//! - **Following.** It shows the active editor's tree for the edits made
//!   in that editor, the user's ([`Origin::User`]). The Workbench tells it
//!   what to follow each frame ([`Workbench::follow_undo_tree`]), as it
//!   tells Lean Goals: the tree is read again when another buffer is
//!   active, or its history ([`fe_buffer::Buffer::history_revision`])
//!   changes, or it's saved, which the buffer's [`BufferEvent::Saved`]
//!   tells, as a save doesn't change the revision. Hidden, it reads
//!   nothing. With no text editor
//!   active, an empty state says to open one.

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use fe_buffer::{BufferEvent, BufferId, Origin, Subscription, UndoTree};
use fe_editor::{EditorModel, text_diff::MAX_DIFF_BYTES};
use fe_git::graph::{GraphLayout, GraphRow};
use fe_gpui::{EditorTheme, EditorView, pane_item::file_name};
use fe_ui::{
    CODE_SMALL, EmptyState, FamilySlot, FontFamilies, Icon, List, ListRow, OwnedRows, RowState,
    RowsOwner,
};
use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, FocusHandle, Focusable,
    InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, Render, SharedString,
    Styled as _, Task, WeakEntity, Window, div, px, svg, uniform_list,
};
use kiln_l10n::{tr, verbatim};

use crate::{
    DockPanel, Workbench,
    dock::{DockOp, SidebarPanel},
    workbench::{
        git_commands::git_log::{
            GraphColors, RowsProbe, cell_lanes,
            commit_diff::{Diffed, Line, NotShown, loading},
            graph_cell,
        },
        toast::{self, Toast},
    },
    workbench_commands::local_history_view::{restore_edits, stamp, when},
};

/// The panel in the sidebar: on the rail once it has shown; focused when
/// shown.
pub(crate) const SIDEBAR: SidebarPanel = SidebarPanel {
    panel: crate::DockPanel::new("undo_tree"),
    name: verbatim!("Undo Tree"),
    icon: Icon::Undo,
    show_command: "undo_tree.show",
    show_op: DockOp::ShowUndoTree,
    order: 120,
    always_on_rail: false,
    focus_on_show: true,
};

/// The lanes of `tree`'s rows, one per state as the panel lists them: its
/// nodes newest first, then the root. Each node goes to the git Graph's
/// layout as a commit whose one parent is the state it was made from, so a
/// branch is laid out as a git branch is; the root has no parent.
pub(crate) fn graph_rows(tree: &UndoTree) -> Vec<GraphRow> {
    let mut layout = GraphLayout::new();
    let nodes = tree.nodes.iter().rev();
    let mut rows: Vec<GraphRow> = nodes
        .map(|node| layout.push(&node.seq.to_string(), &[node.parent.to_string()]))
        .collect();
    rows.push(layout.push(&0.to_string(), &[]));
    rows
}

/// One state of the tree, as its row shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Row {
    /// Its change number; 0 for the root, "Original".
    pub(crate) seq: u64,
    /// When the change was made; none for the root.
    pub(crate) at: Option<SystemTime>,
    pub(crate) inserted: usize,
    pub(crate) removed: usize,
    /// A save was made at this state.
    pub(crate) saved: bool,
    /// It's the current state.
    pub(crate) current: bool,
}

/// The rows of `tree`, in the order [`graph_rows`] lays them out.
fn rows(tree: &UndoTree) -> Vec<Row> {
    let nodes = tree.nodes.iter().rev().map(|node| Row {
        seq: node.seq,
        at: Some(SystemTime::UNIX_EPOCH + Duration::from_millis(node.at_unix_ms)),
        inserted: node.inserted,
        removed: node.removed,
        saved: !node.saves.is_empty(),
        current: tree.current == node.seq,
    });
    let root = Row {
        seq: 0,
        at: None,
        inserted: 0,
        removed: 0,
        saved: !tree.root_saves.is_empty(),
        current: tree.current == 0,
    };
    nodes.chain([root]).collect()
}

impl Row {
    /// Its first text: "Change 3", or "Original" for the root.
    fn change(&self) -> SharedString {
        match self.seq {
            0 => tr!("workbench-undo-tree-original"),
            seq => tr!("workbench-undo-tree-change", seq = seq),
        }
    }

    /// Its number as the row shows it: "3", or "Original" for the root.
    pub(crate) fn number(&self) -> SharedString {
        match self.seq {
            0 => tr!("workbench-undo-tree-original"),
            seq => seq.to_string().into(),
        }
    }

    /// How long before `now` it was made: under a day, how long ago, else
    /// when ([`when`] and [`stamp`], as Local History says it). Nothing for
    /// the root.
    pub(crate) fn time(&self, now: SystemTime) -> Option<SharedString> {
        let at = self.at?;
        let (ago, count) = when(at, now);
        Some(tr!(
            "workbench-undo-tree-time",
            ago = ago,
            count = count,
            stamp = stamp(at)
        ))
    }

    /// `+inserted −removed`; nothing for the root.
    pub(crate) fn size(&self) -> Option<SharedString> {
        self.at.map(|_| {
            tr!(
                "workbench-undo-tree-size",
                inserted = self.inserted as u64,
                removed = self.removed as u64
            )
        })
    }

    /// What a screen reader says of it at `now`: its change number, time
    /// and size, and whether it was saved and is current, in words.
    pub(crate) fn name(&self, now: SystemTime) -> SharedString {
        let yes = |on: bool| if on { "yes" } else { "no" };
        match self.time(now) {
            Some(time) => tr!(
                "workbench-undo-tree-row",
                change = self.change(),
                time = time,
                inserted = self.inserted as u64,
                removed = self.removed as u64,
                saved = yes(self.saved),
                current = yes(self.current)
            ),
            None => tr!(
                "workbench-undo-tree-row-original",
                saved = yes(self.saved),
                current = yes(self.current)
            ),
        }
    }
}

/// The most diff rows the preview lists, before saying how many more there
/// are.
pub(crate) const PREVIEW_ROWS: usize = 1000;

/// The most characters of a row the preview draws: the panel is far
/// narrower.
const PREVIEW_CHARS: usize = 500;

/// What a preview is of: the buffer as of its history revision, and the
/// selected state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct PreviewOf {
    buffer: BufferId,
    revision: u64,
    seq: u64,
}

/// What's under the list.
#[derive(Clone, Default)]
enum Preview {
    /// No row is selected: nothing.
    #[default]
    None,
    /// The current state is.
    Current,
    Loading,
    Diff(Arc<Diffed>),
    /// Why there's no diff.
    Message(SharedString),
}

/// How many rows the preview of `diffed` lists, the one saying how many
/// more there are included.
fn preview_len(diffed: &Diffed) -> usize {
    let len = diffed.lines.len();
    len.min(PREVIEW_ROWS) + usize::from(len > PREVIEW_ROWS)
}

/// Row `ix` of the preview of `diffed`: its line, none for the row saying
/// how many more there are, and its text.
fn preview_row(diffed: &Diffed, ix: usize) -> (Option<&Line>, String) {
    match diffed.lines.get(ix).filter(|_| ix < PREVIEW_ROWS) {
        Some(line) => (Some(line), diffed.line_text(line)),
        None => {
            let more = diffed.lines.len().saturating_sub(PREVIEW_ROWS);
            let more = tr!("workbench-lens-notebook-more", count = more);
            (None, more.to_string())
        }
    }
}

/// The mark before a preview row, so colour is never the only cue.
fn glyph(line: Option<&Line>) -> Option<SharedString> {
    match line? {
        Line::Removed(_) => Some(verbatim!("\u{2212}").into()),
        Line::Added(_) => Some(verbatim!("+").into()),
        Line::Same { .. } | Line::Hidden { .. } => None,
    }
}

/// Ends `editor`'s pending vim command, visual mode and insert session, as
/// an edit of its host's does, dropping any unused autoindent now rather than
/// under a walk or a restore. It scrolls the caret into view on the next
/// frame.
fn settle(editor: &mut EditorView, cx: &mut Context<EditorView>) {
    editor.edit_and_reveal(|_| Vec::new(), cx);
}

/// What the panel does to a row's state.
#[derive(Clone, Copy)]
enum Act {
    GoTo,
    Restore,
}

/// What the panel was last told to follow: whether it shows, and the
/// active editor's buffer, if one is active, as of its last history change
/// and save.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Followed {
    visible: bool,
    at: Option<At>,
}

/// A buffer as of its last history change ([`At::revision`]) and its last
/// save, by how many saves the panel has seen of it: a save doesn't change
/// the revision.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct At {
    buffer: BufferId,
    revision: u64,
    saves: u64,
}

/// The active buffer's events, for its saves, and how many it has seen.
struct Saves {
    buffer: BufferId,
    events: Subscription,
    count: u64,
}

pub(crate) struct UndoTreePanel {
    workbench: WeakEntity<Workbench>,
    /// What it was last told to follow; none before the first follow.
    followed: Option<Followed>,
    /// The active buffer's saves; none with no text editor active.
    saves: Option<Saves>,
    /// Whether a text editor was active when the tree was last read.
    editor: bool,
    rows: Vec<Row>,
    graph: Vec<GraphRow>,
    /// The graph cell's width in lanes: the widest row's.
    lanes: usize,
    /// How many trees it has read, the rows' ids' part.
    read: u64,
    /// The rows: their selection, keys and scrolling.
    list: Entity<List<OwnedRows<Self>>>,
    /// The list's.
    focus: FocusHandle,
    /// What the preview is of; none with no row selected.
    previewed: Option<PreviewOf>,
    preview: Preview,
    /// The diff being made for it: replacing it drops the one before.
    diffing: Option<Task<()>>,
}

impl UndoTreePanel {
    pub(crate) fn new(workbench: WeakEntity<Workbench>, cx: &mut Context<Self>) -> Self {
        let rows = OwnedRows::new(cx.weak_entity()).confirm_on_click(true);
        let list = cx.new(|cx| List::new(rows, cx));
        let focus = list.focus_handle(cx);
        // A moved selection ([`Self::follow`] sees to new rows under it).
        cx.observe(&list, |panel, _, cx| panel.update_preview(cx))
            .detach();
        Self {
            workbench,
            followed: None,
            saves: None,
            editor: false,
            rows: Vec::new(),
            graph: Vec::new(),
            lanes: 0,
            read: 0,
            list,
            focus,
            previewed: None,
            preview: Preview::None,
            diffing: None,
        }
    }

    pub(crate) fn title(&self, _: &App) -> SharedString {
        tr!("workbench-undo-tree-title")
    }

    /// The buffer whose saves it counts.
    fn saves_of(&self) -> Option<BufferId> {
        self.saves.as_ref().map(|saves| saves.buffer)
    }

    /// Counts the saves of `buffer`, from its `events`, in place of
    /// another's.
    fn count_saves(&mut self, buffer: Option<(BufferId, Subscription)>) {
        self.saves = buffer.map(|(buffer, events)| Saves {
            buffer,
            events,
            count: 0,
        });
    }

    /// How many saves it has seen of the buffer it counts, counting those
    /// since it last looked.
    fn saves(&mut self) -> u64 {
        let Some(saves) = self.saves.as_mut() else {
            return 0;
        };
        let events = saves.events.drain();
        let saved = |event: &&BufferEvent| matches!(event, BufferEvent::Saved { .. });
        saves.count += events.iter().filter(saved).count() as u64;
        saves.count
    }

    /// Selects the current state's row.
    fn select_current(&mut self, cx: &mut Context<Self>) {
        let Some(ix) = self.rows.iter().position(|row| row.current) else {
            return;
        };
        self.list.update(cx, |list, cx| list.select(ix, cx));
    }

    /// Previews the selected state, unless the preview is of it already, or
    /// the panel is hidden.
    fn update_preview(&mut self, cx: &mut Context<Self>) {
        let Some(followed) = self.followed.filter(|followed| followed.visible) else {
            return;
        };
        let selected = self.list.read(cx).selected();
        let row = selected.and_then(|ix| self.rows.get(ix));
        let of = followed.at.zip(row).map(|(at, row)| PreviewOf {
            buffer: at.buffer,
            revision: at.revision,
            seq: row.seq,
        });
        if of == self.previewed {
            return;
        }
        let current = row.is_some_and(|row| row.current);
        self.previewed = of;
        self.diffing = None;
        self.preview = match of {
            None => Preview::None,
            Some(_) if current => Preview::Current,
            Some(of) => self.diff(of, cx),
        };
        cx.notify();
    }

    /// Starts diffing `of`'s state against the current text, off the main
    /// thread: what to show until it lands.
    fn diff(&mut self, of: PreviewOf, cx: &mut Context<Self>) -> Preview {
        let editor = (self.workbench.upgrade())
            .and_then(|workbench| workbench.read(cx).undo_tree_editor(of.buffer, cx));
        let Some(editor) = editor else {
            return Preview::None;
        };
        let (current, state) = {
            let buffer = editor.read(cx).model().buffer();
            let state = buffer.text_at(&Origin::User, of.seq);
            (buffer.text().clone(), state)
        };
        let state = match state {
            Ok(Some(state)) => state,
            Ok(None) => return Preview::None,
            Err(error) => return Preview::Message(error.to_string().into()),
        };
        let diffed = cx.background_spawn(async move {
            let (current, state) = (current.to_string(), state.to_string());
            if current.len().max(state.len()) > MAX_DIFF_BYTES {
                return Err(NotShown::TooLarge);
            }
            // No path: the preview names no symbols, so nothing is parsed.
            Ok(Diffed::new(current, state, Path::new("")))
        });
        self.diffing = Some(cx.spawn(async move |panel, cx| {
            let diffed = diffed.await;
            panel
                .update(cx, |panel, cx| {
                    // An edit not yet followed: the next follow diffs again.
                    let revision = editor.read(cx).model().buffer().history_revision();
                    if panel.previewed != Some(of) || revision != of.revision {
                        return;
                    }
                    panel.preview = match diffed {
                        Ok(diffed) => Preview::Diff(Arc::new(diffed)),
                        Err(why) => Preview::Message(why.text()),
                    };
                    cx.notify();
                })
                .ok();
        }));
        Preview::Loading
    }

    /// What's under the list: the preview, if a row is selected.
    fn render_preview(&self, cx: &App) -> Option<AnyElement> {
        let ui = fe_ui::ui_theme(cx);
        let message = |text: SharedString| {
            (div().p_2().text_color(ui.muted_text).child(text)).into_any_element()
        };
        let body = match &self.preview {
            Preview::None => return None,
            Preview::Current => message(tr!("workbench-undo-tree-current-state")),
            Preview::Loading => message(loading()),
            Preview::Message(text) => message(text.clone()),
            Preview::Diff(diffed) => self.render_diff(diffed.clone(), cx),
        };
        let preview = div()
            .debug_selector(|| "undo-tree-preview".into())
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .border_t_1()
            .border_color(ui.border)
            .child(body);
        Some(preview.into_any_element())
    }

    fn render_diff(&self, diffed: Arc<Diffed>, cx: &App) -> AnyElement {
        // The colours the diff views are drawn in: the editors'.
        let theme = match self.workbench.upgrade() {
            Some(workbench) => workbench.read(cx).pane().read(cx).theme().clone(),
            None => EditorTheme::default_dark(cx),
        };
        let (removed, added) = (theme.diff_removed_row, theme.diff_added_row);
        let (deleted, inserted) = (theme.change_deleted, theme.change_added);
        let muted = fe_ui::ui_theme(cx).muted_text;
        let code = (cx.try_global::<FontFamilies>().cloned().unwrap_or_default())
            .family(FamilySlot::Code, cx);
        let count = preview_len(&diffed);
        uniform_list("undo-tree-preview-rows", count, move |range, _, _| {
            range
                .map(|ix| {
                    let (line, text) = preview_row(&diffed, ix);
                    let text: String = text.chars().take(PREVIEW_CHARS).collect();
                    let row = div()
                        .h(CODE_SMALL.line_height)
                        .w_full()
                        .flex()
                        .overflow_hidden()
                        .whitespace_nowrap();
                    let (row, color) = match line {
                        Some(Line::Removed(_)) => (row.bg(removed), deleted),
                        Some(Line::Added(_)) => (row.bg(added), inserted),
                        Some(Line::Same { .. }) => (row, muted),
                        Some(Line::Hidden { .. }) | None => (row.text_color(muted), muted),
                    };
                    let mark = div().flex_none().w(px(16.)).text_center();
                    row.child(mark.text_color(color).children(glyph(line)))
                        .child(text.replace('\t', "    "))
                })
                .collect()
        })
        .flex_1()
        .font_family(code)
        .text_size(CODE_SMALL.size)
        .line_height(CODE_SMALL.line_height)
        .into_any_element()
    }

    /// Does `act` to the state of row `ix`, once the list is free to be
    /// read and updated.
    fn act(&self, ix: usize, act: Act, window: &mut Window, cx: &mut Context<Self>) {
        let Some(seq) = self.rows.get(ix).map(|row| row.seq) else {
            return;
        };
        let Some(buffer) = self.followed.and_then(|followed| followed.at) else {
            return;
        };
        let (workbench, buffer) = (self.workbench.clone(), buffer.buffer);
        window.defer(cx, move |window, cx| {
            workbench
                .update(cx, |workbench, cx| match act {
                    Act::GoTo => workbench.go_to_undo_state(buffer, seq, cx),
                    Act::Restore => workbench.restore_undo_state(buffer, seq, window, cx),
                })
                .ok();
        });
    }

    /// Shift-Enter restores the selected state, and `q` with vim on, or
    /// Escape, hides the panel. Every other key is the list's.
    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        let modifiers = keystroke.modifiers;
        match keystroke.key.as_str() {
            "enter" if modifiers == gpui::Modifiers::shift() => {
                if let Some(ix) = self.list.read(cx).selected() {
                    self.act(ix, Act::Restore, window, cx);
                }
            }
            key if !modifiers.modified()
                && (key == "escape" || key == "q" && fe_gpui::vim_enabled(cx)) =>
            {
                let workbench = self.workbench.clone();
                window.defer(cx, move |window, cx| {
                    workbench
                        .update(cx, |workbench, cx| workbench.hide_undo_tree(window, cx))
                        .ok();
                });
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    /// Whether `followed` is what it was last told to follow.
    fn follows(&self, followed: Followed) -> bool {
        self.followed == Some(followed)
    }

    /// Shows `tree`, the active editor's, or the empty state if there's
    /// none, following `followed`. `tree` is read only while the panel
    /// shows: hidden, it keeps the rows it has.
    fn follow(
        &mut self,
        followed: Followed,
        tree: Option<Option<UndoTree>>,
        cx: &mut Context<Self>,
    ) {
        self.followed = Some(followed);
        let Some(tree) = tree else {
            return;
        };
        self.editor = tree.is_some();
        (self.rows, self.graph) = match tree {
            Some(tree) => (rows(&tree), graph_rows(&tree)),
            None => Default::default(),
        };
        self.lanes = self.graph.iter().map(cell_lanes).max().unwrap_or(0);
        self.read += 1;
        let (count, read) = (self.rows.len(), self.read);
        let id = SharedString::from(format!("{}{read}", verbatim!("undo-tree-")));
        self.list.update(cx, |list, cx| {
            list.delegate_mut().set_rows(count, id, read);
            list.rows_changed(cx);
        });
        cx.notify();
        // This runs as the workbench draws: the list's notify doesn't reach
        // the observer then, and the workbench can't be read until after.
        let panel = cx.weak_entity();
        cx.defer(move |cx| {
            panel.update(cx, |panel, cx| panel.update_preview(cx)).ok();
        });
    }

    fn empty_state(&self) -> EmptyState {
        EmptyState::new()
            .icon(Icon::Undo)
            .heading(tr!("workbench-undo-tree-empty"))
            .track_focus(&self.focus)
    }
}

impl RowsOwner for UndoTreePanel {
    fn render_list_row(
        &mut self,
        ix: usize,
        state: RowState,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (Some(row), Some(graph)) = (self.rows.get(ix), self.graph.get(ix)) else {
            return div().into_any_element();
        };
        let ui = fe_ui::ui_theme(cx);
        let colors = GraphColors::new(cx);
        let now = SystemTime::now();
        let cell = graph_cell(
            graph.clone(),
            colors,
            false,
            self.lanes,
            ix,
            RowsProbe::default(),
        );
        let mark = |icon: Icon, color| {
            svg()
                .path(icon.path())
                .size(px(12.))
                .flex_none()
                .text_color(color)
        };
        let muted = |text: SharedString| div().flex_none().text_color(ui.muted_text).child(text);
        ListRow::new(state)
            .px_2()
            .gap_2()
            .overflow_hidden()
            .whitespace_nowrap()
            .child(cell)
            .child(div().flex_none().child(row.number()))
            .children(row.time(now).map(muted))
            .children(row.size().map(muted))
            .child(div().flex_1())
            .children(row.saved.then(|| mark(Icon::Save, ui.muted_text)))
            .children(row.current.then(|| mark(Icon::CircleDot, ui.accent)))
            .into_any_element()
    }

    fn list_row_confirmed(
        &mut self,
        ix: usize,
        stamp: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if stamp == self.read {
            self.act(ix, Act::GoTo, window, cx);
        }
    }

    fn list_name(&self, _: &App) -> SharedString {
        tr!("workbench-undo-tree-list")
    }

    fn list_row_name(&self, ix: usize, _: &App) -> SharedString {
        (self.rows.get(ix)).map_or_else(SharedString::default, |row| row.name(SystemTime::now()))
    }

    fn list_vim_keys(&self, cx: &App) -> bool {
        fe_gpui::vim_enabled(cx)
    }
}

impl Focusable for UndoTreePanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for UndoTreePanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let ui = fe_ui::ui_theme(cx);
        let (body, preview) = match self.editor {
            true => (
                (div().flex_1().min_h_0())
                    .child(self.list.clone())
                    .into_any_element(),
                self.render_preview(cx),
            ),
            false => (self.empty_state().into_any_element(), None),
        };
        div()
            .debug_selector(|| "sidebar-panel".into())
            .on_key_down(cx.listener(Self::on_key_down))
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
            .child(body)
            .children(preview)
    }
}

impl Workbench {
    /// `undo_tree.show`: shows the Undo Tree panel, focused, made now if it
    /// hasn't been.
    pub(crate) fn show_undo_tree(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.dock().read(cx).undo_tree().is_none() {
            let workbench = cx.weak_entity();
            let panel = cx.new(|cx| UndoTreePanel::new(workbench, cx));
            self.dock()
                .update(cx, |dock, cx| dock.set_undo_tree(panel.clone(), cx));
        }
        self.run_dock_op(DockOp::ShowUndoTree, window, cx);
        // Its rows as of now, before the frame draws it.
        self.follow_undo_tree(cx);
    }

    /// Hides the Undo Tree panel if it shows; focus in it goes to the
    /// active editor.
    pub(crate) fn hide_undo_tree(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.hide_bottom_tool(DockPanel::UndoTree.id(), window, cx);
    }

    /// `undo_tree.toggle`: hides the panel if it shows, else shows it as
    /// `undo_tree.show` does.
    pub(crate) fn toggle_undo_tree(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.tool_shown(DockPanel::UndoTree.id(), cx) {
            self.hide_undo_tree(window, cx);
        } else {
            self.show_undo_tree(window, cx);
        }
    }

    /// The active editor, if its buffer is `buffer`, the one the panel's
    /// rows are of.
    fn undo_tree_editor(&self, buffer: BufferId, cx: &App) -> Option<gpui::Entity<EditorView>> {
        let editor = self.active_editor(cx)?;
        (editor.read(cx).model().buffer().id() == buffer).then(|| editor.clone())
    }

    /// Takes `buffer` to its state `seq`, as [`EditorModel::undo_to`] does:
    /// tree navigation, not a new edit. The current state is left alone.
    fn go_to_undo_state(&mut self, buffer: BufferId, seq: u64, cx: &mut Context<Self>) {
        let Some(editor) = self.undo_tree_editor(buffer, cx) else {
            return;
        };
        let conflict = {
            let buffer = editor.read(cx).model().buffer();
            if buffer.undo_tree(&Origin::User).current == seq {
                return;
            }
            // A walk that would be refused leaves the vim session alone too.
            buffer.text_at(&Origin::User, seq).err()
        };
        if let Some(error) = conflict {
            return toast::show(cx, Toast::info(error.to_string()));
        }
        let walked = editor.update(cx, |editor, cx| {
            settle(editor, cx);
            editor.model_mut().undo_to(seq)
        });
        if let Err(error) = walked {
            return toast::show(cx, Toast::info(error.to_string()));
        }
        self.reselect_undo_state(buffer, cx);
    }

    /// Turns `buffer`'s text into that of its state `seq` as one new edit of
    /// only what differs ([`restore_edits`], diffed off the main thread). If
    /// the buffer changes meanwhile, nothing is restored and a toast says
    /// so. Focus stays wherever it is by then.
    fn restore_undo_state(
        &mut self,
        buffer: BufferId,
        seq: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(editor) = self.undo_tree_editor(buffer, cx) else {
            return;
        };
        // A restore that would be refused leaves the vim session alone.
        let conflict = (editor.read(cx).model().buffer())
            .text_at(&Origin::User, seq)
            .err();
        if let Some(error) = conflict {
            return toast::show(cx, Toast::info(error.to_string()));
        }
        // Before the text is read, so applying the edits changes nothing
        // under them.
        editor.update(cx, settle);
        let (current, state, version) = {
            let buffer = editor.read(cx).model().buffer();
            let state = buffer.text_at(&Origin::User, seq);
            (buffer.text().clone(), state, buffer.version())
        };
        let state = match state {
            Ok(Some(state)) => state,
            Ok(None) => return,
            Err(error) => return toast::show(cx, Toast::info(error.to_string())),
        };
        let edits =
            cx.background_spawn(
                async move { restore_edits(&current.to_string(), &state.to_string()) },
            );
        cx.spawn_in(window, async move |workbench, cx| {
            let edits = edits.await;
            workbench
                .update(cx, |workbench, cx| {
                    // Checked first, as even an empty edit ends the vim
                    // session; and again after that, for the edits' offsets.
                    let mut moved = editor.read(cx).model().buffer().version() != version;
                    if !moved {
                        editor.update(cx, |editor, cx| {
                            let plan = |model: &EditorModel| {
                                moved = model.buffer().version() != version;
                                if moved { Vec::new() } else { edits }
                            };
                            editor.edit_and_reveal(plan, cx)
                        });
                    }
                    if moved {
                        let name = file_name(editor.read(cx).model().path());
                        let message = tr!(
                            "workbench-navigation-local-history-restore-moved",
                            name = name
                        );
                        let detail = tr!("workbench-navigation-local-history-restore-moved-detail");
                        let toast = Toast::info(message.to_string()).detail(detail.to_string());
                        return toast::show(cx, toast);
                    }
                    workbench.reselect_undo_state(buffer, cx);
                })
                .ok();
        })
        .detach();
    }

    /// Reads the tree again now and selects its current state, if the panel
    /// still shows `buffer`'s.
    fn reselect_undo_state(&mut self, buffer: BufferId, cx: &mut Context<Self>) {
        let shown = self.tool_shown(DockPanel::UndoTree.id(), cx);
        if !shown || self.undo_tree_editor(buffer, cx).is_none() {
            return;
        }
        self.follow_undo_tree(cx);
        if let Some(panel) = self.dock().read(cx).undo_tree().cloned() {
            panel.update(cx, |panel, cx| panel.select_current(cx));
        }
    }

    /// The undotree plugin's ex command `name`, typed with `bang`, a range
    /// or `args`, if it's one this panel takes: `:UndotreeToggle`,
    /// `:UndotreeShow`, `:UndotreeHide` and `:UndotreeFocus`, with nothing
    /// more. False, doing nothing, for any other, which is answered as
    /// any unknown command is.
    pub(crate) fn undotree_ex(
        &mut self,
        name: &str,
        bang: bool,
        range: bool,
        args: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if bang || range || !args.trim().is_empty() {
            return false;
        }
        match name {
            "UndotreeToggle" => self.toggle_undo_tree(window, cx),
            "UndotreeShow" | "UndotreeFocus" => self.show_undo_tree(window, cx),
            "UndotreeHide" => self.hide_undo_tree(window, cx),
            _ => return false,
        }
        true
    }

    /// Tells the Undo Tree panel, if it has been made, which editor is
    /// active and whether the panel shows: called as the workbench renders,
    /// so an edit, an undo, a save or another tab reaches it by the next
    /// frame. It reads the tree again only when that has changed.
    pub(crate) fn follow_undo_tree(&mut self, cx: &mut Context<Self>) {
        let Some(panel) = self.dock().read(cx).undo_tree().cloned() else {
            return;
        };
        let visible = self.tool_shown(DockPanel::UndoTree.id(), cx);
        let editor = self.active_editor(cx).cloned();
        let buffer = editor
            .as_ref()
            .map(|editor| editor.read(cx).model().buffer().id());
        if panel.read(cx).saves_of() != buffer {
            let events = (editor.as_ref()).map(|editor| {
                editor.update(cx, |view, _| view.model_mut().buffer_mut().subscribe())
            });
            panel.update(cx, |panel, _| panel.count_saves(buffer.zip(events)));
        }
        let saves = panel.update(cx, |panel, _| panel.saves());
        let at = editor.as_ref().map(|editor| {
            let buffer = editor.read(cx).model().buffer();
            At {
                buffer: buffer.id(),
                revision: buffer.history_revision(),
                saves,
            }
        });
        let followed = Followed { visible, at };
        if panel.read(cx).follows(followed) {
            return;
        }
        // The editor's own edits are the user's.
        let tree = visible.then(|| {
            (editor.as_ref())
                .map(|editor| editor.read(cx).model().buffer().undo_tree(&Origin::User))
        });
        panel.update(cx, |panel, cx| panel.follow(followed, tree, cx));
    }
}

#[cfg(test)]
impl UndoTreePanel {
    /// The rows it lists, or none with the empty state.
    pub(crate) fn rows(&self) -> &[Row] {
        &self.rows
    }

    /// The lanes of its rows.
    pub(crate) fn graph(&self) -> &[GraphRow] {
        &self.graph
    }

    /// Whether it shows the empty state.
    pub(crate) fn is_empty_state(&self) -> bool {
        !self.editor
    }

    /// The preview's rows as it draws them, `−`, `+` or a space before each
    /// diff row's text; its one message else; nothing with none.
    pub(crate) fn preview(&self) -> Vec<String> {
        match &self.preview {
            Preview::None => Vec::new(),
            Preview::Current => vec![tr!("workbench-undo-tree-current-state").into()],
            Preview::Loading => vec![loading().into()],
            Preview::Message(text) => vec![text.to_string()],
            Preview::Diff(diffed) => (0..preview_len(diffed))
                .map(|ix| {
                    let (line, text) = preview_row(diffed, ix);
                    let mark = glyph(line).unwrap_or_else(|| " ".into());
                    format!("{mark}{text}")
                })
                .collect(),
        }
    }
}

#[cfg(test)]
#[path = "undo_tree_panel_tests.rs"]
mod undo_tree_panel_tests;

#[cfg(test)]
#[path = "undo_tree_actions_tests.rs"]
mod undo_tree_actions_tests;

#[cfg(test)]
#[path = "undo_tree_preview_tests.rs"]
mod undo_tree_preview_tests;
