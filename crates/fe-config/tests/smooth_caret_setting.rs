//! `editor.smooth_caret`: on by default, a settings file turns it off, and
//! the schema, the template and the settings reference list it.

use fe_config::{Settings, SettingsStore};

#[test]
fn on_by_default_and_a_settings_file_turns_it_off() {
    assert!(Settings::default().editor.smooth_caret);

    let dir = tempfile::tempdir().unwrap();
    let user = dir.path().join("settings.toml");
    std::fs::write(&user, "[editor]\nsmooth_caret = false\n").unwrap();
    let store = SettingsStore::load(Some(user), None);
    assert_eq!(store.diagnostics(), []);
    assert!(!store.settings().editor.smooth_caret);
}

#[test]
fn the_schema_the_template_and_the_reference_list_it() {
    let schema: serde_json::Value =
        serde_json::from_str(include_str!("../settings.schema.json")).unwrap();
    let key = &schema["$defs"]["EditorSettings"]["properties"]["smooth_caret"];
    assert_eq!(key["type"], "boolean");
    assert_eq!(key["default"], true);
    assert!(include_str!("../settings-template.toml").contains("\n# smooth_caret = true\n"));
    let reference = include_str!("../../../docs/user/src/reference/settings.md");
    let (_, section) = reference
        .split_once("\n### `editor.smooth_caret`\n")
        .expect("the reference has a heading for it");
    let section = section.split("\n### ").next().unwrap();
    assert!(section.contains("- Type: boolean"), "{section}");
    assert!(section.contains("- Default: `true`"), "{section}");
}
