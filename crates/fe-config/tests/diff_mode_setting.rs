//! `editor.diff_mode`: lines by default, a settings file picks syntax, and an
//! unknown value is a diagnostic.

use fe_config::{DiffMode, Settings, SettingsStore};

#[test]
fn lines_by_default_and_a_settings_file_picks_syntax() {
    assert_eq!(Settings::default().editor.diff_mode, DiffMode::Lines);

    let dir = tempfile::tempdir().unwrap();
    let user = dir.path().join("settings.toml");
    std::fs::write(&user, "[editor]\ndiff_mode = \"syntax\"\n").unwrap();
    let store = SettingsStore::load(Some(user.clone()), None);
    assert_eq!(store.diagnostics(), []);
    assert_eq!(store.settings().editor.diff_mode, DiffMode::Syntax);

    std::fs::write(&user, "[editor]\ndiff_mode = \"words\"\n").unwrap();
    let store = SettingsStore::load(Some(user), None);
    assert_ne!(store.diagnostics(), []);
    assert_eq!(store.settings().editor.diff_mode, DiffMode::Lines);
}
