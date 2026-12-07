//! The headless editor: a buffer, its selections, and the commands that move,
//! select and edit. UI layers render it and translate input into these calls.
//! Must never depend on GPUI.

use std::{
    cell::{Cell, Ref, RefCell, RefMut},
    collections::{HashMap, HashSet, VecDeque},
    io,
    ops::{Range, RangeInclusive},
    path::{Path, PathBuf},
    rc::{Rc, Weak},
    sync::Arc,
    time::Instant,
};

use fe_buffer::{
    Bias, Buffer, BufferEvent, BufferSnapshot, DiskStamp, EditKind, Origin, ResolvedSelection,
    Selection, SelectionSet, Subscription, Text, TransactionId, UndoError, Version,
};
use fe_display::{CharWidth, DisplayMap, ExpandedRow, LineNumbers, Monospace, WRAP_SLICE_BYTES};
use unicode_segmentation::{GraphemeCursor, GraphemeIncomplete};

pub mod agent_rows;
mod auto_indent;
pub mod auto_save;
mod case_transform;
pub mod changeset;
mod column_select;
pub mod commands;
mod comment;
pub mod completion;
mod cursor_history;
pub mod decorations;
mod delete_extent;
pub mod diagnostics;
mod disk;
mod eol_commands;
mod fold_levels;
pub mod ghost_text;
mod indent_convert;
pub mod indent_guides;
mod indent_style;
pub mod inline_diff;
mod join_lines;
pub mod l10n;
pub mod lane;
pub mod lane_project;
mod last_edit;
mod line_sort;
pub mod linked_ranges;
mod move_to_match;
mod multi_cursor;
pub mod occurrences;
mod pairs;
mod plugin_access;
mod row_change_decorations;
pub mod row_changes;
mod row_insert;
mod rows;
pub mod scripted_ai;
mod smart_select;
pub mod snippet;
mod subword;
pub mod text_diff;
mod transpose;
mod trim_whitespace;
mod typing;
mod viewer;
pub mod word_completion;

pub use agent_rows::{AgentRows, LaneMark};
pub use auto_indent::IndentSuggestion;
pub use changeset::{
    BufferSet, Changeset, ChangesetError, Counts, DetachedHunks, FileEntry, RevertOutcome, Summary,
};
pub use comment::CommentTokens;
pub use disk::{SaveError, SaveJob, Saved, save_target};
pub use indent_style::{IndentStyle, detect_indent_style};
pub use inline_diff::InlineDiff;
pub use lane_project::{FilePrecondition, PreconditionCheck, lane_project};
pub use multi_cursor::MAX_OCCURRENCES;
pub use text_diff::{Hunk, HunkKind, Side, TextDiff};
pub use trim_whitespace::trailing_whitespace;
pub use typing::TYPING_PAUSE;
pub use viewer::{COPY_LIMIT, CopyError, Outcome, ViewerModel};

use decorations::{Decoration, DecorationProvider, ProviderId};
use diagnostics::{AnyDiagnosticSet, Diagnostic, DiagnosticEntry, DiagnosticSet};
use row_changes::{RowChange, RowChangeState};
use typing::{Typed, TypingGroup};

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Movement {
    Left,
    Right,
    Up,
    Down,
    WordLeft,
    WordRight,
    /// To the next part of a name: `foo|Bar`, `HTTP|Server`, `snake|_case`.
    SubwordLeft,
    SubwordRight,
    /// First non-blank character, or column 0 if already there.
    LineStart,
    LineEnd,
    DocumentStart,
    DocumentEnd,
    PageUp(u32),
    PageDown(u32),
}

impl Movement {
    fn is_vertical(self) -> bool {
        matches!(
            self,
            Movement::Up | Movement::Down | Movement::PageUp(_) | Movement::PageDown(_)
        )
    }

    /// Whether a caret moved into folded rows should go past them, rather
    /// than back to their header.
    fn is_forward(self) -> bool {
        matches!(
            self,
            Movement::Right
                | Movement::WordRight
                | Movement::SubwordRight
                | Movement::Down
                | Movement::PageDown(_)
                | Movement::DocumentEnd
        )
    }
}

/// One view's editing state over a buffer. Models made by
/// [`EditorModel::split`] share one buffer, and with it the text, undo history
/// and dirty state; each keeps its own selections, folds and wrap.
///
/// Another model's edits reach this one when it catches up: on
/// [`EditorModel::sync_display`] (which the UI calls every frame), when an
/// edit through [`EditorModel::buffer_mut`] ends, and before any command
/// that moves or edits the selections or computes its own positions.
///
/// Reads through `&self` can't catch up. They show the model consistently
/// as of its last catch-up: [`EditorModel::text`], [`EditorModel::snapshot`],
/// [`EditorModel::display`], [`EditorModel::selections`] and
/// [`EditorModel::copy_text`] all agree. Methods that take positions or rows
/// from the caller read them in those same coordinates, since that's what
/// the caller was shown.
pub struct EditorModel {
    buffer: Rc<RefCell<Buffer>>,
    /// The buffer's edits, shared with its other models.
    history: Rc<RefCell<History>>,
    /// This model's version in `history`: its snapshot's.
    caught_up: Rc<Cell<Version>>,
    /// The buffer as of this model's last catch-up.
    snapshot: BufferSnapshot,
    selections: SelectionSet,
    /// Char column, within its display row, each selection's head tries to
    /// keep while moving vertically.
    goals: Vec<Option<usize>>,
    /// The keyboard box selection under way, if any; any selection change
    /// but its own ends it.
    column_box: Option<column_select::ColumnBox>,
    tab_size: usize,
    /// What tab, indent and outdent use; `None` for `tab_size` spaces.
    indent_style: Option<IndentStyle>,
    /// The file it saves to, as last set through this model; the paths
    /// set through its splits since follow on (see [`disk::PathLink`]).
    path: Rc<disk::PathLink>,
    events: Subscription,
    /// Display rows: soft wrap and folds. Synced after each edit.
    display: DisplayMap,
    widths: Box<dyn CharWidth>,
    soft_wrap: bool,
    /// The width to wrap at when soft wrap is on, in `widths`' unit.
    wrap_width: f32,
    /// Who edits and undoes: the invoking actor while a command runs (see
    /// [`EditorModel::run_as`]), the user otherwise.
    origin: Origin,
    /// The transactions the running command produced; `None` outside one.
    transactions: Option<Vec<TransactionId>>,
    /// The buffer's diagnostics, as this model shows them: a
    /// [`DiagnosticSet`] keyed by the host's types, once it has applied
    /// one.
    diagnostics: Option<Box<dyn AnyDiagnosticSet>>,
    /// The diff base and its per-version changes; shared with splits
    /// (see [`EditorModel::own_row_changes`]).
    row_changes: Rc<RowChangeState>,
    /// Decoration providers, in registration order; shared with splits.
    decorations: Vec<(ProviderId, Rc<RefCell<dyn DecorationProvider>>)>,
    /// The run of typing the next keystroke may join, as one undo step.
    typing: Option<TypingGroup>,
    /// What typing pauses are measured on; shared with splits.
    clock: Rc<dyn Fn() -> Instant>,
    /// Whether typing an opener closes it (see [`EditorModel::insert_typed`]).
    auto_close: bool,
    /// vim's 'cursorline': whether the caret's row is banded.
    cursor_line: bool,
    /// Whether the gutter's numbers are held at each row's own
    /// ([`EditorModel::fix_absolute_line_numbers`]).
    absolute_line_numbers: bool,
    /// The pairs typing inserted whose closers typing may still move over,
    /// by closer (see [`EditorModel::forget_auto_closed`]).
    auto_closed: Vec<pairs::AutoClosed>,
    /// What shrinking selection steps back through (see [`smart_select`]).
    expand_history: Option<smart_select::ExpandHistory>,
    /// The snippet whose tabstops tab and shift-tab walk (see [`snippet`]).
    snippet: Option<snippet::SnippetSession>,
    /// Where the user's last edit ended; shared with splits (see
    /// [`last_edit`]).
    last_edit: last_edit::LastEdit,
    /// The selections Cursor Undo and Cursor Redo step through.
    cursor_history: cursor_history::CursorHistory,
    /// The ranges whose typing is mirrored (see [`linked_ranges`]).
    linked: Option<linked_ranges::LinkedSession>,
}

impl EditorModel {
    /// A model of `buffer`, saved to `path`. Saves refuse a file changed
    /// since the buffer's [`DiskStamp`](fe_buffer::DiskStamp); a buffer
    /// that doesn't know one (see [`Buffer::disk_stamp_known`]) is
    /// stamped by its first save.
    pub fn new(mut buffer: Buffer, path: Option<PathBuf>) -> Self {
        let events = buffer.subscribe();
        let snapshot = buffer.snapshot();
        let selections = SelectionSet::caret(&snapshot, 0);
        let display = DisplayMap::new(&snapshot, 4);
        let indent_style = detect_indent_style(snapshot.text());
        let mut history = History::new(buffer.subscribe(), &snapshot);
        history.stamped = path.clone();
        let caught_up = history.join(snapshot.version());
        let model = Self {
            buffer: Rc::new(RefCell::new(buffer)),
            history: Rc::new(RefCell::new(history)),
            caught_up,
            snapshot,
            selections,
            goals: Vec::new(),
            column_box: None,
            tab_size: 4,
            indent_style,
            path: disk::PathLink::new(path),
            events,
            display,
            widths: Box::new(Monospace),
            soft_wrap: false,
            wrap_width: 80.,
            origin: Origin::User,
            transactions: None,
            diagnostics: None,
            row_changes: RowChangeState::new(),
            decorations: Vec::new(),
            typing: None,
            clock: Rc::new(Instant::now),
            auto_close: true,
            cursor_line: true,
            absolute_line_numbers: false,
            auto_closed: Vec::new(),
            expand_history: None,
            snippet: None,
            last_edit: Rc::default(),
            cursor_history: Default::default(),
            linked: None,
        };
        model.row_changes.track(&model.caught_up);
        model
    }

    /// Reads `path` as UTF-8, recording the file's stamp so a save can
    /// tell whether something else wrote it since.
    pub fn open(path: impl AsRef<Path>) -> io::Result<Self> {
        let path = path.as_ref();
        let file = std::fs::File::open(path)?;
        let stamp = DiskStamp::from_metadata(&file.metadata()?)?;
        let mut buffer = Buffer::from_reader(io::BufReader::with_capacity(256 * 1024, file))?;
        buffer.set_disk_stamp(Some(stamp));
        Ok(Self::new(buffer, Some(path.to_path_buf())))
    }

    /// A second model over the same buffer, for a split: same path, tab size,
    /// indent style, wrap, line numbers, auto-closing, selections, diagnostics and decoration providers (the same
    /// ones; providers added to either later aren't added to the other),
    /// but its own display rows with nothing folded. It shares this one's
    /// row changes, diff base and all, until [`EditorModel::own_row_changes`].
    /// Its char widths are [`Monospace`] until set.
    pub fn split(&self) -> EditorModel {
        let (events, snapshot) = {
            let mut buffer = self.buffer.borrow_mut();
            (buffer.subscribe(), buffer.snapshot())
        };
        let caught_up = {
            let mut history = self.history.borrow_mut();
            history.record();
            history.join(snapshot.version())
        };
        let mut model = Self {
            buffer: Rc::clone(&self.buffer),
            history: Rc::clone(&self.history),
            caught_up,
            display: DisplayMap::new(&snapshot, self.tab_size),
            snapshot,
            selections: self.selections.clone(),
            goals: Vec::new(),
            column_box: None,
            tab_size: self.tab_size,
            indent_style: self.indent_style,
            path: Rc::clone(self.path.latest()),
            events,
            widths: Box::new(Monospace),
            soft_wrap: self.soft_wrap,
            wrap_width: self.wrap_width,
            origin: Origin::User,
            transactions: None,
            diagnostics: self.diagnostics.as_ref().map(|set| set.boxed_clone()),
            row_changes: Rc::clone(&self.row_changes),
            decorations: self.decorations.clone(),
            typing: None,
            clock: Rc::clone(&self.clock),
            auto_close: self.auto_close,
            cursor_line: self.cursor_line,
            absolute_line_numbers: false,
            auto_closed: Vec::new(),
            expand_history: None,
            snippet: None,
            last_edit: Rc::clone(&self.last_edit),
            cursor_history: Default::default(),
            linked: None,
        };
        model.row_changes.track(&model.caught_up);
        model.display.set_line_numbers(self.line_numbers());
        model.display.set_scroll_off(self.scroll_off());
        model.apply_wrap();
        model
    }

    /// Gives this model row changes of its own, with no diff base: models
    /// split from it before keep the state they shared with it, base and
    /// change bars, and models split from it after share the new one. For
    /// a split that compares against something else, such as a diff view's
    /// other side, while the file's editors compare against git.
    pub fn own_row_changes(&mut self) {
        self.row_changes = RowChangeState::new();
        self.row_changes.track(&self.caught_up);
    }

    /// Whether `other` edits the same buffer, made from this one (or it from
    /// this) by [`EditorModel::split`].
    pub fn shares_buffer_with(&self, other: &EditorModel) -> bool {
        Rc::ptr_eq(&self.buffer, &other.buffer)
    }

    /// The file it saves to: the path last set through this model or any
    /// split of its buffer ([`EditorModel::set_path`]).
    pub fn path(&self) -> Option<&Path> {
        self.path.latest().path()
    }

    /// The shared buffer, as it is now. Don't hold the borrow across calls
    /// into this or another model of the buffer.
    pub fn buffer(&self) -> Ref<'_, Buffer> {
        self.buffer.borrow()
    }

    /// The shared buffer, to edit directly. Dropping the guard catches this
    /// model up; don't hold it across calls into another model of the
    /// buffer.
    pub fn buffer_mut(&mut self) -> BufferMut<'_> {
        BufferMut {
            buffer: Some(self.buffer.borrow_mut()),
            shared: &self.buffer,
            history: &self.history,
            caught_up: &self.caught_up,
            snapshot: &mut self.snapshot,
            display: &mut self.display,
            widths: &mut self.widths,
            events: &self.events,
            last_edit: &self.last_edit,
            by_user: self.origin == Origin::User,
        }
    }

    /// The buffer as of the last catch-up (see [`EditorModel`]).
    pub fn snapshot(&self) -> &BufferSnapshot {
        &self.snapshot
    }

    /// The text as of the last catch-up (see [`EditorModel`]).
    pub fn text(&self) -> &Text {
        self.snapshot.text()
    }

    pub fn tab_size(&self) -> usize {
        self.tab_size
    }

    pub fn set_tab_size(&mut self, tab_size: usize) {
        self.tab_size = tab_size.max(1);
        self.display.set_tab_size(self.tab_size, &mut *self.widths);
        self.wrap_near_cursor();
    }

    /// The indentation the text used when the model was made (see
    /// [`detect_indent_style`]), or as set since; `None` when it couldn't
    /// tell, for `tab_size` spaces.
    pub fn indent_style(&self) -> Option<IndentStyle> {
        self.indent_style
    }

    pub fn set_indent_style(&mut self, style: Option<IndentStyle>) {
        // A zero width would divide by zero in `tab`: use the default.
        self.indent_style = match style {
            Some(IndentStyle::Spaces(0)) => None,
            style => style,
        };
    }

    /// One level of indentation: a tab, `n` spaces for
    /// [`IndentStyle::Spaces`], or `tab_size` spaces with no style.
    pub fn indent_unit(&self) -> String {
        match self.indent_style {
            Some(IndentStyle::Tabs) => "\t".to_owned(),
            Some(IndentStyle::Spaces(n)) => " ".repeat(n.into()),
            None => " ".repeat(self.tab_size),
        }
    }

    /// The display rows, as of the last catch-up (see [`EditorModel`]).
    pub fn display(&self) -> &DisplayMap {
        &self.display
    }

    /// Catches up with the buffer: takes in edits made through other models
    /// or [`EditorModel::buffer_mut`], bringing the display rows up to date.
    /// Wrapping rows still pending is [`EditorModel::wrap_pending`]'s job.
    pub fn sync_display(&mut self) {
        self.refresh();
        if let Some(set) = &mut self.diagnostics {
            set.refresh(&self.snapshot);
        }
        for (_, provider) in &self.decorations {
            provider.borrow_mut().refresh(&self.snapshot);
        }
        // Nothing reads events outside undo and redo, which drain them
        // first; this keeps them from piling up while others edit.
        self.events.drain();
        self.poll_typing();
        self.forget_auto_closed();
        self.follow_snippet();
        self.follow_linked();
        // Lets go of the paths a split set since.
        self.path = Rc::clone(self.path.latest());
    }

    /// The buffer's diagnostics in the text as of the last catch-up (see
    /// [`EditorModel`]), by start.
    pub fn diagnostics(&self) -> Vec<DiagnosticEntry<'_>> {
        self.diagnostics
            .as_ref()
            .map_or_else(Vec::new, |set| set.entries(&self.snapshot))
    }

    /// Registers `provider`, painted over those registered before it at the
    /// same priority. The host keeps its own handle to update it, then
    /// repaints.
    pub fn add_decoration_provider(
        &mut self,
        provider: Rc<RefCell<dyn DecorationProvider>>,
    ) -> ProviderId {
        let id = ProviderId::next();
        self.decorations.push((id, provider));
        id
    }

    /// Unregisters provider `id`; returns whether it was registered.
    pub fn remove_decoration_provider(&mut self, id: ProviderId) -> bool {
        let before = self.decorations.len();
        self.decorations.retain(|(registered, _)| *registered != id);
        self.decorations.len() != before
    }

    /// Every provider's decorations overlapping `range`, in the text as of
    /// the last catch-up (see [`EditorModel`]), in paint order: by
    /// priority, then registration, then start, the last on top.
    pub fn decorations(&self, range: Range<usize>) -> Vec<Decoration> {
        let mut all: Vec<(usize, Decoration)> = Vec::new();
        let mut out = Vec::new();
        // The changed-rows provider is shared state, not registry
        // membership, so every split sees a base the moment it's set;
        // below every registered provider.
        let shared = self
            .row_changes
            .has_base()
            .then(|| self.row_changes.provider())
            .flatten()
            .map(|provider| (ProviderId::next(), provider));
        let registry = shared.into_iter().chain(self.decorations.iter().cloned());
        for (registered, (_, provider)) in registry.enumerate() {
            provider
                .borrow()
                .decorations(&self.snapshot, range.clone(), &mut out);
            all.extend(out.drain(..).map(|item| (registered, item)));
        }
        all.sort_by_key(|(registered, item)| (item.priority, *registered, item.range.start));
        all.into_iter().map(|(_, item)| item).collect()
    }

    /// Sets the text [`EditorModel::row_changes`] compares against (the
    /// file's text in git, say); `None` turns row changes off. Setting the
    /// same text again changes nothing.
    /// Diffing resumes after [`EditorModel::supply_row_changes`].
    pub fn set_diff_base(&mut self, base: Option<Arc<str>>) {
        self.row_changes.set_base(base);
    }

    /// Takes `changes` as buffer version `version`'s row changes against
    /// `base`, diffed by the host (off the main thread, say), and from now
    /// on never diffs: [`EditorModel::row_changes`] gives the changes
    /// supplied for the snapshot's version, or until those arrive the last
    /// ones supplied. `base` is what [`EditorModel::revert_changes`]
    /// reverts to. [`EditorModel::set_diff_base`] diffs again. Shared with
    /// splits, as the base is.
    pub fn supply_row_changes(
        &mut self,
        base: Arc<str>,
        version: Version,
        changes: Arc<[RowChange]>,
    ) {
        self.row_changes.supply(base, version, changes);
    }

    /// Puts the diff base's rows back over every change meeting `rows` (rows
    /// of the current text; a deletion meets them when they hold its row or
    /// the row above), each change whole, as one edit and one undo step,
    /// with the caret on the first reverted row. Returns how many changes
    /// reverted; 0, with no edit, without a base or a change in `rows`.
    pub fn revert_changes(&mut self, rows: Range<u32>) -> usize {
        self.sync_display();
        let Some(base) = self.row_changes.base() else {
            return 0;
        };
        let text = self.text().to_string();
        let diff = TextDiff::new(&base, &text);
        let picked = |row: u32| rows.contains(&row);
        let chosen: Vec<&Hunk> = diff
            .hunks()
            .iter()
            .filter(|hunk| {
                if hunk.right.is_empty() {
                    picked(hunk.right.start) || hunk.right.start.checked_sub(1).is_some_and(picked)
                } else {
                    rows.start.max(hunk.right.start) < rows.end.min(hunk.right.end)
                }
            })
            .collect();
        let Some(first) = chosen.first() else {
            return 0;
        };
        let first_row = first.right.start;
        let (base_text, _) = Text::from_file_contents(&base);
        let edits = {
            let current = self.text();
            chosen
                .iter()
                .map(|hunk| row_swap(current, &hunk.right, &base_text, &hunk.left))
                .collect()
        };
        let count = chosen.len();
        self.apply_with_carets(edits);
        let text = self.text();
        let at = text.row_start(first_row.min(text.row_count().saturating_sub(1)));
        self.set_selections([caret(at)]);
        count
    }

    /// The text as of the last catch-up against the diff base, as changed
    /// rows sorted by row; empty without a base, when the text equals it, or
    /// when the base or the text is over 5 MiB. Diffed lazily, once per
    /// buffer version, unless the host supplies them
    /// ([`EditorModel::supply_row_changes`]).
    pub fn row_changes(&self) -> Arc<[RowChange]> {
        self.row_changes.changes(&self.snapshot)
    }

    /// The diagnostics as the host applied them, if it keyed them by `S`
    /// and `I`.
    pub fn diagnostic_set<S: Copy + Eq + 'static, I: Copy + Eq + 'static>(
        &self,
    ) -> Option<&DiagnosticSet<S, I>> {
        self.diagnostics.as_ref()?.as_any().downcast_ref()
    }

    /// Catches up, then [`DiagnosticSet::apply`]s `items` to the buffer's
    /// diagnostics. A set keyed by other types is replaced.
    pub fn apply_diagnostics<S: Copy + Eq + 'static, I: Copy + Eq + 'static>(
        &mut self,
        server: S,
        identity: I,
        version: Version,
        items: Vec<(Range<usize>, Diagnostic)>,
        active: Option<I>,
    ) -> bool {
        self.sync_display();
        let set = diagnostic_set_mut::<S, I>(&mut self.diagnostics);
        set.apply(&self.snapshot, server, identity, version, items, active)
    }

    /// [`DiagnosticSet::clear`]s `server`'s diagnostics from `identity`.
    pub fn clear_diagnostics<S: Copy + Eq + 'static, I: Copy + Eq + 'static>(
        &mut self,
        server: S,
        identity: I,
    ) -> bool {
        diagnostic_set_mut::<S, I>(&mut self.diagnostics).clear(server, identity)
    }

    /// Forgets every diagnostic, and the identities seen cleared: for a
    /// host whose servers' keys start over.
    pub fn reset_diagnostics(&mut self) {
        self.diagnostics = None;
    }

    /// Takes a new snapshot and syncs the display rows to it, if the buffer
    /// moved on. Leaves the events for the caller.
    fn refresh(&mut self) {
        catch_up(
            &self.buffer,
            &self.history,
            &self.caught_up,
            &mut self.snapshot,
            &mut self.display,
            &mut *self.widths,
        );
    }

    /// Measures chars for soft wrap; [`Monospace`] until set.
    pub fn set_char_widths(&mut self, widths: Box<dyn CharWidth>) {
        self.widths = widths;
        self.sync_display();
        self.display.rewrap(&mut *self.widths);
        self.wrap_near_cursor();
    }

    pub fn soft_wrap(&self) -> bool {
        self.soft_wrap
    }

    pub fn set_soft_wrap(&mut self, soft_wrap: bool) {
        self.soft_wrap = soft_wrap;
        self.apply_wrap();
    }

    pub fn toggle_soft_wrap(&mut self) {
        self.set_soft_wrap(!self.soft_wrap);
    }

    /// Which numbers the gutter shows: vim's 'number' and
    /// 'relativenumber'. Each row's number until set.
    pub fn line_numbers(&self) -> LineNumbers {
        self.display.line_numbers()
    }

    /// Holds the gutter at each row's own number, whatever is set after:
    /// `:set rnu`, `nonu` and the editor's setting then change nothing.
    pub fn fix_absolute_line_numbers(&mut self) {
        self.absolute_line_numbers = true;
        self.display.set_line_numbers(LineNumbers::default());
    }

    pub fn set_line_numbers(&mut self, line_numbers: LineNumbers) {
        if self.absolute_line_numbers {
            return;
        }
        self.display.set_line_numbers(line_numbers);
    }

    /// vim's 'scrolloff': the rows autoscroll keeps between the caret and
    /// the window's edge. 3 until set.
    pub fn scroll_off(&self) -> u32 {
        self.display.scroll_off()
    }

    pub fn set_scroll_off(&mut self, scroll_off: u32) {
        self.display.set_scroll_off(scroll_off);
    }

    /// vim's 'cursorline': whether the caret's row is banded. On until set.
    pub fn cursor_line(&self) -> bool {
        self.cursor_line
    }

    pub fn set_cursor_line(&mut self, cursor_line: bool) {
        self.cursor_line = cursor_line;
    }

    /// vim's 'number': each row's number, or with 'relativenumber' the
    /// caret's row's.
    pub fn number(&self) -> bool {
        self.line_numbers().number
    }

    pub fn set_number(&mut self, number: bool) {
        let relative = self.line_numbers().relative;
        self.set_line_numbers(LineNumbers { number, relative });
    }

    /// vim's 'relativenumber': how many rows each row is from the primary
    /// caret's.
    pub fn relative_number(&self) -> bool {
        self.line_numbers().relative
    }

    pub fn set_relative_number(&mut self, relative: bool) {
        let number = self.line_numbers().number;
        self.set_line_numbers(LineNumbers { number, relative });
    }

    /// Where soft wrap wraps when it's on, in the unit of the char widths.
    pub fn set_wrap_width(&mut self, width: f32) {
        if self.fit_wrap_width(width) {
            self.wrap_near_cursor();
        }
    }

    /// Like [`EditorModel::set_wrap_width`], but wraps nothing: for the frame
    /// loop, which wraps pending rows a slice at a time around the
    /// viewport. Returns whether the wrap width changed.
    pub fn fit_wrap_width(&mut self, width: f32) -> bool {
        self.wrap_width = width;
        self.invalidate_wrap()
    }

    fn apply_wrap(&mut self) {
        if self.invalidate_wrap() {
            self.wrap_near_cursor();
        }
    }

    /// Points the display at the wrap width in force, marking rows pending
    /// if it changed. Returns whether it did.
    fn invalidate_wrap(&mut self) -> bool {
        self.sync_display();
        let width = self.soft_wrap.then_some(self.wrap_width);
        let changed = width != self.display.wrap_width();
        self.display.set_wrap_width(width, &mut *self.widths);
        changed
    }

    /// Wraps one slice of pending rows around the primary cursor's buffer
    /// row, so a small file is wrapped by the time a command returns and a
    /// large one has the rows the cursor is on.
    fn wrap_near_cursor(&mut self) {
        let row = self
            .text()
            .offset_to_point(self.primary_selection().head())
            .row;
        self.wrap_pending(row);
    }

    /// Wraps one [`WRAP_SLICE_BYTES`] slice of pending rows, those from
    /// buffer row `around_row` onward first. Returns whether rows are still
    /// pending; the frame loop calls this until they're not.
    pub fn wrap_pending(&mut self, around_row: u32) -> bool {
        self.display
            .wrap_pending(around_row, WRAP_SLICE_BYTES, &mut *self.widths)
    }

    /// [`EditorModel::wrap_pending`] for a viewport whose top is `top`, in
    /// display rows. Wraps around the top row's buffer row and returns
    /// whether rows are still pending, and the top that keeps the top
    /// row's first char at the same height: on a row that is now wrapped
    /// differently, the row it moved into.
    pub fn wrap_pending_at(&mut self, top: f32) -> (bool, f32) {
        let top = top.max(0.);
        let row = (top as u32).min(self.display.row_count().saturating_sub(1));
        let anchor = self.display.row(row);
        let pending = self.wrap_pending(anchor.buffer_row);
        let row_now = self.display.row_for_offset(anchor.range.start);
        (pending, row_now as f32 + (top - row as f32))
    }

    /// Folds the rows each selection spans or, for a caret, the fold
    /// `candidate_at` gives for its row, else the indented block it heads or
    /// is in. Carets folded away move to the fold's header.
    ///
    /// `candidate_at` gives rows of [`EditorModel::text`], for the row the
    /// caret is shown on: those folds are made there and then caught up
    /// with the buffer. Selected rows and indented blocks are found in the
    /// buffer as it is once caught up, and a selection spanning rows then
    /// folds them whether or not it got a candidate.
    pub fn fold(&mut self, candidate_at: &dyn Fn(u32) -> Option<RangeInclusive<u32>>) {
        self.fold_from(candidate_at, true);
    }

    /// [`EditorModel::fold`], with the indented block for a caret `candidate_at`
    /// has nothing for only if `indent_fallback`. Selected rows fold either way.
    pub fn fold_from(
        &mut self,
        candidate_at: &dyn Fn(u32) -> Option<RangeInclusive<u32>>,
        indent_fallback: bool,
    ) {
        let shown = self.snapshot.clone();
        let latest = self.buffer.borrow().snapshot();
        let mut selections = Vec::new();
        for selection in self.selections.iter() {
            let candidate = if selected_rows(&latest, selection).is_some() {
                None
            } else {
                let offset = shown.resolve(&selection.start);
                candidate_at(shown.text().offset_to_point(offset).row)
            };
            let has_candidate = candidate.is_some();
            if let Some(rows) = candidate {
                self.display.fold(rows);
            }
            selections.push((*selection, has_candidate));
        }
        self.sync_display();
        let text = self.text().clone();
        for (selection, has_candidate) in selections {
            let rows = selected_rows(&self.snapshot, &selection).or_else(|| {
                let offset = self.snapshot.resolve(&selection.start);
                let row = text.offset_to_point(offset).row;
                (!has_candidate && indent_fallback)
                    .then(|| indented_block(&text, row, self.tab_size))?
            });
            if let Some(rows) = rows {
                self.display.fold(rows);
            }
        }
        self.move_folded_carets();
    }

    /// Folds every one of `candidates`, rows of [`EditorModel::text`], or
    /// with none, every indented block in the buffer as it is now. Carets
    /// folded away move to the fold's header.
    pub fn fold_all(&mut self, candidates: impl IntoIterator<Item = RangeInclusive<u32>>) {
        let mut candidates = candidates.into_iter().peekable();
        if candidates.peek().is_some() {
            self.display.fold_many(candidates);
            self.sync_display();
        } else {
            self.sync_display();
            let blocks = indented_blocks(self.text(), self.tab_size);
            self.display.fold_many(blocks);
        }
        self.move_folded_carets();
    }

    /// Folds every one of `candidates`, rows of [`EditorModel::text`], and
    /// nothing else: with none, nothing folds. Carets folded away move to
    /// the fold's header.
    pub fn fold_all_exact(&mut self, candidates: impl IntoIterator<Item = RangeInclusive<u32>>) {
        self.display.fold_many(candidates);
        self.sync_display();
        self.move_folded_carets();
    }

    /// Folds every one of `folds`, rows of [`EditorModel::text`], and touches
    /// nothing else, so the selections, their primary and the goal columns
    /// stand: for a host closing folds it opened, with no caret in them.
    pub fn restore_folds(&mut self, folds: impl IntoIterator<Item = RangeInclusive<u32>>) {
        self.display.fold_many(folds);
        self.sync_display();
    }

    /// Folds `rows`, rows of [`EditorModel::text`], behind their first.
    /// Carets folded away move to it.
    pub fn fold_rows(&mut self, rows: RangeInclusive<u32>) {
        self.display.fold(rows);
        self.sync_display();
        self.move_folded_carets();
    }

    /// Unfolds the folds whose header or hidden rows overlap `rows`, rows of
    /// [`EditorModel::text`].
    pub fn unfold_rows(&mut self, rows: RangeInclusive<u32>) {
        self.display.unfold(rows);
        self.sync_display();
    }

    /// Unfolds the folds on the rows of each selection.
    pub fn unfold(&mut self) {
        self.sync_display();
        for selection in self.selections() {
            let start = self.text().offset_to_point(selection.range.start).row;
            let end = self.text().offset_to_point(selection.range.end).row;
            self.unfold_rows(start..=end);
        }
    }

    pub fn unfold_all(&mut self) {
        self.sync_display();
        self.display.unfold_all();
    }

    /// Moves the carets in folded rows to their fold's header.
    fn move_folded_carets(&mut self) {
        let selections: Vec<_> = self
            .selections()
            .into_iter()
            .map(|selection| {
                let head = self.skip_folds(selection.head(), false);
                if head == selection.head() {
                    selection
                } else {
                    caret(head)
                }
            })
            .collect();
        self.set_selections(selections);
    }

    /// Moves an offset in folded rows out of them: past them going
    /// `forward` (unless they run to the end), otherwise to the end of
    /// their header.
    fn skip_folds(&self, offset: usize, forward: bool) -> usize {
        let text = self.text();
        let row = text.offset_to_point(offset).row;
        let Some(hidden) = self.display.hidden_rows(row) else {
            return offset;
        };
        if forward && hidden.end < text.row_count() {
            return text.row_start(hidden.end);
        }
        let header = hidden.start - 1;
        text.row_start(header) + text.row_len(header) as usize
    }

    pub fn is_dirty(&self) -> bool {
        self.buffer.borrow().is_dirty()
    }

    /// The selections, sorted by position, in [`EditorModel::text`]'s
    /// offsets.
    pub fn selections(&self) -> Vec<ResolvedSelection> {
        self.selections.resolve(&self.snapshot)
    }

    /// The selection that scrolling follows: the one Select Next Occurrence
    /// or Move Last Selection to Next Find Match last added or moved, while
    /// no other change replaces the selections; otherwise the last one.
    pub fn primary_selection(&self) -> ResolvedSelection {
        self.selections
            .primary_in(&self.snapshot)
            .unwrap_or(ResolvedSelection {
                range: 0..0,
                reversed: false,
            })
    }

    pub fn expanded_row(&self, row: u32) -> ExpandedRow {
        ExpandedRow::new(&self.text().row_to_string(row), self.tab_size)
    }

    /// Replaces all selections, given in [`EditorModel::text`]'s offsets.
    /// They're sorted and overlapping ones merged.
    /// Ends any run of typing, even if they're where they were.
    pub fn set_selections(&mut self, selections: impl IntoIterator<Item = ResolvedSelection>) {
        let selections = SelectionSet::from_resolved(&self.snapshot, selections);
        self.replace_selections(selections);
    }

    /// [`EditorModel::set_selections`], making the one at `primary` (or
    /// the one it merges into) the primary selection.
    pub(crate) fn set_selections_with_primary(
        &mut self,
        selections: impl IntoIterator<Item = ResolvedSelection>,
        primary: Range<usize>,
    ) {
        let selections: Vec<_> = selections.into_iter().collect();
        let set = match selections
            .iter()
            .position(|selection| selection.range == primary)
        {
            Some(ix) => SelectionSet::from_resolved_with_primary(&self.snapshot, selections, ix),
            None => SelectionSet::from_resolved(&self.snapshot, selections),
        };
        self.replace_selections(set);
    }

    /// The selections as offsets, with what moving them keeps (which is
    /// primary, the columns vertical moves aim for, a box selection under
    /// way) and the cursor history's earlier selections, for
    /// [`EditorModel::restore_selection_state`].
    pub fn selection_state(&self) -> SelectionState {
        let selections = self.selections();
        let primary = self.primary_selection();
        let primary = selections
            .iter()
            .position(|selection| *selection == primary);
        SelectionState {
            selections,
            primary,
            goals: self.goals.clone(),
            column_box: self.column_box.clone(),
            cursor_history: self.cursor_history.resolve(&self.snapshot),
            expand_history: self.live_expand_history(),
        }
    }

    /// Puts back `state`, taken from this model, once the buffer is back at
    /// the text it had then, after edits that took it away and back (as
    /// [`Buffer::import_undo`] makes): catches up with the buffer, then
    /// selects the same offsets, with the same primary, goals and box
    /// selection (which goes on from the text as it is now), and puts the
    /// cursor history's earlier selections back at their offsets, without
    /// ending a run of typing or recording cursor history, as though the
    /// edits never moved them. A state from a text of another length is
    /// ignored.
    pub fn restore_selection_state(&mut self, state: SelectionState) {
        self.refresh();
        let len = self.text().len();
        if state
            .selections
            .iter()
            .any(|selection| selection.range.end > len)
        {
            return;
        }
        self.selections = match state.primary {
            Some(ix) => {
                SelectionSet::from_resolved_with_primary(&self.snapshot, state.selections, ix)
            }
            None => SelectionSet::from_resolved(&self.snapshot, state.selections),
        };
        self.goals = state.goals;
        let version = self.snapshot.version();
        self.column_box = (state.column_box).map(|column_box| column_box.at_version(version));
        self.cursor_history =
            cursor_history::CursorHistory::anchored(state.cursor_history, &self.snapshot);
        self.expand_history = (state.expand_history).map(|history| history.at_version(version));
    }

    /// Has undoing and redoing each of `transactions`, from this model or
    /// any other of its buffer, put one caret at the start of the text it
    /// changes (the first edit of the batch it ends with), rather than one
    /// at the end of each edit: for transactions no editor made, as an
    /// undo history read from disk.
    pub fn put_carets_at_change_start(
        &mut self,
        transactions: impl IntoIterator<Item = TransactionId>,
    ) {
        let mut history = self.history.borrow_mut();
        history.change_start_carets.extend(transactions);
    }

    fn replace_selections(&mut self, selections: SelectionSet) {
        self.end_typing();
        self.goals.clear();
        self.column_box = None;
        self.record_cursor_history(&selections);
        self.selections = selections;
        self.forget_auto_closed();
        self.follow_snippet();
        self.follow_linked();
    }

    /// Places a single caret.
    pub fn set_cursor(&mut self, offset: usize) {
        let offset = self.text().clip_offset(offset, Bias::Left);
        self.goals.clear();
        self.set_selections_moving([caret(offset)]);
    }

    /// Selects `range`; `reversed` puts the head at its start.
    pub fn select_range(&mut self, range: Range<usize>, reversed: bool) {
        let text = self.text();
        let range =
            text.clip_offset(range.start, Bias::Left)..text.clip_offset(range.end, Bias::Right);
        self.goals.clear();
        self.set_selections([ResolvedSelection { range, reversed }]);
    }

    /// Moves the primary selection's head to `offset`, keeping its tail; other
    /// selections are dropped. Used for shift-click and drag.
    pub fn extend_primary_to(&mut self, offset: usize) {
        let offset = self.text().clip_offset(offset, Bias::Left);
        let tail = self.primary_selection().tail();
        self.goals.clear();
        self.set_selections([selection_from(tail, offset)]);
    }

    pub fn select_all(&mut self) {
        self.sync_display();
        let len = self.text().len();
        self.select_range(0..len, false);
    }

    /// The word (or run of punctuation or whitespace) around `offset`.
    pub fn word_range_at(&self, offset: usize) -> Range<usize> {
        let text = self.text();
        let row = self.row_span(offset);
        let class_at = |ix: usize| {
            chars_forward(text, ix..row.end)
                .next()
                .map(|(_, ch)| CharClass::of(ch))
        };
        // A click just past a word (on the space after it, or at the row's
        // end) selects the word rather than the gap.
        let mut col = offset;
        let prev = chars_backward(text, row.start..col)
            .next()
            .map(|(ix, _)| ix);
        let prev_class = prev.and_then(class_at);
        let class = match (class_at(col), prev_class) {
            (None | Some(CharClass::Whitespace), Some(prev_class))
                if prev_class != CharClass::Whitespace =>
            {
                col = prev.expect("has a previous char");
                prev_class
            }
            (Some(class), _) => class,
            (None, Some(prev_class)) => prev_class,
            (None, None) => return offset..offset,
        };
        let start = chars_backward(text, row.start..col)
            .take_while(|&(_, ch)| CharClass::of(ch) == class)
            .last()
            .map_or(col, |(ix, _)| ix);
        let end = chars_forward(text, col..row.end)
            .find(|&(_, ch)| CharClass::of(ch) != class)
            .map_or(row.end, |(ix, _)| ix);
        start..end
    }

    /// The whole row around `offset`, including its line break.
    pub fn line_range_at(&self, offset: usize) -> Range<usize> {
        let text = self.text();
        let row = text.offset_to_point(offset).row;
        let start = text.row_start(row);
        let end = if row + 1 < text.row_count() {
            text.row_start(row + 1)
        } else {
            text.len()
        };
        start..end
    }

    pub fn move_cursors(&mut self, movement: Movement, extend: bool) {
        self.sync_display();
        let selections = self.selections();
        if !movement.is_vertical() || self.goals.len() != selections.len() {
            self.goals = vec![None; selections.len()];
        }
        let mut goals = std::mem::take(&mut self.goals);
        let mut moved = Vec::with_capacity(selections.len());
        for (selection, goal) in selections.iter().zip(goals.iter_mut()) {
            let (tail, head) = (selection.tail(), selection.head());
            let collapsed = !extend && !selection.range.is_empty();
            let new_head = match movement {
                Movement::Left if collapsed => selection.range.start,
                Movement::Right if collapsed => selection.range.end,
                _ => self.moved(head, movement, goal),
            };
            moved.push(if extend {
                selection_from(tail, new_head)
            } else {
                caret(new_head)
            });
        }
        self.set_selections_moving(moved);
        // Merging can change the count; goals only survive if it didn't.
        self.goals = if goals.len() == self.selections.len() {
            goals
        } else {
            Vec::new()
        };
    }

    fn moved(&self, offset: usize, movement: Movement, goal: &mut Option<usize>) -> usize {
        let text = self.text();
        let moved = match movement {
            Movement::Left => self.prev_grapheme(offset),
            Movement::Right => self.next_grapheme(offset),
            Movement::WordLeft => self.prev_word(offset),
            Movement::WordRight => self.next_word(offset),
            Movement::SubwordLeft => self.prev_subword(offset),
            Movement::SubwordRight => self.next_subword(offset),
            Movement::LineStart => {
                let row = self.row_span(offset);
                let indent = row.start + self.indent_len(&row);
                if offset == indent { row.start } else { indent }
            }
            Movement::LineEnd => {
                let row = text.offset_to_point(offset).row;
                text.row_start(row) + text.row_len(row) as usize
            }
            Movement::DocumentStart => 0,
            Movement::DocumentEnd => text.len(),
            Movement::Up => self.vertical(offset, -1, goal),
            Movement::Down => self.vertical(offset, 1, goal),
            Movement::PageUp(rows) => self.vertical(offset, -(rows.max(1) as i64), goal),
            Movement::PageDown(rows) => self.vertical(offset, rows.max(1) as i64, goal),
        };
        self.skip_folds(moved, movement.is_forward())
    }

    /// Moves `delta` display rows, keeping the goal column.
    fn vertical(&self, offset: usize, delta: i64, goal: &mut Option<usize>) -> usize {
        let display = &self.display;
        let row = display.row_for_offset(offset);
        let column = *goal.get_or_insert_with(|| {
            let range = display.row(row).range;
            let expanded = self.expanded_range(range.clone());
            expanded.visible_column(expanded.to_display(offset.saturating_sub(range.start)))
        });
        let target = row as i64 + delta;
        if target < 0 {
            return 0;
        }
        if target >= display.row_count() as i64 {
            return self.text().len();
        }
        let target = display.row(target as u32);
        let expanded = self.expanded_range(target.range.clone());
        let column =
            expanded.to_buffer(expanded.display_col_for_visible_column(column), Bias::Left);
        let offset = target.range.start + column;
        if !target.last && offset >= target.range.end {
            // The end of a soft-wrapped row is the start of the next one.
            let before_end = self.prev_grapheme(target.range.end);
            return before_end.max(target.range.start);
        }
        offset
    }

    fn expanded_range(&self, range: Range<usize>) -> ExpandedRow {
        ExpandedRow::new(&self.text().slice_to_string(range), self.tab_size)
    }

    /// The offsets of the row containing `offset`, without its line break.
    pub(crate) fn row_span(&self, offset: usize) -> Range<usize> {
        let text = self.text();
        let row = text.offset_to_point(offset).row;
        let start = text.row_start(row);
        start..start + text.row_len(row) as usize
    }

    /// The length of the whitespace the row starts with.
    fn indent_len(&self, row: &Range<usize>) -> usize {
        chars_forward(self.text(), row.clone())
            .find(|&(_, ch)| !ch.is_whitespace())
            .map_or(row.end, |(ix, _)| ix)
            - row.start
    }

    /// The grapheme boundary after (`forward`) or before `offset` within its
    /// row, reading a window of the row around it, widened while a cluster
    /// might continue past its edge.
    fn grapheme_boundary(&self, offset: usize, row: &Range<usize>, forward: bool) -> usize {
        let text = self.text();
        let (row_start, row_len) = (row.start, row.len());
        let col = offset - row_start;
        let mut cursor = GraphemeCursor::new(col, row_len, true);
        let mut half = GRAPHEME_WINDOW;
        loop {
            let start = text.clip_offset(offset.saturating_sub(half).max(row_start), Bias::Left);
            let end = text.clip_offset((offset + half).min(row.end), Bias::Right);
            let window = text.slice_to_string(start..end);
            let found = if forward {
                cursor.next_boundary(&window, start - row_start)
            } else {
                cursor.prev_boundary(&window, start - row_start)
            };
            match found {
                Ok(boundary) => {
                    return match (boundary, forward) {
                        (Some(boundary), _) => row_start + boundary,
                        (None, true) => row.end,
                        (None, false) => row_start,
                    };
                }
                Err(GraphemeIncomplete::PreContext(end)) => {
                    // Context before the window: a run of regional indicators
                    // or an emoji sequence can reach back past it.
                    let end = row_start + end;
                    let start =
                        text.clip_offset(end.saturating_sub(half).max(row_start), Bias::Left);
                    cursor.provide_context(&text.slice_to_string(start..end), start - row_start);
                }
                Err(_) if start == row_start && end == row.end => {
                    return if forward { row.end } else { row_start };
                }
                Err(_) => half *= 2,
            }
        }
    }

    pub(crate) fn prev_grapheme(&self, offset: usize) -> usize {
        let row = self.row_span(offset);
        if offset == row.start {
            return offset.saturating_sub(1);
        }
        self.grapheme_boundary(offset, &row, false)
    }

    pub(crate) fn next_grapheme(&self, offset: usize) -> usize {
        let row = self.row_span(offset);
        if offset >= row.end {
            return (offset + 1).min(self.text().len());
        }
        self.grapheme_boundary(offset, &row, true)
    }

    pub(crate) fn next_word(&self, offset: usize) -> usize {
        let row = self.row_span(offset);
        if offset >= row.end {
            return (offset + 1).min(self.text().len());
        }
        let mut chars = chars_forward(self.text(), offset..row.end).peekable();
        let mut end = offset;
        while let Some(&(ix, ch)) = chars.peek()
            && ch.is_whitespace()
        {
            end = ix + ch.len_utf8();
            chars.next();
        }
        if let Some(&(_, first)) = chars.peek() {
            let class = CharClass::of(first);
            while let Some(&(ix, ch)) = chars.peek()
                && CharClass::of(ch) == class
            {
                end = ix + ch.len_utf8();
                chars.next();
            }
        }
        end
    }

    pub(crate) fn prev_word(&self, offset: usize) -> usize {
        let row = self.row_span(offset);
        if offset == row.start {
            return offset.saturating_sub(1);
        }
        let mut chars = chars_backward(self.text(), row.start..offset).peekable();
        let mut start = offset;
        while let Some(&(ix, ch)) = chars.peek()
            && ch.is_whitespace()
        {
            start = ix;
            chars.next();
        }
        if let Some(&(_, first)) = chars.peek() {
            let class = CharClass::of(first);
            while let Some(&(ix, ch)) = chars.peek()
                && CharClass::of(ch) == class
            {
                start = ix;
                chars.next();
            }
        }
        start
    }

    /// Replaces every selection with `text` and leaves a caret after each,
    /// as typing does: consecutive typing is one undo step (see
    /// [`TYPING_PAUSE`]).
    pub fn insert(&mut self, text: &str) {
        self.insert_grouped(text, Typed::insert(text));
    }

    /// [`EditorModel::insert`], joining the run of typing only if `typed`
    /// says to; `None` makes it a step of its own (a paste, an accepted
    /// suggestion).
    pub(crate) fn insert_grouped(&mut self, text: &str, typed: Option<Typed>) {
        self.sync_display();
        let selections = self.selections();
        let edits = selections
            .iter()
            .map(|selection| (selection.range.clone(), text.to_string()));
        self.apply_typed(edits.collect(), typed);
    }

    /// Like [`EditorModel::insert`], but if `text` has one line per selection,
    /// each selection gets its own line.
    pub fn paste(&mut self, text: &str) {
        self.sync_display();
        let selections = self.selections();
        let lines: Vec<&str> = text.lines().collect();
        if selections.len() > 1 && lines.len() == selections.len() {
            let edits = selections
                .iter()
                .zip(lines)
                .map(|(selection, line)| (selection.range.clone(), line.to_string()))
                .collect();
            self.apply_with_carets(edits);
        } else {
            self.insert_grouped(text, None);
        }
    }

    /// Inserts a line break, copying the current row's indentation, as for
    /// a host without syntax; `editor.newline` indents by the host's
    /// language ([`EditorModel::newline_in`]).
    pub fn newline(&mut self) {
        self.sync_display();
        let edits = self
            .selections()
            .into_iter()
            .map(|selection| {
                let row = self.row_span(selection.range.start);
                let indent_len = self.indent_len(&row).min(selection.range.start - row.start);
                let indent = self
                    .text()
                    .slice_to_string(row.start..row.start + indent_len);
                (selection.range, format!("\n{indent}"))
            })
            .collect();
        self.apply_with_carets(edits);
    }

    /// Inserts a tab at each caret with [`IndentStyle::Tabs`], else spaces
    /// up to the next multiple of the indent width (`tab_size` with no
    /// style); or if any selection touches more than one row, indents the
    /// rows selections touch ([`EditorModel::indent_rows`]).
    pub fn tab(&mut self) {
        self.sync_display();
        if self.touches_many_rows() {
            self.indent_rows();
            return;
        }
        let width = match self.indent_style {
            Some(IndentStyle::Tabs) => {
                let edits = self
                    .selections()
                    .into_iter()
                    .map(|selection| (selection.range, "\t".to_owned()))
                    .collect();
                self.apply_typed(edits, Typed::insert("\t"));
                return;
            }
            Some(IndentStyle::Spaces(n)) => usize::from(n),
            None => self.tab_size,
        };
        let edits = self
            .selections()
            .into_iter()
            .map(|selection| {
                let row = self.text().offset_to_point(selection.range.start).row;
                let expanded = self.expanded_row(row);
                let col = selection.range.start - self.text().row_start(row);
                let column = expanded.char_column(expanded.to_display(col));
                (selection.range, " ".repeat(width - column % width))
            })
            .collect();
        self.apply_typed(edits, Typed::insert(" "));
    }

    /// Deletes back a grapheme, or both halves of an empty pair typing
    /// closed (see [`EditorModel::insert_typed`]).
    pub fn backspace(&mut self) {
        self.delete_typed(|model, offset| {
            model
                .empty_pair_at(offset)
                .unwrap_or_else(|| model.prev_grapheme(offset)..offset)
        });
    }

    pub fn delete_forward(&mut self) {
        self.delete_typed(|model, offset| offset..model.next_grapheme(offset));
    }

    pub fn delete_word_left(&mut self) {
        self.delete_typed(|model, offset| model.prev_word(offset)..offset);
    }

    /// [`EditorModel::delete_with`] as typed: with only carets, consecutive
    /// deletes are one undo step.
    fn delete_typed(&mut self, around: impl Fn(&Self, usize) -> Range<usize>) {
        self.sync_display();
        let carets = self
            .selections()
            .iter()
            .all(|selection| selection.range.is_empty());
        self.delete_with(around, carets.then(Typed::delete));
    }

    /// Deletes each selection, or for carets the range `around` gives.
    pub(crate) fn delete_with(
        &mut self,
        around: impl Fn(&Self, usize) -> Range<usize>,
        typed: Option<Typed>,
    ) {
        self.sync_display();
        let edits = self
            .selections()
            .into_iter()
            .map(|selection| {
                let range = if selection.range.is_empty() {
                    around(self, selection.range.start)
                } else {
                    selection.range
                };
                (range, String::new())
            })
            .collect();
        self.apply_typed(edits, typed);
    }

    /// The text to copy: each selection, one per line. With only carets, the
    /// caret rows (including line breaks) are copied instead; the flag says so.
    pub fn copy_text(&self) -> (String, bool) {
        let selections = self.selections();
        let text = self.text();
        if selections
            .iter()
            .all(|selection| selection.range.is_empty())
        {
            let mut rows = String::new();
            for selection in &selections {
                rows.push_str(&text.slice_to_string(self.line_range_at(selection.range.start)));
            }
            if !rows.ends_with('\n') {
                rows.push('\n');
            }
            return (rows, true);
        }
        let parts: Vec<String> = selections
            .iter()
            .filter(|selection| !selection.range.is_empty())
            .map(|selection| text.slice_to_string(selection.range.clone()))
            .collect();
        (parts.join("\n"), false)
    }

    /// Copies, then deletes the selections (or caret rows).
    pub fn cut(&mut self) -> String {
        self.sync_display();
        let (copied, whole_rows) = self.copy_text();
        if whole_rows {
            let edits = self
                .selections()
                .into_iter()
                .map(|selection| (self.line_range_at(selection.range.start), String::new()))
                .collect();
            self.apply_with_carets(edits);
        } else {
            self.delete_with(|_, offset| offset..offset, None);
        }
        copied
    }

    pub fn undo(&mut self) -> Result<Option<TransactionId>, UndoError> {
        let ours = self.origin.clone();
        self.history_step(EditKind::Undo, |buffer| {
            buffer.undo(|origin| *origin == ours)
        })
    }

    pub fn redo(&mut self) -> Result<Option<TransactionId>, UndoError> {
        let ours = self.origin.clone();
        self.history_step(EditKind::Redo, |buffer| {
            buffer.redo(|origin| *origin == ours)
        })
    }

    /// Undoes or redoes (`kind`) what `step` does to the buffer, landing
    /// the carets as [`EditorModel::undo`] and [`EditorModel::redo`] do.
    fn history_step(
        &mut self,
        kind: EditKind,
        step: impl FnOnce(&mut Buffer) -> Result<Option<TransactionId>, UndoError>,
    ) -> Result<Option<TransactionId>, UndoError> {
        self.sync_display();
        self.end_typing();
        let result = step(&mut self.buffer.borrow_mut());
        if kind == EditKind::Undo {
            let pick = (self.caret_pick(&result).and_then(|pick| pick.undo))
                .or_else(|| self.change_start(&result));
            let starts = self.typing_starts(&result);
            self.place_carets_after_history_change(EditKind::Undo, pick, starts, None);
        } else {
            let pick = (self.caret_pick(&result).and_then(|pick| pick.redo))
                .or_else(|| self.change_start(&result));
            let selections = self.redo_selections(&result);
            self.place_carets_after_history_change(EditKind::Redo, pick, None, selections);
        }
        self.produced(result)
    }

    /// Takes this model's origin's history to its state `seq` in the
    /// buffer's [`UndoTree`](fe_buffer::UndoTree), as
    /// [`Buffer::undo_to`] does, but a step at a time
    /// ([`Buffer::undo_node`], [`Buffer::redo_node`]) with
    /// [`EditorModel::undo`] and [`EditorModel::redo`]'s caret handling, so
    /// the carets land where the last step's would, caret picks and redo selections
    /// included. Every step is checked first
    /// ([`Buffer::begin_undo_to`]), so a conflict anywhere on the way
    /// changes nothing, the run of typing included. Returns each step's
    /// transaction and kind, in order; `Ok(None)` if `seq` isn't a state
    /// of the tree.
    #[allow(clippy::type_complexity)]
    pub fn undo_to(
        &mut self,
        seq: u64,
    ) -> Result<Option<Vec<(TransactionId, EditKind)>>, UndoError> {
        let origin = self.origin.clone();
        let Some(walk) = self.buffer.borrow_mut().begin_undo_to(&origin, seq)? else {
            return Ok(None);
        };
        self.sync_display();
        self.end_typing();
        let steps = self.walk_steps(&origin, &walk.path);
        // The history limit the walk held off applies now, whatever the
        // steps did.
        self.buffer.borrow_mut().end_undo_to(walk);
        steps.map(Some)
    }

    /// Takes the steps of a walk [`EditorModel::undo_to`] began.
    fn walk_steps(
        &mut self,
        origin: &Origin,
        path: &fe_buffer::UndoPath,
    ) -> Result<Vec<(TransactionId, EditKind)>, UndoError> {
        let mut steps = Vec::with_capacity(path.undo.len() + path.redo.len());
        for &seq in &path.undo {
            let step = |buffer: &mut Buffer| buffer.undo_node(origin, seq);
            let Some(id) = self.history_step(EditKind::Undo, step)? else {
                debug_assert!(false, "a planned undo of {seq} has nothing to undo");
                break;
            };
            steps.push((id, EditKind::Undo));
        }
        for &seq in &path.redo {
            let step = |buffer: &mut Buffer| buffer.redo_node(origin, seq);
            let Some(id) = self.history_step(EditKind::Redo, step)? else {
                debug_assert!(false, "a planned redo of {seq} has nothing to redo");
                break;
            };
            steps.push((id, EditKind::Redo));
        }
        Ok(steps)
    }

    /// Where the transaction `result` undid or redid puts its caret, if it
    /// was given one ([`History::caret_picks`]).
    fn caret_pick(&self, result: &Result<Option<TransactionId>, UndoError>) -> Option<CaretPick> {
        let Ok(Some(id)) = result else {
            return None;
        };
        self.history.borrow().caret_picks.get(id).copied()
    }

    /// The selections a redo of the transaction `result` redid restores, if
    /// it was given them ([`EditorModel::pick_redo_selections`]).
    fn redo_selections(
        &self,
        result: &Result<Option<TransactionId>, UndoError>,
    ) -> Option<RedoSelections> {
        let Ok(Some(id)) = result else {
            return None;
        };
        self.history.borrow().redo_selections.get(id).cloned()
    }

    /// Has redoing transaction `id` restore `selections`, rather than a
    /// caret at the end of each edit.
    pub(crate) fn pick_redo_selections(&mut self, id: TransactionId, selections: RedoSelections) {
        self.history
            .borrow_mut()
            .redo_selections
            .insert(id, selections);
        self.prune_picks();
    }

    /// For a transaction [`EditorModel::put_carets_at_change_start`] named,
    /// a caret at the start of the first edit of the batch it ends with.
    fn change_start(&self, result: &Result<Option<TransactionId>, UndoError>) -> Option<CaretAt> {
        let Ok(Some(id)) = result else {
            return None;
        };
        self.history
            .borrow()
            .change_start_carets
            .contains(id)
            .then_some(CaretAt {
                edit: 0,
                count: CaretAt::ANY,
                offset: 0,
            })
    }

    /// Where the run of deletes `result` undid began, if its carets are
    /// known ([`History::typing_starts`]), followed through every edit since.
    fn typing_starts(
        &self,
        result: &Result<Option<TransactionId>, UndoError>,
    ) -> Option<Vec<usize>> {
        let Ok(Some(id)) = result else {
            return None;
        };
        let mut history = self.history.borrow_mut();
        history.record();
        let (_, starts) = history.typing_starts.get(id)?;
        Some(starts.iter().map(|(at, left)| at + left).collect())
    }

    /// Has undoing and redoing transaction `id`, from this model or any
    /// other of its buffer, put one caret, as `pick` says.
    pub(crate) fn pick_caret(&mut self, id: TransactionId, pick: CaretPick) {
        self.history.borrow_mut().caret_picks.insert(id, pick);
        self.prune_picks();
    }

    /// [`History::prune`] against this model's buffer.
    fn prune_picks(&mut self) {
        let buffer = self.buffer.borrow();
        self.history.borrow_mut().prune_picks(&buffer);
    }

    /// Runs `f` with edits, undo and redo acting as `origin` rather than
    /// the user. Returns its result and the transactions it produced: those
    /// it edited in, and those it undid or redid.
    ///
    /// The model acts as before once `f` exits, even by unwinding, so a
    /// host that catches a panic isn't left editing and undoing as `origin`.
    pub fn run_as<R>(
        &mut self,
        origin: Origin,
        f: impl FnOnce(&mut Self) -> R,
    ) -> (R, Vec<TransactionId>) {
        /// Puts the outer origin and transactions back when dropped.
        struct Restore<'a> {
            model: &'a mut EditorModel,
            origin: Origin,
            transactions: Option<Vec<TransactionId>>,
        }

        impl Drop for Restore<'_> {
            fn drop(&mut self) {
                self.model.origin = std::mem::replace(&mut self.origin, Origin::User);
                self.model.transactions = self.transactions.take();
            }
        }

        let outer = std::mem::replace(&mut self.origin, origin);
        let outer_transactions = self.transactions.replace(Vec::new());
        let restore = Restore {
            model: self,
            origin: outer,
            transactions: outer_transactions,
        };
        let result = f(restore.model);
        let transactions = restore.model.transactions.take();
        drop(restore);
        (result, transactions.unwrap_or_default())
    }

    /// Notes an undo's or redo's transaction for [`EditorModel::run_as`].
    fn produced(
        &mut self,
        result: Result<Option<TransactionId>, UndoError>,
    ) -> Result<Option<TransactionId>, UndoError> {
        if let (Ok(Some(id)), Some(transactions)) = (&result, &mut self.transactions) {
            transactions.push(*id);
        }
        result
    }

    /// Puts a caret at the end of each edit the last undo or redo batch
    /// made, or, with `starts`, one at each, or, with `pick`, one where it
    /// says, if the batch still has that many edits.
    fn place_carets_after_history_change(
        &mut self,
        kind: EditKind,
        pick: Option<CaretAt>,
        starts: Option<Vec<usize>>,
        selections: Option<RedoSelections>,
    ) {
        let last = self
            .events
            .drain()
            .into_iter()
            .rev()
            .find_map(|event| match event {
                BufferEvent::Edited {
                    kind: event_kind,
                    edits,
                    ..
                } if event_kind == kind => Some(edits),
                _ => None,
            });
        // Anchored before catching up, whose measuring may edit the buffer
        // through another model.
        let carets = last.map(|edits| {
            let snapshot = self.buffer.borrow().snapshot();
            if let Some(picked) = selections.filter(|picked| picked.count == edits.len()) {
                let resolved = picked.items.iter().map(|(edit, range, reversed)| {
                    let start = edits[*edit].new.start;
                    ResolvedSelection {
                        range: (start + range.start).min(edits[*edit].new.end)
                            ..(start + range.end).min(edits[*edit].new.end),
                        reversed: *reversed,
                    }
                });
                return SelectionSet::from_resolved(&snapshot, resolved);
            }
            let heads: Vec<usize> = match pick {
                _ if starts.is_some() => starts.unwrap_or_default(),
                Some(at)
                    if (edits.len() == at.count || at.count == CaretAt::ANY)
                        && at.edit < edits.len() =>
                {
                    let new = &edits[at.edit].new;
                    vec![(new.start + at.offset).min(new.end)]
                }
                _ => edits.iter().map(|edit| edit.new.end).collect(),
            };
            SelectionSet::from_resolved(&snapshot, heads.into_iter().map(caret))
        });
        self.sync_display();
        if let Some(carets) = carets {
            self.goals.clear();
            self.selections = carets;
            self.forget_auto_closed();
            self.follow_snippet();
            self.follow_linked();
        }
    }

    /// Applies one edit per selection (as a single transaction, from the
    /// user unless a command runs as someone else) and puts
    /// a caret at the end of each edit's new text. Ends any run of typing.
    fn apply_with_carets(&mut self, edits: Vec<(Range<usize>, String)>) {
        self.apply_typed(edits, None);
    }

    /// [`EditorModel::apply_with_carets`], joining the run of typing if
    /// `typed` continues it.
    fn apply_typed(&mut self, mut edits: Vec<(Range<usize>, String)>, typed: Option<Typed>) {
        edits.sort_by_key(|(range, _)| range.start);
        // Overlapping ranges (e.g. two carets deleting the same char) merge.
        let mut merged: Vec<(Range<usize>, String)> = Vec::with_capacity(edits.len());
        for (range, text) in edits {
            match merged.last_mut() {
                Some((last, last_text)) if range.start < last.end => {
                    last.end = last.end.max(range.end);
                    last_text.push_str(&text);
                }
                _ => merged.push((range, text)),
            }
        }
        let mut delta = 0isize;
        let mut carets = Vec::with_capacity(merged.len());
        for (range, text) in &merged {
            let start = range.start.checked_add_signed(delta).expect("sorted edits");
            carets.push(caret(start + text.len()));
            delta += text.len() as isize - range.len() as isize;
        }
        self.apply_selecting(merged, carets, typed);
    }

    /// Applies `edits`, sorted and apart, joining the run of typing if
    /// `typed` continues it, and sets `selections`, offsets in the text
    /// they make. Returns the buffer as the edits left it.
    pub(crate) fn apply_selecting(
        &mut self,
        edits: Vec<(Range<usize>, String)>,
        selections: Vec<ResolvedSelection>,
        typed: Option<Typed>,
    ) -> BufferSnapshot {
        let (edits, selections) = self.mirror_snippet_edits(edits, selections);
        let (edits, selections) = self.mirror_linked_edits(edits, selections);
        self.apply_through(selections, |model, buffer| {
            model.edit_typed(buffer, edits, typed)
        })
        .0
    }

    /// [`EditorModel::apply_selecting`], editing through `edit`, which
    /// returns the transaction its edits landed in, if any changed the text.
    /// Returns that too.
    pub(crate) fn apply_through(
        &mut self,
        selections: Vec<ResolvedSelection>,
        edit: impl FnOnce(&mut Self, &mut Buffer) -> Option<TransactionId>,
    ) -> (BufferSnapshot, Option<TransactionId>) {
        // Anchored before catching up, whose measuring may edit the buffer
        // through another model.
        let (selections, snapshot, id) = {
            let shared = Rc::clone(&self.buffer);
            let mut buffer = shared.borrow_mut();
            let id = edit(self, &mut buffer);
            // A command adding to its own transaction produced it once.
            if let (Some(id), Some(transactions)) = (id, &mut self.transactions)
                && transactions.last() != Some(&id)
            {
                transactions.push(id);
            }
            let snapshot = buffer.snapshot();
            let selections = self.carry_primary(&snapshot, selections);
            // Before catching up, which may make a newer edit elsewhere.
            if id.is_some() {
                self.note_edit(&selections);
            }
            self.typing_left(&selections);
            // After the snapshot callers' offsets are in.
            self.sync_snippet_mirrors(&mut buffer, id);
            self.sync_linked_ranges(&buffer, id);
            (selections, snapshot, id)
        };
        self.sync_display();
        self.goals.clear();
        self.selections = selections;
        self.forget_auto_closed();
        self.follow_snippet();
        self.follow_linked();
        (snapshot, id)
    }
}

impl EditorModel {
    /// Anchors `selections`, the ones an edit leaves, in `snapshot`. A
    /// tracked primary selection stays primary: by its place if there is one
    /// of them per selection, in order, as there is for typing; otherwise
    /// (edits merged) the first of them touching where its anchors went.
    pub(crate) fn carry_primary(
        &self,
        snapshot: &BufferSnapshot,
        selections: Vec<ResolvedSelection>,
    ) -> SelectionSet {
        let primary = self
            .selections
            .primary_index_in(&self.snapshot)
            .and_then(|ix| {
                if self.selections().len() == selections.len() {
                    return Some(ix);
                }
                let moved = self.selections.primary_in(snapshot)?.range;
                selections
                    .iter()
                    .enumerate()
                    .filter(|(_, selection)| {
                        selection.range.start <= moved.end && moved.start <= selection.range.end
                    })
                    .min_by_key(|(_, selection)| selection.range.start)
                    .map(|(ix, _)| ix)
            });
        match primary {
            Some(ix) => SelectionSet::from_resolved_with_primary(snapshot, selections, ix),
            None => SelectionSet::from_resolved(snapshot, selections),
        }
    }
}

/// The edit that puts `new_rows` of `new` where `old_rows` of `old` are, the
/// rows being joined by line breaks: the break between a hunk and the rest
/// goes with the hunk's rows, or, at the end of the text, with the rows
/// before it.
fn row_swap(
    old: &Text,
    old_rows: &Range<u32>,
    new: &Text,
    new_rows: &Range<u32>,
) -> (Range<usize>, String) {
    let start = |text: &Text, row: u32| text.row_start(row);
    // The end of `row`'s content, before its line break.
    let end = |text: &Text, row: u32| {
        if row + 1 < text.row_count() {
            text.row_start(row + 1) - 1
        } else {
            text.len()
        }
    };
    let content =
        |rows: &Range<u32>| new.slice_to_string(start(new, rows.start)..end(new, rows.end - 1));
    match (old_rows.is_empty(), new_rows.is_empty()) {
        (false, false) => (
            start(old, old_rows.start)..end(old, old_rows.end - 1),
            content(new_rows),
        ),
        (true, false) if old_rows.start < old.row_count() => (
            start(old, old_rows.start)..start(old, old_rows.start),
            content(new_rows) + "\n",
        ),
        (true, false) => (old.len()..old.len(), format!("\n{}", content(new_rows))),
        (false, true) if old_rows.end < old.row_count() => (
            start(old, old_rows.start)..start(old, old_rows.end),
            String::new(),
        ),
        (false, true) if old_rows.start > 0 => {
            (end(old, old_rows.start - 1)..old.len(), String::new())
        }
        (false, true) => (0..old.len(), String::new()),
        (true, true) => (0..0, String::new()),
    }
}

/// Where the caret goes when a transaction is undone (in its first batch,
/// the last an undo reverts) and redone (in its last), rather than one at
/// each edit: for an accepted completion, whose import shouldn't get one.
#[derive(Clone, Copy, Debug)]
pub(crate) struct CaretPick {
    pub(crate) undo: Option<CaretAt>,
    pub(crate) redo: Option<CaretAt>,
}

/// The selections redoing a transaction of `count` edits restores, each as
/// the index of the edit whose new text holds it, its range in bytes from
/// the start of that text, and whether it's reversed.
#[derive(Clone, Debug)]
pub(crate) struct RedoSelections {
    pub(crate) count: usize,
    pub(crate) items: Vec<(usize, Range<usize>, bool)>,
}

/// A caret `offset` bytes into the text the `edit`th of a batch's `count`
/// edits puts in.
#[derive(Clone, Copy, Debug)]
pub(crate) struct CaretAt {
    pub(crate) edit: usize,
    pub(crate) count: usize,
    pub(crate) offset: usize,
}

impl CaretAt {
    /// A `count` that matches a batch with any number of edits.
    pub(crate) const ANY: usize = usize::MAX;
}

/// The shared buffer, borrowed for editing by [`EditorModel::buffer_mut`].
/// Dropping it catches the model up with the edits made through it.
pub struct BufferMut<'a> {
    /// `None` only while dropping.
    buffer: Option<RefMut<'a, Buffer>>,
    shared: &'a RefCell<Buffer>,
    history: &'a RefCell<History>,
    caught_up: &'a Cell<Version>,
    snapshot: &'a mut BufferSnapshot,
    display: &'a mut DisplayMap,
    widths: &'a mut Box<dyn CharWidth>,
    events: &'a Subscription,
    /// The model's [`last_edit`], and whether its edits are the user's.
    last_edit: &'a last_edit::LastEdit,
    by_user: bool,
}

impl std::ops::Deref for BufferMut<'_> {
    type Target = Buffer;

    fn deref(&self) -> &Buffer {
        self.buffer.as_ref().expect("borrowed until dropped")
    }
}

impl std::ops::DerefMut for BufferMut<'_> {
    fn deref_mut(&mut self) -> &mut Buffer {
        self.buffer.as_mut().expect("borrowed until dropped")
    }
}

impl Drop for BufferMut<'_> {
    fn drop(&mut self) {
        // Measuring may read or edit the buffer through another model.
        drop(self.buffer.take().expect("dropped once"));
        catch_up(
            self.shared,
            self.history,
            self.caught_up,
            self.snapshot,
            self.display,
            &mut **self.widths,
        );
        self.events.drain();
    }
}

/// An [`EditorModel`]'s selections and what moving them keeps; see
/// [`EditorModel::selection_state`].
#[derive(Clone, Debug)]
pub struct SelectionState {
    selections: Vec<ResolvedSelection>,
    primary: Option<usize>,
    goals: Vec<Option<usize>>,
    column_box: Option<column_select::ColumnBox>,
    cursor_history: cursor_history::ResolvedHistory,
    /// The Expand Selection history, if it was live when taken.
    expand_history: Option<smart_select::ExpandHistory>,
}

/// The [`DiagnosticSet`] in `slot`, made afresh if there's none or it's
/// keyed by other types.
fn diagnostic_set_mut<S: Copy + Eq + 'static, I: Copy + Eq + 'static>(
    slot: &mut Option<Box<dyn AnyDiagnosticSet>>,
) -> &mut DiagnosticSet<S, I> {
    let keyed = slot
        .as_ref()
        .is_some_and(|set| set.as_any().is::<DiagnosticSet<S, I>>());
    if !keyed {
        *slot = Some(Box::new(DiagnosticSet::<S, I>::new()));
    }
    slot.as_mut()
        .and_then(|set| set.as_any_mut().downcast_mut())
        .expect("just made")
}

/// Brings `snapshot` and the `display` rows synced to it up to date with
/// `buffer`, recording the batches applied since in `history` first, and
/// marks the model
/// `caught_up` to it. Measuring chars may edit the buffer through another
/// model, so this goes on until the buffer stays put while the rows are
/// synced.
///
/// When several edit batches are taken in at once, the display merges them
/// into one edit spanning them all, which would decide folds for the merged
/// edit rather than for each batch; the folds are set to those
/// [`surviving_folds`] finds instead.
fn catch_up(
    buffer: &RefCell<Buffer>,
    history: &RefCell<History>,
    caught_up: &Cell<Version>,
    snapshot: &mut BufferSnapshot,
    display: &mut DisplayMap,
    widths: &mut dyn CharWidth,
) {
    loop {
        let current = {
            let buffer = buffer.borrow();
            history.borrow_mut().record();
            if buffer.version() == snapshot.version() {
                break;
            }
            buffer.snapshot()
        };
        let batched = current.edits_since(snapshot.version()).nth(1).is_some();
        let folds = (batched && !display.folds().is_empty())
            .then(|| surviving_folds(snapshot, &current, &history.borrow(), display.folds()));
        *snapshot = current;
        display.sync(snapshot, widths);
        if let Some(folds) = folds {
            display.unfold_all();
            display.fold_many(folds);
        }
    }
    caught_up.set(snapshot.version());
    history.borrow_mut().prune();
}

/// The shared buffer's edit batches that a model of it may not have caught
/// up with, each with its edits' [`Shape`]s. The buffer sends each batch
/// with the text right after it, so a batch's shapes come from the real
/// texts on either side, however many batches are recorded together.
struct History {
    /// The buffer's events, recorded when a model catches up or splits.
    events: Subscription,
    /// The text after the last batch recorded.
    last: Text,
    /// Oldest first, from the oldest version a model is caught up to.
    batches: VecDeque<Recorded>,
    /// The version each model is caught up to; dropped models' go dead.
    models: Vec<Weak<Cell<Version>>>,
    /// Where undoing and redoing a transaction puts the caret, for those
    /// given one: accepted completions. Pruned to the transactions undo and
    /// redo can still reach when the buffer's history revision has changed
    /// ([`EditorModel::prune_picks`]), as an entry is added.
    caret_picks: HashMap<TransactionId, CaretPick>,
    /// The selections redoing a transaction restores, for those given
    /// them: row insertions. Pruned as `caret_picks` is.
    redo_selections: HashMap<TransactionId, RedoSelections>,
    /// The history revision `caret_picks` and `redo_selections` were last
    /// pruned at.
    picks_pruned_at: Option<u64>,
    /// Transactions whose undo and redo put one caret at the start of the
    /// text they change ([`EditorModel::put_carets_at_change_start`]).
    change_start_carets: HashSet<TransactionId>,
    /// For runs of typing that delete: the carets when the run began, where
    /// undoing it puts them back, since the restored text ends after a
    /// forward delete's caret. Each is an offset in the text of the version
    /// kept with it, which `record` carries through the edits since, as an
    /// anchor goes, and how much of the run's deleted text lay before it,
    /// which an undo restores there. Pruned as `caret_picks` is.
    typing_starts: HashMap<TransactionId, (Version, Vec<(usize, usize)>)>,
    /// How many saves have been prepared: a run of typing in any model
    /// ends at one, so its snapshot is an undo step's edge.
    save_marks: u64,
    /// The file the buffer's [`DiskStamp`] is of: the one it was read
    /// from, or last saved to or reloaded from. A save to the buffer's path
    /// checks the stamp only while it's this file (see
    /// [`EditorModel::prepare_save_to`]).
    stamped: Option<PathBuf>,
}

struct Recorded {
    /// The version the batch took the buffer to.
    version: Version,
    edits: Arc<[fe_buffer::Edit]>,
    shapes: Box<[Shape]>,
}

impl History {
    /// History from `snapshot`, receiving the buffer's later batches
    /// through `events`.
    fn new(events: Subscription, snapshot: &BufferSnapshot) -> Self {
        History {
            events,
            last: snapshot.text().clone(),
            batches: VecDeque::new(),
            models: Vec::new(),
            caret_picks: HashMap::new(),
            redo_selections: HashMap::new(),
            picks_pruned_at: None,
            change_start_carets: HashSet::new(),
            typing_starts: HashMap::new(),
            save_marks: 0,
            stamped: None,
        }
    }

    /// Drops the entries of the per-transaction maps (`caret_picks`,
    /// `redo_selections`, `typing_starts`, `change_start_carets`) for
    /// transactions undo and redo can no longer reach, other than the open
    /// one. Once per change of the buffer's history revision.
    fn prune_picks(&mut self, buffer: &Buffer) {
        let revision = buffer.history_revision();
        if self.picks_pruned_at == Some(revision) {
            return;
        }
        let mut keep: HashSet<TransactionId> = buffer
            .history_times(|_| true)
            .into_iter()
            .map(|time| time.transaction)
            .collect();
        keep.extend(buffer.open_transaction());
        self.caret_picks.retain(|id, _| keep.contains(id));
        self.redo_selections.retain(|id, _| keep.contains(id));
        self.typing_starts.retain(|id, _| keep.contains(id));
        self.change_start_carets.retain(|id| keep.contains(id));
        self.picks_pruned_at = Some(revision);
    }

    /// Adds a model caught up to `version`, which it marks as it catches
    /// up through the cell.
    fn join(&mut self, version: Version) -> Rc<Cell<Version>> {
        let caught_up = Rc::new(Cell::new(version));
        self.models.push(Rc::downgrade(&caught_up));
        caught_up
    }

    /// Records the batches applied since the last record.
    fn record(&mut self) {
        for event in self.events.drain() {
            let BufferEvent::Edited {
                to,
                edits,
                text,
                transaction,
                kind,
                ..
            } = event
            else {
                continue;
            };
            for (id, (version, starts)) in &mut self.typing_starts {
                if to > *version {
                    let own = *id == transaction && kind == EditKind::Edit;
                    for (at, left) in starts.iter_mut() {
                        *at = map_point(*at, &edits, own.then_some(left));
                    }
                    *version = to;
                }
            }
            let shapes = edits
                .iter()
                .map(|edit| Shape::of(edit, &self.last, &text))
                .collect();
            self.batches.push_back(Recorded {
                version: to,
                edits,
                shapes,
            });
            self.last = text;
        }
    }

    /// The batches recorded after `version`, oldest first.
    fn since(&self, version: Version) -> impl Iterator<Item = &Recorded> {
        let first = self
            .batches
            .partition_point(|batch| batch.version <= version);
        self.batches.range(first..)
    }

    /// Forgets the batches every model has caught up with.
    fn prune(&mut self) {
        self.models.retain(|model| model.strong_count() > 0);
        let Some(oldest) = self
            .models
            .iter()
            .filter_map(|model| Some(model.upgrade()?.get()))
            .min()
        else {
            return;
        };
        while self
            .batches
            .front()
            .is_some_and(|batch| batch.version <= oldest)
        {
            self.batches.pop_front();
        }
    }
}

/// Where `offset` goes through `edits`: not into text inserted at it, and
/// back to the start of text replaced around it. With `left`, edits of the
/// run being followed, it adds to it the replaced text that lay before
/// `offset`.
fn map_point(offset: usize, edits: &[fe_buffer::Edit], mut left: Option<&mut usize>) -> usize {
    let mut delta = 0isize;
    for edit in edits {
        if offset < edit.old.start {
            break;
        } else if edit.old.start < offset && offset <= edit.old.end {
            if let Some(left) = left.as_deref_mut() {
                *left += offset - edit.old.start;
            }
            if offset < edit.old.end {
                return edit.new.start;
            }
        } else if offset == edit.old.start && offset < edit.old.end
            || edit.old.is_empty() && offset == edit.old.start
        {
            return edit.new.start;
        }
        delta = edit.new.end as isize - edit.old.end as isize;
    }
    offset.saturating_add_signed(delta)
}

/// What deciding folds needs of one edit, from the texts before and after
/// its batch.
#[derive(Copy, Clone, Debug)]
struct Shape {
    /// The line breaks in the text it replaced, and in its new text.
    old_breaks: u32,
    new_breaks: u32,
    /// Whether the ends of its old range start rows in the text before,
    /// and those of its new range in the text after.
    old_row_starts: [bool; 2],
    new_row_starts: [bool; 2],
    /// Past the last line break in its new text, if there's one, from the
    /// new text's start; and likewise leaving out its last byte.
    last_row: Option<usize>,
    last_row_before_end: Option<usize>,
}

impl Shape {
    fn of(edit: &fe_buffer::Edit, before: &Text, after: &Text) -> Self {
        let new = &edit.new;
        let last_row = |end: usize| {
            let end = end.max(new.start);
            let row_start = after.row_start(after.offset_to_point(end).row);
            (row_start > new.start).then(|| row_start - new.start)
        };
        Shape {
            old_breaks: line_breaks(before, edit.old.clone()),
            new_breaks: line_breaks(after, new.clone()),
            old_row_starts: [
                is_row_start(before, edit.old.start),
                is_row_start(before, edit.old.end),
            ],
            new_row_starts: [is_row_start(after, new.start), is_row_start(after, new.end)],
            last_row: last_row(new.end),
            last_row_before_end: last_row(new.end.saturating_sub(1)),
        }
    }
}

/// The line breaks in `text`'s `range`.
fn line_breaks(text: &Text, range: Range<usize>) -> u32 {
    text.offset_to_point(range.end).row - text.offset_to_point(range.start).row
}

/// Whether `offset` starts a row of `text`.
fn is_row_start(text: &Text, offset: usize) -> bool {
    offset == 0 || line_breaks(text, offset - 1..offset) == 1
}

/// Where `folds`, rows of `old`'s text, are in `new`'s: those syncing after
/// each edit batch in between would have kept. As [`DisplayMap::sync`]
/// decides for one batch, a fold goes when an edit touches a row it hides,
/// or touches its header and adds or removes line breaks.
///
/// That's decided from the batches' [`Shape`]s in `history`, taken from the
/// texts on either side of each batch as it was applied. A fold whose fate
/// depends on a batch that wasn't recorded is unfolded.
fn surviving_folds(
    old: &BufferSnapshot,
    new: &BufferSnapshot,
    history: &History,
    folds: &[fe_display::Fold],
) -> Vec<RangeInclusive<u32>> {
    let text = old.text();
    let mut live: Vec<FoldSpan> = folds
        .iter()
        .filter(|fold| fold.end < text.row_count())
        .map(|fold| {
            let hidden = text.row_start(fold.start + 1);
            let end = text.row_start(fold.end) + text.row_len(fold.end) as usize;
            FoldSpan {
                header: text.row_start(fold.start),
                hidden,
                hidden_len: end - hidden,
            }
        })
        .collect();
    let mut recorded = history.since(old.version()).peekable();
    let mut shifts = Vec::new();
    for batch in new.edits_since(old.version()) {
        if live.is_empty() {
            break;
        }
        let shapes = recorded
            .next_if(|recorded| Arc::ptr_eq(&recorded.edits, batch))
            .map(|recorded| &*recorded.shapes);
        shifts.clear();
        shifts.push(0);
        let mut shift = 0;
        for edit in batch.iter() {
            shift += edit.new.len() as isize - edit.old.len() as isize;
            shifts.push(shift);
        }
        live.retain_mut(|fold| fold.follow(batch, shapes, &shifts));
    }
    let text = new.text();
    live.iter()
        .map(|fold| {
            let header = text.offset_to_point(fold.hidden - 1).row;
            header..=text.offset_to_point(fold.hidden + fold.hidden_len).row
        })
        .collect()
}

/// A fold followed through edit batches by offset: its header row's
/// start, and the start and length of the rows it hides.
struct FoldSpan {
    header: usize,
    hidden: usize,
    hidden_len: usize,
}

impl FoldSpan {
    /// Follows one batch, whose first `i` edits shift what's after them by
    /// `shifts[i]`, with its edits' `shapes` if it was recorded. Returns
    /// false if syncing after it would drop the fold, or might.
    fn follow(
        &mut self,
        batch: &[fe_buffer::Edit],
        shapes: Option<&[Shape]>,
        shifts: &[isize],
    ) -> bool {
        let (header, hidden) = (self.header, self.hidden);
        let end = hidden + self.hidden_len;
        let shift = |offset: usize, edits: usize| {
            offset
                .checked_add_signed(shifts[edits])
                .expect("shifted by edits before")
        };
        let first = batch.partition_point(|edit| edit.old.end < header);
        let last = first + batch[first..].partition_point(|edit| edit.old.start <= end);
        if first == last {
            self.header = shift(header, first);
            self.hidden = shift(hidden, first);
            return true;
        }
        let Some(shapes) = shapes else {
            return false;
        };
        let touching = || batch[first..last].iter().zip(&shapes[first..last]);
        for (edit, shape) in touching() {
            // An edit touches the rows its ends are on, except the row
            // that one replacing whole rows ends at the start of.
            if edit.old.start >= hidden || edit.old.end > hidden {
                return false;
            }
            let whole = shape.old_row_starts == [true; 2] && shape.new_row_starts == [true; 2];
            let same_rows = shape.old_breaks == shape.new_breaks;
            let kept = if edit.old.end == hidden {
                // Ending at the first hidden row's start, it touches that
                // row unless it replaces whole rows, the header's included.
                whole && same_rows
            } else if edit.old.end == header {
                // Whole rows before the header move it; otherwise the edit
                // touches it.
                whole || same_rows
            } else {
                same_rows
            };
            if !kept {
                return false;
            }
        }
        self.hidden = shift(hidden, batch.partition_point(|edit| edit.old.end <= hidden));
        // The header's row now starts past the last line break before the
        // one ending it. The text between the edits is the header's, which
        // has none, so that's the last in their new text...
        for (edit, shape) in touching().rev() {
            let row = if edit.old.end == hidden {
                // ...the one ending the header among them, when it replaced
                // whole rows through the header's.
                Some(shape.last_row_before_end.unwrap_or(0))
            } else {
                shape.last_row
            };
            if let Some(row) = row {
                self.header = edit.new.start + row;
                return true;
            }
        }
        // ...or, with none there, the one before the header if the edits
        // left it, else the start of the first edit's row.
        let (edit, shape) = (&batch[first], &shapes[first]);
        if edit.old.start >= header {
            self.header = shift(header, first);
        } else if shape.new_row_starts[0] {
            self.header = edit.new.start;
        } else {
            return false;
        }
        true
    }
}

/// The rows `selection` spans in `snapshot`, if it spans more than one. A
/// selection ending at a row's start leaves that row out.
fn selected_rows(snapshot: &BufferSnapshot, selection: &Selection) -> Option<RangeInclusive<u32>> {
    let range = snapshot.resolve_range(&(selection.start..selection.end));
    let text = snapshot.text();
    let start = text.offset_to_point(range.start);
    let end = text.offset_to_point(range.end);
    let last = if end.row > start.row && end.column == 0 {
        end.row - 1
    } else {
        end.row
    };
    (last > start.row).then_some(start.row..=last)
}

fn caret(offset: usize) -> ResolvedSelection {
    ResolvedSelection {
        range: offset..offset,
        reversed: false,
    }
}

fn selection_from(tail: usize, head: usize) -> ResolvedSelection {
    if head < tail {
        ResolvedSelection {
            range: head..tail,
            reversed: true,
        }
    } else {
        ResolvedSelection {
            range: tail..head,
            reversed: false,
        }
    }
}

/// The column `row`'s text starts at, or `None` for a blank row.
fn indent(text: &Text, row: u32, tab_size: usize) -> Option<usize> {
    let mut column = 0;
    for ch in text.row_to_string(row).chars() {
        match ch {
            ' ' => column += 1,
            '\t' => column += tab_size - column % tab_size,
            ch if ch.is_whitespace() => {}
            _ => return Some(column),
        }
    }
    None
}

/// The rows of the block indented under `row`, with `row` as its header: or
/// if `row` heads none, the block it's in. Blank rows inside belong to the
/// block; trailing ones don't.
fn indented_block(text: &Text, row: u32, tab_size: usize) -> Option<RangeInclusive<u32>> {
    let indent = |row: u32| indent(text, row, tab_size);
    let block_under = |header: u32| {
        let level = indent(header)?;
        let mut last = header;
        for row in header + 1..text.row_count() {
            match indent(row) {
                Some(indent) if indent <= level => break,
                Some(_) => last = row,
                None => {}
            }
        }
        (last > header).then_some(header..=last)
    };
    if let Some(block) = block_under(row) {
        return Some(block);
    }
    let level = indent(row)?;
    let header = (0..row)
        .rev()
        .find(|&above| indent(above).is_some_and(|indent| indent < level))?;
    block_under(header)
}

/// Every block [`indented_block`] finds under a row, in one pass.
fn indented_blocks(text: &Text, tab_size: usize) -> Vec<RangeInclusive<u32>> {
    let mut blocks = Vec::new();
    // The rows heading the blocks open so far, with their indents, outermost
    // first.
    let mut open: Vec<(u32, usize)> = Vec::new();
    let mut last_text_row = 0;
    let mut close = |open: &mut Vec<(u32, usize)>, level: usize, last_text_row: u32| {
        while let Some(&(header, _)) = open.last().filter(|(_, indent)| *indent >= level) {
            open.pop();
            if last_text_row > header {
                blocks.push(header..=last_text_row);
            }
        }
    };
    for row in 0..text.row_count() {
        let Some(level) = indent(text, row, tab_size) else {
            continue;
        };
        close(&mut open, level, last_text_row);
        open.push((row, level));
        last_text_row = row;
    }
    close(&mut open, 0, last_text_row);
    blocks
}

/// How far either side of a caret a grapheme move first reads.
const GRAPHEME_WINDOW: usize = 1024;

/// The chars in `range` with their offsets, read a chunk at a time.
fn chars_forward(text: &Text, range: Range<usize>) -> impl Iterator<Item = (usize, char)> {
    let mut pos = range.start;
    text.chunks_in_range(range).flat_map(move |chunk| {
        let base = pos;
        pos += chunk.len();
        chunk.char_indices().map(move |(ix, ch)| (base + ix, ch))
    })
}

/// The chars in `range` with their offsets, last first. Chunks only iterate
/// forward, so this reads the range backwards in blocks of
/// [`GRAPHEME_WINDOW`] bytes.
fn chars_backward(text: &Text, range: Range<usize>) -> impl Iterator<Item = (usize, char)> {
    let mut end = range.end;
    let mut block: Vec<(usize, char)> = Vec::new();
    std::iter::from_fn(move || {
        if block.is_empty() && end > range.start {
            let start = text.clip_offset(end.saturating_sub(GRAPHEME_WINDOW), Bias::Left);
            let start = start.max(range.start);
            block.extend(chars_forward(text, start..end));
            end = start;
        }
        block.pop()
    })
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum CharClass {
    Whitespace,
    Word,
    Punctuation,
}

impl CharClass {
    fn of(ch: char) -> Self {
        if ch.is_whitespace() {
            CharClass::Whitespace
        } else if ch.is_alphanumeric() || ch == '_' {
            CharClass::Word
        } else {
            CharClass::Punctuation
        }
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
#[path = "caret_picks_prune_tests.rs"]
mod caret_picks_prune_tests;
#[cfg(test)]
#[path = "primary_identity_tests.rs"]
mod primary_identity_tests;
