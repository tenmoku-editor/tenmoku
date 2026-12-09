//! The status bar along the window's bottom edge, in B3
//! (`docs/design/design-system.md`, Workbench anatomy): the active item's
//! items, for an editor its vim mode, with vim on, on the left, as a pill
//! in its mode's colour (and `recording @a` beside it while a macro
//! records), and its cursor, selections, indentation, encoding, line
//! endings and language on the right ([`fe_gpui::pane_item::status`]); and
//! whatever items a host sets: on the left, after the mode, the error and
//! warning counts, each with its glyph (`problems_panel.rs`);
//! leftmost of all, while the window's folder isn't trusted, the
//! Restricted Mode pill ([`StatusItem::TRUST`], [`restricted_item`]);
//! on the right, first, the language server's (`lsp.rs`), and last the
//! notification bell ([`StatusItem::NOTIFICATIONS`], kept in step by
//! `notification_inbox_view.rs`). No branch: that is the title bar's
//! (`git_branch.rs`).
//!
//! Items are data ([`StatusItem`], fastedit's name for kiln-shell's
//! [`kiln_shell::StatusItem`], with the built-in items' ids), kept and
//! drawn by kiln-shell's [`kiln_shell::status`]: the host's over the
//! active item's ([`kiln_shell::PaneItem::status_items`]), sorted. Those
//! are computed from the item each time the bar renders, so nothing new is
//! tracked: the bar observes the item the workbench says is active
//! ([`StatusBar::set_active_item`]), and re-renders when it notifies, as
//! an editor does on every caret move and edit. The workbench embeds the
//! bar cached, so its other redraws reuse the bar's last frame.
//!
//! Each item is drawn at least as wide as it has been while the item
//! followed stays ([`kiln_shell::status::StatusWidths`]): the cursor item
//! narrowing from `Ln 10000, Col 120` back to `Ln 1, Col 1`, or the
//! language server's changing, moves no other item. Following another
//! item, as [`StatusBar::set_active_item`] does, lets the widths settle
//! afresh, even while vim's command line shows in the bar's place.
//!
//! While that editor has vim's command line open, the line shows in the
//! bar's place, even with the bar hidden: see [`vim_line`].
//!
//! A click on an editor's encoding item runs `workbench.change_encoding`
//! ([`crate::encoding_picker`]), which the editor's own items don't name.
//! A click on its LF/CRLF item runs `workbench.change_line_ending`
//! ([`crate::line_ending_picker`]), which that item names itself.
//!
//! Its commands, `view.toggle_status_bar` and `language.select`, are those
//! of [`init`]'s registry, in the workbench's [`crate::KEY_CONTEXT`], with
//! `vim_line.cancel` in the line's. Their handlers only name an op: the
//! workbench does it, or the line.

use std::rc::Rc;

use fe_command::{
    Actor, CommandTarget, ContextPredicate, Dispatched, Effect, Invocation, Registry,
};
use fe_gpui::{EditorView, commands::RunCommand, pane_item::status as built_in};
use fe_ui::{ActiveTheme as _, StatusBarFrame};
use gpui::{
    App, AppContext as _, Context, Entity, Global, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, Styled as _, Subscription, WeakEntity, Window, div,
};
use kiln_l10n::{tr, verbatim};
use kiln_shell::{
    ItemHandle, ItemId,
    status::{StatusItems, StatusWidths},
};

use crate::{
    encoding_picker::CHANGE_ENCODING,
    operations::Operations,
    operations_status::OperationsStatus,
    trust::{MANAGE_TRUST, Restricted},
};

pub(crate) use built_in::{language_label, plain_text};

pub use kiln_shell::StatusSide;

/// One item on the bar: kiln-shell's [`kiln_shell::StatusItem`] by
/// fastedit's name, which holds the built-in items' ids
/// ([`StatusItem::CURSOR`] …). Items sort by side, then by `priority`,
/// lower first, so left to right; then in the order they were set, the
/// built-in ones first.
#[derive(Clone, Debug, PartialEq)]
pub struct StatusItem {
    /// Distinct among the bar's items. The built-in ones' are
    /// [`StatusItem::CURSOR`] and the other consts on `StatusItem`.
    pub id: SharedString,
    pub side: StatusSide,
    pub priority: i32,
    pub text: SharedString,
    /// Run when the item is clicked, as a key would run it: dispatched to
    /// the focused element, and up to the workbench. An invocation with no
    /// context gets the focused element's then.
    pub command: Option<Invocation>,
}

impl From<StatusItem> for kiln_shell::StatusItem {
    fn from(item: StatusItem) -> Self {
        let StatusItem {
            id,
            side,
            priority,
            text,
            command,
        } = item;
        let kiln = Self::new(id, side, priority, text);
        match command {
            Some(command) => kiln.command(command),
            None => kiln,
        }
    }
}

/// The built-in items' ids, an editor's ([`fe_gpui::pane_item::status`]):
/// the vim mode on the left, the others on the right, in this order. A host
/// item set with one of them shows in that item's place.
impl StatusItem {
    /// `NORMAL`, `INSERT`, `REPLACE`, `VISUAL`, `VISUAL LINE` or `VISUAL
    /// BLOCK`, only with vim on: on the left, priority 0.
    pub const VIM_MODE: &str = built_in::VIM_MODE;
    /// `recording @a` while vim records a macro into register `a`: on the
    /// left, priority 5, beside the mode.
    pub const VIM_RECORDING: &str = verbatim!("vim_recording");
    /// Vim's last message, such as `E486: Pattern not found: zzz`, until
    /// the next key in the editor: on the left, priority 10.
    pub const VIM_MESSAGE: &str = built_in::VIM_MESSAGE;
    /// `Ln 12, Col 5`, then ` (17 selected)` or ` (3 selections)`: priority
    /// 100.
    pub const CURSOR: &str = built_in::CURSOR;
    /// `Spaces: 4`: priority 200.
    pub const INDENT: &str = built_in::INDENT;
    /// The file's encoding, such as `UTF-8`, `UTF-8 with BOM` or `windows-1252`;
    /// a click runs `workbench.change_encoding`: priority 300.
    pub const ENCODING: &str = built_in::ENCODING;
    /// `LF` or `CRLF`; a click on an editable one runs
    /// `workbench.change_line_ending`: priority 400.
    pub const LINE_ENDING: &str = built_in::LINE_ENDING;
    /// The language's name, `Plain Text`, or `…` while it loads; a click
    /// runs `language.select`: priority 500.
    pub const LANGUAGE: &str = built_in::LANGUAGE;
    /// `1 agent working` / `N agents working`, where the platform draws the
    /// title bar (the unified one has the chip): on the left, priority
    /// [`AGENTS_PRIORITY`], after the operation in progress.
    pub const AGENTS: &str = verbatim!("agents");
    /// The notification bell, an icon with no text, last on the right; a
    /// click runs `notifications.show`: priority [`BELL_PRIORITY`].
    pub const NOTIFICATIONS: &str = verbatim!("notifications");
    /// `Restricted Mode`, a pill in the `restricted` colours with the
    /// shield, while the window's folder isn't trusted; a click runs
    /// `workbench.manage_trust`: leftmost on the left, priority
    /// [`RESTRICTED_PRIORITY`].
    pub const TRUST: &str = verbatim!("trust");
}

/// The Restricted Mode pill's priority: before every other item on the
/// left, the vim mode's included.
pub(crate) const RESTRICTED_PRIORITY: i32 = -1_000;

/// The Restricted Mode pill for `root`, which reviews its trust: the
/// shield and its label on the theme's `restricted` ground, with what it
/// means as its tooltip and its description to a screen reader.
pub(crate) fn restricted_item(root: &Restricted, cx: &App) -> kiln_shell::StatusItem {
    let restricted = &cx.theme().colors.restricted;
    let fill = kiln::ui::StatusFill {
        background: restricted.ground,
        foreground: restricted.text,
    };
    let label = Restricted::label();
    let detail = root.detail();
    let manage = Invocation::of(MANAGE_TRUST).expect("a valid command ID");
    kiln_shell::StatusItem::new(
        StatusItem::TRUST,
        StatusSide::Left,
        RESTRICTED_PRIORITY,
        label.clone(),
    )
    .icon(fe_ui::Icon::ShieldAlert)
    .fill(fill)
    .name(label)
    .description(detail.clone())
    .tooltip(detail)
    .command(manage)
}

/// The agents item's priority: after vim's message, which the operation in
/// progress precedes.
pub(crate) const AGENTS_PRIORITY: i32 = 20;

/// The agents item for `working` lanes Working, which opens the Agents
/// panel: the robot head and the text in the theme's `agent.base`, on its
/// soft ground, never the accent; none at zero.
pub(crate) fn agents_item(
    working: usize,
    agent: gpui::Hsla,
    soft: gpui::Hsla,
) -> Option<kiln_shell::StatusItem> {
    if working == 0 {
        return None;
    }
    let text = tr!("workbench-status-agents-working", count = working);
    let show = Invocation::of(crate::agents_panel::SHOW_COMMAND).expect("a valid command ID");
    let fill = kiln::ui::StatusFill {
        background: soft,
        foreground: agent,
    };
    Some(
        kiln_shell::StatusItem::new(
            StatusItem::AGENTS,
            StatusSide::Left,
            AGENTS_PRIORITY,
            text.clone(),
        )
        .icon(fe_ui::Icon::Bot)
        .fill(fill)
        .name(text)
        .command(show),
    )
}

/// The bell's priority: after every other item on the right.
pub(crate) const BELL_PRIORITY: i32 = 100_000;

/// The bell for an inbox with `needs_you` notifications waiting on the
/// user: the accent dot while there are any, and an accessible name and
/// tooltip that count them.
pub(crate) fn bell_item(needs_you: usize, focus: bool) -> kiln_shell::StatusItem {
    let name = match focus {
        true => tr!("workbench-inbox-bell-focus", count = needs_you),
        false => tr!("workbench-inbox-bell", count = needs_you),
    };
    let show = Invocation::of(crate::workbench::notification_inbox_view::SHOW)
        .expect("a valid command ID");
    kiln_shell::StatusItem::new(
        StatusItem::NOTIFICATIONS,
        StatusSide::Right,
        BELL_PRIORITY,
        SharedString::default(),
    )
    // The slash is Focus mode's: non-urgent toasts are held.
    .icon(match focus {
        true => fe_ui::Icon::BellOff,
        false => fe_ui::Icon::Bell,
    })
    .dot(needs_you > 0)
    .name(name.clone())
    .tooltip(name)
    .command(show)
}

/// The operations the bar shows, and their item.
struct Running {
    operations: Entity<Operations>,
    item: Entity<OperationsStatus>,
    /// Whether any were running at the last render: the bar redraws when
    /// that changes, the item itself when what it says does.
    shown: bool,
    _observe: Subscription,
}

#[derive(Default)]
pub struct StatusBar {
    /// The item followed: the active pane's active tab's.
    item: Option<Box<dyn ItemHandle>>,
    /// That item as an editor, for vim's command line.
    editor: Option<WeakEntity<EditorView>>,
    /// The host's items.
    items: StatusItems,
    /// Each item's widest width while the item followed stays.
    widths: StatusWidths,
    /// How many notifications need the user, for the bell; no bell before
    /// the workbench says ([`StatusBar::set_bell`]).
    bell: Option<(usize, bool)>,
    /// The lanes Working, for the `agents` item ([`StatusBar::set_agents`]).
    agents: usize,
    /// The window's resolved root as trust last told the bar, and the
    /// root in Restricted Mode, for the `trust` pill
    /// ([`StatusBar::set_restricted`]).
    trust_root: Option<kiln::core::layout::LocationKey>,
    restricted: Option<Restricted>,
    /// What was said of Restricted Mode turning on or off, in order.
    #[cfg(test)]
    said_restricted: Vec<SharedString>,
    /// The operation in progress, after the vim mode, while one runs
    /// ([`StatusBar::set_operations`]).
    operations: Option<Running>,
    line: vim_line::VimLine,
    /// Which showing of the nav source item is current, so an earlier one's
    /// expiry leaves a later one be ([`StatusBar::show_expiring`]).
    expiring: u64,
    _observe: Option<Subscription>,
    /// Each item drawn by the last render, in order: its side, id and text.
    #[cfg(test)]
    drawn: Vec<(StatusSide, SharedString, SharedString)>,
    #[cfg(test)]
    renders: usize,
}

impl StatusBar {
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds `item`, or replaces the item with its id where it was. An item
    /// with a built-in item's id shows in its place.
    pub fn set_item(&mut self, item: impl Into<kiln_shell::StatusItem>, cx: &mut Context<Self>) {
        self.items.set(item.into());
        cx.notify();
    }

    /// Adds `item`, and removes it after `after` unless it was replaced by
    /// another `show_expiring` or removed by then.
    pub(crate) fn show_expiring(
        &mut self,
        item: kiln_shell::StatusItem,
        after: std::time::Duration,
        cx: &mut Context<Self>,
    ) {
        let id = item.id.clone();
        self.expiring += 1;
        let current = self.expiring;
        self.set_item(item, cx);
        cx.spawn(async move |bar, cx| {
            cx.background_executor().timer(after).await;
            bar.update(cx, |bar, cx| {
                if bar.expiring == current {
                    bar.remove_item(&id, cx);
                }
            })
            .ok();
        })
        .detach();
    }

    /// Shows the bell, for `needs_you` notifications waiting on the user.
    /// Its text is made as the bar renders, in the locale then.
    pub(crate) fn set_bell(&mut self, needs_you: usize, focus: bool, cx: &mut Context<Self>) {
        if self.bell != Some((needs_you, focus)) {
            self.bell = Some((needs_you, focus));
            cx.notify();
        }
    }

    /// Shows the `agents` item for `working` lanes Working, none at zero;
    /// made as the bar renders, in the theme then.
    pub(crate) fn set_agents(&mut self, working: usize, cx: &mut Context<Self>) {
        if self.agents != working {
            self.agents = working;
            cx.notify();
        }
    }

    /// Shows the `trust` pill for `restricted`, none for `None`; its text
    /// is made as the bar renders, in the locale and theme then. `root` is
    /// the window's resolved root, or `None` before it resolves.
    pub(crate) fn set_restricted(
        &mut self,
        root: Option<kiln::core::layout::LocationKey>,
        restricted: Option<Restricted>,
        cx: &mut Context<Self>,
    ) {
        self.trust_root = root;
        if self.restricted != restricted {
            self.restricted = restricted;
            cx.notify();
        }
    }

    /// The window's resolved root as [`StatusBar::set_restricted`] last
    /// gave it.
    pub(crate) fn trust_root(&self) -> Option<&kiln::core::layout::LocationKey> {
        self.trust_root.as_ref()
    }

    /// Shows the operation in progress of `operations`, after the vim mode,
    /// while one runs ([`crate::operations_status`]).
    pub(crate) fn set_operations(
        &mut self,
        operations: Entity<Operations>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let item = cx.new(|cx| OperationsStatus::new(operations.clone(), window, cx));
        let shown = !operations.read(cx).list().is_empty();
        let observe = cx.observe(&operations, |bar, operations, cx| {
            let any = !operations.read(cx).list().is_empty();
            if let Some(running) = bar.operations.as_mut()
                && running.shown != any
            {
                running.shown = any;
                cx.notify();
            }
        });
        self.operations = Some(Running {
            operations,
            item,
            shown,
            _observe: observe,
        });
        cx.notify();
    }

    /// The operation item.
    pub(crate) fn operations_item(&self) -> Entity<OperationsStatus> {
        self.operations
            .as_ref()
            .expect("operations set")
            .item
            .clone()
    }

    /// Removes the host's item `id`; a built-in item it replaced comes back.
    pub fn remove_item(&mut self, id: &str, cx: &mut Context<Self>) {
        self.items.remove(id);
        cx.notify();
    }

    /// Follows `item`, the active pane's active tab's, or none. The
    /// workbench calls it as it renders, as it does
    /// [`crate::OutlinePanel::set_editor`].
    pub fn set_active_item(
        &mut self,
        item: Option<&dyn ItemHandle>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if item.map(|item| item.id()) == self.item_id() {
            return;
        }
        // Here, not as the bar renders: vim's command line may show in its
        // place, and A to B and back to A between renders is still another.
        self.widths.follow(item.map(|item| item.id()));
        // Now, while the last frame still draws the item left.
        self.leave_line(item.map(|item| item.id().0), window, cx);
        self.editor = item
            .and_then(|item| item.downcast_ref::<EditorView>())
            .map(Entity::downgrade);
        let bar = cx.entity().downgrade();
        self._observe = item.map(|item| {
            let changed = move |window: &mut Window, cx: &mut App| {
                bar.update(cx, |bar, cx| {
                    bar.sync_line(window, cx);
                    cx.notify();
                })
                .ok();
            };
            item.observe_in(window, Box::new(changed), cx)
        });
        self.item = item.map(ItemHandle::boxed_clone);
        // Not while the workbench draws.
        cx.defer_in(window, Self::sync_line);
        cx.notify();
    }

    /// The item followed.
    pub(crate) fn item_id(&self) -> Option<ItemId> {
        self.item.as_ref().map(|item| item.id())
    }

    /// Every item to draw, sorted: the item's, with the editor's macro
    /// recording and the bell, and the host's over them.
    pub(crate) fn items(&self, cx: &App) -> Vec<kiln_shell::StatusItem> {
        let colors = &cx.theme().colors;
        let agents = agents_item(self.agents, colors.agent.base, colors.agent.soft);
        let restricted = (self.restricted.as_ref()).map(|root| restricted_item(root, cx));
        let bell = (self.bell)
            .map(|(needs_you, focus)| bell_item(needs_you, focus))
            .into_iter()
            .chain(agents)
            .chain(restricted);
        let Some(item) = self.item.as_deref() else {
            return self.items.merged(bell);
        };
        let recording = self
            .editor
            .as_ref()
            .and_then(|editor| editor.upgrade())
            .and_then(|editor| editor.read(cx).vim_state()?.recording())
            .map(|register| {
                StatusItem {
                    id: StatusItem::VIM_RECORDING.into(),
                    side: StatusSide::Left,
                    priority: 5,
                    text: tr!(
                        "workbench-status-recording",
                        register = register.to_string()
                    ),
                    command: None,
                }
                .into()
            });
        let mut own = item.status_items(cx);
        if self.editor.is_some() {
            for item in &mut own {
                if item.id == StatusItem::ENCODING && item.command.is_none() {
                    let change = Invocation::of(CHANGE_ENCODING).expect("a valid command ID");
                    item.command = Some(change);
                    item.tooltip = Some(tr!("workbench-status-select-encoding"));
                }
            }
        }
        self.items
            .merged(own.into_iter().chain(recording).chain(bell))
    }
}

impl Render for StatusBar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(line) = self.render_line(cx) {
            // Restricted Mode's pill stays, leftmost, before the line.
            let pill = (self.restricted.as_ref()).map(|root| restricted_item(root, cx));
            #[cfg(test)]
            {
                self.renders += 1;
                self.drawn = (pill.iter())
                    .map(|item| (item.side, item.id.clone(), item.text.clone()))
                    .collect();
            }
            // A press on it runs its command at once, before the line's
            // press-outside handler cancels the line (both in GPUI's
            // capture phase, the pill's first, as it's drawn first): the
            // cancel would redraw the pill on the bar between the press and
            // the release, and the click would be lost.
            let pill = pill.map(|item| {
                let colors = &cx.theme().colors;
                div()
                    .id("status-line-trust")
                    .capture_any_mouse_down(|event, window, cx| {
                        if event.button != gpui::MouseButton::Left {
                            return;
                        }
                        cx.stop_propagation();
                        window.prevent_default();
                        let manage = Invocation::of(MANAGE_TRUST).expect("a valid command ID");
                        let dispatched = kiln::platform::command_actions::dispatch_invocation(
                            manage, window, cx,
                        );
                        if let Err(error) = dispatched {
                            log::warn!("{error}");
                        }
                    })
                    .flex()
                    .flex_none()
                    .items_center()
                    .h(fe_ui::height::STATUS_BAR)
                    .bg(colors.surface.chrome)
                    .border_t_1()
                    .border_color(colors.border.default)
                    .child(kiln_shell::status::status_entry(item, cx))
            });
            // In the bar's place, so in its landmark.
            let line = div()
                .id("status-bar-line")
                .w_full()
                .flex()
                .children(pill)
                .child(div().flex_1().min_w_0().child(line));
            return StatusBarFrame::region(line, window, cx).into_any_element();
        }
        let items = self.items(cx);
        #[cfg(test)]
        {
            self.renders += 1;
            self.drawn = items
                .iter()
                .map(|item| (item.side, item.id.clone(), item.text.clone()))
                .collect();
        }
        let operation = self
            .operations
            .as_ref()
            .filter(|running| !running.operations.read(cx).list().is_empty())
            .map(|running| running.item.clone());

        let Some(operation) = operation else {
            return self.widths.bar(items, cx).into_any_element();
        };
        // The operation goes after Restricted Mode, the vim mode and its
        // recording.
        let (left, right): (Vec<_>, Vec<_>) = items
            .into_iter()
            .partition(|item| item.side == StatusSide::Left);
        let after = left
            .iter()
            .take_while(|item| {
                [
                    StatusItem::TRUST,
                    StatusItem::VIM_MODE,
                    StatusItem::VIM_RECORDING,
                ]
                .contains(&item.id.as_ref())
            })
            .count();
        let mut entries: Vec<gpui::AnyElement> = left
            .into_iter()
            .map(|item| self.widths.entry(item, cx).into_any_element())
            .collect();
        entries.insert(after, operation.into_any_element());
        let ui = fe_ui::ui_theme(cx);
        StatusBarFrame::new(&ui)
            .left(entries)
            .right(right.into_iter().map(|item| self.widths.entry(item, cx)))
            .into_any_element()
    }
}

#[cfg(test)]
impl StatusBar {
    /// The texts of the items the last render drew on `side`, left to
    /// right. Whether that frame showed the bar is the window's to say: see
    /// the `status-item:{id}` debug selectors.
    pub(crate) fn drawn(&self, side: StatusSide) -> Vec<(SharedString, SharedString)> {
        self.drawn
            .iter()
            .filter(|(item_side, ..)| *item_side == side)
            .map(|(_, id, text)| (id.clone(), text.clone()))
            .collect()
    }

    /// How many times the bar has rendered.
    pub(crate) fn renders(&self) -> usize {
        self.renders
    }

    /// Notes `said`, said of Restricted Mode turning on or off.
    pub(crate) fn said_restricted(&mut self, said: SharedString) {
        self.said_restricted.push(said);
    }

    /// What was said of Restricted Mode turning on or off, in order.
    pub(crate) fn restricted_said(&self) -> &[SharedString] {
        &self.said_restricted
    }
}

/// The [`CommandTarget`] of the status bar's one registry command: whether
/// the vim command line's cancel ran. The bar's other commands are typed
/// methods of the workbench.
pub(crate) struct StatusCommands;

impl CommandTarget for StatusCommands {
    type Tx = ();
    type Target<'a> = bool;
}

struct Commands(Rc<Registry<StatusCommands>>);

impl Global for Commands {}

/// Registers the status bar's registry commands.
pub(crate) fn init(cx: &mut App) {
    cx.set_global(Commands(Rc::new(registry())));
}

pub(crate) fn registry() -> Registry<StatusCommands> {
    let mut registry = Registry::new();
    registry
        .register(
            vim_line::CANCEL,
            &kiln_l10n::message(&fe_command::l10n::command_key(vim_line::CANCEL)),
            |target: &mut bool, _: &Actor| {
                *target = true;
                Ok(Dispatched::new(Effect::Notify))
            },
        )
        .expect("status bar command IDs are valid and distinct")
        .context(ContextPredicate::identifier(vim_line::KEY_CONTEXT));
    registry
}

/// Whether `run` is the vim command line's cancel, in the line's context.
pub(crate) fn is_cancel_line(run: &RunCommand, cx: &App) -> bool {
    let Some(commands) = cx.try_global::<Commands>() else {
        return false;
    };
    let registry = commands.0.clone();
    if registry.get(&run.0.command).is_none() {
        return false;
    }
    let mut cancel = false;
    if let Err(error) = registry.dispatch(&mut cancel, &run.0) {
        log::warn!("{error}");
    }
    cancel
}

#[path = "vim_line.rs"]
mod vim_line;

#[cfg(test)]
#[path = "status_bar_vim_tests.rs"]
mod vim_tests;

#[cfg(test)]
#[path = "status_bar_visual_tests.rs"]
mod visual_tests;

#[cfg(test)]
mod widths_tests {
    use fe_gpui::{EditorSettings, EditorTheme};
    use gpui::{Focusable as _, TestAppContext, VisualTestContext};

    use crate::{Launch, StatusItem, Workbench};

    /// Lets background work land, then draws a frame.
    fn draw(cx: &mut VisualTestContext) {
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
    }

    /// The widths settle afresh on each change of the item followed, not
    /// as the bar renders: here A to B and back to A with no bar drawn
    /// between, as when vim's command line shows in its place.
    #[gpui::test]
    fn following_another_item_and_back_unseen_lets_the_widths_settle(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let (a, b) = (dir.path().join("a.txt"), dir.path().join("b.txt"));
        std::fs::write(&a, "one\n").unwrap();
        std::fs::write(&b, "two\n").unwrap();
        cx.update(|cx| {
            fe_gpui::init(cx);
            crate::init(cx);
        });
        let launch = Launch {
            root: Some(dir.path().to_owned()),
            file: None,
        };
        let (workbench, cx) = cx.add_window_view(move |window, cx| {
            let theme = EditorTheme::default_dark(cx);
            Workbench::new(launch, theme, EditorSettings::default(), window, cx)
        });
        cx.update(|window, cx| window.focus(&workbench.focus_handle(cx), cx));
        draw(cx);
        let pane = workbench.read_with(cx, |workbench, _| workbench.pane().clone());
        let mut items = Vec::new();
        for path in [b, a] {
            cx.update(|window, cx| pane.update(cx, |pane, cx| pane.open(path, window, cx)));
            draw(cx);
            let item = pane.read_with(cx, |pane, _| {
                pane.active_item().map(|item| item.boxed_clone())
            });
            items.push(item.expect("the file's tab"));
        }
        let (b, a) = (&items[0], &items[1]);
        let bar = workbench.read_with(cx, |workbench, _| workbench.status_bar().clone());
        let drawn = bar.read_with(cx, |bar, _| bar.widths.width(StatusItem::CURSOR));
        assert!(drawn.is_some(), "a's cursor item drawn");

        // In one update: the window draws after each.
        let widths = cx.update(|window, cx| {
            bar.update(cx, |bar, cx| {
                bar.set_active_item(Some(&**b), window, cx);
                bar.set_active_item(Some(&**a), window, cx);
                bar.widths.width(StatusItem::CURSOR)
            })
        });
        assert_eq!(widths, None, "a's widths from before kept");
    }
}
