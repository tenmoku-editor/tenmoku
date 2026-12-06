// SPDX-License-Identifier: Apache-2.0

//! The `kind: "acp"` chat record (the AI agents record, § 5 "Persistence
//! and resume"): a Claude Agent chat saved beside the API chats.

use std::fs;
use std::path::PathBuf;

use fe_chat::{
    AcpChat, AcpTurn, ChatId, ChatKind, ChatRecord, ChatSettings, ChatStore, Conversation,
    ErrorKind, ProviderError, StoreError, TurnState,
};
use serde_json::{Value, json};

/// A fresh directory under the test target dir.
fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("acp-store-{name}"));
    fs::remove_dir_all(&dir).ok();
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn agent_chat(title: &str) -> AcpChat {
    AcpChat {
        id: ChatId::new(),
        agent: "acp.claude-agent".to_owned(),
        session: "session-1".to_owned(),
        lane: 3,
        worktree: PathBuf::from("/state/lanes/3"),
        title: title.to_owned(),
        transcript: vec![
            AcpTurn {
                prompt: "Fix the test".to_owned(),
                attachments: Vec::new(),
                thinking: "Look first.".to_owned(),
                reply: "Fixed.".to_owned(),
                state: TurnState::Done,
                cut_off: false,
                tool_calls: vec![json!({
                    "toolCallId": "call-1",
                    "title": "Read lib.rs",
                    "kind": "read",
                    "status": "completed",
                })],
                plan: Some(json!({"entries": [
                    {"content": "Read", "priority": "medium", "status": "completed"}
                ]})),
            },
            AcpTurn {
                prompt: "And the other".to_owned(),
                attachments: Vec::new(),
                thinking: String::new(),
                reply: String::new(),
                state: TurnState::Failed(ProviderError::new(ErrorKind::Server, "gone".to_owned())),
                cut_off: false,
                tool_calls: Vec::new(),
                plan: None,
            },
        ],
    }
}

fn file(dir: &std::path::Path, id: ChatId) -> PathBuf {
    dir.join(format!("{id}.json"))
}

#[test]
fn an_agent_chat_saves_as_an_acp_record_and_loads_back() {
    let dir = scratch("round-trip").join("chats");
    let store = ChatStore::new(&dir);
    let chat = agent_chat("Fix the test");

    store.save_acp(&chat).unwrap();

    let text: Value = serde_json::from_slice(&fs::read(file(&dir, chat.id)).unwrap()).unwrap();
    assert_eq!(text["kind"], "acp");
    assert_eq!(text["version"], 1);
    assert_eq!(text["revision"], 1);
    assert!(text.get("conversation").is_none(), "{text}");
    let acp = &text["acp"];
    assert_eq!(acp["agent"], "acp.claude-agent");
    assert_eq!(acp["session"], "session-1");
    assert_eq!(acp["lane"], 3);
    assert_eq!(acp["worktree"], "/state/lanes/3");
    assert_eq!(acp["title"], "Fix the test");
    assert_eq!(acp["transcript"][0]["reply"], "Fixed.");
    assert_eq!(acp["transcript"][1]["state"]["failed"]["message"], "gone");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = fs::metadata(file(&dir, chat.id))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    let (record, revision) = store.load_record(chat.id).unwrap();
    assert_eq!(record, ChatRecord::Acp(chat.clone()));
    assert_eq!(revision, 1);
    assert_eq!(record.kind(), ChatKind::Acp);
    assert_eq!(record.id(), chat.id);
    assert_eq!(record.title(), "Fix the test");
}

#[test]
fn files_without_a_kind_load_as_api_chats() {
    let dir = scratch("legacy");
    let store = ChatStore::new(&dir);
    let conversation = Conversation::new(&ChatSettings::default());
    // As every file before Claude Agent was written: no `kind`.
    let old = json!({"version": 1, "revision": 4, "conversation": conversation});
    fs::write(file(&dir, conversation.id), old.to_string()).unwrap();

    let (record, revision) = store.load_record(conversation.id).unwrap();
    assert_eq!(record, ChatRecord::Api(conversation.clone()));
    assert_eq!(revision, 4);
    assert_eq!(store.load(conversation.id).unwrap(), conversation);

    // And an API chat saved now still has none.
    store.save(&conversation).unwrap();
    let text: Value =
        serde_json::from_slice(&fs::read(file(&dir, conversation.id)).unwrap()).unwrap();
    assert!(text.get("kind").is_none(), "{text}");
    assert_eq!(text["revision"], 5);
}

#[test]
fn history_lists_both_kinds() {
    let dir = scratch("list");
    let store = ChatStore::new(&dir);
    let mut api = Conversation::new(&ChatSettings::default());
    api.title = "API question".to_owned();
    let agent = agent_chat("Agent task");
    store.save(&api).unwrap();
    store.save_acp(&agent).unwrap();

    let mut listed: Vec<(String, ChatKind)> = (store.list().into_iter())
        .map(|summary| (summary.title, summary.kind))
        .collect();
    listed.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(
        listed,
        [
            ("API question".to_owned(), ChatKind::Api),
            ("Agent task".to_owned(), ChatKind::Acp),
        ]
    );
}

#[test]
fn an_acp_record_is_not_read_as_an_api_chat() {
    let dir = scratch("not-api");
    let store = ChatStore::new(&dir);
    let agent = agent_chat("Agent task");
    store.save_acp(&agent).unwrap();

    let error = store.load(agent.id).unwrap_err();
    assert!(matches!(error, StoreError::Unreadable { .. }), "{error}");
    assert!(
        error
            .to_string()
            .contains(&file(&dir, agent.id).display().to_string())
    );
    // Still on disk, and still listed.
    assert_eq!(store.list().len(), 1);
}

#[test]
fn an_acp_record_without_its_chat_is_skipped() {
    let dir = scratch("broken");
    let store = ChatStore::new(&dir);
    let id = ChatId::new();
    fs::write(file(&dir, id), r#"{"version": 1, "kind": "acp"}"#).unwrap();

    assert!(store.list().is_empty());
    assert!(matches!(
        store.load_record(id),
        Err(StoreError::Unreadable { .. })
    ));
    assert!(file(&dir, id).exists());
}

#[test]
fn acp_saves_are_compare_and_swap_on_the_revision() {
    let dir = scratch("revision");
    let store = ChatStore::new(&dir);
    let mut agent = agent_chat("first");
    let record = |agent: &AcpChat| ChatRecord::Acp(agent.clone());

    assert_eq!(store.save_record_if(&record(&agent), Some(0)).unwrap(), 1);
    agent.title = "second".to_owned();
    assert_eq!(store.save_record_if(&record(&agent), Some(1)).unwrap(), 2);
    let error = store.save_record_if(&record(&agent), Some(1)).unwrap_err();
    assert!(matches!(error, StoreError::Diverged { current: 2, .. }));
    assert_eq!(store.load_record(agent.id).unwrap().0.title(), "second");
}
