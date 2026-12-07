//! `editor.underline_reassigned`: on by default, a settings file turns it
//! off, and the schema and the template list it.

use fe_config::{Settings, SettingsStore};

#[test]
fn on_by_default_and_a_settings_file_turns_it_off() {
    assert!(Settings::default().editor.underline_reassigned);

    let dir = tempfile::tempdir().unwrap();
    let user = dir.path().join("settings.toml");
    std::fs::write(&user, "[editor]\nunderline_reassigned = false\n").unwrap();
    let store = SettingsStore::load(Some(user), None);
    assert_eq!(store.diagnostics(), []);
    assert!(!store.settings().editor.underline_reassigned);
}

#[test]
fn the_schema_and_the_template_list_it() {
    let schema: serde_json::Value =
        serde_json::from_str(include_str!("../settings.schema.json")).unwrap();
    let key = &schema["$defs"]["EditorSettings"]["properties"]["underline_reassigned"];
    assert_eq!(key["type"], "boolean");
    assert_eq!(key["default"], true);
    assert!(
        include_str!("../settings-template.toml").contains("\n# underline_reassigned = true\n")
    );
}
