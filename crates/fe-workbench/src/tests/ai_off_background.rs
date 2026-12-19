//! With the AI features off (`[experimental] ai`, [`crate::ai_features`])
//! nothing AI starts in the background: no chat preflight, no API key read,
//! no chat provider or ACP host, nothing created under the state directory's
//! `lanes`, `agents` or `chats`, and the records and chats already there are
//! left alone. An LSP multi-file rename still previews in the AI Changes
//! panel. With them on, a window claims its lanes as before.

use std::{
    cell::Cell,
    fs,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};

use fe_acp::preflight::Preflight;
use fe_buffer::Buffer;
use fe_chat::{ChatProvider, ScriptedProvider};
use gpui::{Entity, Task, TestAppContext, VisualTestContext};
use kiln::core::secrets::{Secret, SecretError, SecretStore};

use super::ai_off_window::opened_ai_off;
use super::{open, run_command, run_command_in};
use crate::{
    Launch, Workbench,
    acp_host::AcpHost,
    ai_changes_panel::refactor_preview_view::tests::{
        click, disk, header, previewing, rename, setup, two_files,
    },
    chat_onboarding::{PreflightRunner, found},
    chat_panel::{ChatPanel, ChatStateDir, KeySource},
    lane_record::{LOCK, LaneStateDir, lane_record_tests},
};

/// A key store that counts its reads.
struct CountingStore(Arc<AtomicUsize>);

impl SecretStore for CountingStore {
    fn get(&self, _: &str, _: &str) -> Result<Option<Secret>, SecretError> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok(None)
    }

    fn set(&self, _: &str, _: &str, _: &str) -> Result<(), SecretError> {
        Ok(())
    }

    fn delete(&self, _: &str, _: &str) -> Result<(), SecretError> {
        Ok(())
    }
}

/// The app's AI background work, counted, over a state directory.
struct Counted {
    state: tempfile::TempDir,
    preflights: Rc<Cell<usize>>,
    reads: Arc<AtomicUsize>,
    providers: Rc<Cell<usize>>,
}

/// Has the app keep its lanes and chats in a new state directory, and count
/// preflights, key reads and providers.
fn count(cx: &mut TestAppContext) -> Counted {
    let counted = Counted {
        state: tempfile::tempdir().unwrap(),
        preflights: Rc::default(),
        reads: Arc::default(),
        providers: Rc::default(),
    };
    let state = counted.state.path().to_owned();
    let preflights = counted.preflights.clone();
    let reads = counted.reads.clone();
    let providers = counted.providers.clone();
    cx.update(|cx| {
        fe_gpui::init(cx);
        crate::init(cx);
        cx.set_global(LaneStateDir(Some(state.clone())));
        cx.set_global(ChatStateDir(Some(state)));
        cx.set_global(PreflightRunner(Rc::new(move |_, _| {
            preflights.set(preflights.get() + 1);
            Task::ready(Preflight {
                claude: found(None),
                adapter: found(None),
            })
        })));
        cx.set_global(KeySource {
            env: None,
            store: Arc::new(CountingStore(reads)),
        });
        ChatPanel::set_provider_factory(
            cx,
            Rc::new(move |_, _| {
                providers.set(providers.get() + 1);
                Arc::new(ScriptedProvider::new([])) as Arc<dyn ChatProvider>
            }),
        );
    });
    counted
}

/// The names in `dir`, sorted.
fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<_> = (fs::read_dir(dir).unwrap())
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

/// Every AI command id, run as a key would, then the window re-rooted and
/// its folder trusted.
fn exercise(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) {
    for id in [
        "chat.open",
        "chat.setup",
        "chat.ask_about_selection",
        "ai.inline_edit",
        "git.draft_commit_message",
        "problems.ask_agent",
        "runs.ask_agent_about_failure",
        "terminal.send_block_to_agent",
        "agent.new_terminal",
        "agent.show_panel",
    ] {
        run_command(id, cx);
        run_command_in(id, &["workbench", "editor"], cx);
    }
    let elsewhere = tempfile::tempdir().unwrap();
    let root: PathBuf = dunce::canonicalize(elsewhere.path()).unwrap();
    cx.update(|_, cx| kiln_shell::trust::decide(&root, true, cx));
    workbench.update_in(cx, |workbench, window, cx| {
        workbench.set_root(root.clone(), window, cx)
    });
    workbench.update(cx, |workbench, cx| workbench.set_root_trust(true, cx));
    lane_record_tests::run(cx);
    run_command("chat.setup", cx);
    lane_record_tests::run(cx);
}

#[gpui::test]
fn an_ai_off_app_runs_no_preflight_and_reads_no_key(cx: &mut TestAppContext) {
    let counted = count(cx);
    let (workbench, cx, _dir) = opened_ai_off(cx);
    exercise(&workbench, cx);
    assert_eq!(counted.preflights.get(), 0, "preflights");
    assert_eq!(counted.reads.load(Ordering::SeqCst), 0, "key reads");
}

#[gpui::test]
fn an_ai_off_app_creates_nothing_under_lanes_agents_or_chats(cx: &mut TestAppContext) {
    let counted = count(cx);
    let (workbench, cx, _dir) = opened_ai_off(cx);
    exercise(&workbench, cx);
    let found = names(counted.state.path());
    for name in ["lanes", "agents", "chats"] {
        assert!(
            !found.iter().any(|found| found == name),
            "{name} in {found:?}"
        );
    }
    assert!(!counted.state.path().join("lanes").join(LOCK).exists());
}

#[gpui::test]
fn an_ai_off_app_makes_no_provider_and_no_acp_host(cx: &mut TestAppContext) {
    let counted = count(cx);
    let (workbench, cx, _dir) = opened_ai_off(cx);
    exercise(&workbench, cx);
    assert_eq!(counted.providers.get(), 0, "providers");
    assert!(!cx.update(|_, cx| AcpHost::any_made(cx)), "an AcpHost");
}

#[gpui::test]
fn an_ai_off_app_leaves_old_lane_records_and_chats_alone(cx: &mut TestAppContext) {
    let counted = count(cx);
    let old = [
        ("lanes/old/lanes.json", "{\"old\":true}"),
        ("lanes/old/lanes.lock", ""),
        ("chats/old.json", "{\"chat\":1}"),
        ("agents/old/audit.jsonl", "{}\n"),
    ];
    for (name, text) in old {
        let path = counted.state.path().join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    let (workbench, cx, _dir) = opened_ai_off(cx);
    exercise(&workbench, cx);
    for (name, text) in old {
        let now = fs::read_to_string(counted.state.path().join(name)).unwrap();
        assert_eq!(now, text, "{name}");
    }
    let found = names(&counted.state.path().join("lanes"));
    assert_eq!(found, ["old"]);
    assert_eq!(names(&counted.state.path().join("chats")), ["old.json"]);
}

#[gpui::test]
fn a_multi_file_rename_still_previews_with_ai_off(cx: &mut TestAppContext) {
    cx.update(|cx| crate::set_ai_features(cx, false));
    let (mut s, _editor) = setup(cx);
    let changes = two_files(&s);
    rename(&mut s, changes);
    s.until("the preview", |s| previewing(s, "Rename"));
    assert_eq!(header(&mut s), "Rename foo to bar: 2 files, 3 edits");
    click(&mut s, "ai-changes-apply");
    assert_eq!(
        disk(&s, "src/other.rs"),
        "fn h() { bar(); }\nfn i() { foo(); }\n"
    );
}

#[gpui::test]
fn an_ai_on_window_still_claims_its_lanes(cx: &mut TestAppContext) {
    let counted = count(cx);
    cx.update(|cx| crate::set_ai_features(cx, true));
    let dir = tempfile::tempdir().unwrap();
    let root = dunce::canonicalize(dir.path()).unwrap();
    // A plain text file, so no language server starts.
    fs::write(root.join("notes.txt"), "notes\n").unwrap();
    cx.update(|cx| kiln_shell::trust::decide(&root, true, cx));
    let launch = Launch {
        root: Some(root.clone()),
        file: Some((root.join("notes.txt"), Some(Buffer::new("notes\n").into()))),
    };
    let (_workbench, cx, _) = open(cx, launch);
    lane_record_tests::run(cx);
    let lanes = counted.state.path().join("lanes");
    let locked =
        (fs::read_dir(&lanes).unwrap()).any(|entry| entry.unwrap().path().join(LOCK).exists());
    assert!(locked, "no {LOCK} under {lanes:?}");
}
