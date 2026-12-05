//! Draft from diff on a file that changed type: git writes a file become a
//! symlink, or the reverse, as a deletion and an addition, so its patch has
//! two `diff --git` headers.

use std::{fs, os::unix::fs::symlink, path::Path, process::Command, rc::Rc, sync::Arc};

use fe_chat::{ChatProvider, ReplyScript, ScriptedProvider, StopReason};
use fe_command::{ContextFrame, ContextStack, Invocation};
use fe_gpui::commands::RunCommand;
use gpui::{Focusable as _, TestAppContext, VisualTestContext};
use kiln::core::secrets::MemoryStore;

use crate::{
    Launch,
    chat_panel::{ChatPanel, KeySource},
    tests::open,
};

/// Runs `git` in `dir`, with the developer's own config shut out.
fn git(dir: &Path, args: &[&str]) {
    let output = Command::new("git")
        .args(["-c", "init.defaultBranch=main"])
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .output()
        .expect("run git");
    assert!(
        output.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// A repository with `target.rs` and whatever `commit` makes committed,
/// then whatever `stage` makes of it staged.
fn fixture(commit: impl FnOnce(&Path), stage: impl FnOnce(&Path)) -> tempfile::TempDir {
    let temp = dunce::canonicalize(std::env::temp_dir()).unwrap();
    let dir = tempfile::tempdir_in(temp).unwrap();
    let root = dir.path();
    git(root, &["init", "-q"]);
    for (key, value) in [
        ("user.name", "t"),
        ("user.email", "t@t"),
        ("commit.gpgsign", "false"),
        ("core.symlinks", "true"),
    ] {
        git(root, &["config", key, value]);
    }
    fs::write(root.join("target.rs"), "fn target() {}\n").unwrap();
    commit(root);
    git(root, &["add", "."]);
    git(root, &["commit", "-q", "-m", "init"]);
    stage(root);
    git(root, &["add", "."]);
    dir
}

/// The user text Draft from diff sends for the repository in `dir`, trusted,
/// or `None` if it sends nothing.
fn drafted_from(cx: &mut TestAppContext, dir: &tempfile::TempDir) -> Option<String> {
    let launch = Launch {
        root: Some(dir.path().to_owned()),
        file: None,
    };
    cx.update(super::no_servers);
    let (workbench, cx, _) = open(cx, launch);
    cx.update(|window, _| window.activate_window());
    cx.update(|window, cx| window.focus(&workbench.focus_handle(cx), cx));
    let reply = ReplyScript::new("claude-opus-5-5", "msg")
        .text("Change a type")
        .stop(StopReason::EndTurn);
    let provider = Arc::new(ScriptedProvider::new(vec![reply]));
    let shared = provider.clone();
    cx.update(|_, cx| {
        ChatPanel::set_provider_factory(
            cx,
            Rc::new(move |_, _| shared.clone() as Arc<dyn ChatProvider>),
        );
        cx.set_global(KeySource {
            env: Some("key".to_owned()),
            store: Arc::new(MemoryStore::new()),
        });
    });
    draw(cx);
    workbench.update(cx, |workbench, cx| workbench.set_root_trust(true, cx));
    dispatch("git.show_changes", cx);
    draw(cx);
    dispatch("git.draft_commit_message", cx);
    draw(cx);
    let requests = provider.requests();
    let request = requests.first()?;
    request.messages[0].content[0]["text"]
        .as_str()
        .map(str::to_owned)
}

/// Lets background work land, then draws a frame.
fn draw(cx: &mut VisualTestContext) {
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx.run_until_parked();
}

/// Runs workbench command `id` as an unbound key would.
fn dispatch(id: &str, cx: &mut VisualTestContext) {
    let run = RunCommand(
        Invocation::of(id)
            .unwrap()
            .context(ContextStack::new().with(ContextFrame::new("workbench"))),
    );
    cx.update(|window, cx| window.dispatch_action(Box::new(run), cx));
    cx.run_until_parked();
}

/// Checks that `text` lists `path` as modified and sends both halves of its
/// type change, from mode `old` to mode `new`.
fn assert_sent(text: &str, path: &str, old: &str, new: &str) {
    let listed = format!("<staged-files>\nM {path}\n</staged-files>\n");
    assert!(text.starts_with(&listed), "{text}");
    let header = format!("diff --git a/{path} b/{path}\n");
    assert_eq!(text.matches("diff --git").count(), 2, "{text}");
    assert_eq!(text.matches(&header).count(), 2, "{text}");
    for mode in [
        format!("deleted file mode {old}\n"),
        format!("new file mode {new}\n"),
    ] {
        assert!(text.contains(&mode), "{text}");
    }
}

#[gpui::test]
fn a_file_that_became_a_symlink_is_drafted_from_not_left_out(cx: &mut TestAppContext) {
    let dir = fixture(
        |root| fs::write(root.join("a.rs"), "fn a() {}\n").unwrap(),
        |root| {
            fs::remove_file(root.join("a.rs")).unwrap();
            symlink("target.rs", root.join("a.rs")).unwrap();
        },
    );
    let text = drafted_from(cx, &dir);
    // Nothing is sent when the only staged file is left out.
    let left_out = text
        .as_deref()
        .is_none_or(|text| text.contains("not shown"));
    assert!(!left_out);
    assert_sent(&text.unwrap(), "a.rs", "100644", "120000");
}

/// With a name git quotes in its headers too.
#[gpui::test]
fn a_symlink_that_became_a_file_is_drafted_from(cx: &mut TestAppContext) {
    for (path, quoted) in [("a.rs", "a.rs"), ("é.rs", r"\303\251.rs")] {
        let dir = fixture(
            |root| symlink("target.rs", root.join(path)).unwrap(),
            |root| {
                fs::remove_file(root.join(path)).unwrap();
                fs::write(root.join(path), "fn a() {}\n").unwrap();
            },
        );
        let mut app = cx.clone();
        let text = drafted_from(&mut app, &dir);
        assert!(text.is_some());
        let text = text.unwrap();
        assert!(!text.contains("not shown"));
        assert!(
            text.starts_with(&format!("<staged-files>\nM {path}\n")),
            "{text}"
        );
        let header = match path == quoted {
            true => format!("diff --git a/{path} b/{path}\n"),
            false => format!("diff --git \"a/{quoted}\" \"b/{quoted}\"\n"),
        };
        assert_eq!(text.matches(&header).count(), 2, "{text}");
        assert!(text.contains("deleted file mode 120000\n"), "{text}");
        assert!(text.contains("new file mode 100644\n"), "{text}");
        assert!(text.contains("+fn a() {}\n"), "{text}");
    }
}
