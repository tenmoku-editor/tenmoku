//! The bookmark keys, as VS Code's Bookmarks extension binds them: Toggle,
//! Previous and Next on alt-cmd-k, -j and -l on macOS and ctrl-alt-k, -j
//! and -l elsewhere, in an editor with vim off or in its normal or insert
//! mode. alt-cmd-l stays Find in Selection in the find bar.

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

/// The workbench with an editor focused, in vim `mode` if any.
fn editor(vim: Option<&str>) -> ContextStack {
    let mut editor = ContextFrame::new("editor");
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
fn bookmark_keys() {
    for os in Os::ALL {
        let keymap = keymap(os);
        let modifiers = match os {
            Os::MacOs => "alt-cmd",
            _ => "ctrl-alt",
        };
        for vim in [None, Some("normal"), Some("insert")] {
            for (key, command) in [
                ("k", "bookmarks.toggle"),
                ("j", "bookmarks.previous"),
                ("l", "bookmarks.next"),
            ] {
                let ran = run(&keymap, os, &format!("{modifiers}-{key}"), &editor(vim));
                assert_eq!(ran.as_deref(), Some(command), "{os:?} {vim:?} {key}");
            }
        }
    }
    // The find bar keeps alt-cmd-l.
    let keymap = keymap(Os::MacOs);
    let find_bar: ContextStack = [
        ContextFrame::new("workbench"),
        ContextFrame::new("find_bar"),
    ]
    .into_iter()
    .collect();
    let ran = run(&keymap, Os::MacOs, "alt-cmd-l", &find_bar);
    assert_eq!(ran.as_deref(), Some("find.toggle_in_selection"));
}
