//! Backups and persistent undo are keyed by a location's text form, as the
//! saved layouts are: a local root or file keeps the key it had before
//! there were locations, so what was kept then is found, and a remote one
//! is keyed by its `ssh://` URI.

use std::path::{Path, PathBuf};

use fe_buffer::{
    BackupId, BackupMeta, BackupStore, Buffer, Origin, UndoStore, undo_store::key_of_location,
};
use fe_host::ProjectLocation;

const APP: &str = "/home/me/src/app";
/// FNV-1a 64 of [`APP`]'s bytes: its layouts' key, and so its backups'.
const APP_KEY: &str = "5d9c272582871c99";
const NEON_APP: &str = "ssh://neon/home/me/src/app";
/// FNV-1a 64 of [`NEON_APP`]'s bytes.
const NEON_APP_KEY: &str = "40b89a39e2dcab5f";
/// FNV-1a 64 of the empty path: the rootless windows' key.
const NO_ROOT_KEY: &str = "cbf29ce484222325";

fn neon(text: &str) -> ProjectLocation {
    ProjectLocation::parse(text).unwrap()
}

fn edited(text: &str) -> Buffer {
    let mut buffer = Buffer::new("");
    buffer.edit([(0..0, text)], Origin::User);
    buffer.end_transaction();
    buffer
}

#[test]
fn a_local_root_keeps_its_backups_key() {
    let root = ProjectLocation::Local(APP.into());
    assert_eq!(BackupStore::key(&root), APP_KEY);
    assert_eq!(
        BackupStore::at(Path::new("/state"), &root).dir(),
        Path::new("/state/backups").join(APP_KEY)
    );
    let none = ProjectLocation::Local(PathBuf::new());
    assert_eq!(BackupStore::key(&none), NO_ROOT_KEY);
}

#[test]
fn a_remote_roots_backups_are_keyed_by_its_uri() {
    assert_eq!(BackupStore::key(&neon(NEON_APP)), NEON_APP_KEY);
    assert_eq!(
        BackupStore::at(Path::new("/state"), &neon(NEON_APP)).dir(),
        Path::new("/state/backups").join(NEON_APP_KEY)
    );
}

#[test]
fn a_backup_kept_before_locations_is_found_under_its_local_root() {
    let state = tempfile::tempdir().unwrap();
    let before = BackupStore::new(state.path().join("backups").join(APP_KEY));
    let buffer = edited("unsaved\n");
    let id = BackupId::new();
    let meta = BackupMeta::for_buffer(&buffer, None, "Untitled 1");
    before.write(id, &meta, buffer.text()).unwrap();

    let after = BackupStore::at(state.path(), &ProjectLocation::Local(APP.into()));
    assert_eq!(after.ids().unwrap(), [id]);
    assert_eq!(after.read(id).unwrap().text.to_string(), "unsaved\n");
}

#[test]
fn a_local_files_undo_record_keeps_its_key() {
    let dir = tempfile::tempdir().unwrap();
    let store = UndoStore::new(dir.path().join("undo"));
    let path = dir.path().join("main.rs");
    let record = edited("fn main() {}\n").export_undo().unwrap();
    store.write(&path, &record).unwrap();

    let file = ProjectLocation::Local(path.clone());
    assert_eq!(
        store.file_of_location(&file).unwrap(),
        store.file_of(&path).unwrap()
    );
    assert_eq!(store.read_location(&file).unwrap(), Some(record));
    store.remove_location(&file).unwrap();
    assert_eq!(store.read(&path).unwrap(), None);
}

#[test]
fn a_remote_files_undo_record_is_keyed_by_its_uri() {
    let file = neon("ssh://neon/home/me/src/app/main.rs");
    // FNV-1a 64 of the URI's bytes.
    assert_eq!(key_of_location(&file).unwrap(), "1ac0767a33256636");
    let dir = tempfile::tempdir().unwrap();
    let store = UndoStore::new(dir.path().join("undo"));
    assert_eq!(
        store.file_of_location(&file).unwrap(),
        dir.path().join("undo/1ac0767a33256636.undo")
    );
}

#[test]
fn a_remote_file_never_takes_the_local_record_at_its_path() {
    let dir = tempfile::tempdir().unwrap();
    let store = UndoStore::new(dir.path().join("undo"));
    let path = Path::new("/home/me/src/app/main.rs");
    let local = edited("local\n").export_undo().unwrap();
    let remote = edited("remote\n").export_undo().unwrap();
    store.write(path, &local).unwrap();
    let file = neon("ssh://neon/home/me/src/app/main.rs");
    assert_eq!(store.read_location(&file).unwrap(), None);
    store.write_location(&file, &remote).unwrap();
    assert_eq!(store.read_location(&file).unwrap(), Some(remote));
    assert_eq!(store.read(path).unwrap(), Some(local));
}
