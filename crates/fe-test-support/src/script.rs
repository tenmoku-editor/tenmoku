//! Fake tools as `sh` scripts.

#[cfg(unix)]
use std::{fs, os::unix::fs::PermissionsExt, path::Path};

/// Writes an executable `sh` script at `path` running `body`, creating its
/// parent directory first.
///
/// # Panics
///
/// If the directory or the script can't be written.
#[cfg(unix)]
pub fn executable_script(path: &Path, body: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, format!("#!/bin/sh\n{body}\n")).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}
