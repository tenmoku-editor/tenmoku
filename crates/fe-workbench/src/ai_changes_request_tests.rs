//! Request changes in the AI Changes panel (the agents record's § 8,
//! "Sending feedback back"): the text box under the files, a hunk's Comment
//! adding its `path:rows` to it, Send handing it to the chat as its next
//! message, with the rejected hunks quoted, and the chat's entry point for
//! it. The files are `.txt`, so no language server starts.

use std::{cell::RefCell, path::PathBuf, rc::Rc, sync::Arc};

use fe_buffer::{Buffer, Origin, ProposedChange};
use fe_chat::{ChatEvent, ChatProvider, ReplyScript, ScriptedProvider, StopReason};
use fe_chat_anthropic::ApiKey;
use fe_editor::Changeset;
use gpui::{Entity, Focusable as _, Modifiers, TestAppContext, VisualTestContext};
use kiln::core::secrets::MemoryStore;

use fe_test_support::draw;

use super::{AiChangesPanel, set_request_text};
use crate::{
    Launch, Workbench,
    chat_panel::{ChatPanel, ChatStateDir, KeySource},
    tests::open,
};

const TEXT: &str = "one\ntwo\nthree\nfour\nfive\nsix\nseven\neight\n";

fn proposed() -> String {
    TEXT.replace("two\n", "2\n").replace("seven\n", "7\n")
}

fn reply() -> Vec<ChatEvent> {
    ReplyScript::new("claude-opus-5-5", "msg")
        .text("Sure.")
        .stop(StopReason::EndTurn)
}

/// A trusted folder with `a.txt` open and proposed to, in a window whose
/// chat has a key and a provider that answers every turn.
fn setup(
    cx: &mut TestAppContext,
) -> (
    tempfile::TempDir,
    Entity<Workbench>,
    Entity<ChatPanel>,
    &mut VisualTestContext,
) {
    let dir = tempfile::tempdir().unwrap();
    let state = dir.path().join("state");
    let path: PathBuf = dir.path().join("a.txt");
    std::fs::write(&path, TEXT).unwrap();
    let launch = Launch {
        root: Some(dir.path().to_owned()),
        file: Some((path.clone(), Some(Buffer::new(TEXT).into()))),
    };
    let (workbench, cx, _) = open(cx, launch);
    cx.update(|window, cx| {
        window.activate_window();
        window.focus(&workbench.focus_handle(cx), cx);
        cx.set_global(ChatStateDir(Some(state)));
        cx.set_global(KeySource {
            env: Some("key".to_owned()),
            store: Arc::new(MemoryStore::new()),
        });
        ChatPanel::set_provider_factory(
            cx,
            Rc::new(|_: &ApiKey, _| {
                let replies = (0..4).map(|_| reply());
                Arc::new(ScriptedProvider::new(replies)) as Arc<dyn ChatProvider>
            }),
        );
    });
    workbench.update(cx, |workbench, cx| workbench.set_root_trust(true, cx));
    draw(cx);
    workbench.update_in(cx, |workbench, window, cx| workbench.open_chat(window, cx));
    draw(cx);
    let chat = workbench
        .read_with(cx, |workbench, cx| {
            workbench.dock().read(cx).chat().cloned()
        })
        .expect("made with the dock");
    let editor = workbench.read_with(cx, |workbench, cx| {
        workbench.open_editors(cx).into_iter().next().unwrap()
    });
    let (id, proposal) = editor.read_with(cx, |editor, _| {
        let buffer = editor.model().buffer();
        let snapshot = buffer.snapshot();
        let origin = Origin::Ai {
            agent: "claude".into(),
            session: "s".into(),
        };
        let proposal = ProposedChange::from_text(&snapshot, 0..snapshot.len(), &proposed(), origin);
        (buffer.id(), proposal)
    });
    let mut changeset = Changeset::new(
        "turn",
        Origin::Ai {
            agent: "claude".into(),
            session: "s".into(),
        },
    );
    changeset.add_file(path, id, Rc::new(RefCell::new(proposal)));
    let owner = chat.read_with(cx, |chat, cx| chat.conversation_id(cx));
    workbench.update_in(cx, |workbench, window, cx| {
        workbench.set_changeset_for(changeset, owner, window, cx)
    });
    draw(cx);
    (dir, workbench, chat, cx)
}

fn panel(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) -> Entity<AiChangesPanel> {
    workbench.read_with(cx, |workbench, cx| {
        workbench.dock().read(cx).ai_changes().cloned().unwrap()
    })
}

fn click(selector: &'static str, cx: &mut VisualTestContext) {
    draw(cx);
    let bounds = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} was not drawn"));
    cx.simulate_click(bounds.center(), Modifiers::none());
    draw(cx);
}

/// Clicks a file's row on its second line, clear of its buttons.
fn select_row(selector: &'static str, cx: &mut VisualTestContext) {
    draw(cx);
    let bounds = cx.debug_bounds(selector).expect("the row was drawn");
    let at = bounds.origin + gpui::point(gpui::px(24.), bounds.size.height - gpui::px(8.));
    cx.simulate_click(at, Modifiers::none());
    draw(cx);
}

fn request_text(panel: &Entity<AiChangesPanel>, cx: &mut VisualTestContext) -> String {
    panel.read_with(cx, |panel, cx| panel.request_text(cx))
}

fn user_texts(chat: &Entity<ChatPanel>, cx: &mut VisualTestContext) -> Vec<String> {
    let conversation = chat.read_with(cx, |chat, cx| chat.view().read(cx).conversation().clone());
    conversation
        .turns
        .iter()
        .map(|turn| format!("{:?}", turn.user_content))
        .collect()
}

#[gpui::test]
fn comment_adds_the_hunks_path_and_rows_to_the_text_box(cx: &mut TestAppContext) {
    let (_dir, workbench, _chat, cx) = setup(cx);
    let panel = panel(&workbench, cx);
    select_row("ai-changes-row-a.txt", cx);
    let hunks = panel.read_with(cx, |panel, _| panel.hunks.clone());
    assert_eq!(
        hunks.iter().map(|hunk| hunk.rows).collect::<Vec<_>>(),
        [(2, 2), (7, 7)]
    );

    click("ai-changes-comment-a.txt:7", cx);
    assert_eq!(request_text(&panel, cx), "a.txt:7: ");
    // Typed into the focused box, a line break included; a second Comment
    // then starts a line of its own.
    cx.simulate_input("why?");
    cx.simulate_keystrokes("enter");
    cx.simulate_input("and more");
    click("ai-changes-comment-a.txt:2", cx);
    assert_eq!(
        request_text(&panel, cx),
        "a.txt:7: why?\nand more\na.txt:2: "
    );
}

#[gpui::test]
fn send_makes_the_request_the_chats_next_message_with_rejected_hunks(cx: &mut TestAppContext) {
    let (_dir, workbench, chat, cx) = setup(cx);
    let panel = panel(&workbench, cx);
    click("ai-changes-reject-a.txt", cx);
    panel.update(cx, |panel, cx| {
        set_request_text(&panel.request, "Keep the names.\nBoth hunks.", cx)
    });
    // A draft already in the composer is left alone.
    let view = chat.read_with(cx, |chat, _| chat.view().clone());
    view.update(cx, |view, cx| view.set_composer_text("my draft", cx));

    click("ai-changes-send", cx);
    draw(cx);
    let turns = user_texts(&chat, cx);
    assert_eq!(turns.len(), 1);
    let message = &turns[0];
    assert!(message.contains("Keep the names."), "{message}");
    assert!(message.contains("Both hunks."), "{message}");
    assert!(message.contains("a.txt:2"), "{message}");
    assert!(message.contains("a.txt:7"), "{message}");
    assert!(message.contains("-two"), "{message}");
    assert!(message.contains("+2"), "{message}");
    assert_eq!(request_text(&panel, cx), "");
    assert_eq!(
        view.read_with(cx, |view, cx| view.composer_text(cx)),
        "my draft"
    );
}

#[gpui::test]
fn send_with_nothing_typed_sends_nothing(cx: &mut TestAppContext) {
    let (_dir, workbench, chat, cx) = setup(cx);
    click("ai-changes-reject-a.txt", cx);
    click("ai-changes-send", cx);
    assert!(user_texts(&chat, cx).is_empty());
    drop(workbench);
}

#[gpui::test]
fn the_chat_entry_point_sends_its_text_as_the_next_message(cx: &mut TestAppContext) {
    let (_dir, _workbench, chat, cx) = setup(cx);
    let sent = cx.update(|window, cx| {
        chat.update(cx, |chat, cx| {
            chat.send_instruction("Do it again", window, cx)
        })
    });
    draw(cx);
    assert!(sent);
    assert_eq!(user_texts(&chat, cx).len(), 1);
}

#[gpui::test]
fn send_goes_only_to_the_chat_the_turn_came_from(cx: &mut TestAppContext) {
    let (_dir, workbench, chat, cx) = setup(cx);
    let panel = panel(&workbench, cx);
    panel.update(cx, |panel, cx| {
        set_request_text(&panel.request, "Redo it.", cx)
    });
    // Another chat is showing: nothing is sent, and the text stays.
    cx.update(|window, cx| workbench.update(cx, |workbench, cx| workbench.open_chat(window, cx)));
    draw(cx);
    click("chat-new", cx);
    panel.update_in(cx, |panel, window, cx| panel.send_request(window, cx));
    draw(cx);
    assert!(user_texts(&chat, cx).is_empty());
    assert_eq!(request_text(&panel, cx), "Redo it.");
}

#[gpui::test]
fn a_new_file_can_be_commented_on_and_its_rejection_is_quoted(cx: &mut TestAppContext) {
    let (dir, workbench, chat, cx) = setup(cx);
    let panel = panel(&workbench, cx);
    let new = dir.path().join("new.txt");
    let mut changeset = Changeset::new("turn2", Origin::User);
    changeset.add_new_file(new, "hello\nthere\n");
    let owner = chat.read_with(cx, |chat, cx| chat.conversation_id(cx));
    workbench.update_in(cx, |workbench, window, cx| {
        workbench.set_changeset_for(changeset, owner, window, cx)
    });
    draw(cx);
    select_row("ai-changes-row-new.txt", cx);
    click("ai-changes-comment-new.txt:1-2", cx);
    assert_eq!(request_text(&panel, cx), "new.txt:1-2: ");
    click("ai-changes-reject-new.txt", cx);
    click("ai-changes-send", cx);
    let turns = user_texts(&chat, cx);
    assert!(turns[0].contains("+hello"), "{turns:?}");
}

#[gpui::test]
fn the_instruction_leaves_the_composers_attachments_alone(cx: &mut TestAppContext) {
    let (_dir, _workbench, chat, cx) = setup(cx);
    let view = chat.read_with(cx, |chat, _| chat.view().clone());
    view.update(cx, |view, cx| {
        view.attach(
            fe_chat::ContextItem {
                kind: fe_chat::ContextKind::Selection {
                    path: "a.txt".into(),
                    rows: fe_chat::Rows { first: 1, last: 2 },
                },
                label: "a.txt".into(),
                text: "one".into(),
            },
            cx,
        )
    });
    let sent = cx.update(|window, cx| {
        chat.update(cx, |chat, cx| {
            chat.send_instruction("Do it again", window, cx)
        })
    });
    draw(cx);
    assert!(sent);
    assert_eq!(user_texts(&chat, cx).len(), 1);
    assert!(!user_texts(&chat, cx)[0].contains("one"), "no context");
    assert_eq!(view.read_with(cx, |view, _| view.attachments().len()), 1);
}

#[gpui::test]
fn a_turn_on_another_lane_goes_only_to_the_chat_that_owns_the_lane(cx: &mut TestAppContext) {
    let (_dir, workbench, chat, cx) = setup(cx);
    let panel = panel(&workbench, cx);
    // The API chat shows, and the reviewed turn is lane 2's: not its own.
    workbench.update(cx, |workbench, _| {
        let turn = workbench.ai_changes.as_mut().expect("a turn");
        turn.lane = Some(fe_editor::lane::LaneId::from_number(2).unwrap());
    });
    panel.update(cx, |panel, cx| {
        set_request_text(&panel.request, "Redo it.", cx)
    });
    click("ai-changes-send", cx);
    assert!(user_texts(&chat, cx).is_empty());
    assert_eq!(request_text(&panel, cx), "Redo it.");
    chat.read_with(cx, |chat, cx| {
        assert!(!chat.owns_lane(fe_editor::lane::LaneId::from_number(2).unwrap(), cx));
    });
}

#[gpui::test]
fn another_turn_replacing_the_review_clears_the_draft(cx: &mut TestAppContext) {
    let (dir, workbench, _chat, cx) = setup(cx);
    let panel = panel(&workbench, cx);
    panel.update(cx, |panel, cx| {
        set_request_text(&panel.request, "For the first turn.", cx)
    });
    let mut changeset = Changeset::new("turn2", Origin::User);
    changeset.add_new_file(dir.path().join("new.txt"), "hello\n");
    workbench.update_in(cx, |workbench, window, cx| {
        workbench.set_changeset(changeset, window, cx)
    });
    draw(cx);
    assert_eq!(request_text(&panel, cx), "");
}

#[gpui::test]
fn a_turn_started_in_one_chat_stays_that_chats_when_handed_in_after_a_switch(
    cx: &mut TestAppContext,
) {
    let (dir, workbench, chat, cx) = setup(cx);
    let panel = panel(&workbench, cx);
    // A turn starts in the first chat: its proposals are stamped with it.
    let first = chat.read_with(cx, |chat, cx| chat.conversation_id(cx));
    cx.update(|window, cx| chat.update(cx, |chat, cx| chat.send_instruction("Begin", window, cx)));
    draw(cx);
    let owner = workbench.read_with(cx, |workbench, cx| {
        let proposals = workbench.lanes.read(cx).chat_proposals().expect("a chat's");
        proposals.borrow().owner()
    });
    assert_eq!(owner, Some(first));
    // The user switches chats; the first one's turn is handed in after.
    cx.update(|window, cx| workbench.update(cx, |workbench, cx| workbench.open_chat(window, cx)));
    draw(cx);
    click("chat-new", cx);
    let mut changeset = Changeset::new("late", Origin::User);
    changeset.add_new_file(dir.path().join("late.txt"), "late\n");
    workbench.update_in(cx, |workbench, window, cx| {
        workbench.set_changeset_for(changeset, first, window, cx)
    });
    draw(cx);
    panel.update(cx, |panel, cx| {
        set_request_text(&panel.request, "Fix it.", cx)
    });
    panel.update_in(cx, |panel, window, cx| panel.send_request(window, cx));
    draw(cx);
    // The new chat is showing, and is not where the first chat's review goes.
    assert_eq!(request_text(&panel, cx), "Fix it.");
    let showing = chat.read_with(cx, |chat, cx| chat.conversation_id(cx));
    assert_ne!(showing, first);
    assert_eq!(user_texts(&chat, cx).len(), 0);
}

#[gpui::test]
fn a_rejected_stale_hunk_quotes_what_the_user_has_there_now(cx: &mut TestAppContext) {
    let (_dir, workbench, chat, cx) = setup(cx);
    let panel = panel(&workbench, cx);
    let editor = workbench.read_with(cx, |workbench, cx| {
        workbench.open_editors(cx).into_iter().next().unwrap()
    });
    let edit = |range: std::ops::Range<usize>, text: &'static str, cx: &mut VisualTestContext| {
        editor.update(cx, |editor, cx| {
            let model = editor.model_mut();
            model.buffer_mut().edit([(range, text)], Origin::User);
            cx.notify();
        });
        draw(cx);
    };
    // The user rewrites the line "two" under the first hunk: it goes stale.
    edit(4..7, "mine", cx);
    click("ai-changes-reject-a.txt", cx);
    // Then rewrites it again, after rejecting.
    edit(4..8, "newer", cx);
    panel.update(cx, |panel, cx| {
        set_request_text(&panel.request, "Look again.", cx)
    });
    click("ai-changes-send", cx);
    let turns = user_texts(&chat, cx);
    assert_eq!(turns.len(), 1);
    assert!(turns[0].contains("newer"), "{}", turns[0]);
    assert!(!turns[0].contains("mine"), "{}", turns[0]);
}
