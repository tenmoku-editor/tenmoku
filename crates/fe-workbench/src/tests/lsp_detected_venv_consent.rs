//! Consent for a Python server run from a project's `.venv` or `venv`, found
//! with no setting: what's there at trust runs, and what's written or changed
//! since waits (security review 2 W3).

use std::path::{Path, PathBuf};

use gpui::TestAppContext;

use crate::{
    lsp_consent::project::{PendingProjectConsent, Subject, pending_project_consents},
    tests::{executable, lsp::Lsp},
};

fn pending(s: &mut Lsp) -> Vec<PendingProjectConsent> {
    s.cx.update(|_, cx| pending_project_consents(cx))
}

/// Makes the environment at `dir` with pyright in it, and returns that
/// program.
fn make_env(dir: &Path, text: &str) -> PathBuf {
    let (bin, python) = if cfg!(windows) {
        ("Scripts", "python.exe")
    } else {
        ("bin", "python")
    };
    executable(&dir.join(bin).join(python), "");
    let program = dir.join(bin).join(format!(
        "pyright-langserver{}",
        std::env::consts::EXE_SUFFIX
    ));
    executable(&program, text);
    program
}

/// A workbench with its window active, so it asks.
fn workbench(cx: &mut TestAppContext) -> Lsp {
    let s = Lsp::untrusted(cx);
    s.cx.clone().update(|window, _| window.activate_window());
    s
}

/// Asserts the prompt names `program` as what changed, with nothing
/// launched.
fn asks_for(s: &mut Lsp, program: &Path) {
    s.until("a prompt", |s| s.cx.has_pending_prompt());
    assert_eq!(s.python.launches(), 0);
    let waiting = pending(s);
    let Subject::Files { changed, .. } = &waiting[0].subject else {
        panic!("{waiting:?}");
    };
    let program = program.to_string_lossy().into_owned();
    assert!(changed.contains(&program), "{program} in {changed:?}");
    let (_, detail) = s.cx.pending_prompt().unwrap();
    assert!(detail.contains(&program), "{program} in {detail}");
}

#[gpui::test]
fn a_venv_server_written_after_trust_waits_for_consent(cx: &mut TestAppContext) {
    let mut s = workbench(cx);
    s.set_trust(true);
    let program = make_env(&s.root.join(".venv"), "planted\n");
    s.open("tool.py");
    asks_for(&mut s, &program);
    s.cx.simulate_prompt_answer("Allow");
    s.until("a launch", |s| s.python.launches() == 1);
    assert_eq!(pending(&mut s), []);
}

#[gpui::test]
fn a_venv_server_there_at_trust_starts_unasked(cx: &mut TestAppContext) {
    let mut s = workbench(cx);
    make_env(&s.root.join("venv"), "one\n");
    s.set_trust(true);
    s.open("tool.py");
    s.until("a launch", |s| s.python.launches() == 1);
    assert_eq!(pending(&mut s), []);
    assert!(!s.cx.has_pending_prompt());
}

#[gpui::test]
fn a_venv_server_changed_after_trust_asks_again(cx: &mut TestAppContext) {
    let mut s = workbench(cx);
    let program = make_env(&s.root.join(".venv"), "one\n");
    s.set_trust(true);
    executable(&program, "planted\n");
    s.open("tool.py");
    asks_for(&mut s, &program);
    s.cx.simulate_prompt_answer("Don't Allow");
    s.draw();
    assert!(pending(&mut s)[0].declined);
    assert_eq!(s.python.launches(), 0);
}

#[gpui::test]
fn an_environment_outside_the_root_starts_as_before(cx: &mut TestAppContext) {
    let mut s = workbench(cx);
    let outside = tempfile::tempdir().unwrap();
    let env = dunce::canonicalize(outside.path()).unwrap().join(".venv");
    let program = make_env(&env, "one\n");
    s.write_user_settings(&format!(
        "[lsp.servers.pyright]\nenv = {{ VIRTUAL_ENV = '{}' }}\n",
        env.display()
    ));
    s.set_trust(true);
    executable(&program, "two\n");
    s.open("tool.py");
    s.until("a launch", |s| s.python.launches() == 1);
    assert_eq!(pending(&mut s), []);
}
