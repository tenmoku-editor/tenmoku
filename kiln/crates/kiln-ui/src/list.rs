// SPDX-License-Identifier: Apache-2.0

//! [`List`]: a virtualised list of rows a [`ListDelegate`] supplies, with a
//! selection the list keeps and moves.
//!
//! [`ListRow`] is a row's usual look, for delegates to build on. The list
//! draws a scrollbar over its right edge while its rows overflow.
//!
//! Keys are handled with `on_key_down` on the focused list, not GPUI
//! actions, so a list works with no keymap: `up`, `down`, `home`, `end`,
//! `pageup` and `pagedown` move the selection and `enter` confirms it. A
//! key with a modifier, and any other key, goes on to the app's bindings.
//! With [`ListDelegate::vim_keys`] on, vim's keys do too: `j` and `k` move
//! the selection, `gg` and `G` go to the first and last row, and `o`
//! confirms, as `enter` does.
//!
//! To a screen reader the list is a `ListBox` named by
//! [`ListDelegate::accessible_name`], and each row a `ListBoxOption` named
//! by [`ListDelegate::row_name`], with its place in the list and whether
//! it's selected ([`RowState::option`]). Focus is on the list, so the
//! selected row is its active descendant: the screen reader's focus
//! follows the selection while the list has focus.

use std::{cell::Cell, ops::Range, rc::Rc};

use gpui::{
    AnyElement, App, ClickEvent, Context, Div, ElementId, EventEmitter, FocusHandle, Focusable,
    Hsla, InteractiveElement as _, IntoElement, KeyDownEvent, Keystroke, MouseButton,
    ParentElement, Pixels, Refineable as _, Render, RenderOnce, ScrollStrategy, SharedString,
    StatefulInteractiveElement, StyleRefinement, Styled, Subscription, UniformListScrollHandle,
    WeakEntity, Window, div, prelude::FluentBuilder as _, uniform_list,
};

use crate::{
    ActiveTheme as _, ROW_HEIGHT, Role, States, Tokens,
    nav::{NavKey, nav_key, page_rows},
    node, node_with,
    scroll_area::scrollbar,
    tree_row::{selection_colors, selection_edge},
};

/// How a row is to be drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RowState {
    pub selected: bool,
    /// The pointer is over it.
    pub hovered: bool,
    /// The list has focus, so a selected row shows it with an accent edge.
    pub focused: bool,
}

impl RowState {
    /// The debug selector, in a test build or one with `test-support`, of
    /// a marker over the row [`RowState::option`] made the active
    /// descendant, for tests: the row keeps any selector of its own.
    pub const ACTIVE_DESCENDANT: &str = "kiln-ui-active-descendant";

    /// `element` as a screen reader sees a row of a list: a
    /// `ListBoxOption` named `name`, row `ix` (from 0) of `count`, and
    /// selected or not. A selected row in a focused list (`focused`) is
    /// also the active descendant, where the screen reader's focus is,
    /// which only works while the focused element is an ancestor of the
    /// row: [`List`]'s own rows, or a list such as a tab switcher that
    /// holds focus itself. A picker whose query has focus leaves `focused`
    /// off, as the query is the rows' sibling. The element needs an id,
    /// and is made `relative`.
    pub fn option<E>(
        self,
        element: E,
        name: impl Into<SharedString>,
        (ix, count): (usize, usize),
        window: &Window,
        cx: &mut App,
    ) -> E
    where
        E: StatefulInteractiveElement + gpui::Element + ParentElement + Styled,
    {
        let states = States {
            selected: Some(self.selected),
            ..States::default()
        };
        let active = self.selected && self.focused;
        node_with(element, window, cx, Role::ListBoxOption, name, states)
            .aria_position_in_set(ix + 1)
            .aria_size_of_set(count)
            .relative()
            .when(active, |row| {
                row.aria_active_descendant()
                    .children(active_descendant_marker())
            })
    }

    /// The row's (background, edge) in the theme's list colours: hovered,
    /// selected in a focused list (tinted, with an accent edge down its
    /// left), or selected in one without focus (tinted).
    pub(crate) fn colors(self, c: &Tokens<Hsla>) -> (Option<Hsla>, Option<Hsla>) {
        match (self.selected, self.hovered) {
            (true, _) => {
                let (background, edge) = selection_colors(self.focused, c);
                (Some(background), edge)
            }
            (false, true) => (Some(c.list.row_hover), None),
            (false, false) => (None, None),
        }
    }
}

/// The marker over an active descendant that tests find by
/// [`RowState::ACTIVE_DESCENDANT`]; none outside tests.
fn active_descendant_marker() -> Option<Div> {
    #[cfg(any(test, feature = "test-support"))]
    let marker = Some(
        div()
            .absolute()
            .inset_0()
            .debug_selector(|| RowState::ACTIVE_DESCENDANT.into()),
    );
    #[cfg(not(any(test, feature = "test-support")))]
    let marker = None;
    marker
}

/// A list row's usual look for its [`RowState`], in the theme's list
/// colours: [`ROW_HEIGHT`] tall and full width, its children in a row,
/// centred vertically. Styled like a `div`, the caller's styles over its
/// own.
///
/// ```ignore
/// fn render_row(&mut self, ix: usize, state: RowState, ..) -> AnyElement {
///     ListRow::new(state).px_3().child(self.names[ix].clone()).into_any_element()
/// }
/// ```
#[derive(IntoElement)]
pub struct ListRow {
    base: Div,
    state: RowState,
}

impl ListRow {
    pub fn new(state: RowState) -> Self {
        Self { base: div(), state }
    }
}

impl Styled for ListRow {
    fn style(&mut self) -> &mut StyleRefinement {
        self.base.style()
    }
}

impl ParentElement for ListRow {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.base.extend(elements);
    }
}

impl RenderOnce for ListRow {
    fn render(mut self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let (background, edge) = self.state.colors(&cx.theme().colors);
        let caller = std::mem::take(self.base.style());
        let mut row = self
            .base
            .flex()
            .h(ROW_HEIGHT)
            .w_full()
            .items_center()
            .when_some(background, |row, background| row.bg(background))
            .when_some(edge, |row, edge| {
                row.relative()
                    .child(selection_edge(edge).debug_selector(|| "list-row-edge".into()))
            });
        row.style().refine(&caller);
        row
    }
}

/// What a [`List`] shows: how many rows, and each row's element.
pub trait ListDelegate: Sized + 'static {
    fn count(&self) -> usize;

    /// Row `ix`'s element. Rows are measured from the first, so they should
    /// share one height (such as [`crate::ROW_HEIGHT`]). The list adds the
    /// row's click handling around it. [`ListRow`] gives it the usual look.
    fn render_row(
        &mut self,
        ix: usize,
        state: RowState,
        window: &mut Window,
        cx: &mut Context<List<Self>>,
    ) -> AnyElement;

    /// The list's name to a screen reader, such as "Problems". Unnamed by
    /// default.
    fn accessible_name(&self, _cx: &App) -> SharedString {
        SharedString::default()
    }

    /// Row `ix`'s name to a screen reader: what its row says, such as a
    /// file's name. Unnamed by default.
    fn row_name(&self, _ix: usize, _cx: &App) -> SharedString {
        SharedString::default()
    }

    /// Whether vim's keys move the selection too (see [`List`]'s module
    /// docs), as while the app's vim mode is on. Off by default.
    fn vim_keys(&self, _cx: &App) -> bool {
        false
    }

    /// Whether row `ix` takes the selection, as a file's header among its
    /// matches doesn't: keys pass over a row that doesn't, and a click on
    /// it does nothing. Every row does by default.
    fn selectable(&self, _ix: usize) -> bool {
        true
    }

    /// Row `ix`'s element id: its index by default. A delegate whose rows
    /// are replaced puts what they are of in it, so a press on one row and
    /// a release on the row that replaced it aren't a click.
    fn row_id(&self, ix: usize) -> ElementId {
        ix.into()
    }

    /// Whether one click confirms a row, as well as selecting it; by
    /// default a double click does.
    fn click_confirms(&self) -> bool {
        false
    }

    /// Row `ix` is being confirmed by a click or a key, before
    /// [`ListEvent::Confirmed`] goes out: for what the delegate reads of
    /// its rows as they are now, where a subscriber runs once the update
    /// is over. Nothing by default.
    fn confirmed(&mut self, _ix: usize, _window: &mut Window, _cx: &mut Context<List<Self>>) {}
}

/// What an entity that holds a [`List`]'s rows does for [`OwnedRows`]: it
/// draws each row, and takes a confirmed one.
pub trait RowsOwner: Sized + 'static {
    /// Row `ix`'s element, as [`ListDelegate::render_row`] gives it.
    fn render_list_row(
        &mut self,
        ix: usize,
        state: RowState,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement;

    /// Row `ix` was confirmed, by a click or a key, while the rows were the
    /// ones `stamp` names (see [`OwnedRows::set_rows`]). It runs as the row
    /// is confirmed, inside the list's update, so the owner mustn't update
    /// or read the list here: the row is already selected, and
    /// [`List::selection`] reads the selection.
    fn list_row_confirmed(
        &mut self,
        ix: usize,
        stamp: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    );

    /// As [`ListDelegate::accessible_name`].
    fn list_name(&self, _cx: &App) -> SharedString {
        SharedString::default()
    }

    /// As [`ListDelegate::row_name`].
    fn list_row_name(&self, _ix: usize, _cx: &App) -> SharedString {
        SharedString::default()
    }

    /// As [`ListDelegate::vim_keys`].
    fn list_vim_keys(&self, _cx: &App) -> bool {
        false
    }
}

/// A [`ListDelegate`] for rows an entity, `O`, holds and draws: a panel
/// keeps its rows' data and elements, and the list their selection, keys
/// and scrolling. The owner tells it how many rows there are, which can't
/// be selected, and what they are of ([`OwnedRows::set_rows`]), then
/// calls [`List::rows_changed`].
pub struct OwnedRows<O> {
    owner: WeakEntity<O>,
    /// Each row's: whether it can be selected.
    selectable: Vec<bool>,
    /// What the rows are of: each row's id is it and the row's index.
    id: SharedString,
    /// What the rows are of, handed back with a confirmed row.
    stamp: u64,
    click_confirms: bool,
}

impl<O: RowsOwner> OwnedRows<O> {
    /// No rows, drawn by `owner`.
    pub fn new(owner: WeakEntity<O>) -> Self {
        Self {
            owner,
            selectable: Vec::new(),
            id: SharedString::default(),
            stamp: 0,
            click_confirms: false,
        }
    }

    /// With one click confirming a row, as [`ListDelegate::click_confirms`].
    pub fn confirm_on_click(mut self, on: bool) -> Self {
        self.click_confirms = on;
        self
    }

    /// `count` rows, each of which can be selected, in place of the rows
    /// there were: rows of what `id` and `stamp` name. `id` goes in each
    /// row's element id (see [`ListDelegate::row_id`]), and `stamp` back
    /// to the owner with a confirmed row.
    pub fn set_rows(&mut self, count: usize, id: impl Into<SharedString>, stamp: u64) {
        self.selectable.clear();
        self.selectable.resize(count, true);
        self.id = id.into();
        self.stamp = stamp;
    }

    /// Adds a row, which can be selected if `selectable`.
    pub fn push(&mut self, selectable: bool) {
        self.selectable.push(selectable);
    }
}

impl<O: RowsOwner> ListDelegate for OwnedRows<O> {
    fn count(&self) -> usize {
        self.selectable.len()
    }

    fn render_row(
        &mut self,
        ix: usize,
        state: RowState,
        window: &mut Window,
        cx: &mut Context<List<Self>>,
    ) -> AnyElement {
        let row = (self.owner).update(cx, |owner, cx| owner.render_list_row(ix, state, window, cx));
        row.unwrap_or_else(|_| div().into_any_element())
    }

    fn accessible_name(&self, cx: &App) -> SharedString {
        let owner = self.owner.upgrade();
        owner.map_or_else(SharedString::default, |owner| owner.read(cx).list_name(cx))
    }

    fn row_name(&self, ix: usize, cx: &App) -> SharedString {
        let owner = self.owner.upgrade();
        owner.map_or_else(SharedString::default, |owner| {
            owner.read(cx).list_row_name(ix, cx)
        })
    }

    fn vim_keys(&self, cx: &App) -> bool {
        let owner = self.owner.upgrade();
        owner.is_some_and(|owner| owner.read(cx).list_vim_keys(cx))
    }

    fn selectable(&self, ix: usize) -> bool {
        self.selectable.get(ix).copied().unwrap_or(false)
    }

    fn row_id(&self, ix: usize) -> ElementId {
        ElementId::NamedInteger(self.id.clone(), ix as u64)
    }

    fn click_confirms(&self) -> bool {
        self.click_confirms
    }

    fn confirmed(&mut self, ix: usize, window: &mut Window, cx: &mut Context<List<Self>>) {
        let stamp = self.stamp;
        (self.owner)
            .update(cx, |owner, cx| {
                owner.list_row_confirmed(ix, stamp, window, cx)
            })
            .ok();
    }
}

/// What a [`List`] tells its subscribers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ListEvent {
    /// Row `ix` was selected by a click or a key.
    Selected(usize),
    /// Row `ix` was confirmed: double-clicked, or selected when `enter`
    /// was pressed.
    Confirmed(usize),
}

/// A list of a delegate's rows over GPUI's `uniform_list`, so only the rows
/// in view are built. It owns the selection: a click selects a row, a
/// double click confirms it, and keys move it (see the module docs),
/// scrolling the selected row into view. Subscribe with
/// `cx.subscribe_in(&list, window, ..)` for its [`ListEvent`]s.
pub struct List<D: ListDelegate> {
    delegate: D,
    /// Shared with [`List::selection`]'s readers.
    selected: Rc<Cell<Option<usize>>>,
    hovered: Option<usize>,
    focus: FocusHandle,
    scroll: UniformListScrollHandle,
    /// The scrollbar's thumb while it's dragged.
    grab: Rc<Cell<Option<Pixels>>>,
    /// Vim's `g`, waiting for the second of `gg`.
    pending_g: bool,
    /// Drops `pending_g` when focus leaves, however it does.
    focus_out: Option<Subscription>,
}

impl<D: ListDelegate> EventEmitter<ListEvent> for List<D> {}

impl<D: ListDelegate> List<D> {
    pub fn new(delegate: D, cx: &mut Context<Self>) -> Self {
        Self {
            delegate,
            selected: Rc::default(),
            hovered: None,
            focus: cx.focus_handle(),
            scroll: UniformListScrollHandle::new(),
            grab: Rc::default(),
            pending_g: false,
            focus_out: None,
        }
    }

    pub fn delegate(&self) -> &D {
        &self.delegate
    }

    /// The delegate, to change its rows; call [`List::rows_changed`] after.
    pub fn delegate_mut(&mut self) -> &mut D {
        &mut self.delegate
    }

    /// For the delegate's owner once the rows change: keeps the selection
    /// in range and redraws.
    pub fn rows_changed(&mut self, cx: &mut Context<Self>) {
        let count = self.delegate.count();
        let selected = self.selected.get();
        let selected = selected.map(|ix| ix.min(count.saturating_sub(1)));
        self.selected.set(selected.filter(|_| count > 0));
        self.hovered = self.hovered.filter(|&ix| ix < count);
        cx.notify();
    }

    pub fn selected(&self) -> Option<usize> {
        self.selected.get()
    }

    /// Reads the selection wherever the list's owner has no `App` to read
    /// the list with, as a test's accessor of the owner's.
    pub fn selection(&self) -> Rc<dyn Fn() -> Option<usize>> {
        let selected = self.selected.clone();
        Rc::new(move || selected.get())
    }

    /// The rows' scroll handle, for the owner to scroll them otherwise, or
    /// to read where they were laid out.
    pub fn scroll_handle(&self) -> &UniformListScrollHandle {
        &self.scroll
    }

    /// Selects row `ix` (clamped to the rows; `None` clears the selection)
    /// and scrolls it into view, without emitting an event: for the list's
    /// owner, where a click or a key emits [`ListEvent::Selected`].
    pub fn set_selected(&mut self, ix: Option<usize>, cx: &mut Context<Self>) {
        let count = self.delegate.count();
        self.selected
            .set(ix.filter(|_| count > 0).map(|ix| ix.min(count - 1)));
        self.pending_g = false;
        if let Some(ix) = self.selected.get() {
            self.scroll.scroll_to_item(ix, ScrollStrategy::Nearest);
        }
        cx.notify();
    }

    /// Moves the selection to row `ix` (clamped to the rows; `None` clears
    /// it) without scrolling or emitting: for the list's owner once its
    /// rows move under the selection, as when a row is added above it, so
    /// the selection stays on the same item wherever the list is scrolled.
    pub fn keep_selected(&mut self, ix: Option<usize>, cx: &mut Context<Self>) {
        let count = self.delegate.count();
        self.selected
            .set(ix.filter(|_| count > 0).map(|ix| ix.min(count - 1)));
        cx.notify();
    }

    /// Selects row `ix` as a click or key would, emitting
    /// [`ListEvent::Selected`] if the selection changed.
    pub fn select(&mut self, ix: usize, cx: &mut Context<Self>) {
        let before = self.selected.get();
        self.set_selected(Some(ix), cx);
        let selected = self.selected.get();
        if let Some(ix) = selected.filter(|_| selected != before) {
            cx.emit(ListEvent::Selected(ix));
        }
    }

    /// Selects and confirms row `ix`, if it exists.
    pub fn confirm(&mut self, ix: usize, cx: &mut Context<Self>) {
        if ix < self.delegate.count() {
            self.select(ix, cx);
            cx.emit(ListEvent::Confirmed(ix));
        }
    }

    /// Confirms row `ix` as a click or key does, telling the delegate
    /// first ([`ListDelegate::confirmed`]); nothing for a row it can't
    /// select.
    fn confirm_row(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        if ix < self.delegate.count() && self.delegate.selectable(ix) {
            self.select(ix, cx);
            self.delegate.confirmed(ix, window, cx);
            cx.emit(ListEvent::Confirmed(ix));
        }
    }

    /// Moves the selection `by` rows it can select, as a command such as
    /// "next match" does, past either end to the other if `wrap`, or else
    /// stopping there; from no selection, forward to the first such row
    /// and back to the last. Emits [`ListEvent::Selected`] as a key does.
    pub fn select_by(&mut self, by: isize, wrap: bool, cx: &mut Context<Self>) {
        let count = self.delegate.count();
        let forward = by >= 0;
        let mut at = self.selected.get();
        for _ in 0..by.unsigned_abs() {
            let next = match at {
                None => self.selectable_from(if forward { 0 } else { count }, forward),
                Some(ix) if forward => self.selectable_from(ix + 1, true),
                Some(ix) => self.selectable_from(ix, false),
            };
            let next = match next {
                Some(next) => next,
                None if wrap => {
                    match self.selectable_from(if forward { 0 } else { count }, forward) {
                        Some(next) => next,
                        None => break,
                    }
                }
                None => break,
            };
            at = Some(next);
        }
        if let Some(ix) = at {
            self.select(ix, cx);
        }
    }

    /// Selects the last row it can select if `last`, or else the first,
    /// emitting [`ListEvent::Selected`] as a key does.
    pub fn select_end(&mut self, last: bool, cx: &mut Context<Self>) {
        let end = match last {
            true => self.selectable_from(self.delegate.count(), false),
            false => self.selectable_from(0, true),
        };
        if let Some(ix) = end {
            self.select(ix, cx);
        }
    }

    /// The first row the delegate can select at or after `ix` if
    /// `forward`, or else the last before it.
    fn selectable_from(&self, ix: usize, forward: bool) -> Option<usize> {
        let count = self.delegate.count();
        match forward {
            true => (ix..count).find(|&ix| self.delegate.selectable(ix)),
            false => (0..ix.min(count))
                .rev()
                .find(|&ix| self.delegate.selectable(ix)),
        }
    }

    /// Where a key that asks for row `ix` lands: on it if it can be
    /// selected, or else the nearest row that can past it, going the way
    /// the key went (from the selection), then the other way.
    fn settle(&self, ix: usize) -> Option<usize> {
        let back = self.selected.get().map_or(ix > 0, |selected| ix < selected);
        let (one, other) = match back {
            true => (
                self.selectable_from(ix + 1, false),
                self.selectable_from(ix, true),
            ),
            false => (
                self.selectable_from(ix, true),
                self.selectable_from(ix + 1, false),
            ),
        };
        one.or(other)
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let count = self.delegate.count();
        // Anything but a second `g` drops the first.
        let pending_g = std::mem::take(&mut self.pending_g);
        let vim = match self.delegate.vim_keys(cx) {
            true => vim_key(&event.keystroke, pending_g),
            false => None,
        };
        let key;
        let event = match vim {
            Some(VimKey::PendingG) => {
                self.pending_g = true;
                return cx.stop_propagation();
            }
            Some(VimKey::Is(name)) => {
                key = KeyDownEvent {
                    keystroke: Keystroke::parse(name).expect("a key's name"),
                    ..event.clone()
                };
                &key
            }
            None => event,
        };
        let page = page_rows(&self.scroll, count);
        match nav_key(event, self.selected.get(), count, page) {
            Some(NavKey::To(ix)) => {
                if let Some(ix) = self.settle(ix) {
                    self.select(ix, cx)
                }
            }
            Some(NavKey::Confirm) => {
                if let Some(ix) = self.selected.get() {
                    self.confirm_row(ix, window, cx);
                }
            }
            Some(NavKey::Left | NavKey::Right) | None => return,
        }
        cx.stop_propagation();
    }

    fn on_row_click(
        &mut self,
        ix: usize,
        event: &ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.delegate.selectable(ix) {
            return;
        }
        if event.click_count() >= 2 || self.delegate.click_confirms() {
            self.confirm_row(ix, window, cx);
        } else {
            self.select(ix, cx);
        }
    }

    fn render_rows(
        &mut self,
        range: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let focused = self.focus.is_focused(window);
        let count = self.delegate.count();
        range
            .map(|ix| {
                let state = RowState {
                    selected: self.selected.get() == Some(ix),
                    hovered: self.hovered == Some(ix),
                    focused,
                };
                let row = self.delegate.render_row(ix, state, window, cx);
                let name = self.delegate.row_name(ix, cx);
                state
                    .option(
                        div().id(self.delegate.row_id(ix)),
                        name,
                        (ix, count),
                        window,
                        cx,
                    )
                    .w_full()
                    .on_hover(cx.listener(move |list, hovered: &bool, _, cx| {
                        let now = if *hovered {
                            Some(ix)
                        } else {
                            list.hovered.filter(|&was| was != ix)
                        };
                        if now != list.hovered {
                            list.hovered = now;
                            cx.notify();
                        }
                    }))
                    .on_click(cx.listener(move |list, event, window, cx| {
                        list.on_row_click(ix, event, window, cx)
                    }))
                    .child(row)
                    .into_any_element()
            })
            .collect()
    }
}

/// What a vim key is in a list.
enum VimKey {
    /// The first `g` of `gg`.
    PendingG,
    /// The key it does what this one does.
    Is(&'static str),
}

/// What `keystroke` is as a vim key in a list, with a `g` before it if
/// `pending_g`: none for any other key, or one with a modifier but shift
/// (which only `G` takes).
fn vim_key(keystroke: &Keystroke, pending_g: bool) -> Option<VimKey> {
    let modifiers = keystroke.modifiers;
    if modifiers.control || modifiers.alt || modifiers.platform || modifiers.function {
        return None;
    }
    Some(match (keystroke.key.as_str(), modifiers.shift) {
        ("j", false) => VimKey::Is("down"),
        ("k", false) => VimKey::Is("up"),
        ("o", false) => VimKey::Is("enter"),
        ("g", false) if pending_g => VimKey::Is("home"),
        ("g", false) => VimKey::PendingG,
        ("g", true) => VimKey::Is("end"),
        _ => return None,
    })
}

impl<D: ListDelegate> Focusable for List<D> {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl<D: ListDelegate> Render for List<D> {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.focus_out.is_none() {
            let focus_out = cx.on_focus_out(&self.focus, window, |list, _, _, _| {
                list.pending_g = false;
            });
            self.focus_out = Some(focus_out);
        }
        let focus = self.focus.clone();
        let handle = self.scroll.0.borrow().base_handle.clone();
        // The focused node, so the selected row can be its active
        // descendant.
        let name = self.delegate.accessible_name(cx);
        node(div().id("kiln-list"), window, cx, Role::ListBox, name)
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key_down))
            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                window.focus(&focus, cx)
            })
            .relative()
            .size_full()
            .child(
                uniform_list(
                    "list-rows",
                    self.delegate.count(),
                    cx.processor(|list, range, window, cx| list.render_rows(range, window, cx)),
                )
                .track_scroll(&self.scroll)
                .size_full(),
            )
            .child(scrollbar(handle, self.grab.clone(), cx))
    }
}
