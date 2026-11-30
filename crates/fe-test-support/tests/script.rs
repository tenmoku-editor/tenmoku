//! `executable_script` writes a script that runs.

#![cfg(unix)]

use std::{fs, os::unix::fs::PermissionsExt, process::Command};

use fe_test_support::executable_script;

#[test]
fn executable_script_is_executable_and_runs() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tool");
    executable_script(&path, "echo ran \"$1\"");

    let mode = fs::metadata(&path).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o755);
    let output = Command::new(&path).arg("once").output().unwrap();
    assert!(output.status.success());
    assert_eq!(String::from_utf8(output.stdout).unwrap(), "ran once\n");
}

#[test]
fn executable_script_creates_the_parent_directory() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("bin/nested/tool");
    executable_script(&path, "exit 0");

    assert_eq!(fs::read_to_string(&path).unwrap(), "#!/bin/sh\nexit 0\n");
}
