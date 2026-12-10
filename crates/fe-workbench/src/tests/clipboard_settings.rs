//! `[clipboard]` reloaded in a running app: `history = false` empties the
//! clipboard history and stops it recording, and a lower
//! `history_max_entries` evicts at once. Only the app's settings set it,
//! never a window's settings event (as `workbench.icon_theme`).

use std::{fs, path::Path, sync::Arc};

use fe_config::{Settings, SettingsEvent, SettingsStore};
use fe_gpui::{EditorSettings, EditorTheme};
use gpui::TestAppContext;
use kiln::ui::clipboard::{self, Origin, OriginKind};
use kiln_platform::config::{BatchSender, ConfigService, batch_channel};

use crate::{Launch, Workbench};

/// An app whose settings service reads `user`, with the workbench's init.
fn app(user: &Path, cx: &mut TestAppContext) -> BatchSender {
    let service = SettingsStore::load(Some(user.to_owned()), None).into_inner();
    let (sender, batches) = batch_channel();
    cx.update(|cx| {
        fe_gpui::init(cx);
        crate::init(cx);
        (ConfigService::new().settings(service))
            .start_with(batches, cx)
            .detach();
    });
    cx.run_until_parked();
    sender
}

/// Writes `text` to the user's settings file and has the service reload it.
fn edit_user(user: &Path, text: &str, sender: &BatchSender, cx: &mut TestAppContext) {
    fs::write(user, text).unwrap();
    sender.send(vec![user.to_owned()]);
    cx.run_until_parked();
}

fn copy(text: &str, cx: &mut TestAppContext) {
    cx.update(|cx| clipboard::write_text(cx, text.into(), Origin::new(OriginKind::Copy)));
}

/// The history's texts, newest first.
fn texts(cx: &mut TestAppContext) -> Vec<String> {
    cx.update(|cx| {
        let history = clipboard::history(cx).expect("installed");
        let history = history.borrow();
        history.entries().map(|e| e.text.to_string()).collect()
    })
}

#[gpui::test]
fn init_installs_the_log_at_the_users_limits(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let user = dir.path().join("settings.toml");
    fs::write(
        &user,
        "[clipboard]\nhistory_max_entries = 3\nhistory_max_entry_kb = 1\n",
    )
    .unwrap();
    app(&user, cx);
    cx.update(|cx| {
        assert!(clipboard::is_recording(cx));
        let limits = clipboard::history(cx).unwrap().borrow().limits();
        assert_eq!((limits.max_entries, limits.max_entry_bytes), (3, 1024));
    });
    // A text over 1 KiB is copied but not kept.
    copy(&"x".repeat(1025), cx);
    copy("small", cx);
    assert_eq!(texts(cx), ["small"]);
}

#[gpui::test]
fn a_reload_with_history_off_empties_the_log_and_stops_recording(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let user = dir.path().join("settings.toml");
    fs::write(&user, "").unwrap();
    let sender = app(&user, cx);
    copy("one", cx);
    copy("two", cx);
    let pinned = cx.update(|cx| {
        let id = clipboard::history(cx)
            .unwrap()
            .borrow()
            .entries()
            .last()
            .unwrap()
            .id;
        clipboard::update(cx, |history| history.set_pinned(id, true)).unwrap()
    });
    assert!(pinned);
    assert_eq!(texts(cx), ["one", "two"]);

    edit_user(&user, "[clipboard]\nhistory = false\n", &sender, cx);
    assert_eq!(texts(cx), Vec::<String>::new(), "pins go too");
    assert!(!cx.update(|cx| clipboard::is_recording(cx)));
    // Copies still reach the clipboard, unrecorded.
    copy("three", cx);
    assert_eq!(texts(cx), Vec::<String>::new());
    let pasted = cx.read_from_clipboard().and_then(|item| item.text());
    assert_eq!(pasted.as_deref(), Some("three"));

    // Back on, it records again.
    edit_user(&user, "[clipboard]\nhistory = true\n", &sender, cx);
    assert!(cx.update(|cx| clipboard::is_recording(cx)));
    copy("four", cx);
    assert_eq!(texts(cx), ["four"]);
}

#[gpui::test]
fn a_lower_history_max_entries_evicts_at_once(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let user = dir.path().join("settings.toml");
    fs::write(&user, "").unwrap();
    let sender = app(&user, cx);
    for text in ["a", "b", "c", "d", "e"] {
        copy(text, cx);
    }
    assert_eq!(texts(cx), ["e", "d", "c", "b", "a"]);
    let before = cx.update(|cx| clipboard::generation(cx));

    edit_user(&user, "[clipboard]\nhistory_max_entries = 2\n", &sender, cx);
    assert_eq!(texts(cx), ["e", "d"]);
    assert!(
        cx.update(|cx| clipboard::generation(cx)) > before,
        "observers hear of the eviction"
    );
    // Another key's reload changes nothing, and tells no one.
    let before = cx.update(|cx| clipboard::generation(cx));
    edit_user(
        &user,
        "[clipboard]\nhistory_max_entries = 2\n\n[editor]\ntab_size = 3\n",
        &sender,
        cx,
    );
    assert_eq!(texts(cx), ["e", "d"]);
    assert_eq!(cx.update(|cx| clipboard::generation(cx)), before);
}

/// A window's own settings event, which can carry defaults while the user's
/// file doesn't parse, leaves the app's history alone.
#[gpui::test]
fn a_windows_settings_event_leaves_the_log(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let user = dir.path().join("settings.toml");
    fs::write(&user, "").unwrap();
    app(&user, cx);
    let root = dir.path().join("demo");
    fs::create_dir(&root).unwrap();
    let launch = Launch {
        root: Some(root),
        file: None,
    };
    let window = cx.add_window(|window, cx| {
        let theme = EditorTheme::default_dark(cx);
        Workbench::new(launch, theme, EditorSettings::default(), window, cx)
    });
    cx.run_until_parked();
    copy("kept", cx);
    let mut off = Settings::default();
    off.clipboard.history = false;
    off.clipboard.history_max_entries = 1;
    let event = SettingsEvent {
        settings: Arc::new(off),
        previous: Arc::new(Settings::default()),
        diagnostics: Vec::new(),
    };
    window
        .update(cx, |workbench, _, cx| workbench.reload_settings(&event, cx))
        .unwrap();
    cx.run_until_parked();
    assert_eq!(texts(cx), ["kept"]);
    assert!(cx.update(|cx| clipboard::is_recording(cx)));
}
