// SPDX-License-Identifier: Apache-2.0

//! The modal layer: one modal view at a time over the window, such as a
//! go-to-file picker or a command palette, named by a [`ModalId`].
//!
//! A modal is a [`ModalView`]: a GPUI `ManagedView` (focusable, emitting
//! `DismissEvent`) that can be dismissed from outside, as Escape would. The
//! layer hides it on its `DismissEvent`, or when focus leaves it (another
//! element is clicked, or the window deactivates), dismissing it then. If
//! a modal still has focus as it's hidden, focus goes to the layer's
//! fallback, else back to where it was before the modal showed.
//!
//! A modal that [`ModalView::stays_under`] the one shown over it isn't
//! dismissed: it's kept under, drawn but taking no mouse, and is the modal
//! showing again, focus where it was in it, once the one over it hides. At
//! most one modal is under.
//!
//! ```ignore
//! layer.update(cx, |layer, cx| layer.show_modal(GO_TO_FILE, picker, window, cx));
//! ```

use std::{collections::HashMap, rc::Rc};

use gpui::{
    AnyView, App, Context, DismissEvent, Entity, EntityId, EventEmitter, FocusHandle,
    Focusable as _, InteractiveElement as _, IntoElement, ManagedView, ParentElement as _, Render,
    Styled as _, Subscription, Window, div,
};

use crate::{Picker, PickerDelegate};

/// A modal's identity: `"quick_open"`, `"command_palette"`, …
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ModalId(pub &'static str);

/// A view the modal layer can show.
pub trait ModalView: ManagedView {
    /// Dismisses it as Escape would. It emits `DismissEvent`, as the default
    /// does.
    fn dismiss(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        cx.emit(DismissEvent);
    }

    /// Whether it stays, under `over`, when that modal is shown while this
    /// one is showing, rather than being dismissed.
    fn stays_under(&self, _over: ModalId) -> bool {
        false
    }
}

impl<D: PickerDelegate> ModalView for Picker<D> {
    fn dismiss(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        Picker::dismiss(self, window, cx);
    }
}

/// What the layer tells its host as modals come and go.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModalEvent {
    Shown(ModalId),
    /// Hidden: dismissed, picked from, or left for another element.
    Dismissed(ModalId),
}

/// Where focus goes when a modal that has it hides.
pub type FocusFallback = Rc<dyn Fn(&mut Window, &mut App) -> Option<FocusHandle>>;

/// Dismisses a modal, as Escape would.
type Dismiss = Rc<dyn Fn(&mut Window, &mut App)>;

/// [`ModalView::stays_under`] of a modal.
type StaysUnder = Rc<dyn Fn(ModalId, &App) -> bool>;

struct Active {
    id: ModalId,
    entity: EntityId,
    view: AnyView,
    dismiss: Dismiss,
    focus: FocusHandle,
    stays_under: StaysUnder,
}

/// A modal kept under the one showing.
struct Under {
    modal: Active,
    /// Where focus was in it when it was covered.
    focused: FocusHandle,
}

/// The modal showing, if any, and one kept under it, drawn over its host.
#[derive(Default)]
pub struct ModalLayer {
    active: Option<Active>,
    under: Option<Under>,
    /// Per modal shown: its dismissal and its blur.
    subscriptions: HashMap<EntityId, [Subscription; 2]>,
    /// Focused before each modal showed, by its entity.
    previous: HashMap<EntityId, FocusHandle>,
    fallback: Option<FocusFallback>,
}

impl EventEmitter<ModalEvent> for ModalLayer {}

impl ModalLayer {
    pub fn new() -> Self {
        Self::default()
    }

    /// Where focus goes when a modal that has it hides, rather than back
    /// to where it was before it showed: the host's main view, say. `None`
    /// from it falls back to where focus was.
    pub fn set_focus_fallback(&mut self, fallback: FocusFallback) {
        self.fallback = Some(fallback);
    }

    /// The modal showing, if any.
    pub fn modal(&self) -> Option<ModalId> {
        self.active.as_ref().map(|active| active.id)
    }

    /// The view of the modal showing, if any.
    pub fn modal_view(&self) -> Option<&AnyView> {
        self.active.as_ref().map(|active| &active.view)
    }

    /// Shows `modal` as `id` and focuses it unless focus is in it already.
    /// The one showing, unless it's the same entity, is kept under it if it
    /// [`ModalView::stays_under`] `id`, and else dismissed. It hides on its
    /// `DismissEvent` or when focus leaves it.
    pub fn show_modal<M: ModalView>(
        &mut self,
        id: ModalId,
        modal: Entity<M>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let entity = modal.entity_id();
        // The one under, shown again, comes out from under.
        let was_under = self
            .under
            .take_if(|under| under.modal.entity == entity)
            .is_some();
        // Dismissing the one showing brings back the one under it, which is
        // then asked in turn.
        while let Some(active) = self.active.as_ref() {
            if active.entity == entity {
                break;
            }
            if self.under.is_none() && (active.stays_under)(id, cx) {
                self.cover(window, cx);
                break;
            }
            self.dismiss_modal(window, cx);
        }
        let focus = modal.focus_handle(cx);
        if !focus.contains_focused(window, cx) {
            // One that was under keeps where focus was before it first showed.
            if !was_under && let Some(previous) = window.focused(cx) {
                self.previous.insert(entity, previous);
            }
            window.focus(&focus, cx);
        }
        let dismissed = cx.subscribe_in(
            &modal,
            window,
            move |layer, modal, _: &DismissEvent, window, cx| {
                layer.dismissed(modal.entity_id(), modal.focus_handle(cx), window, cx)
            },
        );
        let weak = modal.downgrade();
        let left = cx.on_blur(&focus, window, move |layer, window, cx| {
            // Covered or gone, its blur doesn't hide it.
            if layer.active.as_ref().map(|active| active.entity) != Some(entity) {
                return;
            }
            if let Some(modal) = weak.upgrade()
                && modal.focus_handle(cx).is_focused(window)
            {
                // The window deactivated: GPUI blurs then too, focus
                // staying on the modal.
                modal.update(cx, |modal, cx| modal.dismiss(window, cx));
            }
            layer.hide(window, cx);
        });
        self.subscriptions.insert(entity, [dismissed, left]);
        let weak = modal.downgrade();
        let asked = weak.clone();
        self.active = Some(Active {
            id,
            entity,
            focus,
            stays_under: Rc::new(move |over, cx| {
                asked
                    .upgrade()
                    .is_some_and(|modal| modal.read(cx).stays_under(over))
            }),
            view: modal.into(),
            dismiss: Rc::new(move |window, cx| {
                if let Some(modal) = weak.upgrade() {
                    modal.update(cx, |modal, cx| modal.dismiss(window, cx));
                }
            }),
        });
        cx.emit(ModalEvent::Shown(id));
        cx.notify();
    }

    /// Keeps the modal showing under the one about to show.
    fn cover(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(modal) = self.active.take() else {
            return;
        };
        let focused = window
            .focused(cx)
            .filter(|focused| modal.focus.contains(focused, window))
            .unwrap_or_else(|| modal.focus.clone());
        self.under = Some(Under { modal, focused });
    }

    /// Dismisses the modal showing, as Escape would. One under it stays.
    pub fn dismiss_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(active) = self.active.as_ref() else {
            return;
        };
        // Held while it's dismissed: the layer may have been all that
        // kept it.
        let (dismiss, _view) = (active.dismiss.clone(), active.view.clone());
        self.hide(window, cx);
        dismiss(window, cx);
    }

    /// Hides the modal showing without dismissing it. The one under it, if
    /// any, is showing again, with focus back where it was.
    fn hide(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(active) = self.active.take() else {
            return;
        };
        cx.emit(ModalEvent::Dismissed(active.id));
        if let Some(Under { modal, focused }) = self.under.take() {
            window.focus(&focused, cx);
            cx.emit(ModalEvent::Shown(modal.id));
            self.active = Some(modal);
        }
        cx.notify();
    }

    /// A modal emitted `DismissEvent`: focus leaves it, if it has it, and
    /// it hides if it's the one showing or the one under.
    fn dismissed(
        &mut self,
        entity: EntityId,
        focus: FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let previous = self.previous.remove(&entity);
        let showing = self.active.as_ref().map(|active| active.entity) == Some(entity);
        // With one under, `hide` gives focus back to it.
        if !(showing && self.under.is_some()) && focus.contains_focused(window, cx) {
            let fallback = self.fallback.clone();
            let to = fallback
                .and_then(|fallback| fallback(window, cx))
                .or(previous);
            if let Some(to) = to {
                window.focus(&to, cx);
            }
        }
        if showing {
            self.hide(window, cx);
        } else if let Some(under) = self.under.take_if(|under| under.modal.entity == entity) {
            cx.emit(ModalEvent::Dismissed(under.modal.id));
            cx.notify();
        }
    }
}

impl Render for ModalLayer {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        // The modal positions itself, over the layer's host; between the one
        // under and it, a cover takes the mouse.
        let under = self.under.as_ref().map(|under| under.modal.view.clone());
        let cover = under
            .is_some()
            .then(|| div().absolute().inset_0().occlude());
        div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .children(under)
            .children(cover)
            .children(self.modal_view().cloned())
    }
}
