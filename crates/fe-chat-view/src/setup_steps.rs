// SPDX-License-Identifier: Apache-2.0

//! A host's guided setup: the steps to take before the chat can send, each
//! done or to do, with what it found or the command it names and buttons
//! for it, and Retry ([`SetupSteps`], set with [`ChatView::set_setup_steps`]).
//!
//! While a chat has no turns it shows them in place of the chooser
//! ([`crate::setup`]), and the composer stays open: what's typed meanwhile
//! is kept, and sends once the host takes the steps away. A host can also
//! show one step under the state in place of the send
//! ([`ChatView::set_block_step`]), as a link to it.
//!
//! It stays provider-neutral: the titles, details, commands and links are
//! the host's. The view's own text is generic: Done, To do, Copy, Copied,
//! Open Link, Open Terminal and Retry. A button emits a [`StepEvent`] with
//! its text, which the host acts on; the view runs nothing itself.
//!
//! [`ChatView::set_setup_steps`]: crate::ChatView::set_setup_steps
//! [`ChatView::set_block_step`]: crate::ChatView::set_block_step

use gpui::{
    AnyElement, Context, Div, EventEmitter, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, Styled as _, div, prelude::FluentBuilder as _, relative,
};
use kiln_l10n::{text, tr, verbatim};
use kiln_ui::{Button, ScrollArea, UiTheme, h_flex, v_flex};

use crate::{ChatView, reply};

/// The guided setup's debug selector.
pub const STEPS_SELECTOR: &str = verbatim!("chat-setup-steps");

/// The steps the host shows while the chat can't send yet.
#[derive(Clone, Debug, PartialEq)]
pub struct SetupSteps {
    pub heading: SharedString,
    pub hint: SharedString,
    pub steps: Vec<SetupStep>,
    /// The host is checking again: Retry shows "Checking…" and does
    /// nothing.
    pub checking: bool,
}

/// One step.
#[derive(Clone, Debug, PartialEq)]
pub struct SetupStep {
    /// The host's name for it: its debug selectors' suffix
    /// (`chat-setup-step-<id>`, `chat-setup-step-status-<id>`,
    /// `chat-setup-step-copy-<id>`, `chat-setup-step-link-<id>`,
    /// `chat-setup-step-terminal-<id>`).
    pub id: SharedString,
    pub title: SharedString,
    /// What it's for, or why it's to do, under the title.
    pub detail: SharedString,
    pub status: StepStatus,
    /// The command it names, shown as code under the detail.
    pub command: Option<SharedString>,
    /// Its buttons, in order. A done step shows none.
    pub actions: Vec<StepAction>,
}

/// Where a step stands.
#[derive(Clone, Debug, PartialEq)]
pub enum StepStatus {
    /// Done: the text says what was found (a path and a version), if
    /// anything.
    Done(Option<SharedString>),
    /// Still to do.
    ToDo,
    /// The host can't know: no mark, and the detail says when it's needed.
    Unknown,
}

/// What a step's button does: each emits the [`StepEvent`] of its name
/// with its text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StepAction {
    /// Copy: the button then reads Copied.
    Copy(SharedString),
    /// Open Link: a web page.
    OpenUrl(SharedString),
    /// Open Terminal: a command for the host to type, never run.
    OpenTerminal(SharedString),
}

/// What the user pressed in the guided setup.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StepEvent {
    /// Copy this text to the clipboard.
    Copy(SharedString),
    /// Open this page.
    OpenUrl(SharedString),
    /// Open a terminal with this command typed in.
    OpenTerminal(SharedString),
    /// Check again.
    Retry,
}

impl EventEmitter<StepEvent> for ChatView {}

/// A button of a step: one of the guided setup's, or the step under the
/// state in place of the send.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StepAt {
    Setup(usize),
    Block,
}

impl StepAction {
    fn event(&self) -> StepEvent {
        match self {
            StepAction::Copy(text) => StepEvent::Copy(text.clone()),
            StepAction::OpenUrl(url) => StepEvent::OpenUrl(url.clone()),
            StepAction::OpenTerminal(command) => StepEvent::OpenTerminal(command.clone()),
        }
    }

    /// Its debug selector's kind.
    fn kind(&self) -> &'static str {
        match self {
            StepAction::Copy(_) => verbatim!("copy"),
            StepAction::OpenUrl(_) => verbatim!("link"),
            StepAction::OpenTerminal(_) => verbatim!("terminal"),
        }
    }
}

impl ChatView {
    /// Step `at`, as set.
    fn step(&self, at: StepAt) -> Option<&SetupStep> {
        match at {
            StepAt::Setup(index) => self.steps.as_ref()?.steps.get(index),
            StepAt::Block => self.block_step.as_ref(),
        }
    }

    /// Presses step `step`'s button `action` in the guided setup, as a
    /// click does.
    pub fn press_step_action(&mut self, step: usize, action: usize, cx: &mut Context<Self>) {
        self.press_at(StepAt::Setup(step), action, cx);
    }

    /// Presses button `action` of the step under the state in place of the
    /// send, as a click does.
    pub fn press_block_step_action(&mut self, action: usize, cx: &mut Context<Self>) {
        self.press_at(StepAt::Block, action, cx);
    }

    fn press_at(&mut self, at: StepAt, action: usize, cx: &mut Context<Self>) {
        let Some(step) = self.step(at) else {
            return;
        };
        if matches!(step.status, StepStatus::Done(_)) {
            return;
        }
        let Some(pressed) = step.actions.get(action) else {
            return;
        };
        let event = pressed.event();
        if matches!(pressed, StepAction::Copy(_)) {
            self.copied = Some((at, action));
            cx.notify();
        }
        cx.emit(event);
    }

    /// Presses Retry, as a click does: nothing while the host checks.
    pub fn press_setup_retry(&mut self, cx: &mut Context<Self>) {
        if (self.steps.as_ref()).is_some_and(|steps| !steps.checking) {
            cx.emit(StepEvent::Retry);
        }
    }

    /// Whether button `action` of step `at` was the last Copy pressed.
    pub(crate) fn copied(&self, at: StepAt, action: usize) -> bool {
        self.copied == Some((at, action))
    }

    /// The guided setup, top to bottom and scrolled as one: the heading and
    /// hint, Retry, then the steps. A narrow panel wraps them tall, so
    /// Retry comes before them, where it's always in reach.
    pub(crate) fn render_steps(
        &self,
        steps: &SetupSteps,
        ui: &UiTheme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let rows: Vec<AnyElement> = (steps.steps.iter().enumerate())
            .map(|(index, step)| self.render_step(StepAt::Setup(index), step, ui, cx))
            .collect();
        let retry = if steps.checking {
            Button::new(
                verbatim!("chat-setup-steps-retry"),
                text!("chat-view-setup-checking"),
            )
            .small()
            .disabled(true)
        } else {
            let retry = cx.listener(|this, _, _, cx| this.press_setup_retry(cx));
            Button::new(
                verbatim!("chat-setup-steps-retry"),
                text!("chat-view-setup-steps-retry"),
            )
            .small()
            .primary()
            .on_click(retry)
        }
        .debug_selector(|| verbatim!("chat-setup-steps-retry").into());
        ScrollArea::new(verbatim!("chat-setup-steps-scroll"))
            .debug_selector(|| STEPS_SELECTOR.into())
            .flex_1()
            .min_h_0()
            .child(
                v_flex()
                    .p_3()
                    .gap_2()
                    .child(
                        div()
                            .debug_selector(|| verbatim!("chat-setup-steps-heading").into())
                            .text_color(ui.text)
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(steps.heading.clone()),
                    )
                    .child(div().text_color(ui.muted_text).child(steps.hint.clone()))
                    .child(h_flex().child(retry))
                    .children(rows),
            )
            .into_any_element()
    }

    /// Step `at`: its title and status, its detail and command, and its
    /// buttons.
    pub(crate) fn render_step(
        &self,
        at: StepAt,
        step: &SetupStep,
        ui: &UiTheme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = step.id.clone();
        let done = matches!(step.status, StepStatus::Done(_));
        let status: Option<(SharedString, Option<SharedString>, _)> = match &step.status {
            StepStatus::Done(found) => Some((
                tr!("chat-view-setup-step-done"),
                found.clone(),
                ui.muted_text,
            )),
            StepStatus::ToDo => Some((tr!("chat-view-setup-step-to-do"), None, ui.text)),
            StepStatus::Unknown => None,
        };
        let status = status.map(|(label, found, color)| {
            let status_selector = selector(verbatim!("chat-setup-step-status"), &id);
            h_flex()
                .debug_selector(move || status_selector.clone())
                .gap_1()
                .text_color(color)
                .child(label)
                .children(found.map(|found| div().text_color(ui.muted_text).child(found)))
        });
        let command = (!done).then(|| self.step_command(step, ui, cx)).flatten();
        let buttons = (!done).then(|| self.step_buttons(at, step, cx));
        let step_selector = selector(verbatim!("chat-setup-step"), &id);
        v_flex()
            .debug_selector(move || step_selector.clone())
            .w_full()
            .gap_1()
            .p_2()
            .border_1()
            .border_color(ui.border)
            .rounded_md()
            .text_left()
            .when(done, |row| row.opacity(0.8))
            .child(
                h_flex()
                    .gap_2()
                    .justify_between()
                    .child(div().text_color(ui.text).child(step.title.clone()))
                    .children(status),
            )
            .child(div().text_color(ui.muted_text).child(step.detail.clone()))
            .children(command)
            .children(buttons)
            .into_any_element()
    }

    /// Step `at` as a link under the state in place of the send: its
    /// command and buttons in one row, so a short panel keeps the state's
    /// own buttons in reach. The title names its buttons.
    pub(crate) fn render_step_link(
        &self,
        at: StepAt,
        step: &SetupStep,
        ui: &UiTheme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let step_selector = selector(verbatim!("chat-setup-step"), &step.id);
        h_flex()
            .debug_selector(move || step_selector.clone())
            .gap_1()
            .flex_wrap()
            .items_center()
            .children(self.step_command(step, ui, cx))
            .child(self.step_buttons(at, step, cx))
            .into_any_element()
    }

    /// The command `step` names, as code.
    fn step_command(&self, step: &SetupStep, ui: &UiTheme, cx: &Context<Self>) -> Option<Div> {
        let style = reply::reply_style(self.composer().read(cx).theme(), ui);
        let command = step.command.clone()?;
        Some(
            div()
                .px_1()
                .rounded_md()
                .bg(style.code_background)
                .font_family(style.code_font_family.clone())
                .text_size(style.code_font_size)
                .line_height(relative(style.code_line_height))
                .child(command),
        )
    }

    /// Step `at`'s buttons, named by its title; a Copy pressed reads
    /// Copied.
    fn step_buttons(&self, at: StepAt, step: &SetupStep, cx: &mut Context<Self>) -> Div {
        let id = step.id.clone();
        h_flex()
            .gap_1()
            .flex_wrap()
            .children((step.actions.iter().enumerate()).map(|(action, pressed)| {
                let label = match pressed {
                    StepAction::Copy(_) if self.copied(at, action) => {
                        text!("chat-view-setup-copied")
                    }
                    StepAction::Copy(_) => text!("chat-view-setup-copy"),
                    StepAction::OpenUrl(_) => text!("chat-view-setup-open-link"),
                    StepAction::OpenTerminal(_) => text!("chat-view-setup-open-terminal"),
                };
                let press = cx.listener(move |this, _, _, cx| this.press_at(at, action, cx));
                let button_selector = selector(
                    &format!("{}-{}", verbatim!("chat-setup-step"), pressed.kind()),
                    &id,
                );
                let element_id = SharedString::from(button_selector.clone());
                Button::new((element_id, action), label)
                    .small()
                    .name(step.title.clone())
                    .debug_selector(move || button_selector.clone())
                    .on_click(press)
            }))
    }
}

/// Step `id`'s debug selector of `kind`.
fn selector(kind: &str, id: &str) -> String {
    format!("{kind}-{id}")
}

#[cfg(test)]
#[path = "setup_steps_tests.rs"]
mod tests;
