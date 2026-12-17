//! `editor.open_csv_as_table`: on by default, a settings file turns it off
//! and on.

use fe_config::{Settings, SettingsStore};

#[test]
fn open_csv_as_table_defaults_on_and_parses() {
    assert!(Settings::default().editor.open_csv_as_table);

    let dir = tempfile::tempdir().unwrap();
    let user = dir.path().join("settings.toml");
    let project = dir.path().join("project.toml");
    let load = |user_text: &str, project_text: &str| {
        std::fs::write(&user, user_text).unwrap();
        std::fs::write(&project, project_text).unwrap();
        let store = SettingsStore::load(Some(user.clone()), Some(project.clone()));
        assert_eq!(store.diagnostics(), []);
        store.settings().editor.open_csv_as_table
    };
    let off = "[editor]\nopen_csv_as_table = false\n";
    let on = "[editor]\nopen_csv_as_table = true\n";
    assert!(!load(off, ""));
    assert!(!load("", off));
    assert!(!load(on, off));
    assert!(load(off, on));

    let schema: serde_json::Value =
        serde_json::from_str(include_str!("../settings.schema.json")).unwrap();
    let key = &schema["$defs"]["EditorSettings"]["properties"]["open_csv_as_table"];
    assert_eq!(key["type"], "boolean");
    assert_eq!(key["default"], true);
    assert!(include_str!("../settings-template.toml").contains("\n# open_csv_as_table = true\n"));
}
