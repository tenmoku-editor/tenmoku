//! The Databases panel: the user's saved database connections
//! ([`crate::databases_store`]) in the sidebar, each expanding into its
//! schema. `database.show` shows it, made the first time it runs and on
//! the rail from its first showing, as Lean Goals is. A remote window
//! doesn't offer it (`LOCAL_ONLY` in `dock.rs`): its `database.*` commands
//! show a notice there instead ([`Workbench::refuse_remote_databases`]).
//!
//! - **The tree** is kiln-ui's [`Tree`] over [`SchemaTree`]: each
//!   connection, badged `read-only` or `production`; under it each database
//!   (`main`, attached ones) when it has more than one; then Tables and
//!   Views; each table, its detail counting its columns; then its Columns
//!   (`name  TYPE PK NOT NULL = default`), Indexes (`name  (a, b) UNIQUE`)
//!   and Triggers. A connection's schema is read the first time it's
//!   expanded, "Loading…" showing until it comes; a failure is the
//!   connection's detail, on the error tone, and Refresh tries again.
//! - **Empty**, it says so, with a button that adds a SQLite file.
//! - **Commands** (`database.*`, in `workbench_commands.rs`) act on the
//!   selected node's connection, or say to select one first. The header's ⋯
//!   menu offers them. Enter or a double click on a table or view opens its
//!   rows ([`OPEN_TABLE`], `sql_run.rs`). The two toggles, of the read-only
//!   and production flags, act on the active SQL file's connection too.
//! - **Rename** opens a name field over the tree (kiln-ui's [`TextField`],
//!   as the project tree's rename has): Enter renames, Escape or leaving
//!   it doesn't.

use std::rc::Rc;

use fe_db::{ColumnInfo, Index, Schema, SchemaDb, Table};
use fe_ui::{
    ActiveTheme as _, BadgeTone, Button, EmptyState, Icon, MenuEntry, MenuInput, PopupMenu, Role,
    TextField, TextFieldEvent, Tree, TreeEvent, TreeModel,
};
use gpui::{
    Anchor, AnyElement, App, AppContext as _, Bounds, ClipboardItem, Context, Entity, FocusHandle,
    Focusable, InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, Pixels,
    Point, Render, SharedString, Styled as _, Subscription, WeakEntity, Window, anchored, deferred,
    div, point, px,
};
use kiln_l10n::{text, tr, verbatim};
use kiln_shell::PaneAction;

use crate::{
    Workbench,
    databases_store::{self, Connection, DatabasesStore, SchemaState},
    dock::{DockOp, SidebarPanel},
    sql_run,
    workbench::toast::Toast,
};

/// The panel in the sidebar: on the rail once it has shown; focused when
/// shown. Its title row says "Databases", from the catalogue.
pub(crate) const SIDEBAR: SidebarPanel = SidebarPanel {
    panel: crate::DockPanel::new("databases"),
    name: verbatim!("Databases"),
    icon: Icon::Database,
    show_command: "database.show",
    show_op: DockOp::ShowDatabases,
    order: 110,
    always_on_rail: false,
    focus_on_show: true,
};

/// The header's ⋯ button: its action id.
pub(crate) const MENU_BUTTON: &str = "databases-menu";

/// The panel's key context.
const KEY_CONTEXT: &str = "databases_panel";

/// The empty state's selector.
pub(crate) const EMPTY_SELECTOR: &str = "databases-empty";

/// Opens the selected table's rows ([`crate::sql_run`]).
pub(crate) const OPEN_TABLE: &str = "database.open_table";

/// Tables or views.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Kind {
    Tables,
    Views,
}

/// A table's or view's lists.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Section {
    Columns,
    Indexes,
    Triggers,
}

/// A table or view of a database of a connection.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct TableAt {
    pub(crate) connection: String,
    pub(crate) db: String,
    pub(crate) kind: Kind,
    pub(crate) table: String,
}

/// A node of the tree, by what it names, so the selection and what's
/// expanded follow it as the schema is read again.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Node {
    /// A connection, by id.
    Connection(String),
    /// "Loading…", under a connection whose schema is being read.
    Loading(String),
    /// A database of a connection with more than one.
    Database {
        connection: String,
        db: String,
    },
    Group {
        connection: String,
        db: String,
        kind: Kind,
    },
    Table(TableAt),
    Section(TableAt, Section),
    Column(TableAt, String),
    Index(TableAt, String),
    Trigger(TableAt, String),
}

impl Node {
    /// The connection it's under, or is.
    pub(crate) fn connection(&self) -> &str {
        match self {
            Node::Connection(id) | Node::Loading(id) => id,
            Node::Database { connection, .. } | Node::Group { connection, .. } => connection,
            Node::Table(at)
            | Node::Section(at, _)
            | Node::Column(at, _)
            | Node::Index(at, _)
            | Node::Trigger(at, _) => &at.connection,
        }
    }
}

/// A connection as the tree shows it.
#[derive(Clone, Debug)]
struct Shown {
    connection: Connection,
    schema: SchemaState,
}

/// What the tree shows: the store's connections and their schemas as of
/// its last change ([`DatabasesPanel::sync`]).
#[derive(Default)]
pub(crate) struct SchemaTree {
    shown: Vec<Shown>,
}

impl SchemaTree {
    fn shown(&self, id: &str) -> Option<&Shown> {
        self.shown.iter().find(|shown| shown.connection.id == id)
    }

    /// Connection `id`'s schema, as last read or while it's read again.
    fn schema(&self, id: &str) -> Option<&Schema> {
        match &self.shown(id)?.schema {
            SchemaState::Read(schema) | SchemaState::Loading(Some(schema)) => Some(schema),
            _ => None,
        }
    }

    fn db(&self, connection: &str, db: &str) -> Option<&SchemaDb> {
        (self.schema(connection)?.databases.iter()).find(|shown| shown.name == db)
    }

    fn table(&self, at: &TableAt) -> Option<&Table> {
        let db = self.db(&at.connection, &at.db)?;
        let tables = match at.kind {
            Kind::Tables => &db.tables,
            Kind::Views => &db.views,
        };
        tables.iter().find(|table| table.name == at.table)
    }

    /// The databases the tree shows of `schema`: `temp` only once something
    /// is in it.
    fn databases(schema: &Schema) -> impl Iterator<Item = &SchemaDb> {
        (schema.databases.iter()).filter(|db| {
            !db.name.eq_ignore_ascii_case(verbatim!("temp"))
                || !(db.tables.is_empty() && db.views.is_empty())
        })
    }

    fn groups(connection: &str, db: &str) -> Vec<Node> {
        [Kind::Tables, Kind::Views]
            .map(|kind| Node::Group {
                connection: connection.to_owned(),
                db: db.to_owned(),
                kind,
            })
            .into()
    }

    /// What Copy Name copies of `node`: its identifier, or for a heading
    /// the name of what it's under.
    pub(crate) fn name(&self, node: &Node) -> Option<String> {
        Some(match node {
            Node::Connection(id) | Node::Loading(id) => self.shown(id)?.connection.name.clone(),
            Node::Database { db, .. } | Node::Group { db, .. } => db.clone(),
            Node::Table(at) | Node::Section(at, _) => at.table.clone(),
            Node::Column(_, name) | Node::Index(_, name) | Node::Trigger(_, name) => name.clone(),
        })
    }
}

/// A column's detail: its declared type, then `PK`, `NOT NULL` and
/// `= default` as they apply.
fn column_detail(column: &ColumnInfo) -> String {
    let mut parts = Vec::new();
    if !column.decl_type.is_empty() {
        parts.push(column.decl_type.clone());
    }
    if column.primary_key > 0 {
        parts.push(verbatim!("PK").to_owned());
    }
    if column.not_null {
        parts.push(verbatim!("NOT NULL").to_owned());
    }
    if let Some(default) = &column.default {
        parts.push(["=", default.as_str()].join(" "));
    }
    parts.join(" ")
}

/// An index's detail: its columns in parentheses, an expression as `…`,
/// then `UNIQUE` if it is.
fn index_detail(index: &Index) -> String {
    let columns: Vec<&str> = (index.columns.iter())
        .map(|column| match column.is_empty() {
            true => "…",
            false => column,
        })
        .collect();
    let mut detail = format!("({})", columns.join(", "));
    if index.unique {
        detail.push(' ');
        detail.push_str(verbatim!("UNIQUE"));
    }
    detail
}

impl TreeModel for SchemaTree {
    type Id = Node;

    fn roots(&self) -> Vec<Node> {
        (self.shown.iter())
            .map(|shown| Node::Connection(shown.connection.id.clone()))
            .collect()
    }

    fn children(&self, node: &Node) -> Vec<Node> {
        match node {
            Node::Connection(id) => {
                let Some(shown) = self.shown(id) else {
                    return Vec::new();
                };
                let schema = match &shown.schema {
                    SchemaState::Unread | SchemaState::Loading(None) => {
                        return vec![Node::Loading(id.clone())];
                    }
                    SchemaState::Failed(_) => return Vec::new(),
                    SchemaState::Read(schema) | SchemaState::Loading(Some(schema)) => schema,
                };
                let dbs: Vec<&SchemaDb> = Self::databases(schema).collect();
                match dbs.as_slice() {
                    [] => Vec::new(),
                    [db] => Self::groups(id, &db.name),
                    _ => (dbs.iter())
                        .map(|db| Node::Database {
                            connection: id.clone(),
                            db: db.name.clone(),
                        })
                        .collect(),
                }
            }
            Node::Loading(_) => Vec::new(),
            Node::Database { connection, db } => Self::groups(connection, db),
            Node::Group {
                connection,
                db,
                kind,
            } => {
                let Some(shown) = self.db(connection, db) else {
                    return Vec::new();
                };
                let tables = match kind {
                    Kind::Tables => &shown.tables,
                    Kind::Views => &shown.views,
                };
                (tables.iter())
                    .map(|table| {
                        Node::Table(TableAt {
                            connection: connection.clone(),
                            db: db.clone(),
                            kind: *kind,
                            table: table.name.clone(),
                        })
                    })
                    .collect()
            }
            Node::Table(at) => {
                let Some(table) = self.table(at) else {
                    return Vec::new();
                };
                let mut sections = vec![Node::Section(at.clone(), Section::Columns)];
                if !table.indexes.is_empty() {
                    sections.push(Node::Section(at.clone(), Section::Indexes));
                }
                if !table.triggers.is_empty() {
                    sections.push(Node::Section(at.clone(), Section::Triggers));
                }
                sections
            }
            Node::Section(at, section) => {
                let Some(table) = self.table(at) else {
                    return Vec::new();
                };
                let at = at.clone();
                match section {
                    Section::Columns => (table.columns.iter())
                        .map(|column| Node::Column(at.clone(), column.name.clone()))
                        .collect(),
                    Section::Indexes => (table.indexes.iter())
                        .map(|index| Node::Index(at.clone(), index.name.clone()))
                        .collect(),
                    Section::Triggers => (table.triggers.iter())
                        .map(|trigger| Node::Trigger(at.clone(), trigger.clone()))
                        .collect(),
                }
            }
            Node::Column(..) | Node::Index(..) | Node::Trigger(..) => Vec::new(),
        }
    }

    fn is_parent(&self, node: &Node) -> bool {
        match node {
            // Read once expanded.
            Node::Connection(id) => (self.shown(id))
                .is_some_and(|shown| !matches!(shown.schema, SchemaState::Failed(_))),
            _ => !self.children(node).is_empty(),
        }
    }

    fn label(&self, node: &Node) -> SharedString {
        match node {
            Node::Connection(id) => (self.shown(id))
                .map(|shown| shown.connection.name.clone().into())
                .unwrap_or_default(),
            Node::Loading(_) => tr!("workbench-databases-loading"),
            Node::Database { db, .. } => db.clone().into(),
            Node::Group { kind, .. } => match kind {
                Kind::Tables => tr!("workbench-databases-tables"),
                Kind::Views => tr!("workbench-databases-views"),
            },
            Node::Table(at) => at.table.clone().into(),
            Node::Section(_, section) => match section {
                Section::Columns => tr!("workbench-databases-columns-heading"),
                Section::Indexes => tr!("workbench-databases-indexes"),
                Section::Triggers => tr!("workbench-databases-triggers"),
            },
            Node::Column(_, name) | Node::Index(_, name) | Node::Trigger(_, name) => {
                name.clone().into()
            }
        }
    }

    fn icon(&self, node: &Node, expanded: bool) -> Option<Icon> {
        Some(match node {
            Node::Connection(_) | Node::Database { .. } => Icon::Database,
            Node::Loading(_) => return None,
            Node::Group { .. } | Node::Section(..) => match expanded {
                true => Icon::FolderOpen,
                false => Icon::Folder,
            },
            Node::Table(at) => match at.kind {
                Kind::Tables => Icon::Table,
                Kind::Views => Icon::Eye,
            },
            Node::Column(at, name) => {
                let key = (self.table(at)?.columns.iter())
                    .any(|column| column.name == *name && column.primary_key > 0);
                match key {
                    true => Icon::KeyRound,
                    false => Icon::Columns2,
                }
            }
            Node::Index(..) => Icon::ListTree,
            Node::Trigger(..) => Icon::Play,
        })
    }

    /// The text after `node`'s label: a failure for a connection, a count of
    /// columns for a table, a column's type and constraints, an index's
    /// columns.
    fn detail(&self, node: &Node) -> Option<(SharedString, BadgeTone)> {
        match node {
            Node::Connection(id) => match &self.shown(id)?.schema {
                SchemaState::Failed(error) => Some((error.clone().into(), BadgeTone::Error)),
                _ => None,
            },
            Node::Table(at) => {
                let count = self.table(at)?.columns.len();
                Some((
                    tr!("workbench-databases-columns", count = count),
                    BadgeTone::Neutral,
                ))
            }
            Node::Column(at, name) => {
                let column = (self.table(at)?.columns.iter()).find(|c| c.name == *name)?;
                Some((column_detail(column).into(), BadgeTone::Neutral))
            }
            Node::Index(at, name) => {
                let index = (self.table(at)?.indexes.iter()).find(|i| i.name == *name)?;
                Some((index_detail(index).into(), BadgeTone::Neutral))
            }
            _ => None,
        }
    }

    /// A connection's badge: `production`, else `read-only`, if either.
    fn badge(&self, node: &Node) -> Option<(SharedString, BadgeTone)> {
        let Node::Connection(id) = node else {
            return None;
        };
        let connection = &self.shown(id)?.connection;
        if connection.production {
            Some((tr!("workbench-databases-production"), BadgeTone::Error))
        } else if connection.read_only {
            Some((tr!("workbench-databases-read-only"), BadgeTone::Neutral))
        } else {
            None
        }
    }
}

/// An entry of the ⋯ menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MenuItem {
    Add,
    Refresh,
    Rename,
    CopyName,
    Remove,
}

impl MenuItem {
    /// The command it runs, whose title it shows.
    pub(crate) fn command(self) -> &'static str {
        match self {
            MenuItem::Add => "database.add_sqlite",
            MenuItem::Refresh => "database.refresh",
            MenuItem::Rename => "database.rename",
            MenuItem::CopyName => "database.copy_name",
            MenuItem::Remove => "database.remove",
        }
    }

    /// Whether it needs a selected node.
    fn needs_selection(self) -> bool {
        self != MenuItem::Add
    }
}

/// The ⋯ menu's entries; `None` is a separator.
const MENU: [Option<MenuItem>; 7] = [
    Some(MenuItem::Add),
    None,
    Some(MenuItem::Refresh),
    Some(MenuItem::Rename),
    Some(MenuItem::CopyName),
    None,
    Some(MenuItem::Remove),
];

/// The open ⋯ menu.
struct OpenMenu {
    menu: PopupMenu,
    /// Where it hangs from, in the window.
    at: Point<Pixels>,
    /// The ⋯ button's bounds, whose own click closes it.
    opener: Option<Bounds<Pixels>>,
}

/// The open rename field.
struct Rename {
    connection: String,
    input: Entity<TextField>,
    _subscriptions: [Subscription; 2],
}

pub(crate) struct DatabasesPanel {
    store: Entity<DatabasesStore>,
    tree: Entity<Tree<SchemaTree>>,
    menu: Option<OpenMenu>,
    rename: Option<Rename>,
    this: WeakEntity<Self>,
    _subscriptions: [Subscription; 2],
}

impl DatabasesPanel {
    pub(crate) fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let store = databases_store::store(cx);
        let tree = cx.new(|cx| Tree::new(SchemaTree::default(), cx));
        let subscriptions = [
            cx.observe(&store, |panel, _, cx| panel.sync(cx)),
            cx.subscribe_in(&tree, window, |panel, _, event, window, cx| {
                panel.on_tree(event, window, cx)
            }),
        ];
        let mut panel = Self {
            store,
            tree,
            menu: None,
            rename: None,
            this: cx.weak_entity(),
            _subscriptions: subscriptions,
        };
        panel.sync(cx);
        panel
    }

    pub(crate) fn title(&self, _: &App) -> SharedString {
        tr!("workbench-databases-title")
    }

    /// The store changed: the tree shows its connections and schemas now.
    fn sync(&mut self, cx: &mut Context<Self>) {
        let store = self.store.read(cx);
        let shown = (store.connections().iter())
            .map(|connection| Shown {
                connection: connection.clone(),
                schema: store.schema_state(&connection.id),
            })
            .collect();
        self.tree.update(cx, |tree, cx| {
            tree.model_mut().shown = shown;
            tree.model_changed(cx);
        });
        if (self.rename.as_ref())
            .is_some_and(|rename| self.store.read(cx).connection(&rename.connection).is_none())
        {
            self.rename = None;
        }
        cx.notify();
    }

    /// A connection expanded is read, the first time; a right click opens
    /// the ⋯ menu's items at the pointer.
    fn on_tree(&mut self, event: &TreeEvent<Node>, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            TreeEvent::Expanded(Node::Connection(id)) => {
                (self.store).update(cx, |store, cx| store.load(id, cx));
            }
            // A right click: the ⋯ menu, at the pointer.
            TreeEvent::ContextMenu(_, at) => self.open_menu(*at, None, window, cx),
            // Enter, or a double click, on a table or view opens its rows.
            // Once the panel's update is over: the command reads it.
            TreeEvent::Confirmed(Node::Table(_)) => {
                window.defer(cx, |window, cx| {
                    kiln_shell::dock::run_action(OPEN_TABLE, window, cx)
                });
            }
            // Enter on another node with children opens or closes it.
            TreeEvent::Confirmed(node) => {
                let expanded = self.tree.read(cx).is_expanded(node);
                if self.tree.read(cx).model().is_parent(node) {
                    self.set_expanded(node, !expanded, cx);
                }
            }
            _ => {}
        }
    }

    /// Expands or collapses `node`, reading its schema if it's a connection
    /// expanded for the first time.
    pub(crate) fn set_expanded(&mut self, node: &Node, expanded: bool, cx: &mut Context<Self>) {
        if let (Node::Connection(id), true) = (node, expanded) {
            (self.store).update(cx, |store, cx| store.load(id, cx));
        }
        (self.tree).update(cx, |tree, cx| tree.set_expanded(node, expanded, cx));
    }

    /// Selects connection `id`, expanded: a connection just added.
    pub(crate) fn reveal_connection(&mut self, id: &str, cx: &mut Context<Self>) {
        let node = Node::Connection(id.to_owned());
        self.set_expanded(&node, true, cx);
        (self.tree).update(cx, |tree, cx| tree.set_selected(Some(&node), cx));
    }

    /// The selected node, if any.
    pub(crate) fn selected(&self, cx: &App) -> Option<Node> {
        self.tree.read(cx).selected_id().cloned()
    }

    /// The selected node's name ([`SchemaTree::name`]).
    pub(crate) fn selected_name(&self, cx: &App) -> Option<String> {
        let tree = self.tree.read(cx);
        tree.model().name(tree.selected_id()?)
    }

    /// Opens the name field for connection `id`, its name selected.
    pub(crate) fn start_rename(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(name) = (self.store.read(cx).connection(id)).map(|c| c.name.clone()) else {
            return;
        };
        let input = cx.new(|cx| {
            let mut input = TextField::new(window, cx)
                .placeholder(text!("workbench-databases-new-name"))
                .text(&name);
            input.set_selection(0, name.len(), cx);
            input
        });
        let focus = input.focus_handle(cx);
        let submitted = cx.subscribe_in(&input, window, |panel, _, event, window, cx| {
            if *event == TextFieldEvent::Submitted {
                panel.commit_rename(window, cx);
            }
        });
        let input_id = input.entity_id();
        let blur = cx.on_blur(&focus, window, move |panel, _, cx| {
            if (panel.rename.as_ref()).is_some_and(|rename| rename.input.entity_id() == input_id) {
                panel.rename = None;
                cx.notify();
            }
        });
        self.rename = Some(Rename {
            connection: id.to_owned(),
            input,
            _subscriptions: [submitted, blur],
        });
        window.focus(&focus, cx);
        cx.notify();
    }

    /// Enter in the name field: renames, and gives the tree focus back.
    fn commit_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(rename) = self.rename.take() else {
            return;
        };
        let name = rename.input.read(cx).value().to_owned();
        (self.store).update(cx, |store, cx| store.rename(&rename.connection, &name, cx));
        window.focus(&self.tree.focus_handle(cx), cx);
        cx.notify();
    }

    /// Escape in the name field: closes it, renaming nothing.
    fn on_rename_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.key == "escape" && self.rename.take().is_some() {
            cx.stop_propagation();
            window.focus(&self.tree.focus_handle(cx), cx);
            cx.notify();
        }
    }

    /// The header's actions: ⋯, its menu.
    pub(crate) fn pane_actions(&self) -> Vec<PaneAction> {
        let (run, anchored) = (self.this.clone(), self.this.clone());
        vec![PaneAction {
            id: MENU_BUTTON,
            icon: Icon::Ellipsis,
            title: tr!("workbench-databases-more"),
            command: None,
            run: Rc::new(move |window, cx| {
                let at = point(px(8.), px(8.));
                (run.update(cx, |panel, cx| panel.toggle_menu(at, None, window, cx))).ok();
            }),
            anchored: Some(Rc::new(move |bounds, window, cx| {
                let at = bounds.bottom_left() + point(px(0.), px(2.));
                (anchored.update(cx, |panel, cx| {
                    panel.toggle_menu(at, Some(bounds), window, cx)
                }))
                .ok();
            })),
        }]
    }

    /// Opens the ⋯ menu at `at`, or closes it if it's open.
    pub(crate) fn toggle_menu(
        &mut self,
        at: Point<Pixels>,
        opener: Option<Bounds<Pixels>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match self.menu.take() {
            Some(open) => {
                open.menu.close(window, cx);
                cx.notify();
            }
            None => self.open_menu(at, opener, window, cx),
        }
    }

    /// Opens the menu at `at`, in place of one open: under the ⋯ button
    /// (`opener`, whose own click closes it), or at a right click.
    fn open_menu(
        &mut self,
        at: Point<Pixels>,
        opener: Option<Bounds<Pixels>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.menu = None;
        let selected = self.selected(cx).is_some();
        let entries = (MENU.iter())
            .map(|item| match item {
                Some(item) => MenuEntry::Item {
                    title: fe_command::l10n::command_label(item.command(), ""),
                    shortcut: None,
                },
                None => MenuEntry::Separator,
            })
            .collect();
        let disabled = (MENU.iter().enumerate())
            .filter(|(_, item)| item.is_some_and(|item| item.needs_selection() && !selected))
            .map(|(ix, _)| ix);
        let opener_focus = self.tree.focus_handle(cx);
        let menu = PopupMenu::new(entries)
            .disabled(disabled)
            .item_nodes()
            .take_focus(
                &opener_focus,
                verbatim!("databases_menu"),
                window,
                cx,
                |panel, _, cx| {
                    panel.menu = None;
                    cx.notify();
                },
            );
        self.menu = Some(OpenMenu { menu, at, opener });
        cx.notify();
    }

    /// What the open menu's keys and pointer ask.
    fn on_menu_input(&mut self, input: MenuInput, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = &self.menu else {
            return;
        };
        match input {
            MenuInput::Handled => cx.notify(),
            MenuInput::Chosen(ix) => {
                if let Some(open) = self.menu.take() {
                    open.menu.close(window, cx);
                }
                cx.notify();
                if let Some(item) = MENU.get(ix).copied().flatten() {
                    kiln_shell::dock::run_action(item.command(), window, cx);
                }
            }
            MenuInput::Escape => {
                if let Some(open) = self.menu.take() {
                    open.menu.close(window, cx);
                }
                cx.notify();
            }
            MenuInput::PressedOutside(at)
                if !open.opener.is_some_and(|opener| opener.contains(&at)) =>
            {
                if let Some(open) = self.menu.take() {
                    open.menu.close(window, cx);
                }
                cx.notify();
            }
            MenuInput::PressedOutside(_) => {}
        }
    }

    fn render_menu(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let open = self.menu.as_ref()?;
        let menu = open.menu.render(
            "databases-menu-panel",
            cx,
            |panel| Some(&mut panel.menu.as_mut()?.menu),
            Self::on_menu_input,
        );
        let menu = fe_ui::node(
            menu,
            window,
            cx,
            Role::Menu,
            tr!("workbench-databases-more"),
        );
        Some(
            deferred(
                anchored()
                    .position(open.at)
                    .anchor(Anchor::TopLeft)
                    .snap_to_window_with_margin(px(4.))
                    .child(menu),
            )
            .with_priority(1)
            .into_any_element(),
        )
    }

    fn empty_state(&self, cx: &App) -> EmptyState {
        let add = MenuItem::Add.command();
        EmptyState::new()
            .icon(Icon::Database)
            .heading(tr!("workbench-databases-empty"))
            .action(
                Button::new(
                    verbatim!("databases-add"),
                    text!("workbench-databases-add-sqlite"),
                )
                .small()
                .on_click(move |_, window, cx| kiln_shell::dock::run_action(add, window, cx)),
            )
            .selector(EMPTY_SELECTOR)
            .track_focus(&self.tree.focus_handle(cx))
    }
}

impl Focusable for DatabasesPanel {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.tree.focus_handle(cx)
    }
}

impl Render for DatabasesPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let ui = fe_ui::ui_theme(cx);
        let empty = self.store.read(cx).connections().is_empty();
        let rename = self.rename.as_ref().map(|rename| {
            div()
                .flex_none()
                .p_1()
                .border_b_1()
                .border_color(cx.theme().colors.border.subtle)
                .on_key_down(cx.listener(Self::on_rename_key))
                .child(rename.input.clone())
        });
        let body = match empty {
            true => self.empty_state(cx).into_any_element(),
            false => div()
                .flex_1()
                .min_h_0()
                .child(self.tree.clone())
                .into_any_element(),
        };
        div()
            .key_context(KEY_CONTEXT)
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
            .children(rename)
            .child(body)
            .children(self.render_menu(window, cx))
    }
}

/// What runs once a connection is added: given its id.
pub(crate) type Added = dyn FnOnce(&mut Workbench, &str, &mut Window, &mut Context<Workbench>);

impl Workbench {
    /// In a remote window, which doesn't offer databases: shows "Databases
    /// aren't available in remote windows yet" and is true, the command not
    /// to be done.
    pub(crate) fn refuse_remote_databases(&mut self, cx: &mut Context<Self>) -> bool {
        let notice = crate::dock::remote_notice(DockOp::ShowDatabases);
        self.refuse_remote(DockOp::ShowDatabases, notice, cx)
    }

    /// The Databases panel, made now if it hasn't been.
    pub(crate) fn databases_panel(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<DatabasesPanel> {
        if let Some(panel) = self.dock().read(cx).databases() {
            return panel.clone();
        }
        let panel = cx.new(|cx| DatabasesPanel::new(window, cx));
        self.dock()
            .update(cx, |dock, cx| dock.set_databases(panel.clone(), cx));
        panel
    }

    /// `database.show`: shows the Databases panel, made now if it hasn't
    /// been.
    pub(crate) fn show_databases(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.refuse_remote_databases(cx) {
            return;
        }
        self.databases_panel(window, cx);
        self.run_dock_op(DockOp::ShowDatabases, window, cx);
    }

    /// `database.add_sqlite`: asks for a file and, if it's a SQLite
    /// database, adds it read-write, named after its stem, and shows it
    /// expanded. A file that isn't one is refused, with a notice.
    pub(crate) fn add_sqlite_database(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.add_sqlite_database_then(None, window, cx);
    }

    /// [`Workbench::add_sqlite_database`], then `added` with the new
    /// connection's id.
    pub(crate) fn add_sqlite_database_then(
        &mut self,
        added: Option<Box<Added>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.refuse_remote_databases(cx) {
            return;
        }
        let answer = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(tr!("workbench-databases-add-button")),
        });
        cx.spawn_in(window, async move |workbench, cx| {
            let path = match answer.await {
                Ok(Ok(Some(paths))) => paths.into_iter().next(),
                Ok(Ok(None)) | Err(_) => None,
                Ok(Err(error)) => {
                    log::warn!("the open panel failed: {error}");
                    None
                }
            };
            let Some(path) = path else {
                return;
            };
            let checked = path.clone();
            let is_sqlite = cx
                .background_spawn(async move { databases_store::is_sqlite(&checked) })
                .await;
            (workbench.update_in(cx, |workbench, window, cx| {
                if !is_sqlite {
                    let name = (path.file_name())
                        .map(|name| name.to_string_lossy().into_owned())
                        .unwrap_or_else(|| path.to_string_lossy().into_owned());
                    let notice = Toast::error(tr!("workbench-databases-not-sqlite", name = name));
                    workbench
                        .toasts
                        .update(cx, |layer, cx| layer.push(notice, cx));
                    return;
                }
                let store = databases_store::store(cx);
                let id = store.update(cx, |store, cx| store.add_sqlite(path, cx));
                let panel = workbench.databases_panel(window, cx);
                workbench.run_dock_op(DockOp::ShowDatabases, window, cx);
                panel.update(cx, |panel, cx| panel.reveal_connection(&id, cx));
                if let Some(added) = added {
                    added(workbench, &id, window, cx);
                }
            }))
            .ok();
        })
        .detach();
    }

    /// The node selected in the Databases panel, if it's been made; else
    /// "Select a connection first", and `None`. In a remote window, its
    /// notice, and `None`.
    pub(crate) fn selected_database_node(&mut self, cx: &mut Context<Self>) -> Option<Node> {
        if self.refuse_remote_databases(cx) {
            return None;
        }
        let selected =
            (self.dock().read(cx).databases()).and_then(|panel| panel.read(cx).selected(cx));
        if selected.is_none() {
            let notice = Toast::info(tr!("workbench-databases-select-first"));
            self.toasts.update(cx, |layer, cx| layer.push(notice, cx));
        }
        selected
    }

    /// The connection `database.toggle_*` act on: the panel's selected one
    /// while the panel has focus, else the active SQL file's, else the
    /// panel's selected one; with none, as [`Self::selected_database_node`].
    fn toggled_connection(&mut self, window: &Window, cx: &mut Context<Self>) -> Option<String> {
        if self.refuse_remote_databases(cx) {
            return None;
        }
        let in_panel = (self.dock().read(cx).databases())
            .is_some_and(|panel| panel.focus_handle(cx).contains_focused(window, cx));
        let editor = (self.active_editor(cx).cloned())
            .filter(|editor| !in_panel && sql_run::is_sql(editor.read(cx)));
        if let Some(connection) = editor.and_then(|editor| self.sql_connection(&editor, cx)) {
            return Some(connection.id);
        }
        let node = self.selected_database_node(cx)?;
        Some(node.connection().to_owned())
    }

    /// `database.toggle_read_only`.
    pub(crate) fn toggle_database_read_only(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(id) = self.toggled_connection(window, cx) {
            self.toggle_connection_read_only(&id, cx);
        }
    }

    /// `database.toggle_production`.
    pub(crate) fn toggle_database_production(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(id) = self.toggled_connection(window, cx) else {
            return;
        };
        let store = databases_store::store(cx);
        store.update(cx, |store, cx| {
            if let Some(production) = store.connection(&id).map(|c| c.production) {
                store.set_production(&id, !production, cx);
            }
        });
        cx.notify();
    }

    /// `database.remove`: forgets the selected node's connection, closing
    /// it; its file stays.
    pub(crate) fn remove_database(&mut self, cx: &mut Context<Self>) {
        let Some(node) = self.selected_database_node(cx) else {
            return;
        };
        let store = databases_store::store(cx);
        store.update(cx, |store, cx| store.remove(node.connection(), cx));
    }

    /// `database.rename`: names the selected node's connection in the
    /// panel's name field.
    pub(crate) fn rename_database(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(node) = self.selected_database_node(cx) else {
            return;
        };
        self.run_dock_op(DockOp::ShowDatabases, window, cx);
        if let Some(panel) = self.dock().read(cx).databases().cloned() {
            panel.update(cx, |panel, cx| {
                panel.start_rename(node.connection(), window, cx)
            });
        }
    }

    /// `database.refresh`: reads the selected node's connection's schema
    /// again, opening it again if it failed to open.
    pub(crate) fn refresh_database(&mut self, cx: &mut Context<Self>) {
        let Some(node) = self.selected_database_node(cx) else {
            return;
        };
        let store = databases_store::store(cx);
        store.update(cx, |store, cx| store.refresh(node.connection(), cx));
    }

    /// `database.copy_name`: puts the selected node's name on the
    /// clipboard: a connection's, a table's, a column's.
    pub(crate) fn copy_database_name(&mut self, cx: &mut Context<Self>) {
        if self.selected_database_node(cx).is_none() {
            return;
        }
        let name =
            (self.dock().read(cx).databases()).and_then(|panel| panel.read(cx).selected_name(cx));
        if let Some(name) = name {
            cx.write_to_clipboard(ClipboardItem::new_string(name));
        }
    }
}

#[cfg(test)]
impl DatabasesPanel {
    /// The visible rows as drawn: indented two spaces a level, each label
    /// then its detail, if any, two spaces after it, and its badge in
    /// brackets.
    pub(crate) fn rows(&self, cx: &App) -> Vec<String> {
        let tree = self.tree.read(cx);
        let model = tree.model();
        (tree.visible())
            .map(|(node, depth)| {
                let mut row = format!("{}{}", "  ".repeat(depth), model.label(node));
                if let Some((detail, _)) = model.detail(node) {
                    row.push_str(&format!("  {detail}"));
                }
                if let Some((badge, _)) = model.badge(node) {
                    row.push_str(&format!(" [{badge}]"));
                }
                row
            })
            .collect()
    }

    /// Selects `node`, as a click would.
    pub(crate) fn select(&mut self, node: &Node, cx: &mut Context<Self>) {
        (self.tree).update(cx, |tree, cx| tree.set_selected(Some(node), cx));
    }

    /// The rename field, if it's open.
    pub(crate) fn rename_input(&self) -> Option<Entity<TextField>> {
        Some(self.rename.as_ref()?.input.clone())
    }

    /// Whether the ⋯ menu is open.
    pub(crate) fn menu_open(&self) -> bool {
        self.menu.is_some()
    }
}
