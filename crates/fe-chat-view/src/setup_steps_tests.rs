// SPDX-License-Identifier: Apache-2.0

//! The guided setup in a test window: a hosted view shows the host's steps
//! in place of its transcript, each done or to do, with the composer open
//! but nothing sent; their buttons, Retry and the step under the state in
//! place of the send emit what the host acts on.

use std::{cell::RefCell, rc::Rc};

use fe_chat::{ChatSettings, Conversation};
use gpui::{Entity, Focusable as _, TestAppContext, VisualTestContext};

use super::{SetupStep, SetupSteps, StepAction, StepAt, StepEvent, StepStatus};
use crate::{ChatOptions, ChatView, SendMessage};

/// A hosted view showing `steps`, and the step events it emits.
fn open(
    steps: SetupSteps,
    cx: &mut TestAppContext,
) -> (
    Entity<ChatView>,
    &mut VisualTestContext,
    Rc<RefCell<Vec<StepEvent>>>,
) {
    cx.update(|cx| {
        fe_gpui::init(cx);
        crate::init(cx);
    });
    let conversation = Conversation::new(&ChatSettings::default());
    let options = ChatOptions {
        max_tokens: 1000,
        fallbacks: false,
    };
    let (view, cx) = cx.add_window_view(move |window, cx| {
        let mut view = ChatView::hosted(conversation, options, window, cx);
        view.set_setup_steps(Some(steps), cx);
        view
    });
    let emitted = Rc::new(RefCell::new(Vec::new()));
    let events = emitted.clone();
    cx.update(|_, cx| {
        cx.subscribe(&view, move |_, event: &StepEvent, _| {
            events.borrow_mut().push(event.clone())
        })
        .detach();
    });
    draw(cx);
    (view, cx, emitted)
}

fn draw(cx: &mut VisualTestContext) {
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
}

fn click(selector: &str, cx: &mut VisualTestContext) {
    let selector: &'static str = selector.to_owned().leak();
    let bounds = (cx.debug_bounds(selector)).unwrap_or_else(|| panic!("{selector} drawn"));
    cx.simulate_click(bounds.center(), Default::default());
    draw(cx);
}

fn shown(selector: &str, cx: &mut VisualTestContext) -> bool {
    cx.debug_bounds(selector.to_owned().leak()).is_some()
}

fn step(id: &str, status: StepStatus, actions: Vec<StepAction>) -> SetupStep {
    SetupStep {
        id: id.to_owned().into(),
        title: format!("{id} title").into(),
        detail: format!("{id} detail").into(),
        status,
        command: Some(format!("{id} --now").into()),
        actions,
    }
}

/// A program found, one to install, and one whose state isn't known.
fn steps(checking: bool) -> SetupSteps {
    SetupSteps {
        heading: "Set up".into(),
        hint: "Take these steps".into(),
        steps: vec![
            step(
                "found",
                StepStatus::Done(Some("/bin/found 1.2.3".into())),
                vec![StepAction::Copy("found --now".into())],
            ),
            step(
                "install",
                StepStatus::ToDo,
                vec![
                    StepAction::Copy("install --now".into()),
                    StepAction::OpenUrl("https://example.com/install".into()),
                    StepAction::OpenTerminal("install --now".into()),
                ],
            ),
            step(
                "login",
                StepStatus::Unknown,
                vec![StepAction::OpenTerminal("login --now".into())],
            ),
        ],
        checking,
    }
}

#[gpui::test]
fn steps_render_done_and_to_do(cx: &mut TestAppContext) {
    let (view, cx, _) = open(steps(false), cx);

    // The steps stand in the empty transcript's place, under the heading,
    // with Retry.
    assert!(shown("chat-setup-steps", cx));
    assert!(!shown("chat-transcript", cx));
    assert!(!shown("chat-no-key", cx));
    assert!(shown("chat-setup-steps-heading", cx));
    assert!(shown("chat-setup-steps-retry", cx));
    for id in ["found", "install", "login"] {
        assert!(shown(&format!("chat-setup-step-{id}"), cx), "{id}");
    }
    // Done, and to do, each marked; a step the host can't know isn't.
    assert!(shown("chat-setup-step-status-found", cx));
    assert!(shown("chat-setup-step-status-install", cx));
    assert!(!shown("chat-setup-step-status-login", cx));
    // A done step has no buttons; the others have theirs.
    assert!(!shown("chat-setup-step-copy-found", cx));
    assert!(shown("chat-setup-step-copy-install", cx));
    assert!(shown("chat-setup-step-link-install", cx));
    assert!(shown("chat-setup-step-terminal-install", cx));
    assert!(shown("chat-setup-step-terminal-login", cx));

    // The composer stays open and keeps what's typed, but nothing sends.
    assert!(view.read_with(cx, |view, cx| !view.composer().read(cx).is_read_only()));
    assert!(view.read_with(cx, |view, _| view.setup_shown()));
    let send = |cx: &mut VisualTestContext| {
        cx.update(|window, cx| {
            let composer = view.read(cx).composer().focus_handle(cx);
            window.focus(&composer, cx);
            window.dispatch_action(Box::new(SendMessage), cx);
        });
        draw(cx);
    };
    view.update(cx, |view, cx| view.set_composer_text("hello", cx));
    send(cx);
    view.read_with(cx, |view, cx| {
        assert!(view.conversation().turns.is_empty());
        assert_eq!(view.composer_text(cx), "hello");
    });

    // Taken away: the transcript, and the kept text sends.
    view.update(cx, |view, cx| view.set_setup_steps(None, cx));
    draw(cx);
    assert!(!shown("chat-setup-steps", cx));
    assert!(shown("chat-transcript", cx));
    send(cx);
    view.read_with(cx, |view, cx| {
        assert_eq!(view.conversation().turns.len(), 1);
        assert_eq!(view.composer_text(cx), "");
    });

    // A chat with turns never shows them.
    view.update(cx, |view, cx| view.set_setup_steps(Some(steps(false)), cx));
    draw(cx);
    assert!(!shown("chat-setup-steps", cx));
}

#[gpui::test]
fn actions_emit_events(cx: &mut TestAppContext) {
    let (view, cx, emitted) = open(steps(false), cx);

    click("chat-setup-step-copy-install", cx);
    click("chat-setup-step-link-install", cx);
    click("chat-setup-step-terminal-install", cx);
    click("chat-setup-step-terminal-login", cx);
    click("chat-setup-steps-retry", cx);
    // A done step's button, pressed as a click would, does nothing.
    view.update(cx, |view, cx| view.press_step_action(0, 0, cx));
    assert_eq!(
        *emitted.borrow(),
        [
            StepEvent::Copy("install --now".into()),
            StepEvent::OpenUrl("https://example.com/install".into()),
            StepEvent::OpenTerminal("install --now".into()),
            StepEvent::OpenTerminal("login --now".into()),
            StepEvent::Retry,
        ]
    );
    // The Copy pressed reads Copied.
    assert!(view.read_with(cx, |view, _| view.copied(StepAt::Setup(1), 0)));

    // While the host checks, Retry does nothing.
    emitted.borrow_mut().clear();
    view.update(cx, |view, cx| view.set_setup_steps(Some(steps(true)), cx));
    draw(cx);
    click("chat-setup-steps-retry", cx);
    view.update(cx, |view, cx| view.press_setup_retry(cx));
    assert!(emitted.borrow().is_empty());

    // A step under the state in place of the send shows only with one, and
    // its buttons emit too.
    let login = step(
        "relogin",
        StepStatus::Unknown,
        vec![StepAction::OpenTerminal("login --now".into())],
    );
    view.update(cx, |view, cx| view.set_block_step(Some(login), cx));
    draw(cx);
    assert!(!shown("chat-setup-step-relogin", cx));
    view.update(cx, |view, cx| {
        view.block_send("Not logged in".into(), None, Vec::new(), cx)
    });
    draw(cx);
    assert!(shown("chat-blocked", cx));
    assert!(shown("chat-setup-step-relogin", cx));
    click("chat-setup-step-terminal-relogin", cx);
    assert_eq!(
        *emitted.borrow(),
        [StepEvent::OpenTerminal("login --now".into())]
    );
}
