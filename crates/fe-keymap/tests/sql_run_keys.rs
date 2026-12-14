//! Database: Run Statement's key: secondary-enter in a SQL editor, with vim
//! off or in its normal or insert mode, and the editor's own command in any
//! other editor.

use std::path::Path;

use fe_command::{ContextFrame, ContextStack};
use fe_keymap::{
    DEFAULT, DEFAULT_KEYMAP_PATH, KeyOutcome, KeySequence, Keymap, KeymapLayer, Matcher,
};
use kiln_core::Os;

fn keymap(os: Os) -> Keymap {
    let (layer, diagnostics) =
        KeymapLayer::parse_for(Path::new(DEFAULT_KEYMAP_PATH), DEFAULT, None, os);
    assert_eq!(diagnostics, [], "{os:?}");
    Keymap::from_layers(vec![layer.unwrap()])
}

/// The workbench with an editor focused, a SQL one if `sql`, in vim
/// `mode` if any.
fn editor(sql: bool, vim: Option<&str>) -> ContextStack {
    let mut editor = ContextFrame::new("editor");
    if sql {
        editor = editor.flag("sql");
    }
    if let Some(mode) = vim {
        editor = editor.flag("vim.enabled").set("vim.mode", mode);
    }
    [ContextFrame::new("workbench"), editor]
        .into_iter()
        .collect()
}

/// What pressing `keys` runs in `stack`.
fn run(keymap: &Keymap, os: Os, keys: &str, stack: &ContextStack) -> Option<String> {
    let mut matcher = Matcher::new(keymap.clone());
    let mut outcome = KeyOutcome::Unmatched(Vec::new());
    for keystroke in KeySequence::parse_for(keys, os).unwrap().keystrokes() {
        outcome = matcher.push(*keystroke, stack);
    }
    if outcome == KeyOutcome::Pending {
        outcome = matcher.flush();
    }
    match outcome {
        KeyOutcome::Dispatch(invocation) => Some(invocation.command.as_str().to_owned()),
        _ => None,
    }
}

#[test]
fn secondary_enter_runs_sql_in_a_sql_editor_only() {
    for os in Os::ALL {
        let keymap = keymap(os);
        for vim in [None, Some("normal"), Some("insert")] {
            let ran = run(&keymap, os, "secondary-enter", &editor(true, vim));
            assert_eq!(ran.as_deref(), Some("sql.run"), "{os:?} {vim:?}");
        }
        // Elsewhere the editor's own: Insert Line Below.
        let ran = run(&keymap, os, "secondary-enter", &editor(false, None));
        assert_eq!(
            ran.as_deref(),
            Some("editor.insert_line_below"),
            "{os:?} not sql"
        );
    }
}
