//! A folder trusted only by an ancestor's decision was never shown to the
//! user (a repository cloned under a trusted `~/code`): its project settings
//! file's language server command isn't consented to as the folder becomes
//! trusted, and waits for the user's answer. One the user trusted itself
//! still has what's there consented to (security review 2 W1).

use std::fs;

use gpui::TestAppContext;

use super::lsp::Lsp;

/// The workbench, its root not trusted yet and its window active, so it
/// asks, its project's settings file running rust-analyzer as its own
/// `./tools/ls`.
fn with_command(cx: &mut TestAppContext) -> Lsp {
    let mut s = Lsp::untrusted(cx);
    s.cx.update(|window, _| window.activate_window());
    for (name, text) in [
        ("tools/ls", "#!/bin/sh\n"),
        (
            ".tenmoku/settings.toml",
            "[lsp.servers.rust-analyzer]\ncommand = \"./tools/ls\"\n",
        ),
    ] {
        let path = s.path(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    assert_eq!(
        s.path(".tenmoku/settings.toml"),
        fe_config::project_settings_path(&s.root)
    );
    s.draw();
    s
}

#[gpui::test]
fn a_project_lsp_command_under_a_trusted_parent_waits_for_consent(cx: &mut TestAppContext) {
    let mut s = with_command(cx);
    let parent = s.root.parent().unwrap().to_owned();
    s.cx.update(|_, cx| crate::trust::decide(&parent, true, cx));
    s.draw();
    assert!(s.workbench.read_with(&s.cx, |w, _| w.root_trusted()));

    s.open("src/main.rs");
    s.until("a prompt or a launch", |s| {
        s.cx.has_pending_prompt() || s.fake.launches() > 0
    });
    assert_eq!(s.fake.launches(), 0, "launched {:?}", s.fake.launched());
    let (_, detail) = s.cx.pending_prompt().expect("a prompt");
    assert!(detail.contains("tools/ls"), "{detail}");

    s.cx.simulate_prompt_answer("Allow");
    s.until("the server allowed", |s| s.fake.launches() == 1);
}

#[gpui::test]
fn a_project_lsp_command_in_a_folder_trusted_itself_starts_unasked(cx: &mut TestAppContext) {
    let mut s = with_command(cx);
    s.set_trust(true);

    s.open("src/main.rs");
    s.until("a launch", |s| s.fake.launches() == 1);
    assert!(!s.cx.has_pending_prompt());
}
