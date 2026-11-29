//! Update Project, Fetch, Push and New Branch have a default key on every
//! platform, each in the `secondary-k g` family, and none of them shares a
//! key or a prefix with another binding.

use std::path::Path;

use fe_command::{ContextFrame, ContextStack};
use fe_keymap::{
    DEFAULT, DEFAULT_KEYMAP_PATH, KeyOutcome, KeySequence, Keymap, KeymapLayer, Matcher,
};
use kiln_core::Os;

type Key = (&'static str, &'static str, &'static str);

const KEYS: [Key; 4] = [
    ("git.update_project", "cmd-k g u", "ctrl-k g u"),
    ("git.fetch", "cmd-k g f", "ctrl-k g f"),
    ("git.push", "cmd-k g p", "ctrl-k g p"),
    ("git.create_branch", "cmd-k g b", "ctrl-k g b"),
];

fn keymap(os: Os) -> Keymap {
    let (layer, diagnostics) =
        KeymapLayer::parse_for(Path::new(DEFAULT_KEYMAP_PATH), DEFAULT, None, os);
    assert_eq!(diagnostics, [], "{os:?}");
    Keymap::from_layers(vec![layer.unwrap()])
}

fn run(keymap: &Keymap, os: Os, keys: &str, stack: &ContextStack) -> Option<String> {
    let mut matcher = Matcher::new(keymap.clone());
    let mut outcome = KeyOutcome::Unmatched(Vec::new());
    for keystroke in KeySequence::parse_for(keys, os).unwrap().keystrokes() {
        outcome = matcher.push(*keystroke, stack);
    }
    match outcome {
        KeyOutcome::Dispatch(invocation) => Some(invocation.command.as_str().to_owned()),
        _ => None,
    }
}

type Pick = fn(&Key) -> &'static str;

fn platforms() -> [(Os, Pick); 2] {
    [(Os::MacOs, |k| k.1), (Os::Linux, |k| k.2)]
}

#[test]
fn each_key_runs_its_command_in_the_workbench_and_an_editor() {
    let stacks = [
        ContextStack::new().with(ContextFrame::new("workbench")),
        ContextStack::new()
            .with(ContextFrame::new("workbench"))
            .with(ContextFrame::new("editor")),
    ];
    for (os, pick) in platforms() {
        let map = keymap(os);
        for key in &KEYS {
            for stack in &stacks {
                assert_eq!(
                    run(&map, os, pick(key), stack).as_deref(),
                    Some(key.0),
                    "{os:?} {}",
                    pick(key)
                );
            }
        }
    }
}

#[test]
fn no_other_binding_shares_a_key_or_a_prefix_with_them() {
    for (os, pick) in platforms() {
        let map = keymap(os);
        for key in &KEYS {
            let ours = KeySequence::parse_for(pick(key), os).unwrap();
            let ours = ours.keystrokes();
            let same: Vec<_> = map
                .bindings()
                .iter()
                .filter(|binding| {
                    let theirs = binding.keys.keystrokes();
                    theirs.starts_with(ours)
                        // A single `ctrl-k` (vim panels' focus up) is the
                        // leader every `ctrl-k` chord shares.
                        || (theirs.len() > 1 && ours.starts_with(theirs))
                })
                .map(|binding| binding.command.as_str())
                .collect();
            assert_eq!(same, [key.0], "{os:?} {}", pick(key));
        }
        // The family's own prefix is `g` after the chord leader only.
        let prefix = KeySequence::parse_for(pick(&KEYS[0]).trim_end_matches(" u"), os).unwrap();
        let in_family = map
            .bindings()
            .iter()
            .filter(|binding| binding.keys.keystrokes().starts_with(prefix.keystrokes()))
            .count();
        assert_eq!(in_family, KEYS.len(), "{os:?}");
    }
}
