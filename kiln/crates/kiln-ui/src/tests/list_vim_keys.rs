// SPDX-License-Identifier: Apache-2.0

//! List's vim keys, which its delegate turns on: `j` and `k` move the
//! selection, `gg` and `G` go to the first and last row, and `o` confirms.

use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, Focusable as _, IntoElement,
    ParentElement as _, Render, Styled as _, Subscription, TestAppContext, VisualTestContext,
    Window, div, px,
};

use crate::{List, ListDelegate, ListEvent, ListRow, ROW_HEIGHT, RowState};

/// Five rows, with vim's keys while `vim` is set.
struct Rows {
    vim: bool,
}

impl ListDelegate for Rows {
    fn count(&self) -> usize {
        5
    }

    fn render_row(
        &mut self,
        ix: usize,
        state: RowState,
        _: &mut Window,
        _: &mut Context<List<Self>>,
    ) -> AnyElement {
        ListRow::new(state)
            .child(format!("Row {ix}"))
            .into_any_element()
    }

    fn vim_keys(&self, _: &App) -> bool {
        self.vim
    }
}

/// A view holding the list, and the events it emitted.
struct Host {
    list: Entity<List<Rows>>,
    events: Vec<ListEvent>,
    _events: Subscription,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .w(px(200.))
            .h(ROW_HEIGHT * 10.)
            .child(self.list.clone())
    }
}

/// The list, focused, with vim's keys if `vim`.
fn host(vim: bool, cx: &mut TestAppContext) -> (Entity<Host>, &mut VisualTestContext) {
    let (host, cx) = cx.add_window_view(|window, cx| {
        let list = cx.new(|cx| List::new(Rows { vim }, cx));
        let events = cx.subscribe_in(&list, window, |host: &mut Host, _, event, _, _| {
            host.events.push(*event)
        });
        Host {
            list,
            events: Vec::new(),
            _events: events,
        }
    });
    let list = host.read_with(cx, |host, _| host.list.clone());
    cx.update(|window, cx| window.focus(&list.focus_handle(cx), cx));
    press("", cx);
    (host, cx)
}

fn press(keys: &str, cx: &mut VisualTestContext) {
    if !keys.is_empty() {
        cx.simulate_keystrokes(keys);
    }
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
}

fn selected(host: &Entity<Host>, cx: &mut VisualTestContext) -> Option<usize> {
    host.read_with(cx, |host, cx| host.list.read(cx).selected())
}

fn take_events(host: &Entity<Host>, cx: &mut VisualTestContext) -> Vec<ListEvent> {
    host.update(cx, |host, _| std::mem::take(&mut host.events))
}

#[gpui::test]
fn j_and_k_move_the_selection_when_vim_keys_are_on(cx: &mut TestAppContext) {
    let (host, cx) = host(true, cx);
    press("j", cx);
    assert_eq!(selected(&host, cx), Some(0));
    press("j j", cx);
    assert_eq!(selected(&host, cx), Some(2));
    press("k", cx);
    assert_eq!(selected(&host, cx), Some(1));
    assert_eq!(
        take_events(&host, cx),
        [0, 1, 2, 1].map(ListEvent::Selected)
    );

    press("o", cx);
    assert_eq!(take_events(&host, cx), [ListEvent::Confirmed(1)]);
}

#[gpui::test]
#[allow(non_snake_case)]
fn gg_and_G_go_to_the_ends(cx: &mut TestAppContext) {
    let (host, cx) = host(true, cx);
    press("j j", cx);
    press("shift-g", cx);
    assert_eq!(selected(&host, cx), Some(4));
    press("g g", cx);
    assert_eq!(selected(&host, cx), Some(0));

    // A `g` then anything else is not `gg`.
    press("shift-g g j g", cx);
    assert_eq!(selected(&host, cx), Some(4));
}

#[gpui::test]
fn vim_keys_are_ignored_when_off(cx: &mut TestAppContext) {
    let (host, cx) = host(false, cx);
    press("down", cx);
    press("j j shift-g g g o", cx);
    assert_eq!(selected(&host, cx), Some(0));
    assert_eq!(take_events(&host, cx), [ListEvent::Selected(0)]);
}
