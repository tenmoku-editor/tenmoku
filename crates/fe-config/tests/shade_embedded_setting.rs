//! `editor.shade_embedded`: on by default, a settings file turns it off.

use fe_config::{Settings, SettingsStore};

#[test]
fn on_by_default_and_a_settings_file_turns_it_off() {
    assert!(Settings::default().editor.shade_embedded);

    let dir = tempfile::tempdir().unwrap();
    let user = dir.path().join("settings.toml");
    std::fs::write(&user, "[editor]\nshade_embedded = false\n").unwrap();
    let store = SettingsStore::load(Some(user), None);
    assert_eq!(store.diagnostics(), []);
    assert!(!store.settings().editor.shade_embedded);
}
