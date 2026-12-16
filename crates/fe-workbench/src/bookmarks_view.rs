//! The Explorer's Bookmarks view (T2325): every bookmark of the project
//! ([`crate::bookmarks`]), grouped by file, the third of the Explorer's
//! views, after Structure, collapsed at first.
//!
//! - **Rows.** One group per file, in path order: the installed icon set's
//!   icon for it, its name, its folder dimmed and its count. Under each,
//!   its bookmarks in line order: the name in the UI font, else the line's
//!   text in the code font, dimmed, then `:line`. Lines are the file's
//!   first open buffer's, so typing moves them; a file gone from the disk
//!   is dimmed, "(deleted)", and its bookmarks can only be removed; that's
//!   looked at again as the project's files change, and before an action
//!   that needs the file. To a
//!   screen reader a row is "<name or text>, <file> line <n>" and a group
//!   "<file>, <n> bookmarks".
//! - **Live.** It follows the root's [`BookmarkStore`], shared by every
//!   window on the root: toggles, renames, edits that move lines, saves.
//!   It's handed its window's workbench once that's made ([`init`]), and
//!   follows its root; without one it says to open a folder. A remote
//!   window's Explorer doesn't have it.
//! - **Keys and selection** are kiln-ui's [`List`]'s. A click or Enter on a
//!   bookmark opens its file at its line, in the preview tab if
//!   `workbench.preview_tabs` is on, as a click in the tree does; on a
//!   group, it collapses or expands it, as Left and Right do. A double
//!   click or F2 renames the bookmark in a name field in its row (Enter
//!   names it, an empty name unnames it, Escape or leaving keeps it);
//!   Delete or Backspace removes it. A right click opens a menu of Rename,
//!   Remove and Copy Path:Line. The keys are the view's own, read as keys
//!   go down, as the list's are, so they need no keymap.
//! - **Filter.** Typing while the list has focus (with vim on, `/`) opens a
//!   field above the rows holding what's typed: the rows are then the
//!   bookmarks whose name, text or path holds it, ignoring case, under
//!   their groups, collapsed or not. Enter gives the list its keys back,
//!   the filter kept, and typing again (or `/`) goes back to the field,
//!   adding to it; Escape, in the field or the list, clears it.
//! - **Header.** "Bookmarks", then the count and two actions: Collapse All
//!   (every group, the filter cleared, as it holds its groups open), and
//!   Clear All, `bookmarks.clear_all`'s question.
//! - **`bookmarks.show`**, "Bookmarks: Show Bookmarks", shows the Explorer
//!   with the view expanded and its list focused, its first row selected
//!   if none is ([`crate::dock::DockOp::ShowBookmarks`]).
//!
//! The view's collapse is saved with the layout as Structure's is, by the
//! Explorer's view stack; a layout saved before it loads with it
//! collapsed, as built.

use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
};

use fe_project::FsChange;
use fe_ui::{
    Badge, CODE_SMALL, EmptyState, FamilySlot, FontFamilies, Icon, IconButton, List, ListRow,
    MenuEntry, MenuInput, OwnedRows, PopupMenu, ROW_HEIGHT, Role, RowState, RowsOwner, TextField,
    TextFieldEvent, clipboard, file_icon_ref,
};
use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, FocusHandle, Focusable, InteractiveElement,
    IntoElement, KeyDownEvent, MouseButton, MouseDownEvent, ParentElement as _, Pixels, Point,
    Render, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, WeakEntity,
    Window, anchored, deferred, div, prelude::FluentBuilder as _, px,
};
use kiln::{Cx, platform::command_actions::dispatch_window};
use kiln_l10n::{text, tr, verbatim};
use kiln_shell::ViewId;

use crate::{
    Workbench,
    bookmarks::{Bookmark, BookmarkEvent, BookmarkStore},
    dock::DockOp,
    pane::Reveal,
    project_panel::{PanelEvent, ProjectPanel},
};

/// The view's id among the Explorer's.
pub(crate) const VIEW: ViewId = ViewId("bookmarks");

/// The key context the view's element sets.
pub(crate) const KEY_CONTEXT: &str = "bookmarks_view";

/// What the view lists, as last built from the store.
#[derive(Clone, Debug, PartialEq)]
enum Row {
    /// A file's group: its path from the root, how many bookmarks it has,
    /// and whether it's gone from the disk.
    Group {
        path: PathBuf,
        count: usize,
        missing: bool,
    },
    Mark(Bookmark),
}

/// What a row is of, to find it again once the rows are built anew.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Key {
    Group(PathBuf),
    /// A bookmark by its id, which stays as its line moves.
    Mark(u64),
}

impl Row {
    fn key(&self) -> Key {
        match self {
            Row::Group { path, .. } => Key::Group(path.clone()),
            Row::Mark(mark) => Key::Mark(mark.id),
        }
    }

    fn path(&self) -> &Path {
        match self {
            Row::Group { path, .. } => path,
            Row::Mark(mark) => &mark.path,
        }
    }
}

/// The filter: what's typed, and the field it's typed in.
struct Filter {
    lower: String,
    input: Entity<TextField>,
    _changed: Subscription,
}

/// A bookmark's name field, open in its row: bookmark `id` of the file at
/// `path`.
struct Rename {
    path: PathBuf,
    id: u64,
    input: Entity<TextField>,
    _subscriptions: [Subscription; 2],
}

/// The right click's menu, open, on a bookmark.
struct OpenMenu {
    menu: PopupMenu,
    at: Point<Pixels>,
    mark: Bookmark,
}

/// The menu's items, in order.
const MENU: [MenuItem; 3] = [MenuItem::Rename, MenuItem::Remove, MenuItem::Copy];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MenuItem {
    Rename,
    Remove,
    Copy,
}

impl MenuItem {
    fn title(self) -> SharedString {
        match self {
            MenuItem::Rename => tr!("workbench-bookmarks-view-rename"),
            MenuItem::Remove => tr!("workbench-bookmarks-view-remove"),
            MenuItem::Copy => tr!("workbench-bookmarks-view-copy"),
        }
    }
}

/// The Bookmarks view: see the [module](self).
pub(crate) struct BookmarksView {
    workbench: WeakEntity<Workbench>,
    /// The workbench's root as last seen, and its store; none without a
    /// root.
    root: Option<PathBuf>,
    store: Option<Entity<BookmarkStore>>,
    _store_changed: Option<Subscription>,
    _workbench_changed: Option<Subscription>,
    _files_changed: Option<Subscription>,
    list: Entity<List<OwnedRows<Self>>>,
    focus: FocusHandle,
    rows: Vec<Row>,
    /// The groups collapsed, by path.
    collapsed: HashSet<PathBuf>,
    /// Whether each file's gone from the disk, by path, as last looked at.
    missing: HashMap<PathBuf, bool>,
    /// How many bookmarks there are, filtered or not.
    total: usize,
    /// Each build's number, in its rows' ids: a press on a row and a
    /// release on the one built in its place aren't a click.
    stamp: u64,
    filter: Option<Filter>,
    rename: Option<Rename>,
    menu: Option<OpenMenu>,
}

impl BookmarksView {
    /// A view of no root yet, until it's handed its workbench ([`init`]).
    pub(crate) fn new(cx: &mut Context<Self>) -> Self {
        let rows = OwnedRows::new(cx.weak_entity()).confirm_on_click(true);
        let list = cx.new(|cx| fe_ui::List::new(rows, cx));
        Self {
            workbench: WeakEntity::new_invalid(),
            root: None,
            store: None,
            _store_changed: None,
            _workbench_changed: None,
            _files_changed: None,
            focus: list.focus_handle(cx),
            list,
            rows: Vec::new(),
            collapsed: HashSet::new(),
            missing: HashMap::new(),
            total: 0,
            stamp: 0,
            filter: None,
            rename: None,
            menu: None,
        }
    }

    /// Follows `workbench`'s root from now on, `root` now (none in a
    /// remote window, whose files aren't bookmarked), and its project
    /// `tree`'s file changes, for files deleted or put back.
    fn attach(
        &mut self,
        workbench: &Entity<Workbench>,
        tree: &Entity<ProjectPanel>,
        root: Option<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        self.workbench = workbench.downgrade();
        let files = cx.subscribe(tree, |view, _, event: &PanelEvent, cx| {
            if let PanelEvent::FsChanged(changes) = event {
                view.files_changed(changes, cx);
            }
        });
        self._files_changed = Some(files);
        let changed = cx.observe(workbench, |view, workbench, cx| {
            let workbench = workbench.read(cx);
            let root = (workbench.root().map(Path::to_owned)).filter(|_| !workbench.is_remote(cx));
            view.follow(root, cx);
        });
        self._workbench_changed = Some(changed);
        self.follow(root, cx);
    }

    /// Takes in the workbench's root, if it changed: its store's bookmarks.
    fn follow(&mut self, root: Option<PathBuf>, cx: &mut Context<Self>) {
        if root == self.root {
            return;
        }
        self.store = root.as_ref().map(|root| BookmarkStore::for_root(root, cx));
        // Whether a file's gone is looked at again as its set changes, not
        // as typing moves its lines.
        self._store_changed = (self.store.as_ref()).map(|store| {
            cx.subscribe(store, |view, _, event: &BookmarkEvent, cx| {
                if let BookmarkEvent::Changed(_) = event {
                    view.missing.clear();
                }
                view.rebuild(cx);
            })
        });
        self.root = root;
        self.missing.clear();
        self.collapsed.clear();
        self.rename = None;
        self.menu = None;
        self.rebuild(cx);
    }

    /// Forgets whether the files `changes` touch are gone, and lists them
    /// again if any of them is.
    fn files_changed(&mut self, changes: &[FsChange], cx: &mut Context<Self>) {
        let Some(root) = self.root.clone() else {
            return;
        };
        let before = self.missing.len();
        for change in changes {
            match change {
                FsChange::Path(changed) => {
                    (self.missing).retain(|path, _| !root.join(path).starts_with(changed))
                }
                FsChange::Rescan => self.missing.clear(),
            }
        }
        if self.missing.len() != before {
            self.rebuild(cx);
        }
    }

    /// Whether the file at `path` is gone, looked at now: before an action
    /// that needs it, as the watcher may not have told of it yet. The rows
    /// follow if that's changed.
    fn gone(&mut self, path: &Path, cx: &mut Context<Self>) -> bool {
        let Some(root) = &self.root else {
            return true;
        };
        let gone = !root.join(path).exists();
        if self.missing.insert(path.to_owned(), gone) != Some(gone) {
            self.rebuild(cx);
        }
        gone
    }

    /// Builds the rows from the store's bookmarks as they are now, keeping
    /// the selection on the row it was on.
    fn rebuild(&mut self, cx: &mut Context<Self>) {
        let selected = self.list.read(cx).selected();
        let was = selected.and_then(|ix| self.rows.get(ix)).map(Row::key);
        let (marks, root) = match &self.store {
            Some(store) => {
                let store = store.read(cx);
                (store.listed(), store.root().to_owned())
            }
            None => Default::default(),
        };
        self.total = marks.len();
        let lower = self.filter.as_ref().map(|filter| filter.lower.as_str());
        let mut rows = Vec::new();
        for group in marks.chunk_by(|a, b| a.path == b.path) {
            let path = group[0].path.clone();
            let shown = slashed(&path).to_lowercase();
            let kept: Vec<&Bookmark> = (group.iter())
                .filter(|mark| lower.is_none_or(|lower| matches(mark, &shown, lower)))
                .collect();
            if kept.is_empty() {
                continue;
            }
            let open = lower.is_some() || !self.collapsed.contains(&path);
            let missing =
                *(self.missing.entry(path.clone())).or_insert_with(|| !root.join(&path).exists());
            rows.push(Row::Group {
                count: group.len(),
                missing,
                path,
            });
            if open {
                let marks = kept.into_iter().map(|mark| Bookmark {
                    missing,
                    ..mark.clone()
                });
                rows.extend(marks.map(Row::Mark));
            }
        }
        self.rows = rows;
        self.stamp += 1;
        let now = was
            .and_then(|key| self.rows.iter().position(|row| row.key() == key))
            .or(selected);
        let (count, stamp) = (self.rows.len(), self.stamp);
        let id = format!("{}-{stamp}", verbatim!("bookmarks-row"));
        self.list.update(cx, |list, cx| {
            list.delegate_mut().set_rows(count, id, stamp);
            list.rows_changed(cx);
            list.keep_selected(now, cx);
        });
        // A bookmark gone, or its group collapsed, closes its field.
        if let Some(rename) = &self.rename {
            let key = Key::Mark(rename.id);
            if !self.rows.iter().any(|row| row.key() == key) {
                self.rename = None;
            }
        }
        cx.notify();
    }

    /// The row selected, if any.
    fn selected(&self, cx: &App) -> Option<&Row> {
        self.rows.get(self.list.read(cx).selected()?)
    }

    /// `bookmarks.show`'s part, once the view is expanded: focuses the list,
    /// its first row selected if none is.
    pub(crate) fn focus_from_show(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // A file deleted since is noticed here, as its set's changes are.
        self.missing.clear();
        self.rebuild(cx);
        window.focus(&self.focus, cx);
        if self.list.read(cx).selected().is_none() && !self.rows.is_empty() {
            self.list
                .update(cx, |list, cx| list.set_selected(Some(0), cx));
        }
        cx.notify();
    }

    /// Collapses every group, those the filter hides too, and clears the
    /// filter, which would hold its groups open.
    pub(crate) fn collapse_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let listed = (self.store.as_ref()).map(|store| store.read(cx).listed());
        let paths = (listed.into_iter().flatten()).map(|mark| mark.path);
        self.collapsed.extend(paths);
        let filtering = (self.filter.take())
            .is_some_and(|filter| filter.input.focus_handle(cx).is_focused(window));
        if filtering {
            window.focus(&self.focus, cx);
        }
        self.rebuild(cx);
    }

    /// Clear All: the command's question, for the store shown.
    fn clear_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(store) = self.store.clone() {
            Workbench::ask_to_clear_bookmarks(store, window, cx);
        }
    }

    /// Collapses the group of `path`, or with `open` expands it.
    fn set_group_open(&mut self, path: &Path, open: bool, cx: &mut Context<Self>) {
        let changed = match open {
            true => self.collapsed.remove(path),
            false => self.collapsed.insert(path.to_owned()),
        };
        if changed {
            self.rebuild(cx);
        }
    }

    /// A row confirmed, by a click or Enter: a bookmark's file opens at its
    /// line, and a group collapses or expands.
    fn confirm(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        match self.rows.get(ix).cloned() {
            Some(Row::Group { path, .. }) => {
                let open = self.collapsed.contains(&path);
                self.set_group_open(&path, open, cx);
            }
            Some(Row::Mark(mark)) if !self.gone(&mark.path, cx) => self.open(&mark, window, cx),
            _ => {}
        }
    }

    /// Opens `mark`'s file in the active pane, in the preview tab if
    /// `workbench.preview_tabs` is on, and reveals its line, as the pane
    /// does for any open at a place: a rendered Markdown file shows its
    /// source, and a large file opens in its viewer at the line.
    fn open(&mut self, mark: &Bookmark, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(workbench), Some(store)) = (self.workbench.upgrade(), self.store.as_ref()) else {
            return;
        };
        let path = store.read(cx).root().join(&mark.path);
        let pane = workbench.read(cx).pane().clone();
        let preview = (cx.try_global::<kiln::GlobalSettings<fe_config::Settings>>())
            .is_none_or(|global| global.settings().workbench.preview_tabs);
        let reveal = Some(Reveal {
            row: mark.line.saturating_sub(1),
            columns: 0..0,
            within_row: true,
        });
        pane.update(cx, |pane, cx| match preview {
            true => pane.open_preview_at(path, reveal, window, cx),
            false => pane.open_at(path, reveal, window, cx),
        });
    }

    /// Opens the name field in bookmark `mark`'s row, its name selected.
    fn start_rename(&mut self, mark: &Bookmark, window: &mut Window, cx: &mut Context<Self>) {
        if self.gone(&mark.path, cx) {
            return;
        }
        let name = mark.name.clone().unwrap_or_default();
        let input = cx.new(|cx| {
            let mut input = TextField::new(window, cx)
                .placeholder(text!("workbench-bookmarks-name-placeholder"))
                .text(&name);
            input.set_selection(0, name.len(), cx);
            input
        });
        let focus = input.focus_handle(cx);
        let submitted = cx.subscribe_in(&input, window, |view, _, event, window, cx| {
            if *event == TextFieldEvent::Submitted {
                view.commit_rename(window, cx);
            }
        });
        let id = input.entity_id();
        let blur = cx.on_blur(&focus, window, move |view, _, cx| {
            if (view.rename.as_ref()).is_some_and(|rename| rename.input.entity_id() == id) {
                view.rename = None;
                cx.notify();
            }
        });
        self.rename = Some(Rename {
            path: mark.path.clone(),
            id: mark.id,
            input,
            _subscriptions: [submitted, blur],
        });
        window.focus(&focus, cx);
        cx.notify();
    }

    /// Enter in the name field: names the bookmark what's typed, or
    /// unnames it if nothing is, and gives the list focus back.
    fn commit_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(rename) = self.rename.take() else {
            return;
        };
        let name = rename.input.read(cx).value().trim().to_owned();
        let name = Some(name).filter(|name| !name.is_empty());
        if let Some(store) = &self.store {
            store.update(cx, |store, cx| {
                store.rename(&rename.path, rename.id, name, cx);
            });
        }
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// Removes bookmark `mark`, wherever its line has moved since it was
    /// listed.
    fn remove(&mut self, mark: &Bookmark, cx: &mut Context<Self>) {
        if let Some(store) = &self.store {
            store.update(cx, |store, cx| store.remove(&mark.path, mark.id, cx));
        }
    }

    /// Bookmark `mark` as it is now, its line moved since it was listed,
    /// if it's still there.
    fn now(&self, mark: &Bookmark, cx: &App) -> Option<Bookmark> {
        let listed = self.store.as_ref()?.read(cx).listed();
        (listed.into_iter()).find(|now| now.id == mark.id && now.path == mark.path)
    }

    /// Puts `mark`'s `path:line` on the clipboard, its line as it is now.
    fn copy(&self, mark: &Bookmark, cx: &mut App) {
        let Some(mark) = self.now(mark, cx) else {
            return;
        };
        let text = format!("{}:{}", slashed(&mark.path), mark.line);
        let origin = clipboard::Origin::new(clipboard::OriginKind::Copy);
        clipboard::write_text(cx, text, origin);
    }

    /// Opens the filter's field, focused, holding `typed`; or with the
    /// filter set, focuses its field, `typed` added to what it holds.
    fn start_filter(&mut self, typed: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(filter) = &mut self.filter {
            let input = filter.input.clone();
            let value = format!("{}{typed}", input.read(cx).value());
            filter.lower = value.to_lowercase();
            input.update(cx, |input, cx| input.set_value(&value, cx));
            window.focus(&input.focus_handle(cx), cx);
            self.rebuild(cx);
            self.select_first_mark(cx);
            return;
        }
        let input = cx.new(|cx| {
            TextField::new(window, cx)
                .placeholder(text!("workbench-bookmarks-view-filter"))
                .text(typed)
        });
        let changed = cx.subscribe_in(
            &input,
            window,
            |view, input, event, window, cx| match event {
                TextFieldEvent::Changed => {
                    let lower = input.read(cx).value().to_lowercase();
                    if let Some(filter) = &mut view.filter {
                        filter.lower = lower;
                    }
                    view.rebuild(cx);
                    view.select_first_mark(cx);
                }
                TextFieldEvent::Submitted => window.focus(&view.focus, cx),
                TextFieldEvent::Focused | TextFieldEvent::Blurred => {}
            },
        );
        window.focus(&input.focus_handle(cx), cx);
        self.filter = Some(Filter {
            lower: typed.to_lowercase(),
            input,
            _changed: changed,
        });
        self.rebuild(cx);
        self.select_first_mark(cx);
    }

    /// Selects the first bookmark listed, as the filter narrows the rows.
    fn select_first_mark(&mut self, cx: &mut Context<Self>) {
        let first = (self.rows.iter()).position(|row| matches!(row, Row::Mark(_)));
        self.list
            .update(cx, |list, cx| list.set_selected(first, cx));
    }

    /// Clears the filter, all the rows back, focus to the list.
    fn clear_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.filter.take().is_some() {
            window.focus(&self.focus, cx);
            self.rebuild(cx);
        }
    }

    /// The view's keys, those the list leaves: see the module docs.
    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        let modifiers = event.keystroke.modifiers;
        let rename = self
            .rename
            .as_ref()
            .map(|rename| rename.input.focus_handle(cx));
        if rename.is_some_and(|focus| focus.is_focused(window)) {
            return;
        }
        let filter = self
            .filter
            .as_ref()
            .map(|filter| filter.input.focus_handle(cx));
        if filter.is_some_and(|focus| focus.is_focused(window)) {
            if key == "escape" {
                self.clear_filter(window, cx);
                cx.stop_propagation();
            }
            return;
        }
        if !self.focus.is_focused(window) || modifiers.control || modifiers.platform {
            return;
        }
        let selected = self.selected(cx).cloned();
        match (key, selected) {
            ("escape", _) if self.filter.is_some() => self.clear_filter(window, cx),
            ("f2", Some(Row::Mark(mark))) => self.start_rename(&mark, window, cx),
            ("delete" | "backspace", Some(Row::Mark(mark))) => self.remove(&mark, cx),
            ("left", Some(row)) => {
                let path = row.path().to_owned();
                self.set_group_open(&path, false, cx);
                let group =
                    (self.rows.iter()).position(|row| row.key() == Key::Group(path.clone()));
                self.list
                    .update(cx, |list, cx| list.set_selected(group, cx));
            }
            ("right", Some(Row::Group { path, .. })) => self.set_group_open(&path, true, cx),
            _ => {
                let typed = (event.keystroke.key_char.as_deref())
                    .filter(|_| !modifiers.alt)
                    .filter(|typed| !typed.chars().any(char::is_control));
                let typed = match fe_gpui::vim_enabled(cx) {
                    true => typed.filter(|typed| *typed == "/").map(|_| ""),
                    false => typed,
                };
                match typed {
                    Some(typed) if self.root.is_some() => {
                        let typed = typed.to_owned();
                        self.start_filter(&typed, window, cx);
                    }
                    _ => return,
                }
            }
        }
        cx.stop_propagation();
    }

    /// The name field's keys, before the list's: Escape closes it, and no
    /// key the list moves by reaches it. A key that types isn't stopped,
    /// as that would keep it from the field.
    fn on_rename_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.keystroke.key == "escape" {
            self.rename = None;
            window.focus(&self.focus, cx);
            cx.notify();
        }
        let types = (event.keystroke.key_char.as_deref())
            .is_some_and(|typed| !typed.chars().any(char::is_control));
        if !types {
            cx.stop_propagation();
        }
    }

    /// Opens the menu on bookmark row `ix` at `at`, selecting it.
    fn open_menu(
        &mut self,
        ix: usize,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(Row::Mark(mark)) = self.rows.get(ix).cloned() else {
            return;
        };
        window.focus(&self.focus, cx);
        self.list.update(cx, |list, cx| list.select(ix, cx));
        let missing = self.gone(&mark.path, cx);
        let entries = (MENU.iter())
            .map(|item| MenuEntry::Item {
                title: item.title(),
                shortcut: None,
            })
            .collect();
        // A deleted file's bookmarks can only be removed.
        let disabled = (MENU.iter().enumerate())
            .filter(|(_, item)| missing && **item != MenuItem::Remove)
            .map(|(ix, _)| ix);
        let menu = PopupMenu::new(entries)
            .disabled(disabled)
            .item_nodes()
            .take_focus(
                &self.focus,
                verbatim!("bookmarks_menu"),
                window,
                cx,
                |view, _, cx| {
                    view.menu = None;
                    cx.notify();
                },
            );
        self.menu = Some(OpenMenu { menu, at, mark });
        cx.notify();
    }

    /// What the open menu's keys and pointer ask.
    fn on_menu_input(&mut self, input: MenuInput, window: &mut Window, cx: &mut Context<Self>) {
        let chosen = match input {
            MenuInput::Handled => return cx.notify(),
            MenuInput::Chosen(ix) => MENU.get(ix).copied(),
            MenuInput::Escape | MenuInput::PressedOutside(_) => None,
        };
        let Some(open) = self.menu.take() else {
            return;
        };
        open.menu.close(window, cx);
        cx.notify();
        match chosen {
            Some(MenuItem::Rename) => {
                if let Some(mark) = self.now(&open.mark, cx) {
                    self.start_rename(&mark, window, cx)
                }
            }
            Some(MenuItem::Remove) => self.remove(&open.mark, cx),
            Some(MenuItem::Copy) => self.copy(&open.mark, cx),
            None => {}
        }
    }

    fn render_menu(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let open = self.menu.as_ref()?;
        let menu = open.menu.render(
            "bookmarks-menu-panel",
            cx,
            |view| Some(&mut view.menu.as_mut()?.menu),
            Self::on_menu_input,
        );
        let name = tr!("workbench-dock-bookmarks");
        let menu = fe_ui::node(menu, window, cx, Role::Menu, name);
        Some(
            deferred(
                anchored()
                    .position(open.at)
                    .snap_to_window_with_margin(px(4.))
                    .child(menu),
            )
            .with_priority(1)
            .into_any_element(),
        )
    }

    /// A group's row.
    fn render_group(
        &self,
        path: &Path,
        count: usize,
        missing: bool,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let ui = fe_ui::ui_theme(cx);
        let name = file_name(path);
        let folder = (path.parent())
            .map(slashed)
            .filter(|folder| !folder.is_empty());
        let open = !self.collapsed.contains(path) || self.filter.is_some();
        let chevron = match open {
            true => Icon::ChevronDown,
            false => Icon::ChevronRight,
        };
        let icon = file_icon_ref(&name);
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .gap_1()
            .when(missing, |row| row.opacity(0.6))
            .child(
                gpui::svg()
                    .path(chevron.path())
                    .size(px(12.))
                    .flex_none()
                    .text_color(ui.chevron),
            )
            .child(icon.element(px(14.), ui.icon))
            .child(div().flex_none().truncate().child(name))
            .children(folder.map(|folder| {
                (div().flex_1().min_w_0().truncate())
                    .text_color(ui.muted_text)
                    .child(folder)
            }))
            .when(missing, |row| {
                row.child(
                    (div().flex_none().text_color(ui.muted_text))
                        .child(tr!("workbench-bookmarks-view-deleted")),
                )
            })
            .child(div().flex_1())
            .child(
                (div().flex_none().text_color(ui.muted_text))
                    .child(SharedString::from(count.to_string())),
            )
    }

    /// A bookmark's row, or its name field while it's renamed.
    fn render_mark(&self, mark: &Bookmark, cx: &mut Context<Self>) -> gpui::Div {
        let ui = fe_ui::ui_theme(cx);
        let line = div()
            .flex_none()
            .text_color(ui.muted_text)
            .child(SharedString::from(format!(":{}", mark.line)));
        let renaming = (self.rename.as_ref()).filter(|rename| rename.id == mark.id);
        let label = match (renaming, &mark.name) {
            (Some(rename), _) => (div().flex_1().min_w_0().h(ROW_HEIGHT - px(2.)))
                .flex()
                .items_center()
                // The field's own: a press in it doesn't reach its row or
                // the list, which would take focus and so close it, nor do
                // the keys the list moves by.
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                .on_key_down(cx.listener(Self::on_rename_key_down))
                .debug_selector(|| verbatim!("bookmarks-rename").into())
                .child(rename.input.clone())
                .into_any_element(),
            (None, Some(name)) => (div().flex_1().min_w_0().truncate())
                .child(SharedString::from(name.clone()))
                .into_any_element(),
            (None, None) => {
                let code = (cx.try_global::<FontFamilies>().cloned().unwrap_or_default())
                    .family(FamilySlot::Code, cx);
                (div().flex_1().min_w_0().truncate())
                    .font_family(code)
                    .text_size(CODE_SMALL.size)
                    .text_color(ui.muted_text)
                    .child(SharedString::from(mark.text.clone()))
                    .into_any_element()
            }
        };
        div()
            .flex_1()
            .min_w_0()
            .pl(px(30.))
            .flex()
            .items_center()
            .gap_2()
            .when(mark.missing, |row| row.opacity(0.6))
            .child(label)
            .child(line)
    }

    /// What shows in place of the rows: without a root, or with nothing
    /// to list.
    fn empty_state(&self) -> Option<EmptyState> {
        let state = EmptyState::new().icon(Icon::Pin);
        let state = match (&self.root, self.rows.is_empty(), &self.filter) {
            (None, _, _) => state.heading(tr!("workbench-bookmarks-view-no-root")),
            (Some(_), true, None) => state
                .heading(tr!("workbench-bookmarks-view-none"))
                .hint(tr!("workbench-bookmarks-view-none-hint")),
            _ => return None,
        };
        Some(state.track_focus(&self.focus))
    }
}

/// Whether `mark`, of the file at `path` (lower case), holds `lower`.
fn matches(mark: &Bookmark, path: &str, lower: &str) -> bool {
    path.contains(lower)
        || mark.text.to_lowercase().contains(lower)
        || (mark.name.as_ref()).is_some_and(|name| name.to_lowercase().contains(lower))
}

/// `path` with `/` between its parts, whatever the platform's separator.
fn slashed(path: &Path) -> String {
    let parts = path
        .components()
        .map(|part| part.as_os_str().to_string_lossy());
    parts.collect::<Vec<_>>().join("/")
}

fn file_name(path: &Path) -> String {
    (path.file_name()).map_or_else(|| slashed(path), |name| name.to_string_lossy().into_owned())
}

impl RowsOwner for BookmarksView {
    fn render_list_row(
        &mut self,
        ix: usize,
        state: RowState,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(row) = self.rows.get(ix).cloned() else {
            return div().into_any_element();
        };
        let body = match &row {
            Row::Group {
                path,
                count,
                missing,
            } => self.render_group(path, *count, *missing, cx),
            Row::Mark(mark) => self.render_mark(mark, cx),
        };
        let stamp = self.stamp;
        ListRow::new(state)
            .px_2()
            .overflow_hidden()
            .whitespace_nowrap()
            .child(
                div()
                    .id(("bookmarks-row-body", ix))
                    .debug_selector(move || format!("{}-{ix}", verbatim!("bookmarks-row")))
                    .size_full()
                    .flex()
                    .items_center()
                    // A double click renames, not opening again.
                    .on_click(
                        cx.listener(move |view, event: &gpui::ClickEvent, window, cx| {
                            if event.click_count() < 2 || view.stamp != stamp {
                                return;
                            }
                            if let Some(Row::Mark(mark)) = view.rows.get(ix).cloned() {
                                cx.stop_propagation();
                                view.start_rename(&mark, window, cx);
                            }
                        }),
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |view, event: &MouseDownEvent, window, cx| {
                            if view.stamp == stamp {
                                view.open_menu(ix, event.position, window, cx);
                            }
                        }),
                    )
                    .child(body),
            )
            .into_any_element()
    }

    fn list_row_confirmed(
        &mut self,
        ix: usize,
        stamp: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Out of the list's update: a group's confirm builds its rows anew.
        cx.defer_in(window, move |view, window, cx| {
            if stamp == view.stamp {
                view.confirm(ix, window, cx);
            }
        });
    }

    fn list_name(&self, _: &App) -> SharedString {
        tr!("workbench-dock-bookmarks")
    }

    fn list_row_name(&self, ix: usize, _: &App) -> SharedString {
        match self.rows.get(ix) {
            Some(Row::Group { path, count, .. }) => tr!(
                "workbench-bookmarks-view-group",
                file = slashed(path),
                count = *count
            ),
            Some(Row::Mark(mark)) => {
                let label = mark.name.clone().unwrap_or_else(|| mark.text.clone());
                tr!(
                    "workbench-bookmarks-view-row",
                    label = label,
                    file = slashed(&mark.path),
                    line = mark.line
                )
            }
            None => SharedString::default(),
        }
    }

    fn list_vim_keys(&self, cx: &App) -> bool {
        // While a name's typed, `j` and `k` are its letters.
        self.rename.is_none() && fe_gpui::vim_enabled(cx)
    }
}

impl Focusable for BookmarksView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for BookmarksView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let ui = fe_ui::ui_theme(cx);
        let filter = self.filter.as_ref().map(|filter| {
            div()
                .flex_none()
                .h(ROW_HEIGHT)
                .mx(px(6.))
                .mb_1()
                .flex()
                .items_center()
                .child(filter.input.clone())
        });
        let body = match self.empty_state() {
            Some(state) => state.into_any_element(),
            None if self.rows.is_empty() => (div().px_3().py_1())
                .track_focus(&self.focus)
                .text_color(ui.muted_text)
                .child(tr!("workbench-bookmarks-view-no-matches"))
                .into_any_element(),
            None => (div().flex_1().min_h_0())
                .child(self.list.clone())
                .into_any_element(),
        };
        div()
            .key_context(KEY_CONTEXT)
            .debug_selector(|| verbatim!("bookmarks-view").into())
            .on_key_down(cx.listener(Self::on_key_down))
            .flex_1()
            .min_w_0()
            .size_full()
            .flex()
            .flex_col()
            .bg(ui.panel_background)
            .text_color(ui.text)
            .text_size(px(12.))
            .children(filter)
            .child(body)
            .children(self.render_menu(window, cx))
    }
}

/// The view's header actions: its count, Collapse All and Clear All.
pub(crate) struct BookmarksHeader {
    view: Entity<BookmarksView>,
    _changed: Subscription,
}

impl BookmarksHeader {
    pub(crate) fn new(view: &Entity<BookmarksView>, cx: &mut Context<Self>) -> Self {
        Self {
            view: view.clone(),
            _changed: cx.observe(view, |_, _, cx| cx.notify()),
        }
    }
}

impl Render for BookmarksHeader {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let ui = fe_ui::ui_theme(cx);
        let total = self.view.read(cx).total;
        let (collapse, clear) = (self.view.clone(), self.view.clone());
        let count = tr!("workbench-bookmarks-view-count", count = total);
        let clear_all = "bookmarks.clear_all";
        div()
            .flex()
            .items_center()
            .gap_1()
            .when(total > 0, |header| {
                header.child(Badge::count(total).name(verbatim!("bookmarks-count"), count))
            })
            .child(
                IconButton::new(
                    verbatim!("bookmarks-collapse-all"),
                    Icon::FoldVertical,
                    tr!("workbench-bookmarks-view-collapse-all"),
                    &ui,
                )
                .on_click(move |_, window, cx| {
                    collapse.update(cx, |view, cx| view.collapse_all(window, cx));
                }),
            )
            .child(
                IconButton::new(
                    verbatim!("bookmarks-clear-all"),
                    Icon::ListX,
                    fe_command::l10n::command_label(clear_all, ""),
                    &ui,
                )
                .disabled(total == 0)
                .on_click(move |_, window, cx| {
                    clear.update(cx, |view, cx| view.clear_all(window, cx));
                }),
            )
    }
}

/// The command's declaration: `Workbench`'s one `#[kiln::command]` block
/// is `workbench_commands.rs`'s, so it's declared here, on a type no
/// element attaches, and [`init`]'s listener handles it, as
/// `agent_audit`'s is.
#[allow(dead_code)]
struct BookmarksViewCommands;

// Not offered in a remote window, whose Explorer has no Bookmarks view.
#[kiln::command(context = "workbench && !remote")]
#[allow(dead_code)]
impl BookmarksViewCommands {
    /// Bookmarks: Show Bookmarks
    #[command(id = "bookmarks.show")]
    fn show_bookmarks(&mut self, _: &mut Cx<Self>) {}
}

/// Handles `bookmarks.show` on the window's workbench, and hands each
/// window's view its workbench once that's made.
pub(crate) fn init(cx: &mut App) {
    cx.on_action(|_: &ShowBookmarks, cx| {
        let Some(handle) = dispatch_window(cx).or_else(|| cx.active_window()) else {
            return;
        };
        cx.defer(move |cx| {
            handle
                .update(cx, |_, window, cx| {
                    if let Some(Some(workbench)) = window.root::<Workbench>() {
                        workbench.update(cx, |workbench, cx| {
                            if workbench.is_remote(cx) {
                                return workbench.say_outside(cx);
                            }
                            workbench.run_dock_op(DockOp::ShowBookmarks, window, cx);
                        });
                    }
                })
                .ok();
        });
    });
    cx.observe_new(|workbench: &mut Workbench, window, cx| {
        if window.is_none() {
            return;
        }
        let Some(view) = workbench.dock().read(cx).bookmarks().cloned() else {
            return;
        };
        let root = (workbench.root().map(Path::to_owned)).filter(|_| !workbench.is_remote(cx));
        let tree = workbench.panel().clone();
        let workbench = cx.entity();
        view.update(cx, |view, cx| view.attach(&workbench, &tree, root, cx));
    })
    .detach();
}

#[cfg(test)]
impl BookmarksView {
    /// The rows, as drawn: a group as `<path> <count>`, with ` (deleted)`
    /// if it's gone, and a bookmark as `<name or text>:<line>`.
    pub(crate) fn listing(&self) -> Vec<String> {
        (self.rows.iter())
            .map(|row| match row {
                Row::Group {
                    path,
                    count,
                    missing,
                } => {
                    let deleted = if *missing { " (deleted)" } else { "" };
                    format!("{} {count}{deleted}", slashed(path))
                }
                Row::Mark(mark) => {
                    let label = mark.name.as_ref().unwrap_or(&mark.text);
                    format!("{label}:{}", mark.line)
                }
            })
            .collect()
    }

    /// The row selected.
    pub(crate) fn selected_row(&self, cx: &App) -> Option<usize> {
        self.list.read(cx).selected()
    }

    /// Selects row `ix`, as a click would.
    pub(crate) fn select_row(&self, ix: usize, cx: &mut Context<Self>) {
        self.list.update(cx, |list, cx| list.select(ix, cx));
    }

    /// The rename field, while it's open.
    pub(crate) fn rename_input(&self) -> Option<Entity<TextField>> {
        Some(self.rename.as_ref()?.input.clone())
    }

    /// The filter's field, while the filter's set.
    pub(crate) fn filter_input(&self) -> Option<Entity<TextField>> {
        Some(self.filter.as_ref()?.input.clone())
    }
}
