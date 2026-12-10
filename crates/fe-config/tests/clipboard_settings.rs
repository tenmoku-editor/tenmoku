//! `[clipboard]`: the clipboard history on, at 100 entries of up to 512 KiB
//! each, by default. User-only: a project file's table is dropped.

use fe_config::{
    Settings, SettingsModel, SettingsStore, USER_SETTINGS_TEMPLATE,
    settings::{ClipboardSettings, PROJECT_CLIPBOARD},
    settings_schema,
};

fn load(contents: &str) -> SettingsStore {
    let dir = tempfile::tempdir().unwrap();
    let user = dir.path().join("settings.toml");
    std::fs::write(&user, contents).unwrap();
    SettingsStore::load(Some(user), None)
}

#[test]
fn defaults() {
    let defaults = Settings::default().clipboard;
    assert_eq!(
        defaults,
        ClipboardSettings {
            history: true,
            history_max_entries: 100,
            history_max_entry_kb: 512,
            history_terminal: false,
            history_persist: false,
        }
    );
    let store = load(USER_SETTINGS_TEMPLATE);
    assert_eq!(store.diagnostics(), []);
    assert_eq!(store.settings().clipboard, defaults);
    for line in [
        "[clipboard]\n",
        "# history = true\n",
        "# history_max_entries = 100\n",
        "# history_max_entry_kb = 512\n",
        "# history_terminal = false\n",
        "# history_persist = false\n",
    ] {
        assert!(USER_SETTINGS_TEMPLATE.contains(line), "{line:?}");
    }
}

#[test]
fn a_user_file_sets_each_key() {
    let store = load(
        "[clipboard]\nhistory = false\nhistory_max_entries = 1000\nhistory_max_entry_kb = 8192\n\
         history_terminal = true\nhistory_persist = true\n",
    );
    assert_eq!(store.diagnostics(), []);
    assert_eq!(
        store.settings().clipboard,
        ClipboardSettings {
            history: false,
            history_max_entries: 1000,
            history_max_entry_kb: 8192,
            history_terminal: true,
            history_persist: true,
        }
    );
    let store = load("[clipboard]\nhistory_max_entries = 1\nhistory_max_entry_kb = 1\n");
    assert_eq!(store.diagnostics(), []);
    assert_eq!(store.settings().clipboard.history_max_entries, 1);
    assert_eq!(store.settings().clipboard.history_max_entry_kb, 1);
}

#[test]
fn ranges() {
    for (line, key) in [
        ("history_max_entries = 0", "clipboard.history_max_entries"),
        (
            "history_max_entries = 1001",
            "clipboard.history_max_entries",
        ),
        ("history_max_entry_kb = 0", "clipboard.history_max_entry_kb"),
        (
            "history_max_entry_kb = 8193",
            "clipboard.history_max_entry_kb",
        ),
    ] {
        // Out of range: an error at the value, and the default kept.
        let store = load(&format!("[clipboard]\n{line}\n"));
        let diagnostics = store.diagnostics();
        assert_eq!(diagnostics.len(), 1, "{line}: {diagnostics:#?}");
        assert!(diagnostics[0].is_error(), "{line}: {:?}", diagnostics[0]);
        assert_eq!(diagnostics[0].key.as_deref(), Some(key), "{line}");
        assert_eq!(store.settings().clipboard, ClipboardSettings::default());
    }
    let schema = settings_schema();
    let clipboard = &schema["$defs"]["ClipboardSettings"]["properties"];
    assert_eq!(clipboard["history"]["type"], "boolean");
    assert_eq!(clipboard["history_max_entries"]["minimum"], 1);
    assert_eq!(clipboard["history_max_entries"]["maximum"], 1000);
    assert_eq!(clipboard["history_max_entry_kb"]["minimum"], 1);
    assert_eq!(clipboard["history_max_entry_kb"]["maximum"], 8192);
}

#[test]
fn a_project_file_cannot_set_clipboard() {
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().join("project.toml");
    std::fs::write(
        &project,
        "[clipboard]\nhistory = false\nhistory_max_entries = 5\n\n[terminal]\nscrollback = 5\n",
    )
    .unwrap();
    let store = SettingsStore::load(None, Some(project));
    assert_eq!(store.settings().clipboard, ClipboardSettings::default());
    // Its other tables still apply.
    assert_eq!(store.settings().terminal.scrollback, 5);
    let diagnostics = store.diagnostics();
    let keys: Vec<_> = diagnostics.iter().map(|d| d.key.as_deref()).collect();
    assert_eq!(
        keys,
        [
            Some("clipboard.history"),
            Some("clipboard.history_max_entries")
        ]
    );
    for diagnostic in diagnostics {
        assert!(!diagnostic.is_error(), "{diagnostic:?}");
        assert_eq!(diagnostic.message, PROJECT_CLIPBOARD);
    }
}

#[test]
fn the_settings_editor_treats_it_as_user_only() {
    use serde_json::json;

    let user = "[clipboard]\nhistory_max_entries = 7\n";
    let project = "[clipboard]\nhistory_max_entries = 9\n";
    let model = SettingsModel::new(Some(user), Some(project));
    for key in [
        "clipboard.history",
        "clipboard.history_max_entries",
        "clipboard.history_max_entry_kb",
        "clipboard.history_terminal",
        "clipboard.history_persist",
    ] {
        let entry = model
            .entries()
            .iter()
            .find(|entry| entry.key_path() == key)
            .unwrap_or_else(|| panic!("no entry {key}"));
        assert!(!model.workspace_allowed(entry), "{key}");
    }
    let entry = model
        .entries()
        .iter()
        .find(|entry| entry.key_path() == "clipboard.history_max_entries")
        .unwrap();
    assert_eq!(model.value(entry).value, json!(7));
}
