// SPDX-License-Identifier: Apache-2.0

//! The chooser in a test window: a view with no provider shows the host's
//! rows in place of its transcript, and their buttons and the settings
//! link emit what the host acts on.

use std::{cell::RefCell, rc::Rc};

use fe_chat::{ChatSettings, Conversation};
use gpui::{Entity, TestAppContext, VisualTestContext};

use super::{ChatSetup, SetupAction, SetupEvent, SetupRow, SetupState};
use crate::{ChatOptions, ChatView, ChatViewEvent};

/// What the view emitted, both kinds, oldest first.
#[derive(Debug, PartialEq)]
enum Emitted {
    View(ChatViewEvent),
    Setup(SetupEvent),
}

/// A view with no provider, showing `setup`, and what it emits.
fn open(
    setup: ChatSetup,
    cx: &mut TestAppContext,
) -> (
    Entity<ChatView>,
    &mut VisualTestContext,
    Rc<RefCell<Vec<Emitted>>>,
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
        let mut view = ChatView::make(None, conversation, options, window, cx);
        view.set_setup(Some(setup), cx);
        view
    });
    let emitted = Rc::new(RefCell::new(Vec::new()));
    let (views, setups) = (emitted.clone(), emitted.clone());
    cx.update(|_, cx| {
        cx.subscribe(&view, move |_, event: &ChatViewEvent, _| {
            views.borrow_mut().push(Emitted::View(event.clone()))
        })
        .detach();
        cx.subscribe(&view, move |_, event: &SetupEvent, _| {
            setups.borrow_mut().push(Emitted::Setup(event.clone()))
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

fn row(id: &str, state: SetupState, action: SetupAction) -> SetupRow {
    SetupRow {
        id: id.to_owned().into(),
        title: format!("{id} title").into(),
        detail: format!("{id} detail").into(),
        state,
        action,
    }
}

fn setup(rows: Vec<SetupRow>) -> ChatSetup {
    ChatSetup {
        heading: "Choose".into(),
        hint: "Pick one".into(),
        rows,
        settings_link: true,
    }
}

#[gpui::test]
fn rows_render_with_host_state(cx: &mut TestAppContext) {
    let rows = vec![
        row(
            "ready",
            SetupState::Ready(Some("v1.2.3".into())),
            SetupAction::Choose,
        ),
        row("checking", SetupState::Checking, SetupAction::Choose),
        row(
            "missing",
            SetupState::NeedsSetup("Not installed".into()),
            SetupAction::None,
        ),
        row(
            "key",
            SetupState::NeedsSetup("No key".into()),
            SetupAction::SetKey,
        ),
    ];
    let (view, cx, _) = open(setup(rows), cx);

    // The chooser stands in the empty transcript's place, in EmptyState's
    // frame, the composer read-only.
    assert!(shown("chat-no-key", cx));
    assert!(!shown("chat-transcript", cx));
    assert!(shown("empty-state-heading", cx));
    assert!(view.read_with(cx, |view, cx| view.composer().read(cx).is_read_only()));
    for id in ["ready", "checking", "missing", "key"] {
        assert!(shown(&format!("chat-setup-row-{id}"), cx), "{id}");
        assert!(shown(&format!("chat-setup-state-{id}"), cx), "{id}");
    }
    // Each row's button as its state allows: none while checking or
    // without an action, Set API Key for the key's.
    assert!(shown("chat-setup-choose-ready", cx));
    assert!(!shown("chat-setup-choose-checking", cx));
    assert!(!shown("chat-setup-choose-missing", cx));
    assert!(shown("chat-set-key", cx));
    assert!(shown("chat-setup-settings", cx));

    // A chat with turns, or a provider, shows its transcript instead.
    view.update(cx, |view, cx| {
        view.set_setup(None, cx);
    });
    draw(cx);
    // With none set, the no-key state's own heading and button.
    assert!(shown("chat-no-key", cx));
    assert!(shown("chat-set-key", cx));
    assert!(!shown("chat-setup-settings", cx));
}

#[gpui::test]
fn choosing_a_row_emits_its_id(cx: &mut TestAppContext) {
    let rows = vec![
        row("first", SetupState::Ready(None), SetupAction::Choose),
        row(
            "second",
            SetupState::NeedsSetup("Set it up".into()),
            SetupAction::Choose,
        ),
        row(
            "key",
            SetupState::NeedsSetup("No key".into()),
            SetupAction::SetKey,
        ),
        row(
            "again",
            SetupState::NeedsSetup("Not installed".into()),
            SetupAction::Retry,
        ),
    ];
    let (_, cx, emitted) = open(setup(rows), cx);

    click("chat-setup-choose-second", cx);
    click("chat-setup-choose-first", cx);
    click("chat-set-key", cx);
    // Check Again asks the host to look again, naming the row.
    assert!(!shown("chat-setup-choose-again", cx));
    click("chat-setup-retry-again", cx);
    assert_eq!(
        *emitted.borrow(),
        [
            Emitted::Setup(SetupEvent::Chosen("second".into())),
            Emitted::Setup(SetupEvent::Chosen("first".into())),
            Emitted::View(ChatViewEvent::SetKeyRequested),
            Emitted::Setup(SetupEvent::Retry("again".into())),
        ]
    );
}

#[gpui::test]
fn unavailable_row_cannot_be_chosen(cx: &mut TestAppContext) {
    let rows = vec![
        row(
            "away",
            SetupState::Unavailable("Needs a trusted folder".into()),
            SetupAction::Choose,
        ),
        row("here", SetupState::Ready(None), SetupAction::Choose),
    ];
    let (view, cx, emitted) = open(setup(rows), cx);

    // No button, and clicking the row itself does nothing.
    assert!(shown("chat-setup-row-away", cx));
    assert!(!shown("chat-setup-choose-away", cx));
    click("chat-setup-row-away", cx);
    // Nor does pressing it as a button would.
    view.update(cx, |view, cx| view.press_setup_row(0, cx));
    draw(cx);
    assert!(emitted.borrow().is_empty());
    // Its reason shows.
    assert!(shown("chat-setup-state-away", cx));
}

#[gpui::test]
fn settings_link_emits_open_settings(cx: &mut TestAppContext) {
    let rows = vec![row("one", SetupState::Ready(None), SetupAction::Choose)];
    let (view, cx, emitted) = open(setup(rows.clone()), cx);

    click("chat-setup-settings", cx);
    assert_eq!(
        *emitted.borrow(),
        [Emitted::Setup(SetupEvent::OpenSettings)]
    );

    // A host may leave it out.
    view.update(cx, |view, cx| {
        let mut without = setup(rows);
        without.settings_link = false;
        view.set_setup(Some(without), cx);
    });
    draw(cx);
    assert!(!shown("chat-setup-settings", cx));
}
