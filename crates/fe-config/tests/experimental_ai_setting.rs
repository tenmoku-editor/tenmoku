//! `[experimental] ai`: unset by default, on in debug builds and off in
//! release ones when unset. User-only: a project file's table is dropped.

use fe_config::{
    Settings, SettingsModel, SettingsStore, USER_SETTINGS_TEMPLATE, settings::PROJECT_EXPERIMENTAL,
};

#[test]
fn ai_is_unset_by_default_and_the_template_lists_it() {
    assert_eq!(Settings::default().experimental.ai, None);
    let dir = tempfile::tempdir().unwrap();
    let user = dir.path().join("settings.toml");
    std::fs::write(&user, USER_SETTINGS_TEMPLATE).unwrap();
    let store = SettingsStore::load(Some(user), None);
    assert_eq!(store.diagnostics(), []);
    assert_eq!(store.settings().experimental.ai, None);
    assert!(USER_SETTINGS_TEMPLATE.contains("[experimental]"));
    assert!(USER_SETTINGS_TEMPLATE.contains("# ai"));
}

#[test]
fn unset_ai_is_on_in_debug_builds_and_off_in_release() {
    let experimental = Settings::default().experimental;
    assert!(experimental.ai_enabled_in(true));
    assert!(!experimental.ai_enabled_in(false));
}

#[test]
fn a_set_ai_wins_in_either_build() {
    for set in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let user = dir.path().join("settings.toml");
        std::fs::write(&user, format!("[experimental]\nai = {set}\n")).unwrap();
        let store = SettingsStore::load(Some(user), None);
        assert_eq!(store.diagnostics(), []);
        let experimental = &store.settings().experimental;
        assert_eq!(experimental.ai_enabled_in(true), set);
        assert_eq!(experimental.ai_enabled_in(false), set);
    }
}

#[test]
fn a_project_file_cant_set_experimental_ai() {
    let dir = tempfile::tempdir().unwrap();
    let user = dir.path().join("settings.toml");
    let project = dir.path().join("project.toml");
    std::fs::write(&user, "[experimental]\nai = false\n").unwrap();
    std::fs::write(&project, "[experimental]\nai = true\n").unwrap();
    let store = SettingsStore::load(Some(user), Some(project));
    assert_eq!(store.settings().experimental.ai, Some(false));
    let diagnostics = store.diagnostics();
    assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
    assert_eq!(diagnostics[0].message, PROJECT_EXPERIMENTAL);

    let model = SettingsModel::new(
        Some("[experimental]\nai = false\n"),
        Some("[experimental]\nai = true\n"),
    );
    let entry = model
        .entries()
        .iter()
        .find(|entry| entry.key_path() == "experimental.ai")
        .expect("an experimental.ai entry");
    assert!(!model.workspace_allowed(entry));
    assert_eq!(
        model.value(entry).value,
        serde_json::json!(false),
        "{:?}",
        model.value(entry)
    );
}
