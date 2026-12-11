//! A debugger's marks in the breakpoint lane, left of the line numbers
//! (`docs/design/design-system.md`, Debugger; `docs/decisions/r1b9dw3g0g-debugger.md`
//! §5, card D6, and the lane's amendment in
//! `docs/decisions/skgc7fe5z9-debugger-design.md`): [`EditorView::set_breakpoints`]
//! and [`EditorView::set_breakpoint_handlers`].
//!
//! - **Where.** The gutter's first column is a 16 px lane at 13 px code,
//!   always reserved ([`crate::element::GUTTER_LANE`]). A breakpoint's glyph
//!   is centred in it ([`breakpoint_slot`]), and a frame's arrow too
//!   ([`frame_slot`]), drawn over the breakpoint's on a row with both. Line
//!   numbers always draw. The problem dot, the host's glyph
//!   ([`crate::GutterGlyph`]), the fold column and the change bar keep their
//!   places right of the numbers.
//! - **Rows** are buffer rows of the text at the marks' version, anchored
//!   at each row's start with [`Bias::Right`] as the breakpoint store
//!   anchors them, so they follow edits until the host sets them again.
//!   Two on one row show as one: the first's breakpoint, and the current
//!   frame's arrow over a caller's.
//! - **Pointer.** With handlers, the column (the lane, the room before the
//!   numbers and the numbers) is a click target on every
//!   display row of a line. A plain left click toggles a breakpoint on
//!   that buffer row ([`BreakpointHandlers::on_toggle`]) and leaves the
//!   carets be; a press that moves [`DRAG_SLOP`] before its release is a
//!   drag, as anywhere else in the gutter. A right click opens the host's
//!   menu for the row ([`BreakpointHandlers::menu`]), drawn by the view,
//!   its items named for assistive technology. Over the column the hovered
//!   row's lane and number sit on the fold chevrons' hover tile, and after a rest
//!   its tooltip says what's there ("Add breakpoint, line 7"), which is the
//!   row's accessible name too.
//! - Without a gutter ([`EditorView::set_gutter`]) nothing here draws or
//!   is clicked; the debugger's bands are decorations, which still draw.

use std::{path::Path, rc::Rc};

use fe_buffer::{Anchor, Bias, Version};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AccessibleAction, AnyElement, App, AvailableSpace, Bounds, Context, InteractiveElement as _,
    IntoElement, MouseButton, MouseDownEvent, ParentElement as _, Pixels, Point, SharedString,
    StatefulInteractiveElement as _, Styled as _, WeakEntity, Window, anchored, deferred, div, px,
    size,
};
use kiln_l10n::tr;

use fe_ui::{FocusReturn, MenuFocus};

use crate::{EditorView, element::FrameLayout};

/// The open menu's key context, with kiln's `HOLDS_KEYS`: no binding names it.
const MENU_KEY_CONTEXT: &str = "breakpoint_menu";

/// How far a press on the column may move before it's a drag rather than a
/// click.
pub(crate) const DRAG_SLOP: f32 = 3.;

/// A breakpoint's state, as its glyph shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BreakpointState {
    /// Enabled and verified, or no session to verify it: a filled dot.
    Enabled,
    /// Enabled, and the session's adapter hasn't bound it: a ring. Its
    /// tooltip carries the adapter's message, if it gave one.
    Unverified { message: Option<SharedString> },
    /// Disabled: a grey dot.
    Disabled,
}

/// A stopped session's frame arrow, in the lane over any breakpoint's glyph.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameArrow {
    /// The top frame of the stopped thread: a filled arrow.
    Current,
    /// A caller frame selected in the call stack: an outlined arrow.
    Caller,
}

/// What one buffer row shows in the breakpoint lane.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BreakpointMark {
    /// The buffer row, from 0, in the text at the marks' version.
    pub row: u32,
    pub breakpoint: Option<BreakpointState>,
    pub frame: Option<FrameArrow>,
    /// The buffer row the breakpoint drawn here is set on, when that's not
    /// this one (one the adapter moved): a click and the menu here act on
    /// that row. It follows edits as the mark does.
    pub target: Option<u32>,
}

/// An item of a row's breakpoint menu.
#[derive(Clone)]
pub struct BreakpointMenuItem {
    /// Its title, which names it for assistive technology too.
    pub title: SharedString,
    /// What choosing it does, once the view is done with the click.
    #[allow(clippy::type_complexity)]
    pub run: Rc<dyn Fn(&mut Window, &mut App)>,
}

/// What a click and a right click on the lane and line-number column do.
#[derive(Clone)]
pub struct BreakpointHandlers {
    /// A plain click on buffer row `row`'s lane or number: add or remove one.
    #[allow(clippy::type_complexity)]
    pub on_toggle: Rc<dyn Fn(u32, &mut Window, &mut App)>,
    /// The menu a right click on buffer row `row` opens; none opens for
    /// an empty list.
    #[allow(clippy::type_complexity)]
    pub menu: Rc<dyn Fn(u32, &App) -> Vec<BreakpointMenuItem>>,
}

/// A row's open menu, for the text and marks it was opened on.
struct OpenMenu {
    position: Point<Pixels>,
    items: Vec<BreakpointMenuItem>,
    /// The buffer's version and file then: an edit, a Save As or new marks
    /// make its row and items stale, and it closes.
    version: Version,
    path: Option<std::path::PathBuf>,
    /// The item the keyboard is on, from 0.
    selected: usize,
    /// Which opening this is, for its focus-out callback.
    ticket: u64,
    /// The menu's own focus, which it holds while open.
    focus: MenuFocus,
}

/// What a press on the column waiting for its release is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Pressed {
    /// A buffer row's lane or number: its release toggles a breakpoint.
    Row(u32),
    /// A host's clickable glyph in the lane, its index and row
    /// ([`crate::view::lane_glyphs`]): its release calls the host.
    Glyph(usize, u32),
}

/// The view's marks and what's under way with the pointer.
#[derive(Default)]
pub(crate) struct Breakpoints {
    /// Each mark, anchored at its row's start, and its target's row.
    marks: Vec<(Anchor, BreakpointMark, Option<Anchor>)>,
    handlers: Option<BreakpointHandlers>,
    /// A press on the column waiting for its release: what it's on and
    /// the event.
    pending: Option<(Pressed, MouseDownEvent)>,
    /// While a press that became a drag is handed on.
    handing_on: bool,
    menu: Option<OpenMenu>,
    /// The last ticket given out.
    tickets: u64,
    /// Focus a menu closed without a window gives back at the next render.
    give_back: Option<FocusReturn>,
    /// The column's rows the last frame laid out, in window coordinates:
    /// each buffer row, all its display rows, and its mark.
    pub(crate) targets: Vec<(u32, Bounds<Pixels>, Option<BreakpointMark>)>,
}

impl EditorView {
    /// Shows `marks` in the breakpoint lane, replacing any shown: see
    /// [`crate::view::breakpoints`]. Their rows are those of the text at
    /// `version`, from which they follow edits. Marks for another version
    /// than the buffer's, whose rows it can't tell, show nothing until the
    /// host sets them again.
    pub fn set_breakpoints(
        &mut self,
        version: Version,
        marks: Vec<BreakpointMark>,
        cx: &mut Context<Self>,
    ) {
        let snapshot = self.model.snapshot();
        let marks = match version == snapshot.version() {
            true => marks,
            false => Vec::new(),
        };
        // Marks that changed make an open menu's items stale.
        let changed = {
            let shown: Vec<&BreakpointMark> = self
                .breakpoints
                .marks
                .iter()
                .map(|(_, mark, _)| mark)
                .collect();
            shown.len() != marks.len() || shown.iter().zip(&marks).any(|(old, new)| *old != new)
        };
        if changed {
            self.drop_breakpoint_menu();
        }
        let snapshot = self.model.snapshot();
        let text = self.model.text();
        let last = text.row_count().saturating_sub(1);
        self.breakpoints.marks = (marks.into_iter())
            .map(|mark| {
                let at = |row: u32| snapshot.anchor_at(text.row_start(row.min(last)), Bias::Right);
                let target = mark.target.map(at);
                (at(mark.row), mark, target)
            })
            .collect();
        cx.notify();
    }

    /// Makes the line-number column a click target, toggling and offering
    /// a menu through `handlers`, or not (`None`).
    pub fn set_breakpoint_handlers(
        &mut self,
        handlers: Option<BreakpointHandlers>,
        cx: &mut Context<Self>,
    ) {
        let off = handlers.is_none();
        self.breakpoints.handlers = handlers;
        if off && matches!(self.breakpoints.pending, Some((Pressed::Row(_), _))) {
            self.breakpoints.pending = None;
        }
        // The open menu's items belong to the handlers that offered them.
        self.drop_breakpoint_menu();
        cx.notify();
    }

    /// Whether the line-number column takes clicks.
    pub fn has_breakpoint_handlers(&self) -> bool {
        self.breakpoints.handlers.is_some()
    }

    /// The marks, each on its row as edits have moved it, by row: one per
    /// row, the first's breakpoint and the current frame's arrow over a
    /// caller's.
    pub fn breakpoint_marks(&self) -> Vec<BreakpointMark> {
        let snapshot = self.model.snapshot();
        let text = self.model.text();
        let floor = snapshot.oldest_version();
        // An anchor the log was compacted past can't be read: its mark goes
        // until the host sets the marks again.
        let mut marks: Vec<BreakpointMark> = (self.breakpoints.marks.iter())
            .filter(|(anchor, _, target)| {
                anchor.version() >= floor && target.is_none_or(|target| target.version() >= floor)
            })
            .map(|(anchor, mark, target)| {
                let row = |anchor: &Anchor| text.offset_to_point(snapshot.resolve(anchor)).row;
                BreakpointMark {
                    row: row(anchor),
                    target: target.as_ref().map(row),
                    ..mark.clone()
                }
            })
            .collect();
        marks.sort_by_key(|mark| mark.row);
        let mut merged: Vec<BreakpointMark> = Vec::with_capacity(marks.len());
        for mark in marks {
            match merged.last_mut() {
                Some(last) if last.row == mark.row => {
                    if last.breakpoint.is_none() {
                        last.breakpoint = mark.breakpoint;
                        last.target = mark.target;
                    }
                    last.frame = match (last.frame, mark.frame) {
                        (Some(FrameArrow::Current), _) | (_, Some(FrameArrow::Current)) => {
                            Some(FrameArrow::Current)
                        }
                        (frame, other) => frame.or(other),
                    };
                }
                _ => merged.push(mark),
            }
        }
        merged.retain(|mark| mark.breakpoint.is_some() || mark.frame.is_some());
        merged
    }

    /// The row a click or the menu on buffer row `row` acts on: the target
    /// of the breakpoint drawn there, else the row itself.
    fn action_row(&self, row: u32) -> u32 {
        (self.breakpoint_marks().into_iter())
            .find(|mark| mark.row == row)
            .and_then(|mark| mark.target)
            .unwrap_or(row)
    }

    /// What a screen reader's Click on buffer row `row`'s line number does:
    /// toggles a breakpoint there, as a click does. For tests outside the
    /// crate too, which have no screen reader to ask.
    #[doc(hidden)]
    pub fn activate_breakpoint_row(
        &mut self,
        row: u32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(handlers) = self.breakpoints.handlers.clone().filter(|_| self.gutter) else {
            return;
        };
        let (row, on_toggle) = (self.action_row(row), handlers.on_toggle);
        window.defer(cx, move |window, cx| on_toggle(row, window, cx));
    }

    /// The buffer row whose line-number column, in the last frame, holds
    /// window `position`: with handlers and a gutter only.
    pub(crate) fn breakpoint_row_at(&self, position: Point<Pixels>) -> Option<u32> {
        if !self.gutter || self.breakpoints.handlers.is_none() {
            return None;
        }
        let layout = self.layout.as_ref()?;
        let column = layout.bounds(number_column(layout));
        if !column.contains(&position) {
            return None;
        }
        let frame = &layout.frame;
        let y = f32::from(position.y - layout.origin.y);
        (frame.rows.iter())
            .find(|row| {
                let top = frame.row_top(row.row);
                top <= y && y < top + frame.line_height
            })
            .map(|row| row.buffer_row)
    }

    /// A left press, before anything else in the gutter takes it: on a
    /// host's clickable glyph in the lane, a plain one waits for its
    /// release to call the host; elsewhere on the line-number column, to
    /// toggle a breakpoint ([`Self::release_breakpoint`]). Whether it took
    /// it.
    pub(crate) fn press_breakpoint(&mut self, event: &MouseDownEvent) -> bool {
        if self.breakpoints.handing_on
            || event.button != MouseButton::Left
            || event.modifiers.modified()
        {
            return false;
        }
        let pressed = match self.lane_glyph_at(event.position) {
            Some((index, row)) => Pressed::Glyph(index, row),
            None => match self.breakpoint_row_at(event.position) {
                Some(row) => Pressed::Row(row),
                None => return false,
            },
        };
        self.breakpoints.pending = Some((pressed, event.clone()));
        true
    }

    /// Forgets a press on a host's glyph waiting for its release: the
    /// glyphs changed under it.
    pub(crate) fn drop_lane_glyph_press(&mut self) {
        if matches!(self.breakpoints.pending, Some((Pressed::Glyph(..), _))) {
            self.breakpoints.pending = None;
        }
    }

    /// The pointer moved with a press on the column waiting: past
    /// [`DRAG_SLOP`] it's a drag, handed on as a press there would have
    /// gone without breakpoints. Whether one was waiting and still is.
    pub(crate) fn drag_breakpoint_press(
        &mut self,
        position: Point<Pixels>,
        pressed: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some((_, down)) = &self.breakpoints.pending else {
            return false;
        };
        if !pressed {
            self.breakpoints.pending = None;
            return false;
        }
        let moved = position - down.position;
        let far = f32::from(moved.x).hypot(f32::from(moved.y)) > DRAG_SLOP;
        if !far {
            return true;
        }
        let Some((_, down)) = self.breakpoints.pending.take() else {
            return false;
        };
        self.breakpoints.handing_on = true;
        self.press_proceeds(&down, window, cx);
        self.breakpoints.handing_on = false;
        false
    }

    /// A left release: a press on the column waiting, released on its row,
    /// toggles that row's breakpoint; one on a host's glyph, released on
    /// it, calls the host. Whether one was waiting.
    pub(crate) fn release_breakpoint(
        &mut self,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some((pressed, _)) = self.breakpoints.pending.take() else {
            return false;
        };
        let row = match pressed {
            Pressed::Row(row) => row,
            Pressed::Glyph(index, row) => {
                if self.lane_glyph_at(position) == Some((index, row)) {
                    self.click_lane_glyph(index, row, window, cx);
                }
                return true;
            }
        };
        let on_row = self.breakpoint_row_at(position) == Some(row);
        if let Some(handlers) = self.breakpoints.handlers.clone().filter(|_| on_row) {
            // The host updates this view, which is busy until then.
            let (row, on_toggle) = (self.action_row(row), handlers.on_toggle);
            window.defer(cx, move |window, cx| on_toggle(row, window, cx));
        }
        true
    }

    /// A right press: on the line-number column, opens the host's menu for
    /// its row where it was pressed, once the press is handled.
    pub(crate) fn on_right_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(row) = self.breakpoint_row_at(event.position) else {
            return;
        };
        let Some(handlers) = self.breakpoints.handlers.clone() else {
            return;
        };
        cx.stop_propagation();
        let row = self.action_row(row);
        // Asked once this view is done with the press, as the host reads it.
        let (view, position) = (cx.entity().downgrade(), event.position);
        window.defer(cx, move |window, cx| {
            let items = (handlers.menu)(row, cx);
            if items.is_empty() {
                return;
            }
            (view.update(cx, |view, cx| {
                let version = view.model.snapshot().version();
                let path = view.model.path().map(Path::to_owned);
                // Settled here, not left to the editor's blur, which runs
                // only in a draw of an active window.
                view.cancel_composition(cx);
                view.breakpoints.give_back = None;
                view.breakpoints.tickets += 1;
                let ticket = view.breakpoints.tickets;
                let focus = MenuFocus::take(&view.focus, window, cx, move |view, window, cx| {
                    if (view.breakpoints.menu.as_ref()).is_some_and(|menu| menu.ticket == ticket) {
                        // Focus went elsewhere: it stays there.
                        view.close_breakpoint_menu_in(window, cx);
                        // Told in a draw's focus phase, which asks for no
                        // frame: the next one takes the menu away.
                        cx.defer_in(window, |_, _, cx| cx.notify());
                    }
                });
                view.breakpoints.menu = Some(OpenMenu {
                    position,
                    items,
                    version,
                    path,
                    selected: 0,
                    ticket,
                    focus,
                });
                cx.notify();
            }))
            .ok();
        });
    }

    /// What buffer row `row`'s line number says, as its tooltip and its
    /// accessible name. For tests outside the crate.
    #[doc(hidden)]
    pub fn breakpoint_row_label(&self, row: u32) -> SharedString {
        let marks = self.breakpoint_marks();
        row_label(row, marks.iter().find(|mark| mark.row == row))
    }

    /// The open menu's items' titles. For tests outside the crate.
    #[doc(hidden)]
    pub fn breakpoint_menu(&self) -> Option<Vec<SharedString>> {
        let menu = self.breakpoints.menu.as_ref()?;
        Some(menu.items.iter().map(|item| item.title.clone()).collect())
    }

    /// Whether the menu is open: it has the focus, but until a frame is
    /// drawn the platform may still hold the editor's input handler, so an
    /// input method's late calls are refused.
    pub(crate) fn breakpoint_menu_open(&self) -> bool {
        self.breakpoints.menu.is_some()
    }

    /// Closes the menu, giving focus back to the editor if the menu has it.
    pub(crate) fn close_breakpoint_menu_in(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(menu) = self.breakpoints.menu.take() {
            menu.focus.give_back(window, cx);
            cx.notify();
        }
    }

    /// Takes the menu away, leaving its focus to go back at the next
    /// render. Whether there was one.
    fn drop_breakpoint_menu(&mut self) -> bool {
        let Some(menu) = self.breakpoints.menu.take() else {
            return false;
        };
        self.breakpoints.give_back = Some(menu.focus.give_back_later());
        true
    }

    /// Gives focus back for a menu closed without a window, if it still
    /// has it. At the view's render.
    pub(crate) fn settle_breakpoint_menu_focus(&mut self, window: &mut Window, cx: &mut App) {
        if let Some(give_back) = self.breakpoints.give_back.take() {
            give_back.finish(window, cx);
        }
    }

    /// A key while the menu is open: Up and Down move through its items,
    /// Home and End to the first and last, Enter and Space choose, Escape
    /// closes it. The menu has its own focus while it's open, so the
    /// editor sees none of these keys, and no input method has a handler to
    /// take them; closing gives focus back to the editor. Whether it took
    /// it.
    pub(crate) fn breakpoint_menu_key(
        &mut self,
        keystroke: &gpui::Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(menu) = self.breakpoints.menu.as_mut() else {
            return false;
        };
        // The platform modifier's keys stay the app's; every other key is
        // the menu's while it's open, shifted or not, and the editor, vim
        // included, doesn't see it.
        if keystroke.modifiers.platform {
            return false;
        }
        let last = menu.items.len().saturating_sub(1);
        match keystroke.key.as_str() {
            "escape" => self.close_breakpoint_menu_in(window, cx),
            "down" => menu.selected = (menu.selected + 1).min(last),
            "up" => menu.selected = menu.selected.saturating_sub(1),
            "home" => menu.selected = 0,
            "end" => menu.selected = last,
            "enter" | "space" => {
                let ix = menu.selected;
                self.choose_breakpoint_menu_item(ix, window, cx);
            }
            // Typed text and the vim keys among it are the menu's, not the
            // editor's, while it's open.
            _ => {}
        }
        cx.notify();
        true
    }

    /// The open menu's item the keyboard is on. For tests.
    #[cfg(test)]
    pub(crate) fn breakpoint_menu_selected(&self) -> Option<usize> {
        Some(self.breakpoints.menu.as_ref()?.selected)
    }

    /// Chooses item `ix` of the open menu, closing it. For the menu's rows
    /// and for tests outside the crate.
    #[doc(hidden)]
    pub fn choose_breakpoint_menu_item(
        &mut self,
        ix: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(menu) = self.breakpoints.menu.take() else {
            return;
        };
        cx.notify();
        // Before the item runs, so one that moves focus keeps that move.
        let current = self.menu_is_current(&menu);
        menu.focus.give_back(window, cx);
        if !current {
            return;
        }
        if let Some(item) = menu.items.get(ix) {
            let run = item.run.clone();
            window.defer(cx, move |window, cx| run(window, cx));
        }
    }

    /// Whether `menu` was opened on the text and file the view has now.
    fn menu_is_current(&self, menu: &OpenMenu) -> bool {
        menu.version == self.model.snapshot().version() && menu.path.as_deref() == self.model.path()
    }

    /// The open menu, over the window where it was asked for; closed if
    /// the text or the file changed under it.
    pub(crate) fn breakpoint_menu_layer(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        use fe_ui::ActiveTheme as _;
        if (self.breakpoints.menu.as_ref()).is_some_and(|menu| !self.menu_is_current(menu)) {
            self.close_breakpoint_menu_in(window, cx);
        }
        let menu = self.breakpoints.menu.as_ref()?;
        let colors = cx.theme().colors;
        let mut rows = Vec::with_capacity(menu.items.len());
        let selected = menu.selected;
        for (ix, item) in menu.items.iter().enumerate() {
            let row = div()
                .id(("breakpoint-menu-item", ix))
                .flex()
                .items_center()
                .h(fe_ui::height::ROW)
                .px_3()
                .rounded(fe_ui::radius::CONTROL)
                .hover(|row| row.bg(colors.state.hover))
                .when(ix == selected, |row| row.bg(colors.state.hover))
                .child(item.title.clone())
                .on_click(cx.listener(move |view, _, window, cx| {
                    cx.stop_propagation();
                    view.choose_breakpoint_menu_item(ix, window, cx);
                }));
            let row = fe_ui::node(row, window, cx, fe_ui::Role::MenuItem, item.title.clone());
            rows.push(row);
        }
        let panel = div()
            .id("breakpoint-menu")
            .debug_selector(|| "breakpoint-menu".into())
            .track_focus(menu.focus.handle())
            .key_context(fe_ui::menu_key_context(MENU_KEY_CONTEXT))
            .on_key_down(cx.listener(|view, event: &gpui::KeyDownEvent, window, cx| {
                if view.breakpoint_menu_key(&event.keystroke, window, cx) {
                    cx.stop_propagation();
                }
            }))
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down_out(
                cx.listener(|view, _, window, cx| view.close_breakpoint_menu_in(window, cx)),
            )
            .min_w(px(160.))
            .flex()
            .flex_col()
            .p_1()
            .bg(colors.surface.panel)
            .border_1()
            .border_color(colors.border.default)
            .rounded(fe_ui::radius::MENU)
            .shadow_lg()
            .text_color(colors.text.primary)
            .children(rows);
        let panel = fe_ui::node(
            panel,
            window,
            cx,
            fe_ui::Role::Menu,
            tr!("gpui-debug-breakpoint-menu"),
        );
        Some(
            deferred(
                anchored()
                    .position(menu.position)
                    .snap_to_window()
                    .child(panel),
            )
            .with_priority(1)
            .into_any_element(),
        )
    }

    /// The column's rows as the last frame laid them out, each a target
    /// that names its row for assistive technology and, after a rest under
    /// the pointer, shows the same words as a tooltip.
    pub(crate) fn layout_breakpoint_targets(
        &mut self,
        this: WeakEntity<Self>,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<AnyElement> {
        let targets = &self.breakpoints.targets;
        let first = targets.first()?;
        let mut column = first.1;
        for (_, bounds, _) in targets {
            column = column.union(bounds);
        }
        // Named only for a screen reader: a frame's labels aren't free.
        let named = window.is_a11y_active();
        let mut children = Vec::with_capacity(targets.len());
        for (row, bounds, mark) in targets {
            let (row, mark, this) = (*row, mark.clone(), this.clone());
            let label = named.then(|| row_label(row, mark.as_ref()));
            let target = div()
                .id(("breakpoint-row", row as usize))
                .absolute()
                .left(bounds.left() - column.left())
                .top(bounds.top() - column.top())
                .w(bounds.size.width)
                .h(bounds.size.height)
                .tooltip(move |window, cx| {
                    fe_ui::tooltip_text(row_label(row, mark.as_ref()))(window, cx)
                })
                // A screen reader's Click toggles, as a click does; the
                // pointer's own go through the editor.
                ;
            let target = fe_ui::on_action(
                target,
                window,
                cx,
                AccessibleAction::Click,
                move |_, window, cx| {
                    (this.update(cx, |view, cx| view.activate_breakpoint_row(row, window, cx)))
                        .ok();
                },
            );
            let target = match label {
                Some(label) => fe_ui::node(target, window, cx, fe_ui::Role::Button, label),
                None => target,
            };
            children.push(target);
        }
        let mut element = div()
            .w(column.size.width)
            .h(column.size.height)
            .children(children)
            .into_any_element();
        let space = size(
            AvailableSpace::Definite(column.size.width),
            AvailableSpace::Definite(column.size.height),
        );
        element.layout_as_root(space, window, cx);
        element.prepaint_at(column.origin, window, cx);
        Some(element)
    }
}

/// The debugger's click target column of `layout`'s frame, in frame
/// coordinates: the breakpoint lane, the room before the numbers and the
/// numbers, after any annotation column.
pub(crate) fn number_column(layout: &FrameLayout) -> fe_display::layout::Rect {
    let frame = &layout.frame;
    let left = frame.breakpoint_lane.x;
    fe_display::layout::Rect {
        x: left,
        y: 0.,
        width: (frame.problem_column.x - left).max(0.),
        height: frame.height,
    }
}

/// `width` at 13 px code, scaled to `font_size` and rounded, as the
/// gutter's columns are.
fn scaled(width: f32, font_size: f32) -> f32 {
    (width * font_size / 13.).round()
}

/// A glyph `width` × `height` centred in `lane`, the frame's breakpoint lane
/// ([`fe_display::layout::Frame::breakpoint_lane`]), on a row whose top is
/// `top`, in frame coordinates.
fn lane_slot(
    lane: fe_display::layout::Rect,
    top: f32,
    line_height: f32,
    width: f32,
    height: f32,
) -> fe_display::layout::Rect {
    fe_display::layout::Rect {
        x: lane.x + ((lane.width - width) / 2.).round(),
        y: top + ((line_height - height) / 2.).round(),
        width,
        height,
    }
}

/// The breakpoint's slot on a row whose top is `top`: a square
/// [`fe_ui::glyph::BREAKPOINT`] across, centred in the lane and the row.
pub(crate) fn breakpoint_slot(
    lane: fe_display::layout::Rect,
    top: f32,
    line_height: f32,
    font_size: f32,
) -> fe_display::layout::Rect {
    let side = scaled(f32::from(fe_ui::glyph::BREAKPOINT), font_size);
    lane_slot(lane, top, line_height, side, side)
}

/// The frame arrow's slot, as [`breakpoint_slot`] and over it:
/// [`fe_ui::glyph::BREAKPOINT`] wide and [`fe_ui::glyph::ARROW_HEIGHT`] tall.
pub(crate) fn frame_slot(
    lane: fe_display::layout::Rect,
    top: f32,
    line_height: f32,
    font_size: f32,
) -> fe_display::layout::Rect {
    let width = scaled(f32::from(fe_ui::glyph::BREAKPOINT), font_size);
    let height = scaled(f32::from(fe_ui::glyph::ARROW_HEIGHT), font_size);
    lane_slot(lane, top, line_height, width, height)
}

/// What a row's tooltip and accessible name say: what its mark is, or
/// that a click adds a breakpoint, with its line number (`row` from 0).
pub(crate) fn row_label(row: u32, mark: Option<&BreakpointMark>) -> SharedString {
    let line = row + 1;
    let mut parts: Vec<String> = Vec::new();
    match mark.and_then(|mark| mark.frame) {
        Some(FrameArrow::Current) => {
            parts.push(tr!("gpui-debug-stopped-here", line = line).to_string())
        }
        Some(FrameArrow::Caller) => {
            parts.push(tr!("gpui-debug-caller-frame", line = line).to_string())
        }
        None => {}
    }
    match mark.and_then(|mark| mark.breakpoint.as_ref()) {
        Some(BreakpointState::Enabled) => {
            parts.push(tr!("gpui-debug-breakpoint", line = line).to_string())
        }
        Some(BreakpointState::Unverified {
            message: Some(message),
        }) => parts.push(
            tr!(
                "gpui-debug-breakpoint-unbound",
                line = line,
                message = message.as_ref()
            )
            .to_string(),
        ),
        Some(BreakpointState::Unverified { message: None }) => {
            parts.push(tr!("gpui-debug-breakpoint-unbound-no-message", line = line).to_string())
        }
        Some(BreakpointState::Disabled) => {
            parts.push(tr!("gpui-debug-breakpoint-disabled", line = line).to_string())
        }
        None => {}
    }
    if parts.is_empty() {
        return tr!("gpui-debug-add-breakpoint", line = line);
    }
    parts.join("\n").into()
}

#[cfg(test)]
#[path = "breakpoints_tests.rs"]
mod tests;
