//! The shipped tables without the AI features: no key or menu item leads to
//! an AI command, and nothing else changes.

use std::path::Path;

use fe_command::{ContextFrame, ContextStack};
use fe_keymap::ai::{is_ai_command, without_ai_bindings, without_ai_items};
use fe_keymap::{
    DEFAULT, DEFAULT_KEYMAP_PATH, KeyOutcome, Keymap, KeymapLayer, Keystroke, MENUS, Matcher,
};
use kiln_core::Os;

fn keymap(source: &str, os: Os) -> Keymap {
    let (layer, diagnostics) =
        KeymapLayer::parse_for(Path::new(DEFAULT_KEYMAP_PATH), source, None, os);
    assert_eq!(diagnostics, [], "{os:?}: no conflict or other problem");
    Keymap::from_layers(vec![layer.unwrap()])
}

fn stack(frames: &[&str]) -> ContextStack {
    frames.iter().map(|name| ContextFrame::new(*name)).collect()
}

fn run(keymap: &Keymap, keys: &str, stack: &ContextStack) -> Option<String> {
    let mut matcher = Matcher::new(keymap.clone());
    match matcher.push(Keystroke::parse(keys).unwrap(), stack) {
        KeyOutcome::Dispatch(invocation) => Some(invocation.command.as_str().to_owned()),
        _ => None,
    }
}

/// The `command` of each entry of the array of tables at `path`.
fn commands(source: &str, path: &[&str]) -> Vec<String> {
    fn collect(value: &toml::Value, path: &[&str], out: &mut Vec<String>) {
        match path.split_first() {
            None => {
                if let Some(command) = value.get("command").and_then(toml::Value::as_str) {
                    out.push(command.to_owned());
                }
            }
            Some((first, rest)) => match value.get(first) {
                Some(toml::Value::Array(entries)) => {
                    entries.iter().for_each(|entry| collect(entry, rest, out));
                }
                Some(other) => collect(other, rest, out),
                None => {}
            },
        }
    }
    // Entries may nest a level (`menus.items`): the last name is read per entry.
    let value: toml::Value = toml::from_str(source).unwrap();
    let mut out = Vec::new();
    match path {
        [one] => {
            if let Some(toml::Value::Array(entries)) = value.get(one) {
                entries
                    .iter()
                    .for_each(|entry| collect(entry, &[], &mut out));
            }
        }
        _ => collect(&value, path, &mut out),
    }
    out
}

#[test]
fn without_ai_bindings_drops_the_chat_and_inline_edit_keys() {
    let source = without_ai_bindings(DEFAULT);
    let full_commands = commands(DEFAULT, &["bindings"]);
    assert!(full_commands.iter().any(|c| c == "chat.open"));
    assert!(
        !commands(&source, &["bindings"])
            .iter()
            .any(|c| is_ai_command(c))
    );

    let workbench = stack(&["workbench"]);
    let editor = stack(&["workbench", "editor"]);
    for (os, open, inline) in [
        (Os::MacOs, "ctrl-cmd-i", "cmd-i"),
        (Os::Linux, "ctrl-alt-i", "ctrl-i"),
    ] {
        let full = keymap(DEFAULT, os);
        assert_eq!(run(&full, open, &workbench).as_deref(), Some("chat.open"));
        assert_eq!(
            run(&full, inline, &editor).as_deref(),
            Some("ai.inline_edit"),
            "{os:?}"
        );
        let off = keymap(&source, os);
        assert_eq!(run(&off, open, &workbench), None, "{os:?}");
        assert_eq!(run(&off, inline, &editor), None, "{os:?}");
    }
}

#[test]
fn without_ai_bindings_keeps_every_other_binding() {
    let expected: Vec<String> = commands(DEFAULT, &["bindings"])
        .into_iter()
        .filter(|c| !is_ai_command(c))
        .collect();
    assert_eq!(
        commands(&without_ai_bindings(DEFAULT), &["bindings"]),
        expected
    );
    // The platform-resolved keys of what is left are the full table's.
    for os in [Os::MacOs, Os::Linux] {
        let full = keymap(DEFAULT, os);
        let off = keymap(&without_ai_bindings(DEFAULT), os);
        let kept: Vec<_> = full
            .bindings()
            .iter()
            .filter(|b| !is_ai_command(b.command.as_str()))
            .collect();
        assert_eq!(kept.len(), off.bindings().len(), "{os:?}");
        for (a, b) in kept.iter().zip(off.bindings()) {
            assert_eq!(
                (&a.keys, &a.command, &a.context),
                (&b.keys, &b.command, &b.context)
            );
        }
    }
}

#[test]
fn without_ai_items_drops_chat_and_set_up_ai_chat() {
    let full = commands(MENUS, &["menus", "items"]);
    assert!(full.iter().any(|c| c == "chat.open"));
    assert!(full.iter().any(|c| c == "chat.setup"));
    let expected: Vec<String> = full.into_iter().filter(|c| !is_ai_command(c)).collect();
    let off = without_ai_items(MENUS);
    assert_eq!(commands(&off, &["menus", "items"]), expected);
    // Every menu stays, and the file still loads.
    let (bar, diagnostics) = kiln_core::MenuBar::parse_in(
        Path::new(fe_keymap::menu::DEFAULT_MENUS_PATH),
        &off,
        None,
        Os::Linux,
        &fe_keymap::MENU_SHORTCUT_CONTEXT,
    );
    assert_eq!(diagnostics, []);
    assert!(bar.is_some());
}
