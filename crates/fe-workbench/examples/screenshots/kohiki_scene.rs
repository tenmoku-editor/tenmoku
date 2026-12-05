//! The workbench in Kohiki, the warm-paper light theme (T2267): the demo
//! project's tree in the sidebar with `src/` expanded, and `src/main.rs` in
//! the editor with its doc comment, a selection, and a second, empty caret
//! whose row shows the cursor line (a row with a selection doesn't). The
//! theme is chosen as a user would, by `[theme] light = "builtin/kohiki"`.

use fe_buffer::ResolvedSelection;
use gpui::VisualTestAppContext;
use kiln_platform::screenshots::Result;

use crate::scenes::{MAIN_RS, SCENE_SIZE, capture_with, goldens, use_settings, write_project};

/// The Start page is off: its recent folders list the scene's temporary
/// directory.
const SETTINGS: &str = "[theme]\nmode = \"light\"\nlight = \"builtin/kohiki\"\n\n\
                        [workbench]\nstart_page = false\n";

/// Selected, in `MAIN_RS`.
const SELECTED: &str = "HashMap<String, usize>";

/// The caret's place, in `MAIN_RS`: the start of its row.
const CARET: &str = "    println!";

/// Renders the scene and compares it with its golden, or rewrites the
/// golden. Returns whether it matched.
pub(crate) fn check(cx: &mut VisualTestAppContext) -> Result<bool> {
    let parent = tempfile::tempdir()?;
    let root = write_project(parent.path())?;
    let palette = use_settings(cx, parent.path(), "kohiki", SETTINGS)?;
    let start = MAIN_RS.find(SELECTED).ok_or("the selected text")?;
    let caret = MAIN_RS.find(CARET).ok_or("the caret's row")? + 4;
    let image = capture_with(
        cx,
        &root,
        SCENE_SIZE,
        true,
        &palette,
        move |workbench, _, cx| {
            let editor = workbench.active_editor(cx).expect("main.rs").clone();
            editor.update(cx, |editor, cx| {
                editor.model_mut().set_selections([
                    ResolvedSelection {
                        range: start..start + SELECTED.len(),
                        reversed: false,
                    },
                    ResolvedSelection {
                        range: caret..caret,
                        reversed: false,
                    },
                ]);
                cx.notify();
            });
        },
    )?;
    goldens().check("kohiki_workbench", &image)
}
