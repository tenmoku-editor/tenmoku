// SPDX-License-Identifier: Apache-2.0

//! What a chat that can't send yet shows in place of its empty transcript:
//! the host's ways to chat as rows, each with its state and what choosing
//! it does, and a link to the settings ([`ChatSetup`], set with
//! [`ChatView::set_setup`]).
//!
//! It stays provider-neutral: every row's text is the host's, already
//! localized, and a row is known only by its id. The view's own text is
//! generic: "Checking…", the choose and check-again buttons and the
//! settings link. Choosing a row, checking it again or the link emits a
//! [`SetupEvent`]; a row whose action is
//! [`SetupAction::SetKey`] asks for the key as the no-key state always did
//! ([`ChatViewEvent::SetKeyRequested`]).
//!
//! [`ChatView::set_setup`]: crate::ChatView::set_setup
//! [`ChatViewEvent::SetKeyRequested`]: crate::ChatViewEvent::SetKeyRequested

use gpui::{
    AnyElement, Context, EventEmitter, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, Styled as _, div, prelude::FluentBuilder as _, px,
};
use kiln_l10n::{text, tr, verbatim};
use kiln_ui::{Button, EmptyState, Icon, ScrollArea, UiTheme, h_flex, v_flex};

use crate::{ChatView, view::set_key_button};

/// The chooser's debug selector, which tests (and the no-key state's
/// earlier tests) find it by.
pub const SETUP_SELECTOR: &str = verbatim!("chat-no-key");

/// The chooser the host shows while the chat can't send: a heading and a
/// hint over its rows, and the settings link.
#[derive(Clone, Debug, PartialEq)]
pub struct ChatSetup {
    pub heading: SharedString,
    pub hint: SharedString,
    pub rows: Vec<SetupRow>,
    /// Whether the settings link shows; pressing it emits
    /// [`SetupEvent::OpenSettings`].
    pub settings_link: bool,
}

/// One way to chat.
#[derive(Clone, Debug, PartialEq)]
pub struct SetupRow {
    /// The host's name for it, which [`SetupEvent::Chosen`] carries; also
    /// the row's debug selectors' suffix (`chat-setup-row-<id>`,
    /// `chat-setup-choose-<id>`, `chat-setup-retry-<id>`,
    /// `chat-setup-state-<id>`).
    pub id: SharedString,
    pub title: SharedString,
    /// What it is, under the title.
    pub detail: SharedString,
    pub state: SetupState,
    /// What its button does. A row being checked or unavailable has none,
    /// whatever this says.
    pub action: SetupAction,
}

/// Where a row stands.
#[derive(Clone, Debug, PartialEq)]
pub enum SetupState {
    /// It can be chosen; the text says what was found (versions), if
    /// anything.
    Ready(Option<SharedString>),
    /// Something is missing first: the reason.
    NeedsSetup(SharedString),
    /// The host is still finding out: shown as the view's "Checking…".
    Checking,
    /// It can't be used here: the reason. It can't be chosen.
    Unavailable(SharedString),
}

/// What a row's button does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SetupAction {
    /// Emits [`SetupEvent::Chosen`] with the row's id.
    Choose,
    /// Emits [`ChatViewEvent::SetKeyRequested`]: the button is Set API Key.
    SetKey,
    /// Emits [`SetupEvent::Retry`] with the row's id: the button is Check
    /// Again, for a row whose host can look again (a program installed
    /// since).
    Retry,
    /// No button.
    None,
}

/// What the user did in the chooser.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SetupEvent {
    /// They chose the row with this id.
    Chosen(SharedString),
    /// They asked for the row with this id to be checked again.
    Retry(SharedString),
    /// They pressed the settings link.
    OpenSettings,
}

impl EventEmitter<SetupEvent> for ChatView {}

impl SetupRow {
    /// The action its button does now: none while it's checked or
    /// unavailable.
    pub fn live_action(&self) -> SetupAction {
        match self.state {
            SetupState::Checking | SetupState::Unavailable(_) => SetupAction::None,
            SetupState::Ready(_) | SetupState::NeedsSetup(_) => self.action,
        }
    }
}

impl ChatView {
    /// Presses row `index`'s button, as a click does.
    pub fn press_setup_row(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(row) = self.setup.as_ref().and_then(|setup| setup.rows.get(index)) else {
            return;
        };
        let (action, id) = (row.live_action(), row.id.clone());
        match action {
            SetupAction::Choose => {
                self.close_setup(cx);
                cx.emit(SetupEvent::Chosen(id));
            }
            SetupAction::SetKey => self.request_key(cx),
            SetupAction::Retry => cx.emit(SetupEvent::Retry(id)),
            SetupAction::None => {}
        }
    }

    /// The chooser, in [`EmptyState`]'s frame: the host's, or with none
    /// set, the no-key state's heading and its Set API Key button.
    pub(crate) fn render_setup(&self, ui: &UiTheme, cx: &mut Context<Self>) -> AnyElement {
        let frame = EmptyState::new()
            .icon(Icon::MessageSquare)
            .selector(SETUP_SELECTOR);
        let Some(setup) = &self.setup else {
            return frame
                .heading(tr!("chat-view-no-key"))
                .action(set_key_button(cx))
                .into_any_element();
        };
        let rows =
            (setup.rows.iter().enumerate()).map(|(index, row)| render_row(index, row, ui, cx));
        let mut frame = frame
            .heading(setup.heading.clone())
            .hint(setup.hint.clone())
            .action(
                v_flex()
                    .w_full()
                    .max_w(px(420.))
                    .gap_2()
                    .pt_2()
                    .children(rows),
            );
        if setup.settings_link {
            let open = cx.listener(|_, _, _, cx| cx.emit(SetupEvent::OpenSettings));
            frame = frame.action(
                Button::new(
                    verbatim!("chat-setup-settings"),
                    text!("chat-view-setup-settings"),
                )
                .small()
                .ghost()
                .debug_selector(|| verbatim!("chat-setup-settings").into())
                .on_click(open),
            );
        }
        if self.asked {
            let close = cx.listener(|this, _, _, cx| this.close_setup(cx));
            frame = frame.action(
                Button::new(
                    verbatim!("chat-setup-close"),
                    text!("chat-view-setup-close"),
                )
                .small()
                .ghost()
                .debug_selector(|| verbatim!("chat-setup-close").into())
                .on_click(close),
            );
        }
        // A narrow, short panel wraps the rows taller than it: scrolled as
        // one, still centred where they fit.
        ScrollArea::new(verbatim!("chat-setup-scroll"))
            .debug_selector(|| verbatim!("chat-setup-scroll").into())
            .flex_1()
            .min_h_0()
            .child(v_flex().flex_none().min_h_full().py_2().child(frame))
            .into_any_element()
    }
}

/// Row `index`: its title and detail, its state under them, and its button.
fn render_row(
    index: usize,
    row: &SetupRow,
    ui: &UiTheme,
    cx: &mut Context<ChatView>,
) -> AnyElement {
    let (state, color): (Option<SharedString>, _) = match &row.state {
        SetupState::Ready(found) => (found.clone(), ui.muted_text),
        SetupState::NeedsSetup(reason) => (Some(reason.clone()), ui.text),
        SetupState::Checking => (Some(tr!("chat-view-setup-checking")), ui.muted_text),
        SetupState::Unavailable(reason) => (Some(reason.clone()), ui.muted_text),
    };
    let id = row.id.clone();
    let button = match row.live_action() {
        SetupAction::Choose => {
            let press = cx.listener(move |this, _, _, cx| this.press_setup_row(index, cx));
            let choose = selector(verbatim!("chat-setup-choose"), &id);
            Some(
                Button::new(
                    (verbatim!("chat-setup-choose"), index),
                    text!("chat-view-setup-choose"),
                )
                .small()
                .primary()
                .name(row.title.clone())
                .debug_selector(move || choose.clone())
                .on_click(press)
                .into_any_element(),
            )
        }
        SetupAction::SetKey => Some(set_key_button(cx).into_any_element()),
        SetupAction::Retry => {
            let press = cx.listener(move |this, _, _, cx| this.press_setup_row(index, cx));
            let retry = selector(verbatim!("chat-setup-retry"), &id);
            Some(
                Button::new(
                    (verbatim!("chat-setup-retry"), index),
                    text!("chat-view-setup-retry"),
                )
                .small()
                .name(row.title.clone())
                .debug_selector(move || retry.clone())
                .on_click(press)
                .into_any_element(),
            )
        }
        SetupAction::None => None,
    };
    let row_selector = selector(verbatim!("chat-setup-row"), &id);
    let state_selector = selector(verbatim!("chat-setup-state"), &id);
    let unavailable = matches!(row.state, SetupState::Unavailable(_));
    h_flex()
        .debug_selector(move || row_selector.clone())
        .w_full()
        .gap_2()
        .items_center()
        .p_2()
        .border_1()
        .border_color(ui.border)
        .rounded_md()
        .text_left()
        .when(unavailable, |row| row.opacity(0.6))
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap_0p5()
                .child(div().text_color(ui.text).child(row.title.clone()))
                .child(div().text_color(ui.muted_text).child(row.detail.clone()))
                .children(state.map(|state| {
                    div()
                        .debug_selector(move || state_selector.clone())
                        .text_color(color)
                        .child(state)
                })),
        )
        .children(button)
        .into_any_element()
}

/// Row `id`'s debug selector of `kind`.
fn selector(kind: &str, id: &str) -> String {
    format!("{kind}-{id}")
}

#[cfg(test)]
#[path = "setup_tests.rs"]
mod tests;
