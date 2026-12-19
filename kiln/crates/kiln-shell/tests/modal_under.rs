// SPDX-License-Identifier: Apache-2.0

//! A modal that stays under the one shown over it: drawn but taking no
//! mouse, not dismissed, and showing again with its focus once that one
//! hides. One that doesn't stay is dismissed.

use std::{cell::Cell, cell::RefCell, rc::Rc};

use gpui::{
    App, AppContext as _, Context, DismissEvent, Entity, EventEmitter, FocusHandle, Focusable,
    InteractiveElement as _, IntoElement, Modifiers, MouseButton, ParentElement as _, Pixels,
    Render, Styled as _, TestAppContext, VisualTestContext, Window, div, px,
};
use kiln_shell::{ModalEvent, ModalId, ModalLayer, ModalView};

const UNDER: ModalId = ModalId("under");
const OVER: ModalId = ModalId("over");

/// A modal with a focusable body in it, which counts its clicks.
struct Sheet {
    name: &'static str,
    /// Where its body is, so two don't share a place.
    top: Pixels,
    stays_under: Option<ModalId>,
    focus: FocusHandle,
    body: FocusHandle,
    clicks: Rc<Cell<usize>>,
    dismissed: usize,
}

impl EventEmitter<DismissEvent> for Sheet {}

impl Focusable for Sheet {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Sheet {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let (name, clicks) = (self.name, self.clicks.clone());
        div().track_focus(&self.focus).absolute().inset_0().child(
            div()
                .debug_selector(move || name.to_owned())
                .track_focus(&self.body)
                .mt(self.top)
                .w(px(40.))
                .h(px(20.))
                .on_mouse_down(MouseButton::Left, move |_, _, _| {
                    clicks.set(clicks.get() + 1)
                }),
        )
    }
}

impl ModalView for Sheet {
    fn dismiss(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.dismissed += 1;
        cx.emit(DismissEvent);
    }

    fn stays_under(&self, over: ModalId) -> bool {
        self.stays_under == Some(over)
    }
}

struct Host {
    layer: Entity<ModalLayer>,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().relative().size_full().child(self.layer.clone())
    }
}

struct Opened<'a> {
    layer: Entity<ModalLayer>,
    events: Rc<RefCell<Vec<ModalEvent>>>,
    cx: &'a mut VisualTestContext,
}

impl Opened<'_> {
    fn sheet(&mut self, name: &'static str, stays_under: Option<ModalId>) -> Entity<Sheet> {
        self.cx.new(|cx| Sheet {
            name,
            top: px(if name == "sheet-over" { 100. } else { 0. }),
            stays_under,
            focus: cx.focus_handle(),
            body: cx.focus_handle(),
            clicks: Rc::default(),
            dismissed: 0,
        })
    }

    fn draw(&mut self) {
        self.cx.run_until_parked();
        self.cx.update(|window, cx| window.draw(cx).clear(cx));
        self.cx.run_until_parked();
    }

    fn show(&mut self, id: ModalId, modal: &Entity<Sheet>) {
        let (layer, modal) = (self.layer.clone(), modal.clone());
        self.cx.update(|window, cx| {
            layer.update(cx, |layer, cx| layer.show_modal(id, modal, window, cx))
        });
        self.draw();
    }

    fn modal(&mut self) -> Option<ModalId> {
        self.layer.read_with(self.cx, |layer, _| layer.modal())
    }

    /// Shows `under` with its body focused, as the module's blur rule wants:
    /// in the same update, so the modal's own handle never loses focus. Then
    /// shows `over` on it.
    fn cover(&mut self, under: &Entity<Sheet>, over: &Entity<Sheet>) {
        let (layer, modal) = (self.layer.clone(), under.clone());
        self.cx.update(|window, cx| {
            let body = modal.read(cx).body.clone();
            layer.update(cx, |layer, cx| layer.show_modal(UNDER, modal, window, cx));
            window.focus(&body, cx);
        });
        self.draw();
        self.events.borrow_mut().clear();
        self.show(OVER, over);
    }

    fn body_focused(&mut self, sheet: &Entity<Sheet>) -> bool {
        let body = sheet.read_with(self.cx, |sheet, _| sheet.body.clone());
        self.cx.update(|window, _| body.is_focused(window))
    }

    fn click(&mut self, selector: &'static str) {
        let bounds = self.cx.debug_bounds(selector).expect(selector);
        self.cx.simulate_click(bounds.center(), Modifiers::none());
        self.draw();
    }
}

fn open(cx: &mut TestAppContext) -> Opened<'_> {
    let events = Rc::new(RefCell::new(Vec::new()));
    let sink = events.clone();
    let (host, cx) = cx.add_window_view(move |_, cx| {
        let layer = cx.new(|_| ModalLayer::new());
        cx.subscribe(&layer, move |_, _, event, _| sink.borrow_mut().push(*event))
            .detach();
        Host { layer }
    });
    let layer = host.read_with(cx, |host, _| host.layer.clone());
    // Focus changes are heard as an active window draws.
    cx.update(|window, _| window.activate_window());
    Opened { layer, events, cx }
}

#[gpui::test]
fn a_modal_kept_under_is_drawn_and_returns(cx: &mut TestAppContext) {
    let mut s = open(cx);
    let under = s.sheet("sheet-under", Some(OVER));
    let over = s.sheet("sheet-over", None);
    s.cover(&under, &over);
    assert_eq!(s.modal(), Some(OVER));
    assert!(s.cx.debug_bounds("sheet-under").is_some(), "still drawn");
    assert_eq!(under.read_with(s.cx, |sheet, _| sheet.dismissed), 0);
    assert_eq!(*s.events.borrow(), [ModalEvent::Shown(OVER)]);
    let clicks = under.read_with(s.cx, |sheet, _| sheet.clicks.clone());
    let at = s.cx.debug_bounds("sheet-under").unwrap().center();
    s.cx.simulate_click(at, Modifiers::none());
    s.draw();
    assert_eq!(clicks.get(), 0, "covered, it takes no clicks");

    // Dismissed by itself: the one under is back, focus where it was.
    s.events.borrow_mut().clear();
    over.update(s.cx, |_, cx| cx.emit(DismissEvent));
    s.draw();
    assert_eq!(s.modal(), Some(UNDER));
    assert!(s.body_focused(&under));
    assert_eq!(
        *s.events.borrow(),
        [ModalEvent::Dismissed(OVER), ModalEvent::Shown(UNDER)]
    );
    s.click("sheet-under");
    assert_eq!(clicks.get(), 1, "uncovered, it takes them");

    // Dismissed by the host, which acts on the one showing only.
    s.show(OVER, &over);
    let layer = s.layer.clone();
    s.cx.update(|window, cx| layer.update(cx, |layer, cx| layer.dismiss_modal(window, cx)));
    s.draw();
    assert_eq!(s.modal(), Some(UNDER));
    assert!(s.body_focused(&under));
    assert_eq!(under.read_with(s.cx, |sheet, _| sheet.dismissed), 0);

    // Dismissed by itself while covered, it's gone.
    s.show(OVER, &over);
    under.update(s.cx, |_, cx| cx.emit(DismissEvent));
    s.draw();
    assert_eq!(s.modal(), Some(OVER));
    assert!(s.cx.debug_bounds("sheet-under").is_none());
    over.update(s.cx, |_, cx| cx.emit(DismissEvent));
    s.draw();
    assert_eq!(s.modal(), None);
}

#[gpui::test]
fn a_modal_not_kept_under_is_dismissed(cx: &mut TestAppContext) {
    let mut s = open(cx);
    let under = s.sheet("sheet-under", None);
    let over = s.sheet("sheet-over", None);
    s.cover(&under, &over);
    assert_eq!(s.modal(), Some(OVER));
    assert_eq!(under.read_with(s.cx, |sheet, _| sheet.dismissed), 1);
    assert!(s.cx.debug_bounds("sheet-under").is_none());
    assert_eq!(
        *s.events.borrow(),
        [ModalEvent::Dismissed(UNDER), ModalEvent::Shown(OVER)]
    );
}
