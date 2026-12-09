//! `chat.setup` in a headless window, and the toasts that point at it or at
//! the key, with the chooser's and inline edit's test helpers. The folders
//! are temporary, so no language server starts.

use std::{rc::Rc, sync::Arc};

use fe_chat::{BlockKind, ChatEvent, ChatKind, ChatProvider, ScriptedProvider, StopReason};
use fe_chat_view::{SendMessage, SetupAction, SetupState};
use fe_command::{ContextFrame, ContextStack, Invocation};
use fe_gpui::commands::RunCommand;
use gpui::{
    Entity, Focusable as _, ScrollDelta, ScrollWheelEvent, TestAppContext, VisualTestContext,
    point, px,
};
use kiln::core::secrets::MemoryStore;
use kiln_l10n::tr;

use crate::{
    ChatPanel, Workbench,
    chat_onboarding::{
        AGENT_ROW, API_ROW,
        tests::{click, draw, fake_preflight, open_chat, row, view},
    },
    chat_panel::{
        ChatStateDir, KeySource, agent_actions::AgentAsk, chat_store_worker::WorkerHandle,
    },
    inline_edit::tests as inline,
    tests::{committed_repo, open_root},
};

fn run(id: &str, cx: &mut VisualTestContext) {
    let stack = ContextStack::new().with(ContextFrame::new(crate::KEY_CONTEXT));
    let run = RunCommand(Invocation::of(id).unwrap().context(stack));
    cx.update(|window, cx| window.dispatch_action(Box::new(run), cx));
    draw(cx);
}

/// Scrolls the chooser to its end, where Close is, and clicks that.
fn close(cx: &mut VisualTestContext) {
    let bounds = cx.debug_bounds("chat-setup-scroll").expect("the chooser");
    cx.simulate_event(ScrollWheelEvent {
        position: bounds.center(),
        delta: ScrollDelta::Pixels(point(px(0.), px(-2000.))),
        ..Default::default()
    });
    draw(cx);
    let button = cx.debug_bounds("chat-setup-close").expect("Close");
    assert!(
        bounds.contains(&button.center()),
        "{button:?} in {bounds:?}"
    );
    click("chat-setup-close", cx);
}

/// Runs the chat store's requests, which wait to be run by hand in tests.
fn run_store(cx: &mut VisualTestContext) {
    loop {
        draw(cx);
        let ran = cx.update(|_, cx| {
            let worker = cx.try_global::<WorkerHandle>();
            worker.map_or(0, |handle| handle.0.run_pending())
        });
        if ran == 0 {
            break;
        }
    }
}

/// Presses the chooser's row `index`, as its button does.
fn press(index: usize, panel: &Entity<ChatPanel>, cx: &mut VisualTestContext) {
    view(panel, cx).update(cx, |view, cx| view.press_setup_row(index, cx));
    draw(cx);
}

/// Each shown toast's message, and its action's label and command.
fn toasts(
    workbench: &Entity<Workbench>,
    cx: &mut VisualTestContext,
) -> Vec<(String, Option<(String, String)>)> {
    let layer = workbench.read_with(cx, |workbench, _| workbench.toasts().clone());
    layer.read_with(cx, |layer, _| {
        (layer.queue().shown().iter())
            .map(|entry| {
                let action = entry.toast.action.as_ref();
                (
                    entry.toast.message.clone(),
                    action.map(|(label, command)| (label.clone(), command.to_string())),
                )
            })
            .collect()
    })
}

#[gpui::test]
fn set_up_ai_chat_opens_the_chooser(cx: &mut TestAppContext) {
    let root = committed_repo(&[("a.txt", "one\n")]);
    let host = fake_preflight(cx);
    let (workbench, panel, cx) = open_chat(root.path(), true, cx);
    // From a closed dock, the editor area focused.
    run("dock.toggle", cx);
    assert!(!workbench.read_with(cx, |workbench, cx| workbench.dock().read(cx).is_visible()));
    let runs = host.runs();

    run("chat.setup", cx);
    assert!(workbench.read_with(cx, |workbench, cx| workbench.dock().read(cx).is_visible()));
    assert!(cx.update(|window, cx| panel.focus_handle(cx).contains_focused(window, cx)));
    assert!(row(&panel, AGENT_ROW, cx).is_some());
    assert!(row(&panel, API_ROW, cx).is_some());
    assert_eq!(host.runs(), runs + 1, "checked afresh");
}

#[gpui::test]
fn set_up_ai_chat_shows_the_chooser_with_a_key_set(cx: &mut TestAppContext) {
    let root = committed_repo(&[("a.txt", "one\n")]);
    fake_preflight(cx);
    let (_, panel, cx) = open_chat(root.path(), true, cx);
    click("chat-set-key", cx);
    cx.simulate_input("sk-ant-test");
    cx.simulate_keystrokes("enter");
    draw(cx);
    let chat = view(&panel, cx);
    assert!(!chat.read_with(cx, |view, _| view.setup_shown()));
    chat.update(cx, |view, cx| view.set_composer_text("draft", cx));

    // Both rows usable; Close goes back to the chat with its draft.
    run("chat.setup", cx);
    for id in [AGENT_ROW, API_ROW] {
        let (state, action) = row(&panel, id, cx).expect("a row");
        assert!(matches!(state, SetupState::Ready(_)), "{state:?}");
        assert_eq!(action, SetupAction::Choose);
    }
    cx.update(|window, cx| window.dispatch_action(Box::new(SendMessage), cx));
    draw(cx);
    close(cx);
    assert!(!chat.read_with(cx, |view, _| view.setup_shown()));
    chat.read_with(cx, |view, cx| {
        assert_eq!(view.composer_text(cx), "draft", "nothing was sent");
        assert!(view.conversation().turns.is_empty());
    });

    // Choosing the agent in use changes nothing.
    run("chat.setup", cx);
    press(1, &panel, cx);
    assert_eq!(view(&panel, cx), chat);
    assert!(!chat.read_with(cx, |view, _| view.setup_shown()));

    // Choosing the other makes the empty chat one of it, with no chooser.
    run("chat.setup", cx);
    press(0, &panel, cx);
    assert_eq!(
        panel.read_with(cx, |panel, _| panel.agent_kind()),
        ChatKind::Acp
    );
    assert!(!view(&panel, cx).read_with(cx, |view, _| view.setup_shown()));

    // Over a Claude Agent chat that can send, and gone again when closed.
    run("chat.setup", cx);
    assert!(row(&panel, API_ROW, cx).is_some());
    close(cx);
    assert!(!view(&panel, cx).read_with(cx, |view, _| view.setup_shown()));
}

#[gpui::test]
fn the_chooser_stays_over_the_chat_restored_after_it(cx: &mut TestAppContext) {
    let mut app = cx.clone();
    let state = tempfile::tempdir().unwrap();
    let root = committed_repo(&[("a.txt", "one\n")]);
    fake_preflight(cx);
    let reply = vec![
        ChatEvent::Started {
            model: "claude-opus-5-5".to_owned(),
            message_id: "msg".to_owned(),
        },
        ChatEvent::BlockStarted {
            index: 0,
            kind: BlockKind::Text,
        },
        ChatEvent::BlockFinished {
            index: 0,
            block: serde_json::json!({"type": "text", "text": "ok"}),
        },
        ChatEvent::Finished {
            stop_reason: StopReason::EndTurn,
            stop_details: None,
        },
    ];
    cx.update(|cx| {
        cx.set_global(ChatStateDir(Some(state.path().to_owned())));
        cx.set_global(KeySource {
            env: Some("key".to_owned()),
            store: Arc::new(MemoryStore::new()),
        });
        ChatPanel::set_provider_factory(
            cx,
            Rc::new(move |_, _| {
                Arc::new(ScriptedProvider::new([reply.clone()])) as Arc<dyn ChatProvider>
            }),
        );
    });
    let window_on = |cx, id: &str| {
        let (workbench, cx): (_, &mut VisualTestContext) = open_root(cx, root.path());
        cx.update(|window, _| window.activate_window());
        cx.update(|window, cx| window.focus(&workbench.focus_handle(cx), cx));
        workbench.update(cx, |workbench, cx| workbench.set_root_trust(true, cx));
        draw(cx);
        run(id, cx);
        let panel = workbench.read_with(cx, |workbench, cx| {
            workbench.dock().read(cx).chat().cloned().expect("made")
        });
        (panel, cx)
    };

    {
        let (panel, cx) = window_on(cx, "chat.open");
        run_store(cx);
        view(&panel, cx).update(cx, |view, cx| view.set_composer_text("hello", cx));
        cx.update(|window, cx| window.dispatch_action(Box::new(SendMessage), cx));
        run_store(cx);
    }

    // Asked for before the folder's chat is read.
    let (panel, cx) = window_on(&mut app, "chat.setup");
    assert!(view(&panel, cx).read_with(cx, |view, _| view.conversation().turns.is_empty()));
    run_store(cx);
    let turns = view(&panel, cx).read_with(cx, |view, _| view.conversation().turns.len());
    assert_eq!(turns, 1, "restored");
    assert!(row(&panel, API_ROW, cx).is_some());
    close(cx);
    assert!(!view(&panel, cx).read_with(cx, |view, _| view.setup_shown()));
}

#[gpui::test]
fn inline_edit_without_key_toasts_with_set_api_key(cx: &mut TestAppContext) {
    let (f, cx) = inline::setup(cx, vec![], false);
    inline::open_input(cx);
    let open = inline::input_of(&f, cx).unwrap();
    inline::type_text(&open, "make it ten", cx);
    inline::submit(cx);
    draw(cx);
    assert_eq!(
        toasts(&f.workbench, cx),
        [(
            tr!("workbench-chat-inline-no-key").to_string(),
            Some((
                tr!("workbench-chat-inline-set-key").to_string(),
                "chat.set_api_key".to_owned()
            ))
        )]
    );
}

#[gpui::test]
fn ask_agent_without_provider_toasts_with_set_up_ai_chat(cx: &mut TestAppContext) {
    let root = committed_repo(&[("a.txt", "one\n")]);
    fake_preflight(cx);
    let (workbench, panel, cx) = open_chat(root.path(), true, cx);
    // A chooser asked for gives way to the draft.
    run("chat.setup", cx);
    workbench.update_in(cx, |workbench, window, cx| {
        let ask = AgentAsk {
            prompt: "Why?".to_owned(),
            context: vec![],
            output: vec![],
            send: true,
        };
        workbench.ask_agent(ask, window, cx)
    });
    draw(cx);
    assert!(!view(&panel, cx).read_with(cx, |view, _| view.setup_asked()));
    assert_eq!(
        toasts(&workbench, cx),
        [(
            tr!("workbench-chat-ask-no-key").to_string(),
            Some((
                tr!("workbench-chat-ask-set-up").to_string(),
                "chat.setup".to_owned()
            ))
        )]
    );
}

/// The shown chat's draft and what's attached to it.
fn composed(
    panel: &Entity<ChatPanel>,
    cx: &mut VisualTestContext,
) -> (String, Vec<fe_chat::ContextItem>) {
    view(panel, cx).read_with(cx, |view, cx| (view.composer_text(cx), view.attachments()))
}

/// T841 review F1: choosing the other provider for an empty chat makes a
/// new view, and the draft and attachments go to it, both ways.
#[gpui::test]
fn choosing_a_provider_keeps_the_draft_and_what_is_attached(cx: &mut TestAppContext) {
    let root = committed_repo(&[("a.txt", "one\n")]);
    fake_preflight(cx);
    let (_, panel, cx) = open_chat(root.path(), true, cx);
    click("chat-set-key", cx);
    cx.simulate_input("sk-ant-test");
    cx.simulate_keystrokes("enter");
    draw(cx);
    let item = crate::chat_panel::agent_actions::text_item("output", "text");
    let chat = view(&panel, cx);
    chat.update(cx, |view, cx| {
        view.attach(item.clone(), cx);
        view.set_composer_text("draft", cx);
    });

    for (row, kind) in [(0, ChatKind::Acp), (1, ChatKind::Api)] {
        let before = view(&panel, cx);
        run("chat.setup", cx);
        press(row, &panel, cx);
        assert_eq!(panel.read_with(cx, |panel, _| panel.agent_kind()), kind);
        assert_ne!(view(&panel, cx), before, "a new view");
        assert!(!view(&panel, cx).read_with(cx, |view, _| view.setup_shown()));
        assert_eq!(
            composed(&panel, cx),
            ("draft".to_owned(), vec![item.clone()])
        );
    }
}

/// T841 review F1: the Ask agent toast's flow, a draft in the chat that
/// can't send, then Set Up AI Chat…, then Claude Agent.
#[gpui::test]
fn the_ask_agent_draft_survives_choosing_claude_agent(cx: &mut TestAppContext) {
    let root = committed_repo(&[("a.txt", "one\n")]);
    fake_preflight(cx);
    let (workbench, panel, cx) = open_chat(root.path(), true, cx);
    let item = crate::chat_panel::agent_actions::text_item("output", "text");
    workbench.update_in(cx, |workbench, window, cx| {
        let ask = AgentAsk {
            prompt: "Why?".to_owned(),
            context: vec![],
            output: vec![item.clone()],
            send: true,
        };
        workbench.ask_agent(ask, window, cx)
    });
    draw(cx);
    assert_eq!(
        composed(&panel, cx),
        ("Why?".to_owned(), vec![item.clone()])
    );

    // The toast's action runs the command.
    run("chat.setup", cx);
    press(0, &panel, cx);
    assert_eq!(
        panel.read_with(cx, |panel, _| panel.agent_kind()),
        ChatKind::Acp
    );
    assert_eq!(composed(&panel, cx), ("Why?".to_owned(), vec![item]));
}

/// T841 review F1: a file still being read lands in the view it was
/// attached to, so the switch waits for it and then carries it.
#[gpui::test]
fn choosing_a_provider_waits_for_a_file_being_read(cx: &mut TestAppContext) {
    let root = committed_repo(&[("a.txt", "one\n")]);
    fake_preflight(cx);
    let (_, panel, cx) = open_chat(root.path(), true, cx);
    click("chat-set-key", cx);
    cx.simulate_input("sk-ant-test");
    cx.simulate_keystrokes("enter");
    draw(cx);
    let item = crate::chat_panel::agent_actions::text_item("a.txt", "one");
    let chat = view(&panel, cx);
    let id = chat.update(cx, |view, cx| {
        view.set_composer_text("draft", cx);
        view.reserve(item.kind.clone(), item.label.clone(), cx)
    });

    for (row, kind, other) in [
        (0, ChatKind::Acp, ChatKind::Api),
        (1, ChatKind::Api, ChatKind::Acp),
    ] {
        let reading = view(&panel, cx);
        let id = if row == 0 {
            id
        } else {
            reading.update(cx, |view, cx| {
                view.reserve(item.kind.clone(), item.label.clone(), cx)
            })
        };
        run("chat.setup", cx);
        press(row, &panel, cx);
        // Still the chat the file is read for.
        assert_eq!(panel.read_with(cx, |panel, _| panel.agent_kind()), other);
        assert_eq!(view(&panel, cx), reading);
        reading.update(cx, |view, cx| view.fill(id, Some(item.clone()), cx));
        draw(cx);
        assert_eq!(panel.read_with(cx, |panel, _| panel.agent_kind()), kind);
        assert_ne!(view(&panel, cx), reading);
        assert_eq!(
            composed(&panel, cx),
            ("draft".to_owned(), vec![item.clone()])
        );
        // The next round attaches it afresh.
        view(&panel, cx).update(cx, |view, cx| view.clear_attachments(cx));
    }
}

/// T841 review F3: what the user took off the next message stays off in
/// the view the switch makes.
#[gpui::test]
fn choosing_a_provider_keeps_what_the_user_took_off(cx: &mut TestAppContext) {
    let root = committed_repo(&[("a.txt", "one\n")]);
    fake_preflight(cx);
    let (_, panel, cx) = open_chat(root.path(), true, cx);
    click("chat-set-key", cx);
    cx.simulate_input("sk-ant-test");
    cx.simulate_keystrokes("enter");
    draw(cx);
    let hosted = crate::chat_panel::agent_actions::text_item("h", "host");
    let mine = crate::chat_panel::agent_actions::text_item("m", "mine");
    // A host item taken off (its kind with it), and an attachment taken off.
    let chat = view(&panel, cx);
    chat.update(cx, |view, cx| {
        view.set_context(vec![hosted.clone()], cx);
        view.attach(mine.clone(), cx);
        assert_eq!(view.chips().len(), 2);
        view.remove_chip(1, cx);
        view.remove_chip(0, cx);
        assert!(view.chips().is_empty());
    });

    run("chat.setup", cx);
    press(0, &panel, cx);
    let after = view(&panel, cx);
    assert_ne!(after, chat);
    // The host gathers again for the new view.
    after.update(cx, |view, cx| {
        view.set_context(vec![hosted.clone(), mine.clone()], cx);
        assert!(view.chips().is_empty(), "still off");
    });
}
