//! `git.auto_fetch` and `git.auto_fetch_minutes`: on, every 3 minutes, by
//! default; the minutes are 1 to 60.

use fe_config::{Settings, SettingsStore, USER_SETTINGS_TEMPLATE, settings_schema};

fn load(contents: &str) -> SettingsStore {
    let dir = tempfile::tempdir().unwrap();
    let user = dir.path().join("settings.toml");
    std::fs::write(&user, contents).unwrap();
    SettingsStore::load(Some(user), None)
}

#[test]
fn auto_fetch_defaults_are_on_and_3() {
    let git = Settings::default().git;
    assert!(git.auto_fetch);
    assert_eq!(git.auto_fetch_minutes, 3);

    let store = load("[git]\n");
    assert_eq!(store.diagnostics(), []);
    assert!(store.settings().git.auto_fetch);
    assert_eq!(store.settings().git.auto_fetch_minutes, 3);

    let store = load(USER_SETTINGS_TEMPLATE);
    assert_eq!(store.diagnostics(), []);
    assert_eq!(**store.settings(), Settings::default());
    assert!(USER_SETTINGS_TEMPLATE.contains("# auto_fetch = true\n"));
    assert!(USER_SETTINGS_TEMPLATE.contains("# auto_fetch_minutes = 3\n"));
}

#[test]
fn auto_fetch_minutes_are_1_to_60() {
    let store = load("[git]\nauto_fetch = false\nauto_fetch_minutes = 1\n");
    assert_eq!(store.diagnostics(), []);
    assert!(!store.settings().git.auto_fetch);
    assert_eq!(store.settings().git.auto_fetch_minutes, 1);

    let store = load("[git]\nauto_fetch_minutes = 60\n");
    assert_eq!(store.diagnostics(), []);
    assert_eq!(store.settings().git.auto_fetch_minutes, 60);

    // Out of range: an error at the value, and the default kept.
    for minutes in [0, 61] {
        let store = load(&format!("[git]\nauto_fetch_minutes = {minutes}\n"));
        let diagnostics = store.diagnostics();
        assert_eq!(diagnostics.len(), 1, "{diagnostics:#?}");
        assert!(diagnostics[0].is_error(), "{:?}", diagnostics[0]);
        assert_eq!(
            diagnostics[0].key.as_deref(),
            Some("git.auto_fetch_minutes")
        );
        assert_eq!(store.settings().git.auto_fetch_minutes, 3);
    }

    let schema = settings_schema();
    let git = &schema["$defs"]["GitSettings"]["properties"];
    assert_eq!(git["auto_fetch"]["type"], "boolean");
    assert_eq!(git["auto_fetch"]["default"], true);
    assert_eq!(git["auto_fetch_minutes"]["minimum"], 1);
    assert_eq!(git["auto_fetch_minutes"]["maximum"], 60);
    assert_eq!(git["auto_fetch_minutes"]["default"], 3);
}
