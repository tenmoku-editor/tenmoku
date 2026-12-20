//! The editor pane: a tab per open file, the active one's editor below.
//! Its tabs, their strip and their drag and drop are kiln-shell's
//! ([`PaneState`], whose items are the editors, and the viewers of files
//! too large to edit); opening files, revealing a place in them, and what
//! shows while a file is read or failed to be, are fastedit's.
//! [`Pane::tabs`] keeps a [`Tab`] per item in step.

use std::{
    cell::RefCell,
    collections::HashMap,
    io,
    ops::Range,
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
};

use fe_buffer::{Bias, ResolvedSelection};
use fe_command::{ContextFrame, ContextStack, Invocation, Source};
use fe_config::{EditorConfig, EndOfLine, IndentKind, IndentSize};
use fe_editor::{EditorModel, IndentStyle};
use fe_fileview::{FileView, Freshness, LineIndex};
use fe_gpui::{
    DiffView, EditorSettings, EditorTheme, EditorView, FileViewer, FileViewerEvent, HexViewer,
    HexViewerEvent, ImageViewer, PdfNotice, SettingsEvent, commands::RunCommand,
};
use fe_keymap::{KeyOutcome, Keymap, Matcher};
use fe_ui::{
    ActiveTheme as _, Breadcrumbs, Crumb, CrumbKind, Icon, IconButton, TAB_HEIGHT, TOOLBAR_HEIGHT,
    TabBar, UiTheme, file_icon_ref,
};
use gpui::{
    AnyWindowHandle, App, AppContext as _, Bounds, Context, DragMoveEvent, Entity, EntityId,
    EventEmitter, FocusHandle, Focusable, Global, InteractiveElement as _, IntoElement,
    KeyDownEvent, MouseButton, MouseDownEvent, ParentElement as _, Pixels, PromptLevel, Render,
    SharedString, Styled as _, Subscription, Task, WeakEntity, Window, div,
    prelude::FluentBuilder as _,
};
use kiln::ViewCommands as _;
use kiln_l10n::{Text, text, tr};
pub use kiln_shell::PaneEvent;
use kiln_shell::{ItemHandle, ItemId, PaneState, PaneView};

use crate::{
    Workbench,
    closed_editors::{ClosedEditor, SharedClosedEditors, ViewState},
    csv_table::{Kind, MAX_BYTES},
    csv_table_view::{
        CSV_TABLE_CONTEXT, CsvTableView, SHOW_TABLE_TO_SIDE, TOGGLE_TABLE, new_table,
    },
    find_bar::{self, FindBar, FindOp},
    in_place::{self, InPlaceKind, InPlaceView},
    loader::{self, Opened},
    nav::Place,
    open::WindowFile,
    pane_drag::{DraggedTab, TabDropped},
    pane_toolbar::{self, Toolbar, ToolbarRequest},
    start_page::StartPageView,
    tab_switcher::Mru,
    workbench::toast::{self, Toast},
    workbench_commands::markdown_preview::{
        MARKDOWN_PREVIEW_CONTEXT, MarkdownPreview, TOGGLE_PREVIEW, is_markdown,
    },
};

/// A tab's ID, which stays with it as tabs open, close and move: its
/// item's.
pub(crate) type TabId = ItemId;

/// An open file: the pane's item, as fastedit reads it: an editor, or a
/// [`FileViewer`] of a file too large to edit. The item is the tab's
/// [`PaneItem`](kiln_shell::PaneItem) ([`Tab::item`]), which the tab strip
/// and the window's title read.
#[derive(Clone)]
pub struct Tab {
    /// `None` for a buffer that was never saved, such as the welcome text.
    pub path: Option<PathBuf>,
    item: Box<dyn ItemHandle>,
    /// The editor's Markdown preview or CSV table, while it's shown in the
    /// editor's place: `markdown.toggle_preview`, `csv.toggle_table`. The
    /// editor stays the tab's item, so its title, saves, closes and saved
    /// layouts are the editor's, and the view isn't kept in a layout. A
    /// copy of what [`in_place::in_place`] holds for the editor, which
    /// keeps it as the tab moves to another pane.
    in_place: Option<InPlaceView>,
}

impl Tab {
    /// The tab for `item`, its path and in-place view as they are now.
    fn of(item: &dyn ItemHandle, cx: &App) -> Self {
        let editor = item.downcast_ref::<EditorView>();
        Self {
            path: item.path(cx),
            item: item.boxed_clone(),
            in_place: editor.and_then(|editor| in_place::in_place(editor, cx).cloned()),
        }
    }

    /// The view shown in the editor's place: its Markdown preview or CSV
    /// table.
    pub(crate) fn in_place(&self) -> Option<&InPlaceView> {
        self.in_place.as_ref()
    }

    /// The editor's Markdown preview, while it's shown in its place.
    pub(crate) fn preview(&self) -> Option<&Entity<MarkdownPreview>> {
        self.in_place.as_ref()?.markdown()
    }

    /// The editor's CSV table, while it's shown in its place.
    pub(crate) fn table(&self) -> Option<&Entity<CsvTableView>> {
        self.in_place.as_ref()?.table()
    }

    pub(crate) fn id(&self) -> TabId {
        self.item().id()
    }

    /// The tab's item, as kiln-shell holds items.
    pub fn item(&self) -> &dyn ItemHandle {
        &*self.item
    }

    /// The tab's editor; `None` for a viewer.
    pub fn editor(&self) -> Option<&Entity<EditorView>> {
        self.item.downcast_ref()
    }

    /// The tab's image viewer, if it shows an image file.
    pub fn image_viewer(&self) -> Option<&Entity<ImageViewer>> {
        self.item.downcast_ref()
    }

    /// The tab's notice, if it says its file is a PDF.
    pub fn pdf_notice(&self) -> Option<&Entity<PdfNotice>> {
        self.item.downcast_ref()
    }

    /// The tab's viewer, if it shows a file too large to edit.
    pub fn viewer(&self) -> Option<&Entity<FileViewer>> {
        self.item.downcast_ref()
    }

    /// The tab's hex viewer, if it shows a file's bytes.
    pub fn hex_viewer(&self) -> Option<&Entity<HexViewer>> {
        self.item.downcast_ref()
    }
}

pub struct Pane {
    /// The tabs' items, the active one, focus and layout: kiln-shell's.
    state: PaneState<Pane>,
    /// A tab per item, in the same order, kept in step as items come, go
    /// and move.
    tabs: Vec<Tab>,
    /// The file opened last, while it's read: shown in the active tab's
    /// place until it lands.
    opening: Option<PathBuf>,
    /// Reads running, so a second click on a file being read doesn't read it
    /// again. Dropping one cancels it.
    reads: HashMap<PathBuf, Task<()>>,
    /// Why each file being read, or waiting behind a Save As, was opened:
    /// for a look, to land in the preview tab, or to stay. An open to stay
    /// is for good: a later open for a look doesn't undo it.
    intents: HashMap<PathBuf, Intent>,
    /// Where the tab of a file being read goes once it lands, if not at
    /// the end ([`Pane::open_after`]).
    place_after: HashMap<PathBuf, usize>,
    /// The file opened last and why it couldn't be read, shown in the
    /// active tab's place until another tab is shown.
    error: Option<(PathBuf, Text)>,
    /// What to select in the file opened last once its editor exists.
    reveal: Option<(PathBuf, Placed)>,
    /// Bumped by every [`Pane::open_at`], so the open last made can be told
    /// from the ones it superseded.
    open_serial: u64,
    /// Bumped by every tab shown or closed other than by a file's read
    /// landing: the user's navigation, which a pending open mustn't undo.
    navigations: u64,
    /// Set while a file's read lands, whose tab shown isn't a navigation.
    landing: bool,
    /// The tabs Move to New Window is moving: asked to save, or waiting for
    /// the new window to open their file. Asked again meanwhile, they don't
    /// move twice.
    moving: Vec<TabId>,
    /// Where focus goes once the file opened last lands, for an open made
    /// from a panel that keeps it. Dropped by any other open or navigation.
    keep_focus: Option<KeepFocus>,
    /// The editor shown in the active tab's place, as [`Pane::note_shown`]
    /// last saw it, and how many times it has changed: see
    /// [`Revealed::shown`].
    shown: Option<EntityId>,
    shown_serial: u64,
    /// The last reveal applied to an editor, and the open it was for.
    revealed: Option<Revealed>,
    /// The window's closed file editors, which every pane of it shares.
    closed: SharedClosedEditors,
    /// The selections and scroll each file being reopened gets back once
    /// its editor is in the pane ([`Pane::reopen`]).
    restores: HashMap<PathBuf, ViewState>,
    /// Set while the preview tab is replaced, which doesn't close it for
    /// [`Pane::closed_editors`].
    replacing: bool,
    /// Pushes the tabs of a pane closed with them, as Close Pane closes it,
    /// as the pane is released: the workspace holds the only strong handle.
    _released: Subscription,
    theme: EditorTheme,
    /// For editors yet to open.
    settings: EditorSettings,
    /// To [`fe_gpui::ActivePalette`]: recolours the open editors and the
    /// theme later ones open with.
    _palette: Subscription,
    toolbar: Toolbar,
    /// The focused element's context as a click on "…" focused the active
    /// item, which the pane menu reads its keys in.
    menu_context: Option<ContextStack>,
    /// Made by the first `find.show`.
    find: Option<FindBar>,
    /// The Peek Definition widget open in one of the pane's editors, drawn
    /// while that editor shows ([`crate::peek`]).
    pub(crate) peek: Option<crate::peek::Peek>,
    /// The window the last frame drew the pane in, which a viewer's
    /// request to edit its file prompts in.
    window: Option<AnyWindowHandle>,
    this: WeakEntity<Pane>,
    /// The keys typed in a view shown in an editor's place, toward a Save,
    /// or a table's undo or redo.
    save_keys: Rc<RefCell<SaveKeys>>,
    /// Hears each viewer tab's [`FileViewerEvent::EditRequested`], and
    /// each hex viewer tab's [`HexViewerEvent::CopyTooLarge`].
    viewer_events: HashMap<TabId, Subscription>,
    /// The item whose activation the vim buffer registry was last told of.
    logged_active: Option<TabId>,
    /// The active item as last noted ([`Pane::note_switch`]), and how many
    /// times it has become another: counted as it happens, so a switch
    /// away and back between two frames is seen.
    switched_to: Option<TabId>,
    switches: u64,
    /// `switches`, and the workspace's count of active panes, as the
    /// workbench last followed this pane ([`Pane::follow_switches`]).
    followed: Option<(u64, u64)>,
    /// The tabs' order of use: see [`crate::tab_switcher`].
    mru: Mru,
    /// The workbench this pane was made for, which owns the transitions it
    /// notes for the vim buffer registry even after the pane is gone.
    owner: Option<EntityId>,
    /// `lsp.python_environment`, as the window's settings last said: the
    /// one a notebook's kernel starts in (`notebook.rs`). None until a
    /// reload, when the app's stand in.
    python_environment: Option<Option<String>>,
    /// Reads of the files of viewer tabs being converted to editors.
    conversions: HashMap<TabId, Task<()>>,
    /// The zoom of each SVG viewer tab replaced by an editor
    /// ([`Pane::open_as_text`]), for the way back.
    svg_zooms: HashMap<PathBuf, fe_gpui::ImageZoom>,
    /// The reads of `open_as_text` running, by path: a newer request, or
    /// `open_as_image`, drops (cancels) the older one.
    text_reads: HashMap<PathBuf, Task<()>>,
    /// The Start page, which the workbench gives the pane while no tab is
    /// open in the window: drawn while the pane has no tab, nothing being
    /// read into it and no read error, with the pane's focus.
    start_page: Option<Entity<StartPageView>>,
    /// The tab bar's buttons' laid-out bounds.
    #[cfg(test)]
    actions: gpui::ScrollHandle,
    /// The tab bar's buttons the last frame drew: ID and icon.
    #[cfg(test)]
    drawn_actions: Vec<(&'static str, Icon)>,
    /// The crumbs the last frame drew: label, kind and icon.
    #[cfg(test)]
    drawn_crumbs: Vec<(String, CrumbKind, Option<Icon>)>,
    /// The colours the last frame drew the crumbs' labels in.
    #[cfg(test)]
    crumb_colors: Vec<gpui::Hsla>,
    /// The colours the last frame tinted the crumbs' icons in.
    #[cfg(test)]
    crumb_icon_colors: Vec<Option<gpui::Hsla>>,
    #[cfg(test)]
    last_tooltip: Rc<std::cell::RefCell<Option<String>>>,
}

/// What [`Pane::open_tables`] has done for an editor's tab, each once.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Mark {
    /// Settled whether it opens as a table, so a tab keeps what it shows
    /// as it moves to another pane or the setting changes.
    Settled,
    /// Had its csv or tsv language loaded at once, while its own load ran.
    Hurried,
}

/// The editors [`Mark`]ed, until they're released.
#[derive(Default)]
struct Marked(HashMap<(EntityId, Mark), Subscription>);

impl Global for Marked {}

/// Whether `editor` is marked `mark`.
fn is_marked(editor: &Entity<EditorView>, mark: Mark, cx: &App) -> bool {
    (cx.try_global::<Marked>())
        .is_some_and(|marked| marked.0.contains_key(&(editor.entity_id(), mark)))
}

/// Marks `editor` `mark`. Whether it wasn't marked so already.
fn mark(editor: &Entity<EditorView>, mark: Mark, cx: &mut App) -> bool {
    let key = (editor.entity_id(), mark);
    if cx.default_global::<Marked>().0.contains_key(&key) {
        return false;
    }
    let released = cx.observe_release(editor, move |_, cx| {
        cx.default_global::<Marked>().0.remove(&key);
    });
    cx.default_global::<Marked>().0.insert(key, released);
    true
}

/// Settles what `editor`'s tab shows. Whether it wasn't settled already.
fn settle(editor: &Entity<EditorView>, cx: &mut App) -> bool {
    mark(editor, Mark::Settled, cx)
}

/// Saves the file, in the editor and in the view shown in its place.
const SAVE: &str = "editor.save";

/// Undo and redo, in the editor and in its table shown in its place.
const UNDO: &str = "editor.undo";
const REDO: &str = "editor.redo";

/// Runs `command`, one [`SaveKeys::runs`] forwards from the view shown in
/// `editor`'s place, on `editor`. Undo and redo are refused in a read-only
/// editor, as its own are, and end a vim session first.
fn run_forwarded(editor: &Entity<EditorView>, command: &str, window: &mut Window, cx: &mut App) {
    editor.update(cx, |editor, cx| {
        if command == SAVE {
            return editor.save_from_command(window, cx);
        }
        if editor.is_read_only() {
            return;
        }
        editor.edit_and_reveal(|_| Vec::new(), cx);
        let stepped = match command == REDO {
            true => editor.model_mut().redo(),
            false => editor.model_mut().undo(),
        };
        if let Err(error) = stepped {
            log::info!("{command} from the table: {error}");
        }
        cx.notify();
    });
}

/// Where focus goes back to once a file opened from a panel lands.
struct KeepFocus {
    handle: FocusHandle,
    /// Whether the panel's request is still the one asked last.
    current: Box<dyn Fn(&App) -> bool>,
}

/// The keys typed in a view shown in an editor's place,
/// matched as the workbench's editor would match them, with the keymap
/// they're matched against: for [`SaveKeys::runs`].
#[derive(Default)]
struct SaveKeys(Option<(Arc<Keymap>, Matcher)>);

impl SaveKeys {
    /// Which of `commands` `keystroke` ends a key or chord that runs in the
    /// workbench's editor, as the keymap has it now: [`SAVE`], and for a
    /// table [`UNDO`] and [`REDO`]. No binding names the view, so its keys
    /// go on unmatched to its key listener; any other command they'd run in
    /// the editor doesn't apply.
    fn runs(
        &mut self,
        keystroke: &gpui::Keystroke,
        commands: &[&'static str],
        cx: &App,
    ) -> Option<&'static str> {
        let keymap = fe_gpui::current_keymap(cx);
        if (self.0.as_ref()).is_none_or(|(matched, _)| !Arc::ptr_eq(matched, &keymap)) {
            self.0 = Some((keymap.clone(), Matcher::new(keymap)));
        }
        let (_, matcher) = self.0.as_mut().expect("just made");
        let Some(keystroke) = kiln_platform::keys::keystroke(keystroke) else {
            matcher.flush();
            return None;
        };
        let in_editor: ContextStack = [crate::KEY_CONTEXT, fe_editor::commands::CONTEXT]
            .into_iter()
            .map(ContextFrame::new)
            .collect();
        let mut outcome = matcher.push(keystroke, &in_editor);
        // A keystroke that ends a chord matching nothing starts afresh, as
        // the keymap's own matching has it.
        if matches!(&outcome, KeyOutcome::Unmatched(keys) if keys.len() > 1) {
            outcome = matcher.push(keystroke, &in_editor);
        }
        match outcome {
            KeyOutcome::Dispatch(run) | KeyOutcome::DispatchPending(run) => (commands.iter())
                .find(|&&command| run.command.as_str() == command)
                .copied(),
            _ => None,
        }
    }
}

/// What a Markdown, csv or tsv tab shows, its text or the view in the
/// text's place, and which kind of view that is: see [`Pane::shown`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shown {
    Source(InPlaceKind),
    Rendered(InPlaceKind),
}

/// Dispatches `command` as [`pane_toolbar::dispatch`] does, from the mouse,
/// but invoked in `frame` within the workbench.
fn dispatch_in(command: &str, frame: ContextFrame, window: &mut Window, cx: &mut App) {
    let Ok(invocation) = Invocation::of(command) else {
        return;
    };
    let context = [ContextFrame::new(crate::KEY_CONTEXT), frame]
        .into_iter()
        .collect();
    let invocation = invocation.source(Source::Mouse).context(context);
    window.dispatch_action(Box::new(RunCommand(invocation)), cx);
}

/// A tab bar button: its ID, icon, title, command and the frame it's
/// invoked in.
type InPlaceButton = (&'static str, Icon, &'static str, &'static str, ContextFrame);

/// The toggle and the to-the-side button for a tab that shows `shown`, the
/// side one only while the text shows: a Markdown tab's preview buttons,
/// or a csv or tsv tab's table buttons.
fn in_place_buttons(shown: Shown) -> (InPlaceButton, Option<InPlaceButton>) {
    let editor = |kind| {
        let frame = ContextFrame::new(fe_editor::commands::CONTEXT);
        match kind {
            InPlaceKind::Markdown => frame,
            InPlaceKind::Table => frame.flag(crate::csv_table::FLAG),
        }
    };
    let toggle = match shown {
        Shown::Source(InPlaceKind::Markdown) => (
            "markdown-toggle",
            Icon::Eye,
            "workbench-pane-open-preview",
            TOGGLE_PREVIEW,
            editor(InPlaceKind::Markdown),
        ),
        Shown::Rendered(InPlaceKind::Markdown) => (
            "markdown-toggle",
            Icon::Code,
            "workbench-pane-show-source",
            TOGGLE_PREVIEW,
            ContextFrame::new(MARKDOWN_PREVIEW_CONTEXT),
        ),
        Shown::Source(InPlaceKind::Table) => (
            "csv-toggle",
            Icon::Table,
            "workbench-pane-show-table",
            TOGGLE_TABLE,
            editor(InPlaceKind::Table),
        ),
        Shown::Rendered(InPlaceKind::Table) => (
            "csv-toggle",
            Icon::Code,
            "workbench-pane-show-text",
            TOGGLE_TABLE,
            ContextFrame::new(CSV_TABLE_CONTEXT),
        ),
    };
    let side = match shown {
        Shown::Source(kind @ InPlaceKind::Markdown) => Some((
            "markdown-side",
            Icon::PanelRightOpen,
            "workbench-pane-open-preview-to-side",
            "markdown.show_preview_to_side",
            editor(kind),
        )),
        Shown::Source(kind @ InPlaceKind::Table) => Some((
            "csv-side",
            Icon::PanelRightOpen,
            "workbench-pane-open-table-to-side",
            SHOW_TABLE_TO_SIDE,
            editor(kind),
        )),
        Shown::Rendered(_) => None,
    };
    (toggle, side)
}

/// Why a file being read was opened: see [`Pane::open_preview`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Intent {
    /// For a look, in the preview tab.
    Preview,
    /// To stay.
    Keep,
}

impl Pane {
    pub fn new(theme: EditorTheme, settings: EditorSettings, cx: &mut Context<Self>) -> Self {
        Self {
            state: PaneState::new(cx),
            tabs: Vec::new(),
            opening: None,
            reads: HashMap::new(),
            intents: HashMap::new(),
            place_after: HashMap::new(),
            error: None,
            reveal: None,
            open_serial: 0,
            navigations: 0,
            landing: false,
            moving: Vec::new(),
            keep_focus: None,
            shown: None,
            shown_serial: 0,
            revealed: None,
            closed: SharedClosedEditors::default(),
            restores: HashMap::new(),
            replacing: false,
            _released: cx.on_release(|pane, cx| {
                for tab in &pane.tabs {
                    pane.note_closed(tab, cx);
                }
            }),
            theme,
            settings,
            _palette: cx.observe_global::<fe_gpui::ActivePalette>(Self::follow_palette),
            toolbar: Toolbar::default(),
            menu_context: None,
            find: None,
            peek: None,
            window: None,
            this: cx.weak_entity(),
            save_keys: Rc::default(),
            viewer_events: HashMap::new(),
            logged_active: None,
            switched_to: None,
            switches: 0,
            followed: None,
            mru: Mru::default(),
            owner: None,
            python_environment: None,
            conversions: HashMap::new(),
            svg_zooms: HashMap::new(),
            text_reads: HashMap::new(),
            start_page: None,
            #[cfg(test)]
            actions: gpui::ScrollHandle::new(),
            #[cfg(test)]
            drawn_actions: Vec::new(),
            #[cfg(test)]
            drawn_crumbs: Vec::new(),
            #[cfg(test)]
            crumb_colors: Vec::new(),
            #[cfg(test)]
            crumb_icon_colors: Vec::new(),
            #[cfg(test)]
            last_tooltip: Rc::default(),
        }
    }

    /// Shows `page` in the pane's empty state, the Start page, tracking the
    /// pane's focus, or with `None` the plain "No open files" again.
    pub(crate) fn set_start_page(
        &mut self,
        page: Option<Entity<StartPageView>>,
        cx: &mut Context<Self>,
    ) {
        if self.start_page == page {
            return;
        }
        if let Some(page) = &page {
            let focus = self.state.focus().clone();
            page.update(cx, |page, cx| page.set_focus(focus, cx));
        }
        self.start_page = page;
        cx.notify();
    }

    /// The Start page, if the pane shows it: it has it, no tab, nothing
    /// being read into it and no read error.
    pub(crate) fn shown_start_page(&self) -> Option<&Entity<StartPageView>> {
        let empty = self.state.items().is_empty() && self.opening.is_none();
        self.start_page
            .as_ref()
            .filter(|_| empty && self.error.is_none())
    }

    /// Makes the pane `owner`'s, a workbench's: see [`Pane::owner`].
    pub(crate) fn owned_by(&mut self, owner: EntityId) {
        self.owner = Some(owner);
    }

    /// A pane like this one, empty, opening editors as it does.
    pub(crate) fn new_peer(&self, cx: &mut Context<Self>) -> Self {
        let mut pane = Self::new(self.theme.clone(), self.settings.clone(), cx);
        pane.state.set_peers(self.state.peers().clone());
        pane.closed = self.closed.clone();
        pane.owner = self.owner;
        pane.python_environment = self.python_environment.clone();
        pane
    }

    /// `lsp.python_environment` as the window's settings last said it, if
    /// they've reloaded since the pane was made: see `notebook.rs`.
    pub(crate) fn python_environment(&self) -> Option<Option<&str>> {
        (self.python_environment.as_ref()).map(Option::as_deref)
    }

    /// Recolours the pane's editors, and those it opens later, with the
    /// active palette.
    fn follow_palette(&mut self, cx: &mut Context<Self>) {
        let palette = fe_gpui::editor_palette(cx);
        self.theme.set_colors(&palette);
        for editor in self.tabs.iter().filter_map(Tab::editor) {
            editor.update(cx, |editor, cx| editor.set_colors(&palette, cx));
        }
        cx.notify();
    }

    pub(crate) fn toolbar(&self) -> &Toolbar {
        &self.toolbar
    }

    /// Changes the toolbar's state: see [`crate::pane_toolbar`].
    pub(crate) fn update_toolbar(
        &mut self,
        update: impl FnOnce(&mut Toolbar),
        cx: &mut Context<Self>,
    ) {
        update(&mut self.toolbar);
        cx.notify();
    }

    /// Where the last frame laid the pane out; zero-sized before that.
    pub fn bounds(&self) -> Bounds<Pixels> {
        self.state.bounds()
    }

    /// Whether the pane is reading `path` to show it.
    pub(crate) fn is_opening(&self, path: &Path) -> bool {
        self.opening.as_deref() == Some(path)
    }

    /// Drops every read in flight, so none lands: for a pane that has left
    /// the workbench, which a late read would otherwise activate and focus.
    pub(crate) fn abandon_reads(&mut self, cx: &mut Context<Self>) {
        self.reads.clear();
        self.text_reads.clear();
        self.opening = None;
        self.reveal = None;
        cx.notify();
    }

    /// Every file the pane is reading to show, or waiting for the host to
    /// read: each lands in a tab, older reads too.
    pub(crate) fn reading(&self) -> impl Iterator<Item = &Path> {
        (self.reads.keys().map(PathBuf::as_path)).chain(self.opening.as_deref())
    }

    /// Where the caret will be once the file being read lands: at the
    /// revealed offset, else the start of a file opened plainly. `None` if
    /// no file is being read, or the reveal is by row and column, which
    /// can't be an offset before the text exists.
    pub(crate) fn pending_place(&self) -> Option<Place> {
        let path = self.opening.as_ref()?;
        let offset = match self.reveal.as_ref().filter(|(at, _)| at == path) {
            None => 0,
            Some((_, placed)) if placed.reveal.row == 0 => placed.reveal.columns.end,
            Some(_) => return None,
        };
        Some(Place {
            path: path.clone(),
            offset,
        })
    }

    /// Whether the pane is reading a file whose caret place isn't known yet:
    /// the reveal is by row and column, which can't be an offset before the
    /// text exists.
    pub(crate) fn place_pending(&self) -> bool {
        self.opening.is_some() && self.pending_place().is_none()
    }

    /// The theme editors open with.
    pub fn theme(&self) -> &EditorTheme {
        &self.theme
    }

    pub fn tabs(&self) -> &[Tab] {
        &self.tabs
    }

    /// The active tab's index; `None` with no tabs.
    pub fn active(&self) -> Option<usize> {
        self.state.active()
    }

    /// The tabs in order of use, the active one first: see
    /// [`crate::tab_switcher`].
    pub(crate) fn tabs_by_recency(&self) -> Vec<TabId> {
        let open: Vec<TabId> = self.state.items().iter().map(|item| item.id()).collect();
        let active = self.state.active_item().map(|item| item.id());
        self.mru.order(&open, active)
    }

    /// The active tab, whatever shows in its place. By its item, which
    /// kiln-shell has changed before [`PaneView::items_changed`] brings the
    /// tabs in step.
    pub(crate) fn active_tab(&self) -> Option<&Tab> {
        let id = self.state.active_item()?.id();
        self.tabs.iter().find(|tab| tab.id() == id)
    }

    /// The Markdown preview or CSV table shown in the active tab's place,
    /// unless a file being opened or a read error shows.
    pub(crate) fn shown_preview(&self) -> Option<&InPlaceView> {
        self.active_item()?;
        self.active_tab()?.in_place()
    }

    /// Whether the active tab is a Markdown, csv or tsv editor's showing
    /// its text, or its preview or table in the text's place; `None` for
    /// any other tab, or while a file being opened or a read error shows.
    fn shown(&self, cx: &App) -> Option<Shown> {
        self.active_item()?;
        let tab = self.active_tab()?;
        if let Some(view) = &tab.in_place {
            return Some(Shown::Rendered(view.kind()));
        }
        let editor = tab.editor()?.read(cx);
        if is_markdown(editor) {
            return Some(Shown::Source(InPlaceKind::Markdown));
        }
        Kind::of(editor).map(|_| Shown::Source(InPlaceKind::Table))
    }

    /// Shows `view` in the place of tab `ix`'s editor, focused if the tab
    /// is active; with `None`, the editor again, focused if the tab is.
    pub(crate) fn show_in_place(
        &mut self,
        ix: usize,
        view: Option<InPlaceView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.tabs.get_mut(ix) else {
            return;
        };
        let Some(editor) = tab.editor().cloned() else {
            return;
        };
        tab.in_place = view.clone();
        in_place::set_in_place(&editor, view.clone(), cx);
        if self.state.active() == Some(ix) {
            let focus = match &view {
                Some(view) => view.focus_handle(cx),
                None => editor.focus_handle(cx),
            };
            window.focus(&focus, cx);
        }
        cx.notify();
    }

    /// Shows each new csv or tsv tab's table in its editor's place, focused
    /// if the editor is, as `editor.open_csv_as_table` says. An untitled
    /// editor and a file over [`MAX_BYTES`] stay text. A tab whose language
    /// is still loading waits for it, but a csv or tsv file's is loaded at
    /// once, so its table shows from its first frame: for an editor
    /// restored, made without [`Pane::new_editor`]'s preload.
    fn open_tables(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(workbench) = window.root::<Workbench>().flatten() else {
            return;
        };
        for tab in &mut self.tabs {
            let Some(editor) = tab.editor().cloned() else {
                continue;
            };
            // Once: a csv file may be associated with tsv, or the reverse,
            // so both load. Still loading after, its language is another,
            // which it waits for.
            if self.settings.open_csv_as_table
                && editor.read(cx).is_loading_language()
                && !is_marked(&editor, Mark::Settled, cx)
                && mark(&editor, Mark::Hurried, cx)
                && (editor.read(cx).model().path())
                    .and_then(fe_syntax::language_name_for_path)
                    .is_some_and(|name| matches!(name, "csv" | "tsv"))
            {
                fe_syntax::language_by_name("csv");
                fe_syntax::language_by_name("tsv");
                editor.update(cx, |editor, cx| editor.resolve_language(cx));
            }
            if editor.read(cx).is_loading_language() || !settle(&editor, cx) {
                continue;
            }
            let view = editor.read(cx);
            if !self.settings.open_csv_as_table
                || tab.in_place.is_some()
                || view.model().path().is_none()
                || view.model().text().len() > MAX_BYTES
            {
                continue;
            }
            let Some(kind) = Kind::of(view) else {
                continue;
            };
            let focused = editor.focus_handle(cx).is_focused(window);
            let table = InPlaceView::Table(new_table(&editor, kind, true, &workbench, window, cx));
            if focused {
                window.focus(&table.focus_handle(cx), cx);
            }
            in_place::set_in_place(&editor, Some(table.clone()), cx);
            tab.in_place = Some(table);
            cx.notify();
        }
    }

    /// The active tab's editor, unless a file being opened or a read error
    /// shows in its place.
    pub fn active_editor(&self) -> Option<&Entity<EditorView>> {
        if self.opening.is_some() || self.error.is_some() {
            return None;
        }
        self.state.active_item()?.downcast_ref::<EditorView>()
    }

    /// The active tab's item, its editor or viewer, unless a file being
    /// opened or a read error shows in its place: what the status bar
    /// follows.
    pub fn active_item(&self) -> Option<&dyn ItemHandle> {
        if self.opening.is_some() || self.error.is_some() {
            return None;
        }
        self.state.active_item()
    }

    /// What gets focus when focus leaves a hidden panel: the active editor
    /// or viewer, or the preview shown in its place, or else the pane.
    pub(crate) fn focus_target(&self, cx: &App) -> FocusHandle {
        match self.shown_item() {
            Some(item) => item.item_focus_handle(cx),
            None => self.state.focus().clone(),
        }
    }

    /// The window title: the active tab's file name, marked if it has
    /// unsaved changes.
    pub fn title(&self, cx: &App) -> String {
        if let Some(path) = &self.opening {
            return tr!("workbench-pane-title-loading", name = file_name(Some(path))).into();
        }
        match self.state.active_item() {
            Some(item) => item.window_title(cx).into(),
            None => fe_config::APP_NAME.into(),
        }
    }

    /// Opens `model` in a new tab and shows it, without focusing it.
    pub fn add(&mut self, model: EditorModel, cx: &mut Context<Self>) {
        let editor = self.new_editor(model, cx);
        self.add_item(Box::new(editor), cx);
    }

    /// Opens a viewer of `view`, a file too large to edit, in a new tab and
    /// shows it, without focusing it.
    pub(crate) fn add_viewer(
        &mut self,
        view: Arc<FileView>,
        index: Arc<LineIndex>,
        cx: &mut Context<Self>,
    ) {
        let viewer = self.new_viewer(view, index, cx);
        self.add_item(Box::new(viewer), cx);
    }

    /// Opens a hex viewer of `view`, a binary file, in a new tab and shows
    /// it, without focusing it.
    pub(crate) fn add_hex_viewer(&mut self, view: Arc<FileView>, cx: &mut Context<Self>) {
        let viewer = self.new_hex_viewer(view, cx);
        self.add_item(Box::new(viewer), cx);
    }

    /// Opens a viewer of the image file `path` in a new tab and shows it,
    /// without focusing it.
    pub(crate) fn add_image_viewer(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let viewer = self.new_image_viewer(path, cx);
        self.add_item(Box::new(viewer), cx);
    }

    /// Opens a notice that `path` is a PDF in a new tab and shows it,
    /// without focusing it.
    pub(crate) fn add_pdf_notice(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let notice = self.new_pdf_notice(path, cx);
        self.add_item(Box::new(notice), cx);
    }

    /// Opens `item`, an editor or a viewer, in a new tab and shows it,
    /// without focusing it.
    pub(crate) fn add_item(&mut self, item: Box<dyn ItemHandle>, cx: &mut Context<Self>) {
        let ix = self.state.push(item, cx);
        self.state.set_active(ix);
        self.error = None;
        self.sync_tabs(cx);
        self.note_activation(ix, cx);
        self.note_shown(cx);
        cx.notify();
    }

    /// Notes for the vim buffer registry that the tab at `ix` was shown by
    /// a way that doesn't run [`PaneView::activated`].
    fn note_activation(&mut self, ix: usize, cx: &mut App) {
        self.note_switch();
        if let Some(item) = self.state.items().get(ix) {
            self.logged_active = Some(item.id());
            self.mru.activated(item.id());
            vim_log::record(
                &self.this,
                self.owner,
                vim_log::Kind::Activated,
                &**item,
                cx,
            );
        }
    }

    /// Counts the active item becoming another, or none: called after
    /// anything that may change it.
    fn note_switch(&mut self) {
        let active = self.state.active_item().map(|item| item.id());
        if active != self.switched_to {
            self.switched_to = active;
            self.switches += 1;
        }
    }

    /// Whether, since this was last asked, the active item became another
    /// or the window's active pane did, `pane_changes` being the
    /// workspace's count of those: true even if both are back as they
    /// were. False the first time.
    pub(crate) fn follow_switches(&mut self, pane_changes: u64) -> bool {
        let now = (self.switches, pane_changes);
        self.followed.replace(now).is_some_and(|then| then != now)
    }

    /// A tab per item, reusing the tab of an item still open. Each editor,
    /// however it came (opened, split or restored), shows the minimap as
    /// the settings say.
    fn sync_tabs(&mut self, cx: &mut App) {
        let old = std::mem::take(&mut self.tabs);
        let mut added = Vec::new();
        self.tabs = (self.state.items().iter())
            .map(|item| {
                let id = item.id();
                old.iter()
                    .find(|tab| tab.id() == id)
                    .cloned()
                    .unwrap_or_else(|| {
                        added.push(item.boxed_clone());
                        Tab::of(&**item, cx)
                    })
            })
            .collect();
        for item in &added {
            vim_log::record(&self.this, self.owner, vim_log::Kind::Added, &**item, cx);
        }
        for tab in old
            .iter()
            .filter(|tab| !self.tabs.iter().any(|t| t.id() == tab.id()))
        {
            vim_log::record(
                &self.this,
                self.owner,
                vim_log::Kind::Removed,
                tab.item(),
                cx,
            );
        }
        let minimap = fe_gpui::minimap_options(&self.settings);
        for editor in self.tabs.iter().filter_map(Tab::editor) {
            configs::read(editor, cx);
            editor.update(cx, |editor, cx| editor.set_minimap(minimap, cx));
        }
        // A diff view's working side is an editor of its file too, as
        // `Workbench::file_editors` has it.
        for tab in &self.tabs {
            let Some(diff) = tab.item().downcast_ref::<fe_gpui::DiffView>() else {
                continue;
            };
            let right = diff.read(cx).right().clone();
            let view = right.read(cx);
            if view.model().path().is_some() && !view.is_read_only() {
                configs::read(&right, cx);
            }
        }
        let open: Vec<TabId> = self.tabs.iter().map(Tab::id).collect();
        self.mru.retain_open(&open);
        self.viewer_events.retain(|id, _| open.contains(id));
        if !self.replacing {
            for tab in old.iter().filter(|tab| !open.contains(&tab.id())) {
                self.note_closed(tab, cx);
            }
        }
        // A converting viewer that left the pane isn't converted by it.
        for tab in old.iter().filter(|tab| !open.contains(&tab.id())) {
            if let (Some(_), Some(viewer)) = (self.conversions.remove(&tab.id()), tab.viewer()) {
                viewer.update(cx, |viewer, cx| viewer.set_converting(false, cx));
            }
        }
        for tab in &self.tabs {
            if self.viewer_events.contains_key(&tab.id()) {
                continue;
            }
            let subscription = match (tab.viewer(), tab.hex_viewer()) {
                (Some(viewer), _) => self.hear_edit_requests(viewer, cx),
                (_, Some(viewer)) => hear_refused_copies(viewer, cx),
                (None, None) => continue,
            };
            self.viewer_events.insert(tab.id(), subscription);
        }
    }

    /// Pushes `tab`, gone from the pane, to [`Pane::closed_editors`] as it
    /// is now, if it's a file's editor, once the effect cycle is over: a tab
    /// moved to another pane is in it by then, and isn't pushed. A copy of
    /// it, another editor of its file, doesn't stop it.
    fn note_closed(&self, tab: &Tab, cx: &mut App) {
        let Some(closed) =
            (tab.editor()).and_then(|editor| ClosedEditor::of(editor, self.this.clone(), cx))
        else {
            return;
        };
        let (id, stack) = (tab.id(), self.closed.clone());
        // The group as it is then: a pane split off for a move joins it
        // after the tab has left this one.
        let (peers, this) = (self.state.peers().clone(), self.this.clone());
        cx.defer(move |cx| {
            let peers = peers.borrow();
            let panes = peers.iter().chain([&this]).filter_map(WeakEntity::upgrade);
            let moved = (panes.into_iter()).any(|pane| pane.read(cx).state.position(id).is_some());
            if !moved {
                stack.borrow_mut().push(closed);
            }
        });
    }

    /// The window's closed file editors, newest on top, which Reopen
    /// Closed Editor takes from: see [`crate::closed_editors`].
    pub(crate) fn closed_editors(&self) -> &SharedClosedEditors {
        &self.closed
    }

    /// [`PaneView::add_preview`], whose preview tab it replaces isn't
    /// closed for [`Pane::closed_editors`].
    pub(crate) fn replace_preview(&mut self, item: Box<dyn ItemHandle>, cx: &mut App) -> usize {
        self.replacing = true;
        let ix = self.add_preview(item, cx);
        self.replacing = false;
        ix
    }

    /// Hears `viewer` ask to be edited, and handles it in the window the
    /// pane was last drawn in.
    fn hear_edit_requests(&self, viewer: &Entity<FileViewer>, cx: &mut App) -> Subscription {
        let pane = self.this.clone();
        cx.subscribe(viewer, move |viewer, event: &FileViewerEvent, cx| {
            if *event != FileViewerEvent::EditRequested {
                return;
            }
            let Some(pane) = pane.upgrade() else {
                return;
            };
            let Some(window) = pane.read(cx).window else {
                return;
            };
            cx.spawn(async move |cx| {
                cx.update_window(window, |_, window, cx| {
                    pane.update(cx, |pane, cx| pane.edit_requested(&viewer, window, cx))
                })
                .ok();
            })
            .detach();
        })
    }

    /// Converts the viewer tab `viewer` to an editor of its file, after
    /// asking if the file is over [`edit_warning`].
    fn edit_requested(
        &mut self,
        viewer: &Entity<FileViewer>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if viewer.read(cx).is_converting() || self.viewer_position(viewer).is_none() {
            return;
        }
        let view = viewer.read(cx).view().clone();
        if view.len() <= edit_warning(view.path()) {
            self.convert(viewer.clone(), window, cx);
            return;
        }
        viewer.update(cx, |viewer, cx| viewer.set_converting(true, cx));
        let name = file_name(Some(view.path()));
        let question = tr!("workbench-pane-edit-question", name = name);
        let detail = tr!("workbench-pane-edit-detail", size = size_text(view.len()));
        let (edit, cancel) = (tr!("workbench-pane-edit"), tr!("workbench-pane-cancel"));
        let answer = window.prompt(
            PromptLevel::Warning,
            &question,
            Some(&detail),
            &[edit.as_ref(), cancel.as_ref()],
            cx,
        );
        let viewer = viewer.clone();
        cx.spawn_in(window, async move |pane, cx| {
            let confirmed = answer.await.ok() == Some(0);
            pane.update_in(cx, |pane, window, cx| {
                viewer.update(cx, |viewer, cx| viewer.set_converting(false, cx));
                if confirmed {
                    pane.convert(viewer, window, cx);
                }
            })
            .ok();
        })
        .detach();
    }

    fn viewer_position(&self, viewer: &Entity<FileViewer>) -> Option<usize> {
        let id = viewer.entity_id();
        (self.tabs.iter()).position(|tab| tab.viewer().is_some_and(|v| v.entity_id() == id))
    }

    /// Reads `viewer`'s file on the background executor, unless it has
    /// changed on disk, and then replaces the tab with an editor.
    fn convert(&mut self, viewer: Entity<FileViewer>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ix) = self.viewer_position(&viewer) else {
            return;
        };
        let view = viewer.read(cx).view().clone();
        if view.check() == Freshness::Changed {
            viewer.update(cx, |viewer, cx| viewer.refuse_changed(cx));
            return;
        }
        let name = file_name(Some(view.path()));
        viewer.update(cx, |viewer, cx| {
            viewer.set_converting(true, cx);
            viewer.set_banner(tr!("workbench-pane-loading-for-editing", name = name), cx);
        });
        let read = cx.background_spawn({
            let path = view.path().to_owned();
            async move { loader::read(path) }
        });
        let task = cx.spawn_in(window, async move |pane, cx| {
            let result = read.await;
            pane.update_in(cx, |pane, window, cx| {
                pane.converted(viewer, view, result, window, cx)
            })
            .ok();
        });
        self.conversions.insert(self.tabs[ix].id(), task);
    }

    /// Replaces the tab of `viewer`, at the same index, with an editor on
    /// `result`, unless the file changed since the viewer opened it or
    /// couldn't be read: the viewer stays and its banner says why.
    fn converted(
        &mut self,
        viewer: Entity<FileViewer>,
        view: Arc<FileView>,
        result: io::Result<Option<fe_buffer::Buffer>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(ix) = self.viewer_position(&viewer) else {
            return;
        };
        self.conversions.remove(&self.tabs[ix].id());
        // The viewer was reloaded meanwhile: it shows another view of the
        // file now, which this read isn't of.
        if !Arc::ptr_eq(viewer.read(cx).view(), &view) {
            viewer.update(cx, |viewer, cx| viewer.set_converting(false, cx));
            return;
        }
        let buffer = match result {
            Ok(Some(buffer)) if view.check() == Freshness::Unchanged => buffer,
            Ok(_) => {
                viewer.update(cx, |viewer, cx| viewer.refuse_changed(cx));
                return;
            }
            Err(error) => {
                let name = file_name(Some(view.path()));
                viewer.update(cx, |viewer, cx| {
                    viewer.set_converting(false, cx);
                    let banner = tr!(
                        "workbench-pane-cannot-read",
                        name = name,
                        error = error.to_string()
                    );
                    viewer.set_banner(banner, cx);
                });
                return;
            }
        };
        let head = viewer.read(cx).model().head();
        // The file's buffer another editor, a diff or the lanes hold, if
        // one does, as any other opening takes it.
        let path = view.path().to_owned();
        let model = self
            .peer_model(&path, window, cx)
            .unwrap_or_else(|| EditorModel::new(buffer, Some(path)));
        let editor = self.new_editor(model, cx);
        editor.update(cx, |editor, cx| {
            let text = editor.model().text();
            let at = text.clip_offset(head.min(text.len()), Bias::Left);
            editor.select_and_reveal(at..at, cx);
        });
        self.replace_in_place(ix, Box::new(editor), window, cx);
    }

    /// Replaces tab `ix` with `item`, at the same index. The item goes in
    /// before the tab, which then goes. The active index is put back before
    /// the removal so that `take_item` activates no tab: a newer open
    /// pending, and the window's focus, stay as they are.
    fn replace_in_place(
        &mut self,
        ix: usize,
        item: Box<dyn ItemHandle>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let was_active = self.state.active() == Some(ix);
        let had_focus = self.tabs[ix]
            .item()
            .item_focus_handle(cx)
            .contains_focused(window, cx);
        let focus = item.item_focus_handle(cx);
        // Where the old tab is, pinned or not, the old one taken by its ID.
        let old = self.tabs[ix].id();
        if self.state.insert_replacing(ix, item, cx).is_none() {
            return;
        }
        if was_active {
            self.state.set_active(ix);
            self.note_activation(ix, cx);
        }
        if let Some(at) = self.state.position(old) {
            self.take_item(at, window, cx);
        }
        if was_active && had_focus {
            window.focus(&focus, cx);
        }
        cx.notify();
    }

    /// Opens the file `path` as text in an editor, whatever its format: an
    /// SVG viewer tab for it is replaced in place (its zoom kept for
    /// [`Pane::open_as_image`]), an editor tab open already is shown, and
    /// otherwise it opens in a new tab. The file is read on the background
    /// executor. For `image.open_as_text`; ordinary opens still go by
    /// [`loader::is_image`].
    pub fn open_as_text(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(ix) = self.position(&path)
            && self.tabs[ix].editor().is_some()
        {
            self.activate(ix, window, cx);
            return;
        }
        // A hex viewer's file too large to edit, as it opened or as it is
        // now, goes to the text viewer, unread, over the same view.
        if let Some(ix) = self.position(&path)
            && let Some(hex) = self.tabs[ix].hex_viewer()
            && (hex.read(cx).view().len() >= loader::large_bytes(&path) || loader::is_large(&path))
        {
            self.text_reads.remove(&path);
            let view = hex.read(cx).view().clone();
            let index = Arc::new(loader::index(view.clone()));
            let viewer = self.new_viewer(view, index, cx);
            self.replace_in_place(ix, Box::new(viewer), window, cx);
            return;
        }
        // The tab to replace, which the read must still find as it was.
        let origin = self.position(&path).map(|ix| self.tabs[ix].id());
        let navigations = self.navigations;
        let read = cx.background_spawn({
            let path = path.clone();
            async move { loader::read(path) }
        });
        let task = cx.spawn_in(window, {
            let path = path.clone();
            async move |pane, cx| {
                let result = read.await;
                pane.update_in(cx, |pane, window, cx| {
                    pane.text_landed(path, origin, navigations, result, window, cx)
                })
                .ok();
            }
        });
        // A request already running for the file is dropped.
        self.text_reads.insert(path, task);
        cx.notify();
    }

    /// Whether a read for [`Pane::open_as_text`] of `path` is running. Not
    /// once it landed, failed, or was dropped for another or for
    /// [`Pane::open_as_image`]; the pane notifies at each.
    pub(crate) fn is_reading_text(&self, path: &Path) -> bool {
        self.text_reads.contains_key(path)
    }

    /// The read for `open_as_text` landed. It does nothing if the tab it was
    /// for has gone or moved to another pane meanwhile, or if the file has
    /// been opened as text since: the user has moved on. A new tab is shown
    /// only if the user navigated no tabs since `navigations`, else it opens
    /// in the background. The pane notifies, whatever the outcome.
    fn text_landed(
        &mut self,
        path: PathBuf,
        origin: Option<TabId>,
        navigations: u64,
        result: io::Result<Option<fe_buffer::Buffer>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.text_reads.remove(&path);
        cx.notify();
        let position = self.position(&path);
        let ix = match (origin, position) {
            (Some(origin), Some(ix)) if self.tabs[ix].id() == origin => Some(ix),
            (Some(_), _) => return,
            (None, Some(ix)) => {
                // Opened meanwhile.
                if self.tabs[ix].editor().is_some() {
                    self.activate(ix, window, cx);
                }
                return;
            }
            (None, None) => None,
        };
        if ix.is_some_and(|ix| self.tabs[ix].editor().is_some()) {
            return;
        }
        let buffer = match result {
            Ok(buffer) => buffer,
            Err(error) => {
                log::error!("cannot open {} as text: {error}", path.display());
                let name = path.file_name().unwrap_or(path.as_os_str());
                toast::show(
                    cx,
                    Toast::error(tr!(
                        "workbench-pane-cant-open",
                        name = name.to_string_lossy()
                    ))
                    .detail(error.to_string()),
                );
                return;
            }
        };
        let model = self
            .peer_model(&path, window, cx)
            .unwrap_or_else(|| EditorModel::new(loader::buffer_or_new(buffer), Some(path.clone())));
        let editor = self.new_editor(model, cx);
        match ix {
            Some(ix) => {
                if let Some(viewer) = self.tabs[ix].image_viewer() {
                    let zoom = viewer.read(cx).zoom();
                    self.svg_zooms.insert(path, zoom);
                }
                self.replace_in_place(ix, Box::new(editor), window, cx);
            }
            None if self.navigations != navigations => {
                // The user moved on: the file opens behind what they chose.
                let shown = self.state.active();
                let switches = (self.switched_to, self.switches);
                self.add_item(Box::new(editor), cx);
                if let Some(shown) = shown {
                    // Never seen, so not a tab the user has used.
                    if let Some(landed) = self.state.active_item() {
                        self.mru.forget(landed.id());
                    }
                    self.state.set_active(shown);
                    // Nor was it a switch: no frame or event had it.
                    (self.switched_to, self.switches) = switches;
                    // The editor shown is the one the user chose.
                    self.note_shown(cx);
                }
            }
            None => {
                self.add_item(Box::new(editor), cx);
                let ix = self.tabs.len() - 1;
                self.activate(ix, window, cx);
            }
        }
    }

    /// Replaces the editor tab of the SVG `path` with a viewer of it, at the
    /// zoom it had before [`Pane::open_as_text`]. An editor with unsaved
    /// changes stays, with a toast saying why.
    pub fn open_as_image(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ix) = self.position(path) else {
            return;
        };
        // A read for the way to the text is out of date now.
        if self.text_reads.remove(path).is_some() {
            cx.notify();
        }
        if self.tabs[ix].editor().is_none() {
            return;
        }
        if self.tabs[ix].item().is_dirty(cx) {
            toast::show(cx, Toast::error(tr!("workbench-pane-save-before-image")));
            return;
        }
        let zoom = self
            .svg_zooms
            .remove(path)
            .unwrap_or(fe_gpui::ImageZoom::Fit);
        let viewer = self.image_viewer_at(path.to_owned(), zoom, cx);
        self.replace_in_place(ix, Box::new(viewer), window, cx);
    }

    /// Replaces the active tab of `path`, an editor, a large file's viewer
    /// an image viewer or a PDF notice, with a hex viewer of the file, in place. An
    /// editor with unsaved changes stays, with a toast saying why. For
    /// `hex.open_as_hex`; ordinary opens go by [`loader::is_binary`].
    pub fn open_as_hex(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ix) = self.position(path) else {
            return;
        };
        // A read for the way to the text is out of date now.
        if self.text_reads.remove(path).is_some() {
            cx.notify();
        }
        let tab = &self.tabs[ix];
        if tab.editor().is_none()
            && tab.viewer().is_none()
            && tab.image_viewer().is_none()
            && tab.pdf_notice().is_none()
        {
            return;
        }
        if tab.item().is_dirty(cx) {
            toast::show(cx, Toast::error(tr!("workbench-pane-save-before-hex")));
            return;
        }
        // Opening reads nothing: the viewer reads the rows it shows.
        let view = match FileView::open(path) {
            Ok(view) => Arc::new(view),
            Err(error) => {
                let name = path.file_name().unwrap_or(path.as_os_str());
                toast::show(
                    cx,
                    Toast::error(tr!(
                        "workbench-pane-cant-open",
                        name = name.to_string_lossy()
                    ))
                    .detail(error.to_string()),
                );
                return;
            }
        };
        let viewer = self.new_hex_viewer(view, cx);
        self.replace_in_place(ix, Box::new(viewer), window, cx);
    }

    /// Shows the tab for `path` if it's open; otherwise reads the file in the
    /// background and opens it in a new tab, focused, once read. Meanwhile
    /// the pane is focused, as the editor it showed is hidden.
    pub fn open(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self.open_at(path, None, window, cx);
    }

    /// [`Pane::open`], the tab of a file not open yet placed before the tab
    /// now at `after` once it lands, however many reads are in flight, and
    /// shown and focused.
    pub(crate) fn open_after(
        &mut self,
        path: PathBuf,
        after: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.position(&path).is_some() {
            return self.open(path, window, cx);
        }
        let before = self.tabs.len();
        self.open(path.clone(), window, cx);
        match self.position(&path) {
            // Opened at once, over the text another pane holds.
            Some(ix) if ix == before => self.reorder_item(ix, Some(after), window, cx),
            Some(_) => {}
            None => {
                self.place_after.insert(path, after);
            }
        }
    }

    /// [`Pane::open`] for a look: a new tab is the pane's preview, in
    /// italics, in the place of the preview there is, which closes
    /// ([`PaneView::add_preview`]). A tab open already just shows. Once
    /// read, it opens only if it's still the file opened last, or the pane
    /// shows nothing else: an open since, or a tab shown, supersedes it.
    pub fn open_preview(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self.open_tab(path, None, true, window, cx);
    }

    /// [`Pane::open_preview`], then reveals `reveal` as [`Pane::open_at`]
    /// does, the tab kept a preview.
    pub(crate) fn open_preview_at(
        &mut self,
        path: PathBuf,
        reveal: Option<Reveal>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_tab(
            path,
            Placed::new(reveal, Placement::Minimal),
            true,
            window,
            cx,
        );
    }

    /// [`Pane::open`], then selects `reveal` in the file's editor, or puts a
    /// viewer's caret at its start: at once if it's open, else once it's
    /// read, if it's still the file opened last. A file of
    /// [`loader::LARGE_FILE_BYTES`] or more opens in a [`FileViewer`]. A
    /// preview tab of the file is kept, as an ordinary tab, as is a preview
    /// read of it still running.
    pub(crate) fn open_at(
        &mut self,
        path: PathBuf,
        reveal: Option<Reveal>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_tab(
            path,
            Placed::new(reveal, Placement::Minimal),
            false,
            window,
            cx,
        );
    }

    /// [`Pane::open_at`] for a navigation jump (go to definition, a
    /// reference): the editor puts `reveal` near the top unless it shows
    /// already ([`Placement::NearTop`]).
    pub(crate) fn open_at_near_top(
        &mut self,
        path: PathBuf,
        reveal: Reveal,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let placed = Placed::new(Some(reveal), Placement::NearTop);
        self.open_tab(path, placed, false, window, cx);
    }

    /// [`Pane::open_at`] for a panel that keeps focus: a file still to be
    /// read doesn't take it once it lands, unless the user has navigated.
    ///
    /// Focus goes back only if `focus` still has it when the file lands:
    /// otherwise the focus the user moved stays where it is.
    #[cfg(test)]
    pub(crate) fn open_at_keeping_focus(
        &mut self,
        path: PathBuf,
        reveal: Option<Reveal>,
        focus: FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let placement = Placement::Minimal;
        self.open_at_keeping_focus_while(path, reveal, placement, focus, |_| true, window, cx);
    }

    /// [`Pane::open_at_keeping_focus`], also only while `current` says the
    /// panel's request is still the one asked last, with `reveal` placed as
    /// `placement` says.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn open_at_keeping_focus_while(
        &mut self,
        path: PathBuf,
        reveal: Option<Reveal>,
        placement: Placement,
        focus: FocusHandle,
        current: impl Fn(&App) -> bool + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let placed = Placed::new(reveal, placement);
        self.open_tab(path.clone(), placed, false, window, cx);
        if self.opening.as_ref() == Some(&path) {
            self.keep_focus = Some(KeepFocus {
                handle: focus,
                current: Box::new(current),
            });
        }
    }

    /// [`Pane::open_at`] `closed`'s file, revealing its primary selection,
    /// and gives its editor back all its selections and its scroll once
    /// it's in the pane, shown or not: at once if it's open, else once its
    /// read lands, after any wait behind a Save As of it. A read that fails
    /// or is dropped drops them too.
    pub(crate) fn reopen(
        &mut self,
        closed: ClosedEditor,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let reveal = (closed.view.primary()).map(|primary| Reveal::bytes(primary.range.clone()));
        self.restores.insert(closed.path.clone(), closed.view);
        self.open_at(closed.path, reveal, window, cx);
    }

    /// Gives tab `ix`'s editor the selections and scroll its reopen saved
    /// ([`Pane::reopen`]), once.
    fn restore_view(&mut self, ix: usize, cx: &mut App) {
        let tab = &self.tabs[ix];
        let Some(view) = (tab.path.as_ref()).and_then(|path| self.restores.remove(path)) else {
            return;
        };
        if let Some(editor) = tab.editor() {
            view.apply(editor, cx);
        }
    }

    fn open_tab(
        &mut self,
        path: PathBuf,
        reveal: Option<Placed>,
        preview: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_serial += 1;
        self.land_open(path, reveal, preview, window, cx);
    }

    /// What [`Pane::open_tab`] does under the serial it takes: also how an
    /// open that waited for a Save As goes on, as the same open still.
    fn land_open(
        &mut self,
        path: PathBuf,
        reveal: Option<Placed>,
        preview: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.keep_focus = None;
        self.reveal = None;
        // Where the tab goes, if it's placed ([`Pane::open_after`]): kept
        // below by an open that waits, and dropped by any other.
        let place = self.place_after.remove(&path);
        // An open to stay still pending is for good.
        let preview = preview && self.intents.get(&path) != Some(&Intent::Keep);
        if crate::open::any_reserved() {
            let identity = crate::open::file_identity(&path);
            if let Some((_, over)) = crate::open::reserved(&path, identity.as_deref()) {
                self.note_intent(&path, preview);
                self.place_after
                    .extend(place.map(|after| (path.clone(), after)));
                return self.open_once_saved(path, reveal, over, window, cx);
            }
        }
        if let Some(ix) = self.position(&path) {
            self.activate(ix, window, cx);
            if !preview {
                self.pin_item(ix, cx);
            }
            if let Some(reveal) = reveal {
                self.apply(&reveal, ix, window, cx);
            }
            self.restore_view(ix, cx);
            // Activating the active tab says nothing: an open that landed
            // on it, such as one waiting behind a Save As, is told still.
            cx.notify();
            return;
        }
        // An image opens in its viewer, though another pane has the file open as
        // text (`Pane::open_as_text`): that buffer is shared only by it.
        let peer = self
            .peer_model(&path, window, cx)
            .filter(|_| !loader::is_image(&path));
        if let Some(model) = peer {
            let ix = if preview {
                let editor = self.new_editor(model, cx);
                let ix = self.replace_preview(Box::new(editor), cx);
                self.error = None;
                ix
            } else {
                self.add(model, cx);
                self.tabs.len() - 1
            };
            self.open_tables(window, cx);
            let ix = match place {
                Some(after) if !preview => {
                    self.reorder_item(ix, Some(after), window, cx);
                    self.position(&path).unwrap_or(ix)
                }
                _ => ix,
            };
            self.activate(ix, window, cx);
            if let Some(reveal) = reveal {
                self.apply(&reveal, ix, window, cx);
            }
            self.restore_view(ix, cx);
            return;
        }
        self.reveal = reveal.map(|reveal| (path.clone(), reveal));
        self.opening = Some(path.clone());
        self.error = None;
        self.note_shown(cx);
        window.focus(self.state.focus(), cx);
        cx.notify();
        self.note_intent(&path, preview);
        self.place_after
            .extend(place.map(|after| (path.clone(), after)));
        if self.reads.contains_key(&path) {
            return;
        }
        let read = cx.background_spawn({
            let path = path.clone();
            async move { loader::open(path) }
        });
        let task = cx.spawn_in(window, {
            let path = path.clone();
            async move |pane, cx| {
                let result = read.await;
                pane.update_in(cx, |pane, window, cx| {
                    pane.file_read(path, result, window, cx)
                })
                .ok();
            }
        });
        self.reads.insert(path, task);
    }

    /// Notes why `path` is being opened, unless it's to stay already.
    fn note_intent(&mut self, path: &Path, preview: bool) {
        if preview {
            self.intents
                .entry(path.to_owned())
                .or_insert(Intent::Preview);
        } else {
            self.intents.insert(path.to_owned(), Intent::Keep);
        }
    }

    /// Shows `path` being opened until the Save As holding it is over
    /// (`over` closes), then opens it, if it's still the file opened last:
    /// in the tab saved there, if the save went through, and for a look or
    /// to stay as it was last opened.
    fn open_once_saved(
        &mut self,
        path: PathBuf,
        reveal: Option<Placed>,
        over: async_channel::Receiver<()>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.opening = Some(path.clone());
        self.error = None;
        self.note_shown(cx);
        window.focus(self.state.focus(), cx);
        cx.notify();
        let task = cx.spawn_in(window, {
            let path = path.clone();
            async move |pane, cx| {
                over.recv().await.ok();
                pane.update_in(cx, |pane, window, cx| {
                    pane.reads.remove(&path);
                    let intent = pane.intents.remove(&path);
                    let place = pane.place_after.remove(&path);
                    if pane.opening.as_ref() == Some(&path) {
                        pane.opening = None;
                        pane.place_after
                            .extend(place.map(|after| (path.clone(), after)));
                        let preview = intent == Some(Intent::Preview);
                        pane.land_open(path, reveal, preview, window, cx);
                    } else {
                        pane.restores.remove(&path);
                    }
                    // Whoever waits on the read is told it is over, even
                    // when another open or an activation has taken the
                    // pane's place since.
                    cx.notify();
                })
                .ok();
            }
        });
        self.reads.insert(path, task);
    }

    /// Shows `path` as being read, by the host, which hands the result to
    /// [`Pane::file_read`].
    pub fn opening(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.intents.insert(path.clone(), Intent::Keep);
        self.opening = Some(path);
        self.note_shown(cx);
        cx.notify();
    }

    /// Opens a finished read of `path` (`Ok(Opened::Text(None))` is a new
    /// file) in a new tab, unless it's open already: an editor, or for a
    /// large file a [`FileViewer`] under a read-only banner. If another
    /// pane has the file in an editor by now, the tab shares that pane's
    /// buffer instead. The tab is shown and focused if it's
    /// the file opened last, or if the pane shows nothing else (no tab,
    /// read or error); an error is shown in the tab's place, with the pane
    /// focused, only for the file opened last. So an older read never hides
    /// a newer one or its error, and never shows without focus. A read
    /// opened for a look ([`Pane::open_preview`]) that's neither is
    /// superseded, and dropped.
    pub fn file_read(
        &mut self,
        path: PathBuf,
        result: io::Result<Opened>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.landing = true;
        self.file_landed(path, result, window, cx);
        self.landing = false;
    }

    fn file_landed(
        &mut self,
        path: PathBuf,
        result: io::Result<Opened>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.reads.remove(&path);
        let intent = self.intents.remove(&path);
        let place_after = self.place_after.remove(&path);
        let preview = intent == Some(Intent::Preview);
        let last = self.opening.as_ref() == Some(&path);
        let keep = self.keep_focus.take_if(|_| last);
        let was_keeping = keep.is_some();
        // Judged before the landing tab takes focus: who has it, and so
        // who gets it back.
        let before = window.focused(cx);
        let keep =
            keep.filter(|keep| keep.handle.contains_focused(window, cx) && (keep.current)(cx));
        let kept_elsewhere = keep.is_none() && was_keeping;
        if last {
            self.opening = None;
        }
        let empty = self.active().is_none() && self.opening.is_none() && self.error.is_none();
        let reveal = self.reveal.take_if(|(at, _)| last && *at == path);
        match result {
            Ok(_) if preview && !(last || empty) && self.position(&path).is_none() => {
                self.restores.remove(&path);
            }
            Ok(opened) => {
                let open = self.position(&path);
                let ix = open.unwrap_or_else(|| {
                    let item: Box<dyn ItemHandle> = match opened {
                        Opened::Text(buffer) => {
                            let model = self.peer_model(&path, window, cx).unwrap_or_else(|| {
                                EditorModel::new(loader::buffer_or_new(buffer), Some(path))
                            });
                            Box::new(self.new_editor(model, cx))
                        }
                        Opened::Large { view, index } => Box::new(self.new_viewer(view, index, cx)),
                        Opened::Image => Box::new(self.new_image_viewer(path.clone(), cx)),
                        Opened::Pdf => Box::new(self.new_pdf_notice(path.clone(), cx)),
                        Opened::Binary { view } => Box::new(self.new_hex_viewer(view, cx)),
                    };
                    if preview {
                        return self.replace_preview(item, cx);
                    }
                    let at = place_after.unwrap_or(usize::MAX);
                    // Not shown: the active tab stays the same one.
                    let ix = self.state.insert(at, item, cx);
                    self.sync_tabs(cx);
                    ix
                });
                self.open_tables(window, cx);
                if intent == Some(Intent::Keep) {
                    self.pin_item(ix, cx);
                }
                if last || empty {
                    self.activate(ix, window, cx);
                    cx.emit(PaneEvent::Activated);
                }
                if let Some((_, reveal)) = reveal {
                    self.apply(&reveal, ix, window, cx);
                }
                self.restore_view(ix, cx);
            }
            Err(error) => {
                self.restores.remove(&path);
                log::error!("cannot open {}: {error}", path.display());
                let name = path.file_name().unwrap_or(path.as_os_str());
                toast::show(
                    cx,
                    Toast::error(tr!(
                        "workbench-pane-cant-open",
                        name = name.to_string_lossy()
                    ))
                    .detail(error.to_string()),
                );
                if last {
                    let message = text!(
                        "workbench-pane-cannot-open",
                        path = path.display().to_string(),
                        error = error.to_string()
                    );
                    self.error = Some((path.clone(), message));
                    window.focus(self.state.focus(), cx);
                    cx.emit(PaneEvent::Activated);
                }
            }
        }
        if let Some(keep) = keep {
            window.focus(&keep.handle, cx);
        } else if kept_elsewhere {
            // The panel lost focus or its request: the landing doesn't
            // take what the user moved.
            match before {
                Some(before) => window.focus(&before, cx),
                None => window.blur(cx),
            }
        }
        self.note_shown(cx);
        cx.notify();
    }

    /// Selects `placed`'s reveal in tab `ix`'s editor, placed as it says,
    /// for the open last made; in a viewer, puts the caret at its start.
    fn apply(&mut self, placed: &Placed, ix: usize, window: &mut Window, cx: &mut App) {
        let reveal = &placed.reveal;
        let tab = &self.tabs[ix];
        if tab.viewer().is_some() {
            // The viewer puts it at the place as its index reaches it:
            // clipping to the rows found so far would lose it.
            let state = fe_command::Value::from_iter([
                ("row", fe_command::Value::from(reveal.row)),
                ("column", fe_command::Value::from(reveal.columns.start)),
                ("within_row", fe_command::Value::from(reveal.within_row)),
            ]);
            tab.item().apply_state(&state, window, cx);
            return;
        }
        let Some(editor) = tab.editor().cloned() else {
            return;
        };
        // A place in the text shows the text.
        settle(&editor, cx);
        if let Some(view) = self.tabs[ix].in_place.take() {
            in_place::set_in_place(&editor, None, cx);
            if view.focus_handle(cx).contains_focused(window, cx) {
                window.focus(&editor.focus_handle(cx), cx);
            }
            cx.notify(self.this.entity_id());
        }
        reveal.select(placed.placement, &editor, cx);
        self.revealed = Some(Revealed {
            serial: self.open_serial,
            editor: editor.entity_id(),
            selection: editor.read(cx).model().primary_selection(),
            shown: self.shown_serial,
        });
    }

    /// The serial of the open last made: see [`Pane::revealed`].
    pub(crate) fn open_serial(&self) -> u64 {
        self.open_serial
    }

    /// How many times the user has navigated the tabs: a tab shown by
    /// click, cycling, an open or a reorder, or a tab closed. Not counted:
    /// a file's read landing ([`Pane::file_read`]).
    pub(crate) fn navigations(&self) -> u64 {
        self.navigations
    }

    /// What [`Revealed::shown`] is compared with.
    pub(crate) fn shown_serial(&self) -> u64 {
        self.shown_serial
    }

    /// Counts a change to the editor shown in the active tab's place, by
    /// identity: called after anything that may change it. An open find
    /// bar follows the change.
    fn note_shown(&mut self, cx: &mut App) {
        let shown = self.active_editor().map(Entity::entity_id);
        if shown != self.shown {
            self.shown = shown;
            self.shown_serial += 1;
            self.update_find(|find, editor, cx| find.follow(editor, cx), cx);
        }
    }

    /// The last reveal applied to an editor. It's for the open last made if
    /// its serial is [`Pane::open_serial`]: an open's reveal is applied at
    /// most once, right away or when its file is read, and never once
    /// another open supersedes it or a tab is shown in its read's place.
    pub(crate) fn revealed(&self) -> Option<&Revealed> {
        self.revealed.as_ref()
    }

    /// Shows tab `ix` and focuses its editor. A file still being read then
    /// opens in a tab without being shown.
    pub fn activate(&mut self, ix: usize, window: &mut Window, cx: &mut App) {
        self.activate_item(ix, window, cx);
    }

    /// Activates the tab at `ix`, as [`Pane::cycle`] does, so focus, preview
    /// and nav history behave the same; nothing if there's no such tab.
    pub fn activate_at(&mut self, ix: usize, window: &mut Window, cx: &mut App) {
        if ix < self.tabs().len() {
            self.activate_item(ix, window, cx);
        }
    }

    /// Pins the active tab: a preview tab is kept, as an ordinary tab that
    /// the next preview doesn't replace.
    pub fn keep_active(&mut self, cx: &mut App) {
        if let Some(ix) = self.active() {
            self.pin_item(ix, cx);
        }
    }

    /// Whether tab `ix` is pinned: kept at the strip's start, drawn at its
    /// icon's width, and left open by Close Other Tabs, Close Saved and
    /// Close All Editors ([`PaneState::pin`](kiln_shell::PaneState::pin)).
    pub fn is_pinned(&self, ix: usize) -> bool {
        self.state.is_pinned(ix)
    }

    /// Pins tab `ix`, moving it after the tabs pinned before it, as VS
    /// Code's Pin Tab does: a preview tab is kept. The active tab stays
    /// the same one.
    pub fn pin(&mut self, ix: usize, cx: &mut Context<Self>) {
        self.pin_tab(ix, cx);
        cx.notify();
    }

    /// Unpins tab `ix`, moving it to just after the pinned tabs.
    pub fn unpin(&mut self, ix: usize, cx: &mut Context<Self>) {
        self.unpin_tab(ix, cx);
        cx.notify();
    }

    /// Activates the next tab, or with `back` the previous one, wrapping. A
    /// sole tab activates itself, so it too replaces a file being read or a
    /// read error.
    pub fn cycle(&mut self, back: bool, window: &mut Window, cx: &mut App) {
        self.cycle_items(back, window, cx);
    }

    /// Closes the active tab and activates its right neighbour, or the left
    /// one if it was last. A tab with unsaved changes stays open (until
    /// there are save prompts), unless another tab, in this pane or
    /// another, shows its buffer: the changes live on there.
    pub fn close_active(&mut self, window: &mut Window, cx: &mut App) {
        // The intent counts now, not once the tab is gone: a discard prompt
        // may keep it open while a pending open lands.
        self.navigations += 1;
        self.close_active_item(window, cx);
    }

    /// The active tab's file, for Move to New Window, with an editor's
    /// caret as a 1-based line and column (in chars, as Go to Line counts
    /// them); a viewer's moves to its start. `None` for a tab that isn't a
    /// file (settings, a diff, an untitled buffer), or while a file being
    /// opened or a read error shows.
    pub(crate) fn movable_file(&self, cx: &App) -> Option<WindowFile> {
        let id = self.active_item()?.id();
        self.file_of(id, cx)
    }

    /// [`Pane::movable_file`] for the tab `id`.
    fn file_of(&self, id: TabId, cx: &App) -> Option<WindowFile> {
        let tab = self.tabs.iter().find(|tab| tab.id() == id)?;
        let path = tab.path.clone()?;
        let Some(editor) = tab.editor() else {
            return Some(WindowFile {
                path,
                line: None,
                col: None,
            });
        };
        let editor = editor.read(cx);
        let text = editor.model().text();
        let caret = pane_toolbar::caret(editor).min(text.len());
        let point = text.offset_to_point(caret);
        let row_start = text.row_start(point.row);
        let chars = text.slice_to_string(row_start..caret).chars().count();
        Some(WindowFile {
            path,
            line: Some(point.row + 1),
            col: Some(chars as u32 + 1),
        })
    }

    /// Moves the active tab to a new window on `root`, which opens its file
    /// at the same place, then closes it here as Close Tab does: a pane in
    /// a split that it leaves empty closes, a window's last pane stays. It
    /// closes only once the file is in a tab of the new window, and only if
    /// it's still that file's and has no unsaved changes; else it stays. A
    /// tab with unsaved changes asks first, Save and Move or Cancel, and
    /// moves once saved: the new window reads the file, never the unsaved
    /// buffer. Nothing moves for a tab that isn't a file, one already
    /// moving, or with no host opener that opens files.
    pub(crate) fn move_active_to_new_window(
        &mut self,
        root: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(file) = self.movable_file(cx) else {
            return;
        };
        let Some(item) = self.active_item().map(ItemHandle::boxed_clone) else {
            return;
        };
        let id = item.id();
        if self.moving.contains(&id) {
            return;
        }
        self.moving.push(id);
        let asked = item.is_dirty(cx).then(|| {
            let name = file_name(Some(&file.path));
            let question = tr!("workbench-pane-move-question", name = name);
            let detail = tr!("workbench-pane-move-detail");
            let (save, cancel) = (
                tr!("workbench-pane-save-and-move"),
                tr!("workbench-pane-cancel"),
            );
            window.prompt(
                PromptLevel::Warning,
                &question,
                Some(&detail),
                &[save.as_ref(), cancel.as_ref()],
                cx,
            )
        });
        cx.spawn_in(window, async move |pane, cx| {
            if let Some(answer) = asked {
                let moved = async {
                    if answer.await.ok() != Some(0) {
                        return false;
                    }
                    let saving = pane.update_in(cx, |pane, window, cx| {
                        // Gone meanwhile: nothing to save or move.
                        pane.state.position(id)?;
                        item.save(window, cx)
                    });
                    let Ok(Some(saving)) = saving else {
                        return false;
                    };
                    match saving.await {
                        Ok(()) => true,
                        Err(error) => {
                            log::info!(
                                "not moving {}: the save failed: {error}",
                                file.path.display()
                            );
                            false
                        }
                    }
                };
                if !moved.await {
                    pane.update(cx, |pane, _| pane.moving.retain(|moving| *moving != id))
                        .ok();
                    return;
                }
            }
            // The file as it is now: a save may have moved the caret.
            let opened = pane.update(cx, |pane, cx| {
                let file = pane.file_of(id, cx).filter(|_| !item.is_dirty(cx))?;
                crate::open::open_window_with(root, file.clone(), cx).map(|opened| (file, opened))
            });
            let (file, landed) = match opened {
                Ok(Some((file, opened))) => {
                    let landed = opened.await;
                    (file, landed)
                }
                _ => {
                    pane.update(cx, |pane, _| pane.moving.retain(|moving| *moving != id))
                        .ok();
                    return;
                }
            };
            pane.update_in(cx, |pane, window, cx| {
                pane.moving.retain(|moving| *moving != id);
                if !landed {
                    log::info!(
                        "not moving {}: it didn't load in a new window",
                        file.path.display()
                    );
                    let name = file_name(Some(&file.path));
                    toast::show(
                        cx,
                        Toast::error(tr!("workbench-pane-cant-move", name = name)),
                    );
                    return;
                }
                // Still that file's, with nothing unsaved: else it stays,
                // as its changes do.
                let ix = pane.state.position(id);
                let same = (pane.tabs.iter().find(|tab| tab.id() == id))
                    .is_some_and(|tab| tab.path.as_ref() == Some(&file.path));
                if let Some(ix) = ix.filter(|_| same && !item.is_dirty(cx)) {
                    pane.navigations += 1;
                    pane.take_item(ix, window, cx);
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// Closes every tab but the active one and the pinned ones: Close Other
    /// Tabs and vim's `:tabo`. A tab with unsaved changes stays open, as
    /// Close Tab leaves it, unless `force` or another tab, in this pane or
    /// another, shows its buffer still open. Returns how many it kept.
    pub fn close_others(&mut self, force: bool, window: &mut Window, cx: &mut App) -> usize {
        let Some(active) = self.pane().active_item().map(|item| item.id()) else {
            return 0;
        };
        self.close_matching(force, |item, _| item.id() != active, window, cx)
    }

    /// Closes the tabs `pick` chooses, as [`Pane::close_others`] does: a tab
    /// with unsaved changes stays open, unless `force` or another tab shows
    /// its buffer still open, and a pinned tab isn't chosen, as VS Code's
    /// bulk closes skip sticky tabs. Returns how many chosen tabs it kept.
    pub(crate) fn close_matching(
        &mut self,
        force: bool,
        pick: impl Fn(&dyn ItemHandle, &App) -> bool,
        window: &mut Window,
        cx: &mut App,
    ) -> usize {
        let order: Vec<ItemId> = self.pane().items().iter().map(|item| item.id()).collect();
        let active = self.pane().active_item().map(|item| item.id());
        let closing: Vec<_> = (self.pane().items().iter().enumerate())
            .filter(|(ix, item)| !self.is_pinned(*ix) && pick(&***item, cx))
            .map(|(_, item)| item.id())
            .collect();
        let mut kept = 0;
        for id in closing {
            let state = self.pane();
            let Some(ix) = state.position(id) else {
                continue;
            };
            // Asked as each closes: of two tabs showing one buffer, both
            // closing, the second is its last.
            let item = &state.items()[ix];
            if !force && item.is_dirty(cx) && !state.shown_elsewhere(&**item, cx) {
                kept += 1;
            } else {
                self.take_item(ix, window, cx);
            }
        }
        // Each close moved the active tab right; a lone survivor's
        // nearest neighbour is the one to show (the right one on a tie).
        if let Some(active) = active.filter(|id| self.pane().position(*id).is_none()) {
            let at = order.iter().position(|id| *id == active).unwrap_or(0);
            let nearest = (1..order.len()).find_map(|d| {
                [at + d, at.wrapping_sub(d)]
                    .into_iter()
                    .filter_map(|ix| order.get(ix))
                    .find_map(|id| self.pane().position(*id))
            });
            if let Some(ix) = nearest {
                self.activate_item(ix, window, cx);
            }
        }
        kept
    }

    /// Closes the tabs with `ids` without asking: the close of a request
    /// whose items agreed. The pane stays though it's left empty.
    pub(crate) fn take_ids(&mut self, ids: &[ItemId], window: &mut Window, cx: &mut App) {
        for id in ids {
            if let Some(ix) = self.pane().position(*id) {
                self.take_item(ix, window, cx);
            }
        }
        // Else the workspace closes a pane its last tab left.
        self.pane_mut().take_emptied();
    }

    /// [`Pane::take_ids`], but for the tabs pinned now: the close of a bulk
    /// request that waited on a prompt, a tab pinned meanwhile staying, as
    /// the request's live items had it ([`crate::close_many`]).
    pub(crate) fn take_unpinned_ids(&mut self, ids: &[ItemId], window: &mut Window, cx: &mut App) {
        let ids: Vec<ItemId> = (ids.iter().copied())
            .filter(|id| (self.pane().position(*id)).is_some_and(|ix| !self.is_pinned(ix)))
            .collect();
        self.take_ids(&ids, window, cx);
    }

    /// Closes the tabs of the editors on `buffers`, whose buffers the host
    /// removed, without asking: there's nothing left to save.
    pub(crate) fn discard_buffers(
        &mut self,
        buffers: &[fe_buffer::BufferId],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let gone: Vec<usize> = (self.tabs().iter().enumerate())
            .filter(|(_, tab)| {
                (tab.editor())
                    .is_some_and(|editor| buffers.contains(&editor.read(cx).model().buffer().id()))
            })
            .map(|(ix, _)| ix)
            .collect();
        for ix in gone.into_iter().rev() {
            self.take_item(ix, window, cx);
        }
        cx.notify();
    }

    /// Moves tab `ix` to before the tab now at `index`, or else to the end,
    /// and shows and focuses it.
    #[cfg(test)]
    pub(crate) fn reorder(
        &mut self,
        ix: usize,
        index: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.reorder_item(ix, index, window, cx);
        cx.notify();
    }

    /// A model over the buffer of another pane's editor for `path`, if one
    /// has it open; or else over the working buffer of a diff view of the
    /// file, found by its real path, which `git_diff` may have read for the
    /// diff alone; or else over the buffer a lane holds for the file
    /// ([`crate::open::lane_model`]), which a diff view opened on the file
    /// takes too. A viewer has no buffer to share.
    fn peer_model(&self, path: &Path, window: &Window, cx: &App) -> Option<EditorModel> {
        let item = self.state.peer_item(cx, |item| {
            item.downcast_ref::<EditorView>().is_some() && item.path(cx).as_deref() == Some(path)
        });
        match item.and_then(|item| item.downcast::<EditorView>()) {
            Some(editor) => Some(editor.read(cx).model().split()),
            None => crate::Workbench::diff_source(path, cx)
                .or_else(|| crate::open::lane_model(path, window, cx)),
        }
    }

    /// Applies reloaded settings to the open editors and to editors yet to
    /// open.
    pub fn reload_settings(&mut self, event: &SettingsEvent, cx: &mut Context<Self>) {
        self.settings = event.settings.editor.clone();
        self.python_environment = Some(event.settings.lsp.python_environment.clone());
        self.theme.set_metrics(&self.settings, cx);
        let minimap = fe_gpui::minimap_options(&self.settings);
        for editor in self.tabs.iter().filter_map(Tab::editor) {
            editor.update(cx, |editor, cx| {
                editor.reload_settings(event, cx);
                editor.set_minimap(minimap, cx);
                editor
                    .model_mut()
                    .set_auto_close(self.settings.auto_close_pairs);
            });
            if let Some(width) = configs::get(editor.entity_id(), cx).and_then(|c| c.tab_width) {
                editor.update(cx, |editor, _| editor.model_mut().set_tab_size(width));
            }
        }
        cx.notify();
    }

    /// Has each tab take its item's path as it is now: after a save under
    /// another name. An editor whose path changed drops the old file's
    /// `.editorconfig` properties for the settings' tab size and the
    /// indentation its text shows, then reads the new file's.
    pub(crate) fn sync_paths(&mut self, cx: &mut Context<Self>) {
        for tab in &mut self.tabs {
            let path = tab.item.path(cx);
            if tab.path == path {
                continue;
            }
            tab.path = path;
            let Some(editor) = tab.editor() else {
                continue;
            };
            let tab_size = self.settings.tab_size;
            editor.update(cx, |editor, cx| {
                let model = editor.model_mut();
                model.set_tab_size(tab_size);
                let detected = fe_editor::detect_indent_style(model.buffer().text());
                model.set_indent_style(detected);
                cx.notify();
            });
            configs::read(editor, cx);
            // Saved under the name: the editors under it follow it.
            if let Some(path) = tab
                .path
                .clone()
                .filter(|path| configs::is_editorconfig(path))
            {
                editorconfigs_changed(&[fe_project::FsChange::Path(path)], cx);
            }
        }
        // A diff view's working side follows its file the same way: its
        // tab's path is the diff's, so it's told by the path it was read
        // for.
        let working: Vec<Entity<EditorView>> = (self.tabs.iter())
            .filter_map(|tab| tab.item().downcast_ref::<fe_gpui::DiffView>())
            .map(|diff| diff.read(cx).right().clone())
            .collect();
        for editor in working {
            let view = editor.read(cx);
            let Some(path) =
                (view.model().path().map(Path::to_owned)).filter(|_| !view.is_read_only())
            else {
                continue;
            };
            let read = configs::read_path(editor.entity_id(), cx);
            if read.as_ref().is_some_and(|read| *read != path) {
                let tab_size = self.settings.tab_size;
                editor.update(cx, |editor, cx| {
                    let model = editor.model_mut();
                    model.set_tab_size(tab_size);
                    let detected = fe_editor::detect_indent_style(model.buffer().text());
                    model.set_indent_style(detected);
                    cx.notify();
                });
                if configs::is_editorconfig(&path) {
                    editorconfigs_changed(&[fe_project::FsChange::Path(path.clone())], cx);
                }
            }
            configs::read(&editor, cx);
        }
        cx.notify();
    }

    pub(crate) fn position(&self, path: &Path) -> Option<usize> {
        self.tabs
            .iter()
            .position(|tab| tab.path.as_deref() == Some(path))
    }

    pub(crate) fn new_editor(
        &mut self,
        mut model: EditorModel,
        cx: &mut Context<Self>,
    ) -> Entity<EditorView> {
        if model.tab_size() != self.settings.tab_size {
            model.set_tab_size(self.settings.tab_size);
        }
        if model.soft_wrap() != self.settings.soft_wrap {
            model.set_soft_wrap(self.settings.soft_wrap);
        }
        model.set_line_numbers(fe_gpui::line_numbers(self.settings.line_numbers));
        model.set_scroll_off(self.settings.cursor_surrounding_lines);
        model.set_cursor_line(self.settings.cursor_line);
        model.set_auto_close(self.settings.auto_close_pairs);
        // A language not used yet loads in the background. A csv or tsv
        // file's table needs it as its tab lands, before any place shows.
        if self.settings.open_csv_as_table
            && let Some(name) = model.path().and_then(fe_syntax::language_name_for_path)
            && matches!(name, "csv" | "tsv")
        {
            fe_syntax::language_by_name(name);
        }
        let theme = self.theme.clone();
        let settings = self.settings.clone();
        cx.new(|cx| {
            let mut view = EditorView::new(model, theme, cx);
            view.set_wrap_settings(&settings);
            view
        })
    }

    /// A viewer of `view`, a file too large to edit, whose rows `index`
    /// finds, under a banner saying so.
    fn new_viewer(
        &mut self,
        view: Arc<FileView>,
        index: Arc<LineIndex>,
        cx: &mut Context<Self>,
    ) -> Entity<FileViewer> {
        let banner = tr!(
            "workbench-pane-read-only-large",
            size = size_text(view.len()),
            limit = size_text(loader::LARGE_FILE_BYTES)
        );
        let theme = self.theme.clone();
        cx.new(|cx| FileViewer::new(view, index, banner, theme, cx))
    }

    /// A hex viewer of `view`. It has no minimap, whatever the settings
    /// say: [`Pane::sync_tabs`] and [`Pane::reload_settings`] give one to
    /// editors only.
    fn new_hex_viewer(&mut self, view: Arc<FileView>, cx: &mut Context<Self>) -> Entity<HexViewer> {
        let theme = self.theme.clone();
        cx.new(|cx| HexViewer::new(view, theme, cx))
    }

    /// A notice that `path` is a PDF.
    fn new_pdf_notice(&mut self, path: PathBuf, cx: &mut Context<Self>) -> Entity<PdfNotice> {
        let theme = self.theme.clone();
        cx.new(|cx| PdfNotice::new(path, theme, cx))
    }

    /// A viewer of the image file `path`, which decodes it off the main
    /// thread.
    fn new_image_viewer(&mut self, path: PathBuf, cx: &mut Context<Self>) -> Entity<ImageViewer> {
        self.image_viewer_at(path, fe_gpui::ImageZoom::Fit, cx)
    }

    /// A viewer of `path` at `zoom`; an SVG in it may link files in the
    /// project.
    fn image_viewer_at(
        &mut self,
        path: PathBuf,
        zoom: fe_gpui::ImageZoom,
        cx: &mut Context<Self>,
    ) -> Entity<ImageViewer> {
        let theme = self.theme.clone();
        let root = self.toolbar.root.clone();
        cx.new(|cx| ImageViewer::in_workspace(path, zoom, root, theme, cx))
    }

    fn message(&self, text: SharedString, cx: &App) -> gpui::AnyElement {
        let selector = format!("pane-message:{text}");
        div()
            .debug_selector(|| selector)
            .size_full()
            .px_3()
            .py_2()
            .text_color(fe_ui::ui_theme(cx).muted_text)
            .child(text)
            .into_any_element()
    }
}

/// Hears `viewer` refuse a copy over [`fe_editor::COPY_LIMIT`], and says
/// so in a toast.
fn hear_refused_copies(viewer: &Entity<HexViewer>, cx: &mut App) -> Subscription {
    cx.subscribe(viewer, |_, event: &HexViewerEvent, cx| {
        if let HexViewerEvent::CopyTooLarge { len } = event {
            let message = tr!(
                "workbench-pane-hex-copy-too-large",
                size = fe_gpui::size_text(*len),
                limit = fe_gpui::size_text(fe_editor::COPY_LIMIT as u64)
            );
            toast::show(cx, Toast::error(message));
        }
    })
}

/// Has every open editor, in any pane or window, re-read its file's
/// `.editorconfig` properties if `changes` may have changed them: each
/// [`FsChange::Path`] named exactly `.editorconfig` re-reads the editors of
/// files under its directory, and [`FsChange::Rescan`] every editor.
/// Properties read equal to those applied change nothing; others replace
/// them, as on open (see `configs::reread`). Runs once the current update
/// is over, so a workbench or pane being updated can call it.
///
/// A directory and an editor's file are compared as given and, off the
/// main thread, resolved (symlinks followed, up to the nearest folder that
/// exists), so a change the watcher reports by the real path reaches an
/// editor opened through a link, and the other way round.
pub(crate) fn editorconfigs_changed(changes: &[fe_project::FsChange], cx: &mut App) {
    let mut all = false;
    let mut dirs: Vec<PathBuf> = Vec::new();
    for change in changes {
        match change {
            fe_project::FsChange::Rescan => all = true,
            fe_project::FsChange::Path(path) if configs::is_editorconfig(path) => {
                if let Some(dir) = path.parent() {
                    dirs.push(dir.to_owned());
                }
            }
            fe_project::FsChange::Path(_) => {}
        }
    }
    if !all && dirs.is_empty() {
        return;
    }
    cx.defer(move |cx| {
        let mut open: Vec<(Entity<EditorView>, PathBuf)> = Vec::new();
        for editor in all_file_editors(cx) {
            if let Some(path) = editor.read(cx).model().path().map(Path::to_owned) {
                open.push((editor, path));
            }
        }
        if all {
            for (editor, _) in open {
                configs::reread(&editor, cx);
            }
            return;
        }
        let paths: Vec<PathBuf> = open.iter().map(|(_, path)| path.clone()).collect();
        let under = cx.background_spawn(async move {
            let dirs: Vec<(PathBuf, PathBuf)> = (dirs.into_iter())
                .map(|dir| {
                    let resolved = resolve(&dir);
                    (dir, resolved)
                })
                .collect();
            (paths.iter())
                .map(|path| {
                    if dirs.iter().any(|(dir, _)| path.starts_with(dir)) {
                        return true;
                    }
                    let resolved = path.parent().map(resolve);
                    resolved
                        .is_some_and(|parent| (dirs.iter()).any(|(_, dir)| parent.starts_with(dir)))
                })
                .collect::<Vec<bool>>()
        });
        cx.spawn(async move |cx| {
            let under = under.await;
            cx.update(|cx| {
                for ((editor, _), under) in open.into_iter().zip(under) {
                    if under {
                        configs::reread(&editor, cx);
                    }
                }
            });
        })
        .detach();
    });
}

/// `path` with symlinks followed: its nearest ancestor that exists,
/// canonicalized, with the rest joined on. Unresolvable, it's as given.
fn resolve(path: &Path) -> PathBuf {
    let mut rest = Vec::new();
    let mut at = path;
    loop {
        if let Ok(real) = at.canonicalize() {
            return rest.iter().rev().fold(real, |real, name| real.join(name));
        }
        match (at.file_name(), at.parent()) {
            (Some(name), Some(parent)) => {
                rest.push(name.to_owned());
                at = parent;
            }
            _ => return path.to_owned(),
        }
    }
}

/// Every window's open editors of files ([`crate::Workbench::file_editors`]),
/// each once.
fn all_file_editors(cx: &App) -> Vec<Entity<EditorView>> {
    let mut editors: Vec<Entity<EditorView>> = Vec::new();
    for window in cx.windows() {
        let Some(workbench) = window.downcast::<crate::Workbench>() else {
            continue;
        };
        let Ok(workbench) = workbench.read(cx) else {
            continue;
        };
        for editor in workbench.file_editors(cx) {
            if !editors.contains(&editor) {
                editors.push(editor);
            }
        }
    }
    editors
}

/// The `editor.tab_size` of the window `editor` is open in, as it is now.
fn settings_tab_size(editor: &Entity<EditorView>, cx: &App) -> Option<usize> {
    cx.windows().into_iter().find_map(|window| {
        let workbench = window.downcast::<crate::Workbench>()?;
        let workbench = workbench.read(cx).ok()?;
        (workbench.file_editors(cx).contains(editor))
            .then(|| workbench.pane().read(cx).settings.tab_size)
    })
}

/// The `.editorconfig` properties of the editors open, read once per
/// editor whichever pane it's in, so they follow it as its tab moves, and
/// again when an `.editorconfig` changes ([`editorconfigs_changed`]).
mod configs {
    use std::{
        collections::HashMap,
        path::{Path, PathBuf},
    };

    use fe_buffer::BufferEvent;
    use fe_config::{EditorConfig, editorconfig_for};
    use fe_gpui::EditorView;
    use gpui::{App, AppContext as _, Entity, EntityId, Global, Subscription, WeakEntity};

    use super::{apply_config, settings_tab_size};
    use crate::loader;

    /// An editor's properties, of the file they were read for.
    struct Read {
        editor: WeakEntity<EditorView>,
        path: PathBuf,
        /// Those applied; `None` until the first read lands.
        config: Option<EditorConfig>,
        /// The read started last, which is the one that applies.
        latest: u64,
    }

    /// Kept for the settings reloads, the save card and the re-reads.
    #[derive(Default)]
    struct Configs {
        editors: HashMap<EntityId, Read>,
        next: u64,
        /// The editors heard for their saves: of `.editorconfig` files, when
        /// first seen.
        saves: HashMap<EntityId, (WeakEntity<EditorView>, Subscription)>,
    }

    impl Global for Configs {}

    /// Whether `path` names an `.editorconfig` file.
    pub(super) fn is_editorconfig(path: &Path) -> bool {
        path.file_name().is_some_and(|name| name == ".editorconfig")
    }

    /// The file `editor`'s properties were last read for, if any.
    pub(super) fn read_path(editor: EntityId, cx: &App) -> Option<PathBuf> {
        let configs = cx.try_global::<Configs>()?;
        configs.editors.get(&editor).map(|read| read.path.clone())
    }

    /// `editor`'s, if read for the file it has now.
    pub(super) fn get(editor: EntityId, cx: &App) -> Option<EditorConfig> {
        let configs = cx.try_global::<Configs>()?;
        let read = configs.editors.get(&editor)?;
        let now = (read.editor.upgrade()?.read(cx).model().path()).map(Path::to_owned);
        (now.as_ref() == Some(&read.path)).then_some(read.config)?
    }

    /// Starts reading `editor`'s file's properties in the background, unless
    /// they're read or being read for that file, and applies them once read,
    /// if the editor is still open, at that file. An editor of an
    /// `.editorconfig` has the editors under it re-read theirs each time a
    /// save of it is done.
    pub(super) fn read(editor: &Entity<EditorView>, cx: &mut App) {
        let Some(path) = editor.read(cx).model().path().map(ToOwned::to_owned) else {
            return;
        };
        let id = editor.entity_id();
        let configs = cx.default_global::<Configs>();
        (configs.editors).retain(|_, read| read.editor.upgrade().is_some());
        (configs.saves).retain(|_, (editor, _)| editor.upgrade().is_some());
        hear_saves(editor, &path, cx);
        let configs = cx.default_global::<Configs>();
        if configs
            .editors
            .get(&id)
            .is_some_and(|read| read.path == path)
        {
            return;
        }
        start(editor, path, false, cx);
    }

    /// Reads `editor`'s file's properties again, in the background. Once
    /// read, if they're the ones applied, nothing changes; otherwise those
    /// are dropped, tab size back to the window's `editor.tab_size` as it is
    /// then and indentation detected from the text, and the new ones apply
    /// as on open. Of reads that overlap, the last one started applies.
    pub(super) fn reread(editor: &Entity<EditorView>, cx: &mut App) {
        let Some(path) = editor.read(cx).model().path().map(ToOwned::to_owned) else {
            return;
        };
        hear_saves(editor, &path, cx);
        start(editor, path, true, cx);
    }

    /// Reads `path`'s properties for `editor`, superseding any read of them
    /// running, and applies them once read: over the ones applied, if any,
    /// dropping them when `again` (see [`reread`]).
    fn start(editor: &Entity<EditorView>, path: PathBuf, again: bool, cx: &mut App) {
        let id = editor.entity_id();
        let configs = cx.default_global::<Configs>();
        let latest = configs.next;
        configs.next += 1;
        let applied = (configs.editors.get(&id))
            .filter(|read| read.path == path)
            .and_then(|read| read.config);
        configs.editors.insert(
            id,
            Read {
                editor: editor.downgrade(),
                path: path.clone(),
                config: applied,
                latest,
            },
        );
        let read = cx.background_spawn({
            let path = path.clone();
            async move { editorconfig_for(&path) }
        });
        let weak = editor.downgrade();
        cx.spawn(async move |cx| {
            let config = read.await;
            cx.update(|cx| {
                let Some(editor) = weak.upgrade() else {
                    return;
                };
                // Read for a file the editor has left since.
                if editor.read(cx).model().path() != Some(path.as_path()) {
                    return;
                }
                let configs = cx.default_global::<Configs>();
                let Some(read) = configs.editors.get_mut(&id) else {
                    return;
                };
                // Another read started since.
                if read.latest != latest || read.path != path {
                    return;
                }
                let old = read.config.replace(config);
                if old == Some(config) {
                    return;
                }
                // The fallback as it is now: settings may have changed
                // while the read ran.
                let tab_size = (old.is_some() && again)
                    .then(|| settings_tab_size(&editor, cx))
                    .flatten();
                editor.update(cx, |editor, cx| {
                    if old.is_some() && again {
                        let model = editor.model_mut();
                        if let Some(tab_size) = tab_size {
                            model.set_tab_size(tab_size);
                        }
                        let detected = fe_editor::detect_indent_style(model.buffer().text());
                        model.set_indent_style(detected);
                    }
                    let clean = !editor.model().is_dirty();
                    apply_config(editor.model_mut(), &config);
                    editor.set_save_fixes(fe_gpui::SaveFixes {
                        trim_trailing_whitespace: config.trim_trailing_whitespace == Some(true),
                        insert_final_newline: config.insert_final_newline == Some(true),
                    });
                    editor.set_max_line_length(
                        match config.max_line_length {
                            Some(fe_config::editorconfig::MaxLineLength::Columns(n)) => Some(n),
                            _ => None,
                        },
                        cx,
                    );
                    if old.is_none() {
                        new_file_charset(editor, config.charset, clean);
                    }
                    cx.notify();
                });
            });
        })
        .detach();
    }

    /// On `editor`'s first properties: has its buffer, if it's of a file
    /// missing on disk that [`loader::buffer_or_new`] made and is still
    /// missing (not saved since), save in `charset`'s encoding, if there is
    /// one. If it was `clean` before its properties applied, it's clean in
    /// it, with no edit or undo step, so closing it untouched asks nothing.
    /// Either way the buffer is no longer a new file's after: a charset
    /// given later doesn't change it.
    fn new_file_charset(
        editor: &mut EditorView,
        charset: Option<fe_config::editorconfig::Charset>,
        clean: bool,
    ) {
        let mut buffer = editor.model_mut().buffer_mut();
        if !loader::take_new_file(buffer.id()) {
            return;
        }
        let Some(charset) = charset else {
            return;
        };
        if !buffer.disk_stamp_known() || buffer.disk_stamp().is_some() {
            return;
        }
        buffer.set_encoding(loader::charset_encoding(charset));
        if clean {
            // The file is still known missing: `did_save` keeps the stamp.
            buffer.did_save();
        }
    }

    /// Has the editors under `editor`'s directory re-read their properties
    /// each time a save of `editor` is done, if it's of `path`, an
    /// `.editorconfig`, and not heard already: the view redraws after each
    /// save. Heard, it stays so; a save under another name is ignored.
    fn hear_saves(editor: &Entity<EditorView>, path: &Path, cx: &mut App) {
        let id = editor.entity_id();
        if !is_editorconfig(path) || cx.default_global::<Configs>().saves.contains_key(&id) {
            return;
        }
        let saves = editor.update(cx, |editor, _| editor.model_mut().buffer_mut().subscribe());
        let heard = cx.observe(editor, move |editor, cx| {
            let saved =
                (saves.drain().iter()).any(|event| matches!(event, BufferEvent::Saved { .. }));
            let path = editor.read(cx).model().path().map(ToOwned::to_owned);
            if let Some(path) = path.filter(|path| saved && is_editorconfig(path)) {
                super::editorconfigs_changed(&[fe_project::FsChange::Path(path)], cx);
            }
        });
        (cx.default_global::<Configs>().saves).insert(id, (editor.downgrade(), heard));
    }
}

/// The line ending `config` has its file written with, if it sets one
/// fastedit writes.
pub(crate) fn config_line_ending(config: &EditorConfig) -> Option<fe_buffer::LineEnding> {
    match config.end_of_line {
        Some(EndOfLine::Lf) => Some(fe_buffer::LineEnding::Lf),
        Some(EndOfLine::Crlf) => Some(fe_buffer::LineEnding::CrLf),
        Some(EndOfLine::Cr) | None => None,
    }
}

/// Applies `config` to `model`: EditorConfig wins over the indentation
/// detected and over the `editor.tab_size` setting.
fn apply_config(model: &mut EditorModel, config: &EditorConfig) {
    let spaces = |n: usize| IndentStyle::Spaces(u8::try_from(n).unwrap_or(u8::MAX).max(1));
    let size = match config.indent_size {
        Some(IndentSize::Columns(n)) => Some(n),
        Some(IndentSize::Tab) => config.tab_width,
        None => None,
    };
    match (config.indent_style, size) {
        (Some(IndentKind::Tab), _) => model.set_indent_style(Some(IndentStyle::Tabs)),
        (Some(IndentKind::Space), Some(n)) => model.set_indent_style(Some(spaces(n))),
        (None, Some(n)) if matches!(model.indent_style(), Some(IndentStyle::Spaces(_))) => {
            model.set_indent_style(Some(spaces(n)));
        }
        _ => {}
    }
    if let Some(width) = config.tab_width {
        model.set_tab_size(width);
    }
    // A save converts to it; opening leaves the tab clean. Without one, a
    // conversion an earlier configuration asked for goes.
    let ending = config_line_ending(config);
    model.buffer_mut().set_pending_line_ending(ending);
}

/// A reveal applied to an editor: see [`Pane::revealed`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Revealed {
    /// The [`Pane::open_serial`] of the open it was for.
    pub serial: u64,
    pub editor: EntityId,
    /// The editor's primary selection right after, clamped to its text.
    pub selection: ResolvedSelection,
    /// [`Pane::shown_serial`] right after: while it's unchanged, the pane
    /// has shown nothing else in the editor's place.
    pub shown: u64,
}

/// A range to select in a file, by row, as a search match gives it: so it
/// lands right whatever the file's line endings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Reveal {
    /// 0-based.
    pub row: u32,
    /// Byte range in the row's text as the editor decodes it, where an
    /// invalid UTF-8 sequence is a U+FFFD. The search splits lines at `\n`
    /// only, and the editor at a lone `\r` too, so after one of those the
    /// row is off.
    pub columns: Range<usize>,
    /// Clamp `columns` to the row's text, so a column past its end stops at
    /// the end rather than running into the next row.
    pub within_row: bool,
}

impl Reveal {
    /// `range`, in bytes of the whole text as the editor loads it, as
    /// navigation gives one: row 0's columns run on past its end.
    pub(crate) fn bytes(range: Range<usize>) -> Self {
        Self {
            row: 0,
            columns: range,
            within_row: false,
        }
    }

    /// The range in `text`, widened to char boundaries (a byte match can
    /// split a char).
    pub(crate) fn range(&self, text: &fe_text::Text) -> Range<usize> {
        let start = text.row_start(self.row);
        let limit = if self.within_row {
            text.row_len(self.row) as usize
        } else {
            usize::MAX
        };
        let column = |column: usize| start + column.min(limit);
        text.clip_offset(column(self.columns.start), Bias::Left)
            ..text.clip_offset(column(self.columns.end), Bias::Right)
    }

    /// Selects the range ([`Reveal::range`]) against the editor's text as
    /// it is now, and scrolls to it as `placement` says;
    /// `select_and_reveal` clamps a stale one.
    fn select(&self, placement: Placement, editor: &Entity<EditorView>, cx: &mut App) {
        editor.update(cx, |editor, cx| {
            let range = self.range(editor.model().text());
            match placement {
                Placement::Minimal => editor.select_and_reveal(range, cx),
                Placement::NearTop => editor.select_and_reveal_near_top(range, cx),
            }
        });
    }
}

/// Where a reveal puts its target in the editor's view.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Placement {
    /// Scrolled the least that shows it, as the caret's moves are: back
    /// and forward, search results, diagnostics, a file's row.
    #[default]
    Minimal,
    /// Near the top, 'scrolloff' rows below sticky scroll's band, unless it
    /// shows already: a navigation jump's (go to definition, a reference,
    /// a call hierarchy item).
    NearTop,
}

/// A reveal as an open carries it to the editor, with its placement.
#[derive(Clone, Debug)]
struct Placed {
    reveal: Reveal,
    placement: Placement,
}

impl Placed {
    fn new(reveal: Option<Reveal>, placement: Placement) -> Option<Self> {
        reveal.map(|reveal| Self { reveal, placement })
    }
}

/// Converting a viewer's file to an editor asks first above this size.
const EDIT_WARNING_BYTES: u64 = 1024 * 1024 * 1024;

#[cfg(not(test))]
fn edit_warning(_: &Path) -> u64 {
    EDIT_WARNING_BYTES
}

/// The warning threshold for the files under `dir`, which a test lowers.
#[cfg(test)]
static EDIT_WARNINGS: std::sync::Mutex<Vec<(PathBuf, u64)>> = std::sync::Mutex::new(Vec::new());

#[cfg(test)]
fn edit_warning(path: &Path) -> u64 {
    let lowered = EDIT_WARNINGS.lock().unwrap();
    (lowered.iter())
        .find(|(dir, _)| path.starts_with(dir))
        .map_or(EDIT_WARNING_BYTES, |(_, bytes)| *bytes)
}

/// Asks before converting files of more than `bytes` under `dir`, in a
/// test.
#[cfg(test)]
pub(crate) fn lower_edit_warning(dir: &Path, bytes: u64) {
    let mut lowered = EDIT_WARNINGS.lock().unwrap();
    lowered.retain(|(at, _)| at != dir);
    lowered.push((dir.to_owned(), bytes));
}

/// `bytes` for a banner: `1.5 GiB`, `512 MiB`, `12 KiB`.
fn size_text(bytes: u64) -> String {
    fe_gpui::size_text(bytes)
}

pub(crate) fn file_name(path: Option<&Path>) -> String {
    fe_gpui::pane_item::file_name(path)
}

#[cfg(test)]
impl Pane {
    /// Where tab `ix` was laid out in the last frame.
    pub(crate) fn tab_bounds(&self, ix: usize) -> Option<gpui::Bounds<gpui::Pixels>> {
        self.state.tab_bounds(ix)
    }

    /// Scrolls the tab bar left by `by`.
    pub(crate) fn scroll_tabs(&self, by: Pixels) {
        self.state.scroll_tabs(by);
    }

    /// Where the tab bar, left of its buttons, was laid out in the last
    /// frame.
    pub(crate) fn tab_bar_bounds(&self) -> Bounds<Pixels> {
        self.state.tab_bar_bounds()
    }

    /// Where the content below the tab bar was laid out in the last frame.
    pub(crate) fn content_bounds(&self) -> Bounds<Pixels> {
        self.state.content_bounds()
    }

    /// Where the tab bar's button `ix` (a Markdown tab's preview buttons,
    /// Split Right, Split Down, then "…") was laid out in the last frame.
    pub(crate) fn action_bounds(&self, ix: usize) -> Option<Bounds<Pixels>> {
        self.actions.bounds_for_item(ix)
    }

    /// The tab bar's buttons the last frame drew, in order: ID and icon.
    pub(crate) fn drawn_actions(&self) -> &[(&'static str, Icon)] {
        &self.drawn_actions
    }

    /// The crumbs the last frame drew: label, kind and icon.
    pub(crate) fn drawn_crumbs(&self) -> &[(String, CrumbKind, Option<Icon>)] {
        &self.drawn_crumbs
    }

    /// The colours the last frame drew the crumbs' labels in, in order.
    pub(crate) fn crumb_colors(&self) -> &[gpui::Hsla] {
        &self.crumb_colors
    }

    /// The colours the last frame tinted the crumbs' icons in, in order;
    /// `None` for one in the list's icon colour (or a coloured icon).
    pub(crate) fn crumb_icon_colors(&self) -> &[Option<gpui::Hsla>] {
        &self.crumb_icon_colors
    }

    /// The text of the last tooltip built.
    pub(crate) fn last_tooltip(&self) -> Option<String> {
        self.last_tooltip.borrow().clone()
    }

    /// Where a hovering tab would drop.
    pub(crate) fn hovered_drop(&self) -> Option<crate::pane_drag::DropTarget> {
        self.state.hovered_drop()
    }

    /// Where the last frame laid out the drop marker or overlay, if one
    /// showed.
    pub(crate) fn drop_hint_bounds(&self) -> Option<Bounds<Pixels>> {
        self.state.drop_hint_bounds()
    }
}

impl EventEmitter<PaneEvent> for Pane {}

impl EventEmitter<TabDropped> for Pane {}

impl EventEmitter<ToolbarRequest> for Pane {}

impl EventEmitter<crate::find_bar::FindRename> for Pane {}

impl Focusable for Pane {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.state.focus().clone()
    }
}

/// kiln-shell's pane operations, with fastedit's state kept in step: a
/// tab shown replaces a file being read or a read error, and the tabs
/// follow the items.
impl PaneView for Pane {
    fn pane(&self) -> &PaneState<Self> {
        &self.state
    }

    fn pane_mut(&mut self) -> &mut PaneState<Self> {
        &mut self.state
    }

    fn new_peer(&self, cx: &mut Context<Self>) -> Self {
        Pane::new_peer(self, cx)
    }

    /// None while a file is being read in, or its read failed: the pane
    /// shows that over its tab. A Markdown preview or CSV table shown in
    /// its tab's place is shown, and a split copies it.
    fn shown_item(&self) -> Option<&dyn ItemHandle> {
        let item = self.active_item()?;
        match self.active_tab().and_then(Tab::in_place) {
            Some(view) => Some(view.item()),
            None => Some(item),
        }
    }

    /// Focus goes to a Markdown preview or CSV table shown in the tab's
    /// place, not to its hidden editor. Read by the item: the tabs may not be in step
    /// with the items yet, as for an item moved in.
    fn activated(&mut self, ix: usize, window: &mut Window, cx: &mut App) {
        let editor =
            (self.state.items().get(ix)).and_then(|item| item.downcast_ref::<EditorView>());
        if let Some(view) = editor.and_then(|editor| in_place::in_place(editor, cx)) {
            window.focus(&view.focus_handle(cx), cx);
        }
        self.note_activation(ix, cx);
        if !self.landing {
            self.navigations += 1;
            self.keep_focus = None;
        }
        self.opening = None;
        // A read this replaces opens without its reveal.
        self.reveal = None;
        self.error = None;
        self.note_shown(cx);
    }

    fn items_changed(&mut self, cx: &mut App) {
        // A pane whose last tab went while a file is being read into it
        // isn't emptied: the file lands there, so the workspace keeps it.
        if self.opening.is_some() && self.state.items().is_empty() {
            self.state.take_emptied();
        }
        let before = self.tabs.len();
        self.sync_tabs(cx);
        // The active item may change with the items, as when a layout is
        // restored, with no activation to say so.
        let active = self.state.active();
        if let Some(ix) = active
            && self.state.items().get(ix).map(|item| item.id()) != self.logged_active
        {
            self.note_activation(ix, cx);
        }
        // With no items left, none is active.
        self.note_switch();
        if self.tabs.len() < before {
            self.navigations += 1;
        }
        if self.tabs.is_empty() {
            self.error = None;
        }
        self.note_shown(cx);
    }
}

impl Render for Pane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.window = Some(window.window_handle());
        self.open_tables(window, cx);
        crate::peek::sync(self, cx);
        self.sync_find_flag(cx);
        crate::notebook::sync(self, self.settings.notebook_cells, cx);
        self.state.end_hover(cx);
        let tab_bar = self.state.tab_bar(cx);
        let body = if let Some(path) = &self.opening {
            self.message(
                tr!("workbench-pane-loading", name = file_name(Some(path))),
                cx,
            )
        } else if let Some((_, error)) = &self.error {
            self.message(error.resolve(), cx)
        } else if let Some((tab, view)) =
            (self.active_tab()).and_then(|tab| Some((tab, tab.in_place()?)))
        {
            // Saving saves the file, from the keys that save in the editor
            // and from the menu, and a table's undo and redo undo and redo
            // the text; the editor's other commands don't apply.
            let editor = tab.editor().cloned();
            let commands: &[&'static str] = match view.table() {
                Some(_) => &[SAVE, UNDO, REDO],
                None => &[SAVE],
            };
            let (saver, keys) = (editor.clone(), self.save_keys.clone());
            div()
                .key_context(view.key_context())
                .on_key_down(move |event: &KeyDownEvent, window, cx| {
                    if let Some(editor) = &saver
                        && let Some(command) =
                            keys.borrow_mut().runs(&event.keystroke, commands, cx)
                    {
                        run_forwarded(editor, command, window, cx);
                        cx.stop_propagation();
                    }
                })
                .on_action(move |run: &RunCommand, window, cx| match &editor {
                    Some(editor) if commands.contains(&run.0.command.as_str()) => {
                        run_forwarded(editor, run.0.command.as_str(), window, cx)
                    }
                    _ => cx.propagate(),
                })
                .size_full()
                .child(view.view())
                .into_any_element()
        } else if let Some(tab) = self.active_tab() {
            tab.item().to_any_view().into_any_element()
        } else if let Some(page) = self.shown_start_page() {
            page.clone().into_any_element()
        } else {
            self.message(tr!("workbench-pane-no-open-files"), cx)
        };
        // The Start page tracks the pane's focus in its place, so that its
        // keys and commands are on the focus path.
        let page_shown = self.shown_start_page().is_some();
        let drop_layer = self.state.drop_layer(cx);
        // Zen Mode can leave the tab strip out, the toolbar with it.
        let (tab_row, toolbar_row) = match self.state.tab_bar_hidden() {
            false => {
                let tab_row = self.tab_row(tab_bar, cx).into_any_element();
                let toolbar_row = self.toolbar_row(cx).map(IntoElement::into_any_element);
                (Some(tab_row), toolbar_row)
            }
            true => (None, None),
        };
        Self::attach(div(), cx)
            .when(!page_shown, |pane| pane.track_focus(self.state.focus()))
            .capture_any_mouse_down(cx.listener(|_, _, _, cx| cx.emit(PaneEvent::Activated)))
            .on_drag_move(
                cx.listener(|pane, event: &DragMoveEvent<DraggedTab>, _, cx| {
                    if pane.state.drag_moved(event) {
                        cx.notify();
                    }
                }),
            )
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .bg(fe_ui::ui_theme(cx).background)
            .child(self.state.record_bounds())
            .children(tab_row)
            .children(toolbar_row)
            .children(self.find_row(cx))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    // A notebook output's traceback row goes to its line,
                    // before the editor takes the press.
                    .capture_any_mouse_down(cx.listener(
                        |pane, event: &MouseDownEvent, window, cx| {
                            let shown = pane
                                .active_tab()
                                .is_some_and(|tab| tab.in_place().is_none());
                            if event.button == MouseButton::Left
                                && shown
                                && let Some(editor) = pane.active_editor().cloned()
                                && crate::notebook::click(&editor, event.position, window, cx)
                            {
                                cx.stop_propagation();
                            }
                        },
                    ))
                    .when_some(
                        crate::workbench_commands::reading_mode::key_listener(self, cx),
                        |body, keys| body.capture_key_down(keys),
                    )
                    .child(self.state.record_content_bounds())
                    .child(body)
                    .children(crate::workbench_commands::reading_mode::layer(self, cx))
                    .children(crate::peek::layer(self))
                    .children(crate::notebook_images::layer(self))
                    .children(drop_layer),
            )
            .children(self.state.drop_hint(cx))
    }
}

/// The find bar: see [`crate::find_bar`].
impl Pane {
    /// Does `op` in the find bar, made by the first `find.show` or
    /// `find.show_replace`: before that, nothing else does anything.
    /// Closing it focuses the active editor.
    pub(crate) fn run_find(&mut self, op: FindOp, window: &mut Window, cx: &mut Context<Self>) {
        // In a hex viewer's header input the find bar's keys are its own:
        // the pane's find bar isn't open there.
        let hex = (self.tabs.iter().filter_map(Tab::hex_viewer))
            .find(|hex| hex.read(cx).input_focused(window, cx))
            .cloned();
        if let Some(hex) = hex {
            use fe_gpui::HexInputCommand as Input;
            let command = match op {
                FindOp::Show => Some(Input::Show),
                FindOp::Next => Some(Input::Next),
                FindOp::Previous => Some(Input::Previous),
                FindOp::Close => Some(Input::Close),
                FindOp::ToggleCase => Some(Input::ToggleCase),
                _ => None,
            };
            if let Some(command) = command {
                hex.update(cx, |hex, cx| hex.run_input_command(command, window, cx));
            }
            return;
        }
        if op == FindOp::RenameSymbol {
            let editor = self.active_editor().cloned();
            let request =
                (self.find.as_ref()).and_then(|find| find.rename_request(editor.as_ref(), cx));
            if let Some(request) = request {
                cx.emit(request);
            }
            return;
        }
        if matches!(op, FindOp::Show | FindOp::ShowReplace) && self.find.is_none() {
            self.find = Some(FindBar::new(&fe_ui::ui_theme(cx), cx));
        }
        self.update_find(|find, editor, cx| find.run(op, editor, window, cx), cx);
        if op == FindOp::Close {
            window.focus(&self.focus_target(cx), cx);
        }
        cx.notify();
    }

    /// Puts [`find_bar::OPEN_FLAG`] on the active editor's keys while the bar
    /// is open, and takes it off the other tabs', so Escape in the editor
    /// can close the bar.
    fn sync_find_flag(&self, cx: &mut Context<Self>) {
        let open = self.find.as_ref().is_some_and(FindBar::is_shown);
        let active = self.active_editor().map(Entity::entity_id);
        for editor in self.tabs.iter().filter_map(Tab::editor) {
            let on = open && Some(editor.entity_id()) == active;
            editor.update(cx, |editor, cx| {
                editor.set_key_context_flag(find_bar::OPEN_FLAG, on, cx)
            });
        }
    }

    /// Changes the find bar, if there is one, given the active editor.
    pub(crate) fn update_find(
        &mut self,
        update: impl FnOnce(&mut FindBar, Option<&Entity<EditorView>>, &mut App),
        cx: &mut App,
    ) {
        let editor = self.active_editor().cloned();
        if let Some(find) = &mut self.find {
            update(find, editor.as_ref(), cx);
        }
    }

    fn find_row(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let editor = self.active_editor().cloned();
        self.find
            .as_ref()?
            .render(editor.as_ref(), &fe_ui::ui_theme(cx), cx)
    }

    /// What the find bar shows beside its query, and whether it's an
    /// error ([`FindBar::label`]); `None` with no bar or nothing shown. For
    /// tests outside the crate.
    #[doc(hidden)]
    pub fn find_label(&self, cx: &App) -> Option<(gpui::SharedString, bool)> {
        let editor = self.active_editor().map(|editor| editor.read(cx));
        self.find.as_ref()?.label(editor)
    }

    #[cfg(test)]
    pub(crate) fn find_bar(&self) -> Option<&FindBar> {
        self.find.as_ref()
    }
}

impl Pane {
    /// A tab dropped on one of the pane's rows: the workbench moves it.
    pub(crate) fn on_drop(
        &mut self,
        dragged: &DraggedTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.state.dropped(dragged, window.mouse_position(), cx);
    }
}

/// The tab bar's buttons and the toolbar: see [`crate::pane_toolbar`].
impl Pane {
    /// The tab bar, then a Markdown tab's preview buttons or a csv or tsv
    /// tab's table buttons ([`in_place_buttons`]), the tab list,
    /// split right and "…", which stay put as the tabs scroll, drawn as
    /// one bar on the window's chrome
    /// (`docs/design/design-system.md#workbench-anatomy`).
    fn tab_row(&mut self, tab_bar: TabBar, cx: &mut Context<Self>) -> impl IntoElement {
        let ui = fe_ui::ui_theme(cx);
        let chrome = cx.theme().colors.surface.chrome;
        let (toggle, side) = match self.shown(cx).map(in_place_buttons) {
            Some((toggle, side)) => (Some(toggle), side),
            None => (None, None),
        };
        #[cfg(test)]
        {
            self.drawn_actions = (toggle.iter().chain(&side))
                .map(|(id, icon, ..)| (*id, *icon))
                .collect();
            self.drawn_actions.extend([
                ("tab-list", Icon::ChevronDown),
                ("split-right", Icon::Columns2),
                ("pane-menu", Icon::Ellipsis),
            ]);
        }
        // Invoked in the editor, or in the view shown in its place, which
        // their handlers check.
        let in_place_button = |(id, icon, title, command, frame): InPlaceButton| {
            self.button(id, icon, title, Some(command), &ui)
                .on_click(move |_, window, cx| dispatch_in(command, frame.clone(), window, cx))
        };
        let toggle = toggle.map(&in_place_button);
        let side = side.map(&in_place_button);
        let tab_list = self
            .button(
                "tab-list",
                Icon::ChevronDown,
                "workbench-pane-tab-list",
                None,
                &ui,
            )
            .on_click(
                cx.listener(|pane, _, window, cx| pane.request(ToolbarRequest::Tabs, window, cx)),
            );
        let split_right = self
            .button(
                "split-right",
                Icon::Columns2,
                "workbench-pane-split-right",
                Some("pane.split_right"),
                &ui,
            )
            .on_click(move |_, window, cx| {
                pane_toolbar::dispatch("pane.split_right", Source::Mouse, window, cx)
            });
        let more = self
            .button(
                "pane-menu",
                Icon::Ellipsis,
                "workbench-pane-more-actions",
                None,
                &ui,
            )
            .on_click(cx.listener(|pane, _, window, cx| {
                pane.request(ToolbarRequest::PaneCommands, window, cx)
            }));
        let strip = div()
            .id("pane-actions")
            .flex_none()
            .flex()
            .items_center()
            .gap(gpui::px(2.))
            .px_1()
            .h(TAB_HEIGHT)
            .bg(chrome)
            .border_b_1()
            .border_color(ui.border)
            .children(toggle)
            .children(side)
            .child(tab_list)
            .child(split_right)
            .child(more);
        #[cfg(test)]
        let strip = gpui::StatefulInteractiveElement::track_scroll(strip, &self.actions);
        div()
            .flex()
            .flex_none()
            .w_full()
            .h(TAB_HEIGHT)
            .on_drop(self.state.on_drop(cx))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .child(tab_bar)
                    .child(self.state.record_tab_bar_bounds()),
            )
            .child(strip)
    }

    /// The crumbs; nothing while hidden. Back and forward are the title
    /// bar's.
    fn toolbar_row(&mut self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        #[cfg(test)]
        {
            self.drawn_crumbs.clear();
            self.crumb_colors.clear();
            self.crumb_icon_colors.clear();
        }
        if !self.toolbar.visible {
            return None;
        }
        let ui = fe_ui::ui_theme(cx);
        let crumbs = self.crumbs(cx);
        #[cfg(test)]
        {
            // A bundled icon; what's drawn, an asset too, is named by the
            // crumb's `crumb-icon:` selector.
            self.drawn_crumbs = crumbs
                .iter()
                .map(|crumb| {
                    let icon = crumb.icon.as_ref().and_then(fe_ui::IconRef::bundled);
                    (crumb.label.to_string(), crumb.kind, icon)
                })
                .collect();
            self.crumb_colors = crumbs.iter().map(|crumb| crumb.label_color(cx)).collect();
            self.crumb_icon_colors = crumbs.iter().map(|crumb| crumb.icon_color).collect();
        }
        let toolbar = div()
            .flex_none()
            .flex()
            .items_center()
            .gap_1()
            .px_1()
            .w_full()
            .h(TOOLBAR_HEIGHT)
            .overflow_hidden()
            .bg(ui.panel_background)
            .border_b_1()
            .border_color(ui.border)
            .debug_selector(|| "pane-toolbar".into())
            // A tab dropped here goes where the marker in the tab bar says.
            .on_drop(self.state.on_drop(cx))
            .child(Breadcrumbs::new(crumbs, &ui));
        Some(toolbar)
    }

    /// A button named, with a tooltip saying so, by the message `title`,
    /// the tooltip with `command`'s key.
    fn button(
        &self,
        id: &'static str,
        icon: Icon,
        title: &'static str,
        command: Option<&'static str>,
        ui: &UiTheme,
    ) -> IconButton {
        #[cfg(test)]
        let last_tooltip = self.last_tooltip.clone();
        let title = tr!(title);
        IconButton::new(id, icon, title.clone(), ui).tooltip(fe_ui::tooltip_with_live_shortcut(
            title,
            move |cx| command.and_then(|command| pane_toolbar::shortcut(command, cx)),
            move |_text| {
                #[cfg(test)]
                last_tooltip.replace(Some(_text));
            },
        ))
    }

    /// The path crumbs of the file being read or that failed to be read,
    /// or else of the active item's ([`kiln_shell::PaneItem::path`]), then
    /// the item's own crumbs, then the symbol chain if it's of the editor
    /// shown.
    fn crumbs(&self, cx: &mut Context<Self>) -> Vec<Crumb> {
        let Some(path) = self.crumb_path(cx) else {
            return Vec::new();
        };
        let path = path.as_deref();
        // Only an editor buffer with no file is "untitled". A diff view with
        // no working file on its right (HEAD against the index, a commit's
        // change) is named by its tab's title, as is any other item with no
        // file (Settings, Keyboard Shortcuts).
        let titled = (path.is_none() && self.opening.is_none() && self.error.is_none())
            .then(|| self.state.active_item())
            .flatten()
            .filter(|item| item.downcast_ref::<EditorView>().is_none())
            .map(|item| {
                (
                    item.tab_title(cx),
                    item.downcast_ref::<DiffView>().is_some(),
                )
            });
        let path_crumbs = match titled {
            Some((title, file)) => vec![kiln_shell::crumbs::PathCrumb {
                label: title,
                dir: None,
                file,
            }],
            None => pane_toolbar::path_crumbs(path, self.toolbar.root.as_deref()),
        };
        let mut crumbs: Vec<_> =
            path_crumbs
                .into_iter()
                .map(|crumb| {
                    let kind = if crumb.file {
                        CrumbKind::File
                    } else {
                        CrumbKind::Path
                    };
                    let mut element = Crumb::new(crumb.label.clone(), kind);
                    if crumb.file {
                        element = element.icon(file_icon_ref(&crumb.label));
                    }
                    let Some(request) = entries_request(&crumb, path) else {
                        return element;
                    };
                    element.on_click(cx.listener(move |pane, _, window, cx| {
                        pane.request(request.clone(), window, cx)
                    }))
                })
                .collect();
        if let Some(item) = self.state.active_item()
            && self.opening.is_none()
            && self.error.is_none()
        {
            let pane = cx.entity().downgrade();
            crumbs.extend(item.breadcrumbs(cx).into_iter().map(|mut crumb| {
                // Focus the item first, so focus goes back to it once a
                // picker the click opens is dismissed.
                crumb.on_click = crumb.on_click.map(|on_click| {
                    let pane = pane.clone();
                    Rc::new(move |window: &mut Window, cx: &mut App| {
                        if let Some(pane) = pane.upgrade() {
                            let target = pane.read(cx).focus_target(cx);
                            window.focus(&target, cx);
                        }
                        on_click(window, cx);
                    }) as kiln_shell::item::CrumbClick
                });
                crumb.into_crumb()
            }));
        }
        let chain = &self.toolbar.symbols;
        let editor = self
            .active_editor()
            .filter(|editor| chain.editor == Some(editor.entity_id()));
        if let Some(editor) = editor {
            let shown = editor.read(cx);
            let colors: Vec<_> = (chain.items.iter())
                .map(|(_, _, kind)| pane_toolbar::symbol_color(*kind, shown))
                .collect();
            let palette = fe_gpui::editor_palette(cx);
            for ((_, name, kind), color) in chain.items.iter().zip(colors) {
                let mut crumb = Crumb::new(name.clone(), CrumbKind::Symbol)
                    .icon(crate::outline_panel::symbol_icon(*kind))
                    .color(color)
                    .on_click(
                        cx.listener(|pane, _, window, cx| pane.open_quick_outline(window, cx)),
                    );
                if let Some(tint) = crate::outline_panel::symbol_tint(*kind, &palette) {
                    crumb = crumb.icon_color(tint);
                }
                crumbs.push(crumb);
            }
        }
        crumbs
    }

    /// The path the crumbs start from: the file being read or that failed
    /// to be read, or else the active item's, which is `Some(None)` for an
    /// item with none (untitled, Settings). None with no item.
    fn crumb_path(&self, cx: &App) -> Option<Option<PathBuf>> {
        match (&self.opening, &self.error) {
            (Some(path), _) | (None, Some((path, _))) => Some(Some(path.clone())),
            (None, None) => self.state.active_item().map(|item| {
                let diff = item.downcast_ref::<DiffView>();
                item.path(cx).or_else(|| {
                    diff.and_then(|diff| {
                        diff.read(cx)
                            .right()
                            .read(cx)
                            .model()
                            .path()
                            .map(Path::to_owned)
                    })
                })
            }),
        }
    }

    /// `workbench.pick_breadcrumb_path`: opens the picker the file's crumb
    /// opens, its folder's entries with the file selected, whether or not
    /// the breadcrumbs show. False, doing nothing, if the active item has
    /// no file.
    pub(crate) fn pick_breadcrumb_path(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(Some(path)) = self.crumb_path(cx) else {
            return false;
        };
        let crumbs = pane_toolbar::path_crumbs(Some(&path), self.toolbar.root.as_deref());
        let request = (crumbs.iter().rev()).find_map(|crumb| entries_request(crumb, Some(&path)));
        let Some(request) = request else {
            return false;
        };
        self.request(request, window, cx);
        true
    }

    /// `workbench.pick_breadcrumb_symbol`: opens the picker a symbol crumb
    /// opens, Structure's quick outline of the pane's editor, whether or
    /// not the breadcrumbs show. False, doing nothing, if the pane shows no
    /// editor.
    pub(crate) fn pick_breadcrumb_symbol(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.opening.is_some() || self.error.is_some() || self.active_editor().is_none() {
            return false;
        }
        self.open_quick_outline(window, cx);
        true
    }

    /// A symbol crumb's click: Structure's quick outline
    /// ([`pane_toolbar::QUICK_OUTLINE`]) for the pane's editor, focused first
    /// so the outline lists its symbols and focus goes back to it once the
    /// outline is dismissed.
    fn open_quick_outline(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus_target(cx), cx);
        pane_toolbar::dispatch(pane_toolbar::QUICK_OUTLINE, Source::Mouse, window, cx);
    }

    /// A toolbar click asks the workbench for `request`, the active editor
    /// focused first, so focus goes back to it once the picker opened is
    /// dismissed.
    fn request(&mut self, request: ToolbarRequest, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus_target(cx), cx);
        if matches!(request, ToolbarRequest::PaneCommands) {
            let stack = kiln::platform::keys::context_stack(&window.context_stack(), cx);
            self.menu_context = Some(stack);
        }
        cx.emit(request);
    }

    /// The context the pane menu reads its keys in: the focused element's
    /// as "…" was last clicked, else the workbench's editor's.
    pub(crate) fn menu_context(&self) -> ContextStack {
        (self.menu_context.clone()).unwrap_or_else(pane_toolbar::editor_context)
    }
}

/// What a click on path crumb `crumb` asks for: its folder's entries, the
/// file selected if it's the file's crumb, `path` being the file's. None
/// for a crumb with no folder.
fn entries_request(
    crumb: &kiln_shell::crumbs::PathCrumb,
    path: Option<&Path>,
) -> Option<ToolbarRequest> {
    let dir = crumb.dir.clone()?;
    let select = (crumb.file)
        .then(|| path.and_then(Path::file_name).map(ToOwned::to_owned))
        .flatten();
    Some(ToolbarRequest::Entries { dir, select })
}

#[cfg(test)]
#[path = "editorconfig_tests.rs"]
mod editorconfig_tests;

#[cfg(test)]
#[path = "editorconfig_save_tests.rs"]
mod editorconfig_save_tests;

#[cfg(test)]
#[path = "editorconfig_charset_tests.rs"]
mod editorconfig_charset_tests;

#[cfg(test)]
#[path = "editorconfig_reload_tests.rs"]
mod editorconfig_reload_tests;

#[cfg(test)]
#[path = "preview_tab_tests.rs"]
mod preview_tab_tests;

#[cfg(test)]
#[path = "large_file_tests.rs"]
mod large_file_tests;

#[cfg(test)]
#[path = "large_file_edit_tests.rs"]
mod large_file_edit_tests;

/// `editor.auto_close_pairs` reaches the open editors' models on a reload,
/// and those opened after it.
#[cfg(test)]
mod auto_close_tests {
    use std::sync::Arc;

    use fe_buffer::Buffer;
    use fe_config::Settings;
    use gpui::{TestAppContext, VisualTestContext};

    use super::*;
    use crate::{Launch, Workbench};

    fn reload(workbench: &Entity<Workbench>, on: bool, cx: &mut VisualTestContext) {
        let mut settings = Settings::default();
        settings.editor.auto_close_pairs = on;
        let mut previous = Settings::default();
        previous.editor.auto_close_pairs = !on;
        let event = SettingsEvent {
            settings: Arc::new(settings),
            previous: Arc::new(previous),
            diagnostics: Vec::new(),
        };
        workbench.update(cx, |workbench, cx| workbench.reload_settings(&event, cx));
        cx.run_until_parked();
    }

    /// Each editor's model's [`EditorModel::auto_close`], pane by pane.
    fn auto_close(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) -> Vec<bool> {
        workbench.read_with(cx, |workbench, cx| {
            (workbench.pane_group(cx).panes().iter())
                .flat_map(|pane| pane.read(cx).tabs().to_vec())
                .filter_map(|tab| Some(tab.editor()?.read(cx).model().auto_close()))
                .collect()
        })
    }

    #[gpui::test]
    fn reload_reaches_open_and_new_editors(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.rs");
        std::fs::write(&path, "f\n").unwrap();
        std::fs::write(dir.path().join("b.rs"), "g\n").unwrap();
        let launch = Launch {
            root: Some(dir.path().to_owned()),
            file: Some((path, Some(Buffer::from_file_contents("f\n").into()))),
        };
        let (workbench, cx, _) = crate::tests::open(cx, launch);
        assert_eq!(auto_close(&workbench, cx), [true]);

        reload(&workbench, false, cx);
        assert_eq!(auto_close(&workbench, cx), [false]);
        // A file opened since opens as the settings now say.
        let pane = workbench.read_with(cx, |workbench, cx| {
            workbench.pane_group(cx).panes()[0].clone()
        });
        let b = dir.path().join("b.rs");
        cx.update(|window, cx| pane.update(cx, |pane, cx| pane.open(b, window, cx)));
        cx.run_until_parked();
        assert_eq!(auto_close(&workbench, cx), [false, false]);

        reload(&workbench, true, cx);
        assert_eq!(auto_close(&workbench, cx), [true, true]);
    }
}

/// Tab transitions, noted as they happen for the vim buffer registry.
mod vim_log {
    pub(crate) use crate::workbench::vim_host::vim_buffers::{Kind, record};
}
