//! `editor.rainbow_variables`: off by default, a settings file turns it on.

use fe_config::{Settings, SettingsStore};

#[test]
fn off_by_default_and_a_settings_file_turns_it_on() {
    assert!(!Settings::default().editor.rainbow_variables);

    let dir = tempfile::tempdir().unwrap();
    let user = dir.path().join("settings.toml");
    std::fs::write(&user, "[editor]\nrainbow_variables = true\n").unwrap();
    let store = SettingsStore::load(Some(user), None);
    assert_eq!(store.diagnostics(), []);
    assert!(store.settings().editor.rainbow_variables);
}

#[test]
fn the_schema_and_the_template_list_it() {
    let schema: serde_json::Value =
        serde_json::from_str(include_str!("../settings.schema.json")).unwrap();
    let key = &schema["$defs"]["EditorSettings"]["properties"]["rainbow_variables"];
    assert_eq!(key["type"], "boolean");
    assert_eq!(key["default"], false);
    assert!(include_str!("../settings-template.toml").contains("\n# rainbow_variables = false\n"));
}
