//! `editor.shade_embedded` toggled in a running workbench shades and
//! unshades an open file with no restart.

use std::sync::Arc;

use fe_config::{Settings, SettingsEvent};
use fe_gpui::{EditorSettings, EditorTheme};
use gpui::{Focusable as _, TestAppContext, VisualTestContext};

use super::embedded_shading::{marks, open, settle, workbench, write};
use crate::{Launch, Workbench};

const REQUEST: &str = "# Request\n\nA body:\n\n```json\n{\n  \"a\": 1\n}\n```\n";

fn reload(workbench: &gpui::Entity<Workbench>, from: bool, to: bool, cx: &mut VisualTestContext) {
    let mut before = Settings::default();
    before.editor.shade_embedded = from;
    let mut after = Settings::default();
    after.editor.shade_embedded = to;
    let event = SettingsEvent {
        settings: Arc::new(after),
        previous: Arc::new(before),
        diagnostics: Vec::new(),
    };
    workbench.update(cx, |workbench, cx| workbench.reload_settings(&event, cx));
    settle(cx);
}

#[gpui::test]
fn toggling_the_setting_shades_and_unshades_an_open_file(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workbench, cx) = workbench(cx, false);
    let editor = open(&workbench, &write(&dir, "request.md", REQUEST), cx);
    assert_eq!(marks(&workbench, &editor, cx), []);

    reload(&workbench, false, true, cx);
    assert!(
        !marks(&workbench, &editor, cx).is_empty(),
        "shaded once turned on"
    );
    reload(&workbench, true, false, cx);
    assert_eq!(
        marks(&workbench, &editor, cx),
        [],
        "unshaded once turned off"
    );
}

/// A window that starts with the setting already on shades from its first
/// draw: the settings it was built with, not only a reload, carry it.
#[gpui::test]
fn a_window_starting_with_the_setting_on_shades(cx: &mut TestAppContext) {
    cx.update(|cx| {
        fe_gpui::init(cx);
        crate::init(cx);
    });
    let (workbench, cx) = cx.add_window_view(|window, cx| {
        let theme = EditorTheme::default_dark(cx);
        let settings = EditorSettings {
            shade_embedded: true,
            ..EditorSettings::default()
        };
        let launch = Launch {
            root: None,
            file: None,
        };
        Workbench::with_hosts(launch, crate::local_hosts(), theme, settings, window, cx)
    });
    cx.update(|window, cx| window.focus(&workbench.focus_handle(cx), cx));
    let dir = tempfile::tempdir().unwrap();
    let editor = open(&workbench, &write(&dir, "request.md", REQUEST), cx);
    assert!(!marks(&workbench, &editor, cx).is_empty());
}
