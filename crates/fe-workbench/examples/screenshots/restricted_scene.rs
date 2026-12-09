//! Restricted Mode (T2326): the demo workbench, title bar on and
//! `src/main.rs` open, its folder decided untrusted in a trust file in the
//! isolated state directory before it opens, so no prompt shows: the bar on
//! `restricted.ground` with its edge, the Restricted Mode chip after project
//! ▾, the status bar's pill and the shield on the tree's root row. Dark
//! (Yohen) and light (Hakuji).
//!
//! It runs last: the trust file can't be unset in-process, and every later
//! window would read it.

use fe_config::{paths, themes, trust};
use gpui::VisualTestAppContext;
use kiln_platform::screenshots::Result;

use crate::scenes::{SCENE_SIZE, capture, goldens, use_settings, write_project};

/// Renders the scene in each theme and compares it with its golden, or
/// rewrites the golden. Returns whether both matched.
pub(crate) fn check(cx: &mut VisualTestAppContext) -> Result<bool> {
    let parent = tempfile::tempdir()?;
    let root = write_project(parent.path())?;
    let paths = paths::app_paths();
    let file = paths
        .state_dir()
        .ok_or("a state directory")?
        .join("trust.toml");
    trust::TrustStore::load(&file).set(&trust::canonical(&root), false)?;
    cx.update(|cx| fe_workbench::set_trust_file(cx, file));

    let goldens = goldens();
    let mut matched = true;
    for (mode, theme, settings) in [
        (
            "dark",
            themes::DEFAULT_DARK,
            "[workbench]\nstart_page = false\n",
        ),
        (
            "light",
            themes::DEFAULT_LIGHT,
            "[theme]\nmode = \"light\"\n\n[workbench]\nstart_page = false\n",
        ),
    ] {
        let palette = use_settings(cx, parent.path(), theme, settings)?;
        let image = capture(cx, &root, SCENE_SIZE, true, &palette)?;
        matched &= goldens.check(&format!("restricted_mode_{mode}"), &image)?;
    }
    Ok(matched)
}
