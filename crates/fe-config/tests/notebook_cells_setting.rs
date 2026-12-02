//! `editor.notebook_cells`: on by default, and set by the user's settings
//! and the project's.

use fe_config::{Settings, SettingsStore};

#[test]
fn notebook_cells_defaults_on_and_parses() {
    assert!(Settings::default().editor.notebook_cells);

    let dir = tempfile::tempdir().unwrap();
    let user = dir.path().join("settings.toml");
    let project = dir.path().join("project.toml");
    std::fs::write(&user, "[editor]\nnotebook_cells = false\n").unwrap();
    let store = SettingsStore::load(Some(user.clone()), None);
    assert_eq!(store.diagnostics(), []);
    assert!(!store.settings().editor.notebook_cells);

    // The project's turns it back on over the user's.
    std::fs::write(&project, "[editor]\nnotebook_cells = true\n").unwrap();
    let store = SettingsStore::load(Some(user), Some(project.clone()));
    assert_eq!(store.diagnostics(), []);
    assert!(store.settings().editor.notebook_cells);

    // And off with no user file.
    std::fs::write(&project, "[editor]\nnotebook_cells = false\n").unwrap();
    let store = SettingsStore::load(None, Some(project));
    assert_eq!(store.diagnostics(), []);
    assert!(!store.settings().editor.notebook_cells);
}
