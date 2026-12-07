//! `editor.shade_embedded`: off by default, a settings file turns it on.

use fe_config::{Settings, SettingsStore};

#[test]
fn off_by_default_and_a_settings_file_turns_it_on() {
    assert!(!Settings::default().editor.shade_embedded);

    let dir = tempfile::tempdir().unwrap();
    let user = dir.path().join("settings.toml");
    std::fs::write(&user, "[editor]\nshade_embedded = true\n").unwrap();
    let store = SettingsStore::load(Some(user), None);
    assert_eq!(store.diagnostics(), []);
    assert!(store.settings().editor.shade_embedded);
}
