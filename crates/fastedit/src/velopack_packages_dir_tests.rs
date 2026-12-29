//! The AppImage's Velopack packages live under the user's cache, not the
//! world-writable `/var/tmp` (security review F4).

use std::path::{Path, PathBuf};

use crate::velopack_update::{Install, Os};

fn put(path: &Path, bytes: &[u8]) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, bytes).unwrap();
}

/// A mounted AppImage under `mount` and its file at `file`. The binary's path.
fn appimage_tree(mount: &Path, file: &Path) -> PathBuf {
    let bin = mount.join("usr").join("bin");
    let exe = bin.join("tenmoku");
    put(&exe, b"not run");
    put(&bin.join("UpdateNix"), b"not run");
    put(
        &bin.join("sq.version"),
        b"<?xml version=\"1.0\" encoding=\"utf-8\"?><package><metadata><id>TenmokuPrivate</id>\
          <version>1.0.0</version><channel>linux-x86_64-stable</channel><mainExe>tenmoku</mainExe></metadata></package>",
    );
    put(file, b"an AppImage");
    exe
}

#[test]
fn appimage_packages_dir_is_private_to_the_user() {
    let dir = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let file = dir.path().join("Tenmoku.AppImage");
    let exe = appimage_tree(&dir.path().join("mount"), &file);
    let install = Install::locate_at(Os::Linux, "x86_64", &exe, Some(&file), Some(home.path()))
        .expect("the AppImage install");
    let packages = install.config.PackagesDir;
    assert!(!packages.starts_with("/var/tmp"));
    assert!(packages.ends_with("velopack/TenmokuPrivate/packages"));
    let xdg = std::env::var_os("XDG_CACHE_HOME").map(PathBuf::from);
    assert!(packages.starts_with(home.path()) || xdg.is_some_and(|xdg| packages.starts_with(xdg)));
}
