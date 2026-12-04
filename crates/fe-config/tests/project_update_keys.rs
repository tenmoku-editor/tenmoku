//! `update.*`: the whole table is user-only.

use fe_config::settings::PROJECT_UPDATE_CHANNEL;
use fe_config::{SettingsStore, Severity};

fn write(dir: &tempfile::TempDir, name: &str, contents: &str) -> std::path::PathBuf {
    let path = dir.path().join(name);
    std::fs::write(&path, contents).unwrap();
    path
}

#[test]
fn a_project_file_cannot_turn_off_automatic_update_checks() {
    let dir = tempfile::tempdir().unwrap();
    let project = write(
        &dir,
        "p.toml",
        "[update]\nautomatic_checks = false\nchannel = \"preview\"\n",
    );
    let store = SettingsStore::load(None, Some(project));
    assert!(store.settings().update.automatic_checks);
    let warned = |key: &str| {
        store
            .diagnostics()
            .iter()
            .find(|d| d.severity == Severity::Warning && d.key.as_deref() == Some(key))
    };
    assert!(warned("update.automatic_checks").is_some());
    assert_eq!(
        warned("update.channel").map(|d| d.message.as_str()),
        Some(PROJECT_UPDATE_CHANNEL)
    );
}

#[test]
fn the_user_file_still_turns_automatic_update_checks_off() {
    let dir = tempfile::tempdir().unwrap();
    let user = write(&dir, "u.toml", "[update]\nautomatic_checks = false\n");
    let project = write(&dir, "p.toml", "[update]\nautomatic_checks = true\n");
    let store = SettingsStore::load(Some(user), Some(project));
    assert!(!store.settings().update.automatic_checks);
}
