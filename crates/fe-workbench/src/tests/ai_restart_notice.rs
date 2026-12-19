//! A change to `[experimental] ai` while the app runs applies at the next
//! launch ([`crate::ai_features`]): a change away from the launch value says
//! so in a toast and changes nothing else; a change back says nothing.

use std::path::Path;

use gpui::{Entity, TestAppContext, VisualTestContext};
use kiln::platform::config::BatchSender;

use super::remote_no_ai::opened;
use super::{draw, settings_file, toasts};
use crate::Workbench;

/// The toast for the setting turned off while the app runs with it on.
const OFF: &str = "AI features turn off when you restart Tenmoku";

/// Rewrites the settings file at `path` with `text`, and reloads it.
fn rewrite(path: &Path, sender: &BatchSender, text: &str, cx: &mut VisualTestContext) {
    std::fs::write(path, text).unwrap();
    sender.send(vec![path.to_owned()]);
    draw(cx);
}

/// Whether the window has its chat.
fn has_chat(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) -> bool {
    workbench.read_with(cx, |workbench, cx| {
        workbench.dock().read(cx).chat().is_some()
    })
}

/// A local window, the app launched with the AI features on and settings
/// saying so: the settings file's path and the sender that reloads it.
fn launched_on(
    cx: &mut TestAppContext,
) -> (
    Entity<Workbench>,
    &mut VisualTestContext,
    std::path::PathBuf,
    BatchSender,
    [tempfile::TempDir; 2],
) {
    let config = tempfile::tempdir().unwrap();
    let (path, sender) = settings_file(config.path(), "[experimental]\nai = true\n", cx);
    cx.update(|cx| crate::set_ai_features(cx, true));
    let (workbench, cx, dir) = opened(cx, false);
    (workbench, cx, path, sender, [config, dir])
}

#[gpui::test]
fn changing_experimental_ai_says_it_applies_after_a_restart(cx: &mut TestAppContext) {
    let (workbench, cx, path, sender, _dirs) = launched_on(cx);
    assert!(toasts(&workbench, cx).is_empty());
    rewrite(&path, &sender, "[experimental]\nai = false\n", cx);
    assert_eq!(toasts(&workbench, cx), [OFF]);
    // Nothing else changes until then.
    assert!(has_chat(&workbench, cx), "the window keeps its chat");
    // A reload that leaves it as it is says nothing more.
    rewrite(&path, &sender, "[experimental]\nai = false\n# again\n", cx);
    assert_eq!(toasts(&workbench, cx), [OFF]);
}

#[gpui::test]
fn changing_it_back_shows_nothing(cx: &mut TestAppContext) {
    let (workbench, cx, path, sender, _dirs) = launched_on(cx);
    rewrite(&path, &sender, "[experimental]\nai = false\n", cx);
    assert_eq!(toasts(&workbench, cx), [OFF]);
    rewrite(&path, &sender, "[experimental]\nai = true\n", cx);
    assert_eq!(
        toasts(&workbench, cx),
        [OFF],
        "no toast for the launch value"
    );
    assert!(has_chat(&workbench, cx));
}
