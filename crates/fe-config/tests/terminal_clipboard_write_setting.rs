//! `terminal.clipboard_write` (focused): which terminals' OSC 52 output may
//! replace the clipboard. User-only.

use fe_config::{Settings, SettingsStore, TerminalClipboardWrite};

fn user_value(value: &str) -> TerminalClipboardWrite {
    let dir = tempfile::tempdir().unwrap();
    let user = dir.path().join("settings.toml");
    std::fs::write(
        &user,
        format!("[terminal]\nclipboard_write = \"{value}\"\n"),
    )
    .unwrap();
    let store = SettingsStore::load(Some(user), None);
    assert_eq!(store.diagnostics(), []);
    store.settings().terminal.clipboard_write
}

#[test]
fn defaults_to_focused() {
    assert_eq!(
        Settings::default().terminal.clipboard_write,
        TerminalClipboardWrite::Focused
    );
}

#[test]
fn takes_focused_always_and_never() {
    assert_eq!(user_value("focused"), TerminalClipboardWrite::Focused);
    assert_eq!(user_value("always"), TerminalClipboardWrite::Always);
    assert_eq!(user_value("never"), TerminalClipboardWrite::Never);
}

#[test]
fn a_project_file_cannot_set_terminal_clipboard_write() {
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().join("project.toml");
    std::fs::write(
        &project,
        "[terminal]\nclipboard_write = \"always\"\nscrollback = 5\n",
    )
    .unwrap();
    let store = SettingsStore::load(None, Some(project));
    let terminal = &store.settings().terminal;
    assert_eq!(terminal.clipboard_write, TerminalClipboardWrite::Focused);
    assert_eq!(terminal.scrollback, 5);
    assert_eq!(store.diagnostics().len(), 1);
    assert_eq!(
        store.diagnostics()[0].key.as_deref(),
        Some("terminal.clipboard_write")
    );
}

#[test]
fn the_settings_editor_treats_it_as_user_only() {
    use fe_config::SettingsModel;
    use serde_json::json;

    let user = "[terminal]\nclipboard_write = \"never\"\n";
    let project = "[terminal]\nclipboard_write = \"always\"\n";
    let model = SettingsModel::new(Some(user), Some(project));
    let entry = model
        .entries()
        .iter()
        .find(|entry| entry.key_path() == "terminal.clipboard_write")
        .unwrap();
    assert!(!model.workspace_allowed(entry));
    assert_eq!(model.value(entry).value, json!("never"));
}
