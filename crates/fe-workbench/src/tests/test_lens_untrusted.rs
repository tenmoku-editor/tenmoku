//! `cargo metadata` runs only in a trusted root: a folder's toolchain file
//! can make `cargo` run the folder's own program.

#![cfg(unix)]

use std::{env, ffi::OsString};

use fe_test_support::executable_script;
use gpui::TestAppContext;

use crate::test_lens_tests::{LIB, draw, project};

#[gpui::test]
fn an_untrusted_root_reads_no_test_targets(cx: &mut TestAppContext) {
    let bin = tempfile::tempdir().unwrap();
    let marker = bin.path().join("ran");
    executable_script(
        &bin.path().join("cargo"),
        &format!("touch '{}'\nexit 1", marker.display()),
    );
    let mut path = OsString::from(bin.path());
    if let Some(old) = env::var_os("PATH") {
        path.push(":");
        path.push(old);
    }
    // Each test runs in its own process under nextest.
    unsafe { env::set_var("PATH", path) };

    let project = project(cx, "src/lib.rs", LIB, false);
    draw(project.cx);
    assert!(!marker.exists());

    project.workbench.update(project.cx, |workbench, cx| {
        workbench.set_root_trust(true, cx)
    });
    draw(project.cx);
    assert!(marker.exists());

    // Untrusted and trusted again: read again.
    std::fs::remove_file(&marker).unwrap();
    project.workbench.update(project.cx, |workbench, cx| {
        workbench.set_root_trust(false, cx)
    });
    draw(project.cx);
    assert!(!marker.exists());
    project.workbench.update(project.cx, |workbench, cx| {
        workbench.set_root_trust(true, cx)
    });
    draw(project.cx);
    assert!(marker.exists());
}
