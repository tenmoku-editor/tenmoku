//! A [`Workbench`] window for tests, this crate's and, behind the
//! `test-support` feature, a host's. The window's prompts are the test
//! platform's, read with `VisualTestContext::pending_prompt`.

use std::path::Path;

use gpui::{Entity, Focusable as _, TestAppContext, VisualTestContext};

use crate::{Launch, Workbench};

/// The app with the workbench's commands, installing into `extensions`, and
/// a workbench focused in a window of its own.
pub fn registry_window<'a>(
    cx: &'a mut TestAppContext,
    extensions: &Path,
) -> (Entity<Workbench>, &'a mut VisualTestContext) {
    let extensions = extensions.to_owned();
    cx.update(|cx| {
        fe_gpui::init(cx);
        crate::init(cx);
        crate::extension_install::set_extensions_dir(cx, extensions);
    });
    let launch = Launch {
        root: None,
        file: None,
    };
    let (workbench, vcx) = cx.add_window_view(move |window, cx| {
        let theme = fe_gpui::EditorTheme::default_dark(cx);
        Workbench::new(
            launch,
            theme,
            fe_gpui::EditorSettings::default(),
            window,
            cx,
        )
    });
    vcx.update(|window, cx| {
        window.activate_window();
        window.focus(&workbench.focus_handle(cx), cx);
    });
    vcx.run_until_parked();
    (workbench, vcx)
}
