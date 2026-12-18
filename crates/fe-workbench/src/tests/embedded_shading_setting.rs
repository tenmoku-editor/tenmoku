//! `editor.shade_embedded` toggled in a running workbench shades and
//! unshades an open file with no restart.

use std::sync::Arc;

use fe_config::{Settings, SettingsEvent};
use fe_gpui::{EditorSettings, EditorTheme};
use gpui::{Focusable as _, TestAppContext, VisualTestContext};

use super::embedded_shading::{marks, open, settle, write};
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

/// A window built with `settings`, as the app builds one at startup.
fn start(
    settings: EditorSettings,
    cx: &mut TestAppContext,
) -> (gpui::Entity<Workbench>, &mut VisualTestContext) {
    cx.update(|cx| {
        fe_gpui::init(cx);
        crate::init(cx);
    });
    let (workbench, cx) = cx.add_window_view(|window, cx| {
        let theme = EditorTheme::default_dark(cx);
        let launch = Launch {
            root: None,
            file: None,
        };
        Workbench::with_hosts(launch, crate::local_hosts(), theme, settings, window, cx)
    });
    cx.update(|window, cx| window.focus(&workbench.focus_handle(cx), cx));
    (workbench, cx)
}

#[gpui::test]
fn default_settings_shade_and_the_setting_turns_it_off_live(cx: &mut TestAppContext) {
    let (workbench, cx) = start(EditorSettings::default(), cx);
    let dir = tempfile::tempdir().unwrap();
    let editor = open(&workbench, &write(&dir, "request.md", REQUEST), cx);
    assert!(
        !marks(&workbench, &editor, cx).is_empty(),
        "shaded by default"
    );

    reload(&workbench, true, false, cx);
    assert_eq!(
        marks(&workbench, &editor, cx),
        [],
        "unshaded once turned off"
    );
    reload(&workbench, false, true, cx);
    assert!(
        !marks(&workbench, &editor, cx).is_empty(),
        "shaded once turned back on"
    );
}

/// A user's `shade_embedded = false` holds from the first draw: the settings
/// a window is built with, not only a reload, carry it.
#[gpui::test]
fn a_window_starting_with_the_setting_off_does_not_shade(cx: &mut TestAppContext) {
    let settings = EditorSettings {
        shade_embedded: false,
        ..EditorSettings::default()
    };
    let (workbench, cx) = start(settings, cx);
    let dir = tempfile::tempdir().unwrap();
    let editor = open(&workbench, &write(&dir, "request.md", REQUEST), cx);
    assert_eq!(marks(&workbench, &editor, cx), []);
}
