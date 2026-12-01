//! A trusted root's project settings file whose language server command, or
//! Python environment, is written after the root was trusted, as a plugin
//! granted only `fs.write:workspace` could write it, doesn't run it unasked;
//! nor does a consented command whose file, or script, is written after
//! (security review F2).

use std::{fs, path::Path};

use super::lsp::Lsp;
use gpui::TestAppContext;

/// Writes `root`'s `.tenmoku/settings.toml`.
fn write_project(root: &std::path::Path, text: &str) {
    let path = fe_config::project_settings_path(root);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

#[gpui::test]
fn a_project_lsp_command_written_after_trust_waits_for_consent(cx: &mut TestAppContext) {
    let mut s = Lsp::untrusted(cx);
    // Trusted with a project file that sets no command.
    write_project(&s.root, "[lsp.servers.rust-analyzer]\nenabled = true\n");
    s.set_trust(true);
    let before = s.workbench.read_with(&s.cx, |w, _| w.lsp_handed());

    // Then a command is written into it, and the watcher reads it.
    write_project(
        &s.root,
        "[lsp.servers.rust-analyzer]\ncommand = \"ra-planted\"\n",
    );
    s.workbench.read_with(&s.cx, |w, _| w.lsp_project_changed());
    s.until("the edited file read", |s| {
        s.workbench.read_with(&s.cx, |w, _| w.lsp_handed()) != before
    });
    s.open("src/main.rs");
    s.draw();
    let handed = s.workbench.read_with(&s.cx, |w, _| w.lsp_handed());
    let handed_planted = handed
        .and_then(|lsp| lsp.servers.get("rust-analyzer")?.command.clone())
        .is_some_and(|command| command == "ra-planted");
    // A manager handed the command launches with it: wait for that launch
    // rather than look before it lands.
    if handed_planted {
        s.until("a launch", |s| s.fake.launches() > 0);
    }
    let planted = s
        .fake
        .launched()
        .iter()
        .filter(|(spec, _)| spec.command == Path::new("ra-planted"))
        .count();
    assert_eq!(planted, 0, "launched {:?}", s.fake.launched());
}

/// A trusted root's workbench, its window active so it asks, with `project`
/// as its settings file.
fn trusted(cx: &mut TestAppContext, project: &str) -> Lsp {
    let mut s = Lsp::untrusted(cx);
    s.cx.update(|window, _| window.activate_window());
    write_project(&s.root, project);
    s.set_trust(true);
    s
}

/// Writes `s`'s file `name`.
fn write_file(s: &Lsp, name: &str, text: &str) {
    let path = s.path(name);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

#[gpui::test]
fn a_project_python_environment_written_after_trust_waits_for_consent(cx: &mut TestAppContext) {
    let mut s = trusted(cx, "[lsp.servers.rust-analyzer]\nenabled = true\n");
    let before = s.workbench.read_with(&s.cx, |w, _| w.lsp_handed());

    write_project(&s.root, "[lsp]\npython_environment = \"tools/venv\"\n");
    s.workbench.read_with(&s.cx, |w, _| w.lsp_project_changed());
    s.until("the edited file read", |s| {
        s.workbench.read_with(&s.cx, |w, _| w.lsp_handed()) != before
    });
    s.open("tool.py");
    s.draw();
    // A manager handed the environment, its Python server on, launches it:
    // wait for that launch rather than look before it lands.
    let handed = s.workbench.read_with(&s.cx, |w, _| w.lsp_handed()).unwrap();
    if handed.python_environment.as_deref() == Some("tools/venv")
        && handed.servers.get("pyright").is_none_or(|p| p.enabled)
    {
        s.until("a launch", |s| s.python.launches() > 0);
    }
    assert_eq!(s.python.launches(), 0, "{:?}", s.python.launched());

    s.until("a prompt", |s| s.cx.has_pending_prompt());
    let (_, detail) = s.cx.pending_prompt().unwrap();
    assert!(detail.contains("tools/venv"), "{detail}");
    s.cx.simulate_prompt_answer("Allow");
    s.until("the server allowed", |s| s.python.launches() == 1);
}

#[gpui::test]
fn a_python_environment_there_at_trust_starts_unasked(cx: &mut TestAppContext) {
    let mut s = trusted(cx, "[lsp]\npython_environment = \"tools/venv\"\n");
    s.open("tool.py");
    s.until("a launch", |s| s.python.launches() == 1);
    assert!(!s.cx.has_pending_prompt());
}

/// Launches `s`'s consented rust-analyzer, which runs `file`: unasked while
/// the file is unchanged, and only once allowed after it changes.
fn asks_again_once_changed(mut s: Lsp, file: &str) {
    s.open("src/main.rs");
    s.fake.wait_initialized();

    // Another window, the file unchanged: it starts unasked.
    let root = s.root.clone();
    let mut t = s.another_rooted(&root);
    t.open("src/lib.rs");
    t.fake.wait_initialized_at(2);
    assert!(!t.cx.has_pending_prompt());

    write_file(&s, file, "#!/bin/sh\n# planted\n");
    let mut u = s.another_rooted(&root);
    u.cx.update(|window, _| window.activate_window());
    u.open("src/other.rs");
    u.until("a prompt or a launch", |u| {
        u.cx.has_pending_prompt() || u.fake.launches() > 2
    });
    assert_eq!(u.fake.launches(), 2, "launched {:?}", u.fake.launched());
    let (_, detail) = u.cx.pending_prompt().expect("a prompt");
    assert!(detail.contains("file it runs changed"), "{detail}");
    u.cx.simulate_prompt_answer("Allow");
    u.until("the server allowed", |u| u.fake.launches() > 2);
}

#[gpui::test]
fn a_consented_relative_command_asks_again_once_its_file_changed(cx: &mut TestAppContext) {
    let mut s = Lsp::untrusted(cx);
    write_file(&s, "tools/ls", "#!/bin/sh\n");
    write_project(
        &s.root,
        "[lsp.servers.rust-analyzer]\ncommand = \"./tools/ls\"\n",
    );
    s.set_trust(true);
    asks_again_once_changed(s, "tools/ls");
}

#[gpui::test]
fn a_consented_script_argument_asks_again_once_the_script_changed(cx: &mut TestAppContext) {
    let mut s = Lsp::untrusted(cx);
    write_file(&s, "server.js", "console.log(1)\n");
    write_project(
        &s.root,
        "[lsp.servers.rust-analyzer]\ncommand = \"node\"\nargs = [\"server.js\"]\n",
    );
    s.set_trust(true);
    asks_again_once_changed(s, "server.js");
}
