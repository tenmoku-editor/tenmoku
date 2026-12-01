//! A trusted root's project settings file whose language server command is
//! written after the root was trusted, as a plugin granted only
//! `fs.write:workspace` could write it, doesn't run that command unasked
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
