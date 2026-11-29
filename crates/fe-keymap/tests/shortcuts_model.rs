//! The Keyboard Shortcuts editor's model: a row per command with its
//! bindings, searched by command or keys, with clashing bindings marked.

use std::path::Path;

use fe_keymap::{
    CommandInfo, DEFAULT_KEYMAP_PATH, DEFAULT_LINUX, DEFAULT_MACOS, KeySequence, Keymap,
    KeymapLayer, ShortcutIssue, ShortcutRow, ShortcutSource, ShortcutsModel,
};
use kiln_core::Os;

fn layer(name: &str, source: &str) -> KeymapLayer {
    let (layer, diagnostics) = KeymapLayer::parse_for(Path::new(name), source, None, Os::Linux);
    assert_eq!(diagnostics, [], "{name}");
    layer.unwrap()
}

fn command(id: &str, title: &str) -> CommandInfo {
    CommandInfo {
        id: id.into(),
        title: title.into(),
        context: None,
    }
}

fn build(layers: &[(&str, &str)], commands: &[CommandInfo]) -> ShortcutsModel {
    let layers: Vec<KeymapLayer> = layers
        .iter()
        .map(|(name, source)| layer(name, source))
        .collect();
    ShortcutsModel::from_layers(&layers, commands, Os::Linux)
}

fn row<'a>(rows: &'a [ShortcutRow], id: &str) -> &'a ShortcutRow {
    rows.iter()
        .find(|row| row.command == id)
        .unwrap_or_else(|| panic!("no row for {id}"))
}

/// Each row's command with its bindings' keys.
fn summary(rows: &[ShortcutRow]) -> Vec<String> {
    rows.iter()
        .map(|row| {
            let keys: Vec<String> = row
                .bindings
                .iter()
                .map(|binding| binding.keys.to_string())
                .collect();
            format!("{}: {}", row.command, keys.join(", "))
        })
        .collect()
}

fn keys(text: &str) -> KeySequence {
    KeySequence::parse_for(text, Os::Linux).unwrap()
}

const EDITING: &str = r#"
[[bindings]]
keys = "ctrl-s"
command = "workspace.save"

[[bindings]]
keys = "ctrl-k s"
command = "workspace.save"
context = "editor"

[[bindings]]
keys = "ctrl-k ctrl-0"
command = "editor.fold_all"
context = "editor && !vim"

[[bindings]]
keys = "alt-left"
command = "editor.move"
context = "editor"
args = { motion = "word_left" }
"#;

fn editing_commands() -> Vec<CommandInfo> {
    vec![
        command("workspace.save", "Save"),
        command("editor.fold_all", "Fold All"),
        command("editor.move", "Move Cursor"),
        command("workspace.close", "Close Window"),
        command("editor.unfold_all", "Unfold All"),
    ]
}

#[test]
fn row_per_command_with_all_bindings() {
    let model = build(&[("defaults.toml", EDITING)], &editing_commands());
    // In title order, one row each; save's two key sequences in its one row.
    assert_eq!(
        summary(model.rows()),
        [
            "workspace.close: ",
            "editor.fold_all: ctrl-k ctrl-0",
            "editor.move: alt-left",
            "workspace.save: ctrl-s, ctrl-k s",
            "editor.unfold_all: ",
        ]
    );
    let save = row(model.rows(), "workspace.save");
    assert_eq!(save.title, "Save");
    assert!(save.known);
    let labels: Vec<&str> = save.bindings.iter().map(|b| b.label.as_str()).collect();
    assert_eq!(labels, ["Ctrl+S", "Ctrl+K S"]);
    let whens: Vec<Option<&str>> = save.bindings.iter().map(|b| b.when.as_deref()).collect();
    assert_eq!(whens, [None, Some("editor")]);
    let fold = row(model.rows(), "editor.fold_all");
    assert_eq!(fold.bindings[0].when.as_deref(), Some("editor && !vim"));
    assert_eq!(fold.bindings[0].location.line, 11);

    // Labels are the platform's.
    let mac = ShortcutsModel::new(
        &Keymap::from_layers([layer("defaults.toml", EDITING)]),
        &editing_commands(),
        Os::MacOs,
    );
    let fold = row(mac.rows(), "editor.fold_all");
    assert_eq!(fold.bindings[0].label, "⌃K ⌃0");
}

#[test]
fn unbound_commands_listed() {
    let model = build(&[("defaults.toml", EDITING)], &editing_commands());
    for id in ["workspace.close", "editor.unfold_all"] {
        let row = row(model.rows(), id);
        assert!(row.bindings.is_empty(), "{id}");
        assert!(row.known);
    }
    // A command bound but not passed in still gets a row, titled with its ID.
    let model = build(&[("defaults.toml", EDITING)], &[]);
    assert_eq!(model.rows().len(), 3);
    let fold = row(model.rows(), "editor.fold_all");
    assert_eq!(fold.title, "editor.fold_all");
    assert!(!fold.known);
    // A command's own context is carried over.
    let commands = [CommandInfo {
        context: Some("terminal".into()),
        ..command("terminal.clear", "Clear Terminal")
    }];
    let model = build(&[], &commands);
    assert_eq!(model.rows()[0].context.as_deref(), Some("terminal"));
}

const USER: &str = r#"
[[bindings]]
keys = "ctrl-w"
command = "workspace.close"

[[bindings]]
keys = "ctrl-k ctrl-j"
command = "editor.unfold_all"
"#;

#[test]
fn source_default_vs_user() {
    let user = Path::new("keymap.toml");
    let model = build(
        &[("defaults.toml", EDITING), ("keymap.toml", USER)],
        &editing_commands(),
    )
    .with_user_keymap(Some(user));
    let save = row(model.rows(), "workspace.save");
    assert!(
        save.bindings
            .iter()
            .all(|b| b.source == ShortcutSource::Default)
    );
    let close = row(model.rows(), "workspace.close");
    assert_eq!(close.bindings[0].source, ShortcutSource::User);
    assert_eq!(close.bindings[0].location.file, user);

    // A layer after the first that is NOT the user's file - contributed keys, an extension's,
    // an app layer - is not the user's doing, so it reads Default (T2220). The old rule read
    // every layer after 0 as the user's.
    let model = build(
        &[
            ("defaults.toml", EDITING),
            ("contributed.toml", USER),
            ("keymap.toml", ""),
        ],
        &editing_commands(),
    )
    .with_user_keymap(Some(user));
    let close = row(model.rows(), "workspace.close");
    assert_eq!(
        close.bindings[0].location.file,
        Path::new("contributed.toml")
    );
    assert_eq!(close.bindings[0].source, ShortcutSource::Default);

    // Told nothing about the user's file, nothing is the user's.
    let model = build(
        &[("defaults.toml", EDITING), ("contributed.toml", USER)],
        &editing_commands(),
    )
    .with_user_keymap(None);
    let close = row(model.rows(), "workspace.close");
    assert_eq!(close.bindings[0].source, ShortcutSource::Default);
}

/// A plugin's layer stays the plugin's, wherever it sits and whoever the user is (T2107 + T2220).
#[test]
fn source_of_a_host_layer_stays_the_plugins() {
    let plugin = KeymapLayer::host_path("acme.tool");
    let layers = vec![
        layer("defaults.toml", EDITING),
        {
            let (layer, diagnostics) = KeymapLayer::parse_for(&plugin, USER, None, Os::Linux);
            assert_eq!(diagnostics, []);
            layer.unwrap()
        },
        layer("keymap.toml", ""),
    ];
    let model = ShortcutsModel::from_layers(&layers, &editing_commands(), Os::Linux)
        .with_user_keymap(Some(Path::new("keymap.toml")));
    let close = row(model.rows(), "workspace.close");
    assert_eq!(close.bindings[0].source, ShortcutSource::Plugin);
}

#[test]
fn args_are_shown() {
    let model = build(&[("defaults.toml", EDITING)], &editing_commands());
    let moves = row(model.rows(), "editor.move");
    assert_eq!(
        moves.bindings[0].args.as_deref(),
        Some(r#"{"motion":"word_left"}"#)
    );
    let save = row(model.rows(), "workspace.save");
    assert_eq!(save.bindings[0].args, None);
}

fn search(model: &ShortcutsModel, query: &str, exact: bool) -> Vec<String> {
    summary(&model.search(query, exact))
}

#[test]
fn search_by_title() {
    let model = build(&[("defaults.toml", EDITING)], &editing_commands());
    assert_eq!(
        search(&model, "fold", false),
        ["editor.fold_all: ctrl-k ctrl-0", "editor.unfold_all: "]
    );
    // Ignoring case, every word.
    assert_eq!(search(&model, "UNFOLD all", false), ["editor.unfold_all: "]);
    assert_eq!(search(&model, "fold window", false), Vec::<String>::new());
    // The when-text matches, and keeps only that binding.
    assert_eq!(
        search(&model, "save editor", false),
        ["workspace.save: ctrl-k s"]
    );
    assert_eq!(
        search(&model, "!vim", false),
        ["editor.fold_all: ctrl-k ctrl-0"]
    );
    // An empty query lists everything.
    assert_eq!(search(&model, "  ", false), summary(model.rows()));
}

#[test]
fn search_by_id() {
    let model = build(&[("defaults.toml", EDITING)], &editing_commands());
    assert_eq!(
        search(&model, "workspace.", false),
        ["workspace.close: ", "workspace.save: ctrl-s, ctrl-k s"]
    );
    // `@command:` is that command alone.
    assert_eq!(
        search(&model, "@command:editor.fold_all", false),
        ["editor.fold_all: ctrl-k ctrl-0"]
    );
    assert_eq!(
        search(&model, "@command:editor.fold", false),
        Vec::<String>::new()
    );
}

#[test]
fn search_by_keystroke_prefix_and_exact() {
    let model = build(&[("defaults.toml", EDITING)], &editing_commands());
    let both = ["editor.fold_all: ctrl-k ctrl-0", "workspace.save: ctrl-k s"];
    // Keys typed plainly match bindings starting with them.
    assert_eq!(search(&model, "ctrl-k", false), both);
    assert_eq!(search(&model, "@keybinding:ctrl-k", false), both);
    // As the labels print them.
    assert_eq!(search(&model, "Ctrl+K", false), both);
    assert_eq!(search(&model, "ctrl+k ctrl+0", false), [both[0]]);
    // Exact: only bindings equal to them.
    assert_eq!(
        search(&model, "@keybinding:ctrl-k", true),
        Vec::<String>::new()
    );
    assert_eq!(
        search(&model, "@keybinding:ctrl-k s", true),
        ["workspace.save: ctrl-k s"]
    );
    // Quoted keys are exact.
    assert_eq!(
        search(&model, "\"ctrl-s\"", false),
        ["workspace.save: ctrl-s"]
    );
    assert_eq!(search(&model, "\"ctrl-k\"", false), Vec::<String>::new());
    // Explicit keys match only by keys: no binding starts with `s`, though
    // `Save` has one.
    assert_eq!(search(&model, "@keybinding:s", false), Vec::<String>::new());
    // Plain words that parse as keys match by title too.
    assert_eq!(search(&model, "alt-left", false), ["editor.move: alt-left"]);
    // Typed keys are exact too when asked, written either way.
    assert_eq!(search(&model, "ctrl-k", true), Vec::<String>::new());
    assert_eq!(search(&model, "Ctrl+K", true), Vec::<String>::new());
    assert_eq!(search(&model, "ctrl-s", true), ["workspace.save: ctrl-s"]);
    assert_eq!(search(&model, "Ctrl+S", true), ["workspace.save: ctrl-s"]);
    assert_eq!(
        search(&model, "ctrl-k s", true),
        ["workspace.save: ctrl-k s"]
    );
    assert_eq!(
        search(&model, "Ctrl+K S", true),
        ["workspace.save: ctrl-k s"]
    );
}

#[test]
fn search_by_displayed_key_label() {
    let source = r#"
[[bindings]]
keys = "escape"
command = "editor.cancel"

[[bindings]]
keys = "ctrl-escape"
command = "editor.dismiss"

[[bindings]]
keys = "cmd-k"
command = "terminal.clear"
"#;
    let commands = [
        command("editor.cancel", "Cancel"),
        command("editor.dismiss", "Dismiss"),
        command("terminal.clear", "Clear"),
    ];
    let model = build(&[("defaults.toml", source)], &commands);
    let labels: Vec<&str> = model
        .rows()
        .iter()
        .map(|row| row.bindings[0].label.as_str())
        .collect();
    assert_eq!(labels, ["Esc", "Super+K", "Ctrl+Esc"]);
    // Each searched by the label it shows.
    assert_eq!(search(&model, "Esc", false), ["editor.cancel: escape"]);
    assert_eq!(search(&model, "esc", true), ["editor.cancel: escape"]);
    assert_eq!(
        search(&model, "@keybinding:Esc", false),
        ["editor.cancel: escape"]
    );
    assert_eq!(search(&model, "\"Esc\"", false), ["editor.cancel: escape"]);
    assert_eq!(
        search(&model, "Ctrl+Esc", false),
        ["editor.dismiss: ctrl-escape"]
    );
    assert_eq!(
        search(&model, "ctrl-esc", false),
        ["editor.dismiss: ctrl-escape"]
    );
    assert_eq!(search(&model, "Super+K", false), ["terminal.clear: cmd-k"]);
}

#[test]
fn search_by_source() {
    let model = build(
        &[("defaults.toml", EDITING), ("keymap.toml", USER)],
        &editing_commands(),
    );
    assert_eq!(
        search(&model, "@source:user", false),
        [
            "workspace.close: ctrl-w",
            "editor.unfold_all: ctrl-k ctrl-j"
        ]
    );
    assert_eq!(
        search(&model, "@source:default save", false),
        ["workspace.save: ctrl-s, ctrl-k s"]
    );
    // Unbound commands have no source.
    let model = build(&[("defaults.toml", EDITING)], &editing_commands());
    assert_eq!(search(&model, "@source:user", false), Vec::<String>::new());
    assert_eq!(
        search(&model, "@source:default", false),
        [
            "editor.fold_all: ctrl-k ctrl-0",
            "editor.move: alt-left",
            "workspace.save: ctrl-s, ctrl-k s",
        ]
    );
    // With keys, before or after them.
    let both = ["editor.fold_all: ctrl-k ctrl-0", "workspace.save: ctrl-k s"];
    assert_eq!(
        search(&model, "@source:default @keybinding:ctrl-k", false),
        both
    );
    assert_eq!(
        search(&model, "@keybinding:ctrl-k @source:default", false),
        both
    );
    assert_eq!(
        search(&model, "\"ctrl-k s\" @source:default", false),
        [both[1]]
    );
    assert_eq!(
        search(&model, "@keybinding:ctrl-k @source:user", false),
        Vec::<String>::new()
    );
    // So with `@command:`.
    assert_eq!(
        search(&model, "@keybinding:ctrl-k @command:workspace.save", false),
        [both[1]]
    );
    assert_eq!(
        search(&model, "@command:workspace.save @keybinding:ctrl-k", false),
        [both[1]]
    );
}

#[test]
fn unparsable_keystroke_falls_back_to_text() {
    let model = build(&[("defaults.toml", EDITING)], &editing_commands());
    // Not keys: matched as words.
    assert_eq!(
        search(&model, "@keybinding:unfold", false),
        ["editor.unfold_all: "]
    );
    assert_eq!(
        search(&model, "\"close window\"", false),
        ["workspace.close: "]
    );
    assert_eq!(search(&model, "\"ctrl-nope\"", false), Vec::<String>::new());
}

/// Each marked binding as `command keys: issue`.
fn conflicts(model: &ShortcutsModel) -> Vec<String> {
    model
        .conflicts()
        .into_iter()
        .map(|(row, binding, issue)| format!("{} {}: {issue:?}", row.command, binding.keys))
        .collect()
}

#[test]
fn identical_keys_same_context_conflict() {
    let source = r#"
[[bindings]]
keys = "ctrl-d"
command = "editor.delete_line"

[[bindings]]
keys = "ctrl-d"
command = "editor.duplicate"
context = "editor"
"#;
    // Both hold in `[editor]`, where the deeper context wins.
    let model = build(&[("defaults.toml", source)], &[]);
    assert_eq!(
        conflicts(&model),
        [
            r#"editor.delete_line ctrl-d: Conflict { command: "editor.duplicate", wins: false }"#,
            r#"editor.duplicate ctrl-d: Conflict { command: "editor.delete_line", wins: true }"#,
        ]
    );
    // The same keys and context: the later replaces the earlier everywhere.
    let user = r#"
[[bindings]]
keys = "ctrl-d"
command = "editor.select_next"
context = "editor"
"#;
    let model = build(&[("defaults.toml", source), ("keymap.toml", user)], &[]);
    let duplicate = row(model.rows(), "editor.duplicate");
    assert_eq!(
        duplicate.bindings[0].issues,
        [ShortcutIssue::Hidden {
            by: Some("editor.select_next".into())
        }]
    );
    let next = row(model.rows(), "editor.select_next");
    assert!(next.bindings[0].issues.contains(&ShortcutIssue::Conflict {
        command: "editor.duplicate".into(),
        wins: true
    }));
    // Rebinding the same keys to the same command is no conflict.
    let same = r#"
[[bindings]]
keys = "ctrl-d"
command = "editor.duplicate"
context = "editor"
"#;
    let model = build(&[("defaults.toml", source), ("keymap.toml", same)], &[]);
    let duplicate = row(model.rows(), "editor.duplicate");
    assert_eq!(
        duplicate.bindings[0].issues,
        [ShortcutIssue::Hidden {
            by: Some("editor.duplicate".into())
        }]
    );
    assert!(
        !duplicate.bindings[1]
            .issues
            .iter()
            .any(|issue| matches!(issue, ShortcutIssue::Conflict { command, .. } if command == "editor.duplicate"))
    );
}

#[test]
fn different_contexts_do_not_conflict() {
    let source = r#"
[[bindings]]
keys = "ctrl-t"
command = "terminal.new"
context = "terminal"

[[bindings]]
keys = "ctrl-t"
command = "editor.transpose"
context = "editor"
"#;
    let model = build(&[("defaults.toml", source)], &[]);
    assert_eq!(conflicts(&model), Vec::<String>::new());
}

#[test]
fn unbind_hides_default() {
    let user = r#"
[[bindings]]
keys = "ctrl-k s"
context = "editor"
command = ""
"#;
    let model = build(
        &[("defaults.toml", EDITING), ("keymap.toml", user)],
        &editing_commands(),
    );
    let save = row(model.rows(), "workspace.save");
    // Still listed, in the order read, from the defaults, but hidden.
    assert_eq!(save.bindings.len(), 2);
    assert_eq!(save.bindings[1].keys, keys("ctrl-k s"));
    assert_eq!(save.bindings[1].source, ShortcutSource::Default);
    assert_eq!(
        save.bindings[1].issues,
        [ShortcutIssue::Hidden { by: None }]
    );
    assert_eq!(save.bindings[0].issues, []);
    assert_eq!(
        conflicts(&model),
        ["workspace.save ctrl-k s: Hidden { by: None }"]
    );
    // An unbind only hides what's before it.
    let rebound = r#"
[[bindings]]
keys = "ctrl-k s"
context = "editor"
command = ""

[[bindings]]
keys = "ctrl-k s"
context = "editor"
command = "workspace.save_all"
"#;
    let model = build(
        &[("defaults.toml", EDITING), ("keymap.toml", rebound)],
        &editing_commands(),
    );
    assert_eq!(
        conflicts(&model),
        ["workspace.save ctrl-k s: Hidden { by: None }"]
    );
    // A keymap alone no longer has the removed binding.
    let keymap = Keymap::from_layers([layer("defaults.toml", EDITING), layer("keymap.toml", user)]);
    let model = ShortcutsModel::new(&keymap, &editing_commands(), Os::Linux);
    assert_eq!(
        summary(&model.search("@command:workspace.save", false)),
        ["workspace.save: ctrl-s"]
    );
}

#[test]
fn prefix_shadowing() {
    let source = r#"
[[bindings]]
keys = "ctrl-k"
command = "editor.cut_to_end"
context = "editor"

[[bindings]]
keys = "ctrl-k ctrl-0"
command = "editor.fold_all"
context = "editor"
"#;
    let model = build(&[("defaults.toml", source)], &[]);
    let cut = row(model.rows(), "editor.cut_to_end");
    assert_eq!(
        cut.bindings[0].issues,
        [ShortcutIssue::Shadowed {
            by: "editor.fold_all".into(),
            keys: keys("ctrl-k ctrl-0"),
        }]
    );
    // Issues the host finds in more contexts replace the report's.
    let model = model.with_issues(&[]);
    assert_eq!(conflicts(&model), Vec::<String>::new());
}

#[test]
fn every_default_binding_is_listed() {
    for (source, os) in [(DEFAULT_LINUX, Os::Linux), (DEFAULT_MACOS, Os::MacOs)] {
        let (layer, diagnostics) =
            KeymapLayer::parse_for(Path::new(DEFAULT_KEYMAP_PATH), source, None, os);
        assert_eq!(diagnostics, [], "{os:?}");
        let layer = layer.unwrap();
        let keymap = Keymap::from_layers([&layer]);
        assert!(keymap.bindings().len() > 100, "{os:?}");
        let commands = [command("workspace.save", "Save")];
        for model in [
            ShortcutsModel::new(&keymap, &commands, os),
            ShortcutsModel::from_layers(std::slice::from_ref(&layer), &commands, os),
        ] {
            let listed: Vec<_> = model
                .rows()
                .iter()
                .flat_map(|row| {
                    row.bindings
                        .iter()
                        .map(move |binding| (row.command.clone(), binding))
                })
                .collect();
            assert_eq!(listed.len(), keymap.bindings().len(), "{os:?}");
            for binding in keymap.bindings() {
                let rows = listed
                    .iter()
                    .filter(|(command, listed)| {
                        command == binding.command.as_str()
                            && listed.keys == binding.keys
                            && listed.location == binding.location
                    })
                    .count();
                assert_eq!(rows, 1, "{os:?}: {} at {}", binding.keys, binding.location);
            }
            // One row per command, in title order.
            let ids: Vec<&str> = model
                .rows()
                .iter()
                .map(|row| row.command.as_str())
                .collect();
            let mut unique = ids.clone();
            unique.sort_unstable();
            unique.dedup();
            assert_eq!(unique.len(), ids.len(), "{os:?}");
            let titles: Vec<String> = model
                .rows()
                .iter()
                .map(|row| row.title.to_lowercase())
                .collect();
            assert!(titles.is_sorted(), "{os:?}");
        }
    }
}

/// The keyboard reach of A11Y-16a in the default keymap, on each platform:
/// a toast given focus by `toast.focus` moves between its buttons with Tab
/// and Shift-Tab and is dismissed by Escape, in its own context, where they
/// clash with nothing; the commands with no key of their own (section 7:
/// bound only where a sibling surface binds one) are rows to bind them
/// from, found by title.
#[test]
fn keyboard_reach_commands_are_rows_and_toast_keys_are_bound() {
    let reach = [
        command("toast.focus", "Toast: Focus"),
        command("toast.next_button", "Next Notification Button"),
        command("toast.previous_button", "Previous Notification Button"),
        command("toast.dismiss", "Dismiss Notification"),
        command("lsp.run_lens", "Code Lens: Run…"),
        command("editor.apply_inlay_hint", "Apply Inlay Hint"),
        command(
            "workbench.pick_breadcrumb_path",
            "Breadcrumbs: Pick from Folder",
        ),
        command(
            "workbench.pick_breadcrumb_symbol",
            "Breadcrumbs: Pick Symbol",
        ),
        command("pane.reorder_tab_left", "Reorder Tab Left"),
        command("pane.reorder_tab_right", "Reorder Tab Right"),
        command("view_stack.toggle_section", "Toggle Section"),
        command("view_stack.focus_next_section", "Focus Next Section"),
        command(
            "view_stack.focus_previous_section",
            "Focus Previous Section",
        ),
    ];
    for (source, os) in [(DEFAULT_LINUX, Os::Linux), (DEFAULT_MACOS, Os::MacOs)] {
        let (layer, diagnostics) =
            KeymapLayer::parse_for(Path::new(DEFAULT_KEYMAP_PATH), source, None, os);
        assert_eq!(diagnostics, [], "{os:?}");
        let model = ShortcutsModel::from_layers(&[layer.unwrap()], &reach, os);

        // The toast's keys, each in the toast's context alone.
        for (id, key) in [
            ("toast.next_button", "tab"),
            ("toast.previous_button", "shift-tab"),
            ("toast.dismiss", "escape"),
        ] {
            let bound = row(model.rows(), id);
            let keys: Vec<(String, Option<&str>)> = (bound.bindings.iter())
                .map(|binding| (binding.keys.to_string(), binding.when.as_deref()))
                .collect();
            assert_eq!(keys, [(key.to_owned(), Some("toast"))], "{os:?} {id}");
            assert!(
                !(bound.bindings[0].issues.iter())
                    .any(|issue| matches!(issue, ShortcutIssue::Conflict { .. })),
                "{os:?} {id}: {:?}",
                bound.bindings[0].issues
            );
            // Typed into the editor's search, the key finds it.
            let found = search(&model, &format!("@keybinding:{key}"), true);
            assert!(
                found
                    .iter()
                    .any(|line| line.starts_with(&format!("{id}: "))),
                "{os:?} {key}: {found:?}"
            );
        }

        // The rest have no key: rows to bind them from, found by title.
        for info in &reach[..] {
            let listed = row(model.rows(), &info.id);
            assert!(listed.known, "{os:?} {}", info.id);
            if !info.id.starts_with("toast.") || info.id == "toast.focus" {
                assert_eq!(listed.bindings.len(), 0, "{os:?} {}", info.id);
            }
            let found = search(&model, &info.title, false);
            assert!(
                found
                    .iter()
                    .any(|line| line.starts_with(&format!("{}: ", info.id))),
                "{os:?} {}: {found:?}",
                info.id
            );
        }
    }
}

/// The keyboard reach of A11Y-16b in the default keymap, on each platform:
/// a commit's change to all its files binds a diff view's next and
/// previous change keys, F7 and Shift-F7 (and Alt-F5, Shift-Alt-F5), in its
/// own context, where they clash with nothing; the panels' new commands
/// have no key of their own (section 7: bound only where a sibling surface
/// binds one), rows to bind them from, found by title.
#[test]
fn panel_reach_commands_are_rows_and_commit_diff_keys_are_bound() {
    let reach = [
        command("diff.next_change", "Next Change"),
        command("diff.previous_change", "Previous Change"),
        command("settings.add_list_item", "Settings: Add List Item"),
        command("settings.remove_list_item", "Settings: Remove List Item"),
        command("settings.reset_to_default", "Settings: Reset to Default"),
        command("settings.switch_scope", "Settings: Switch Scope"),
        command(
            "shortcuts.copy_command_id",
            "Keyboard Shortcuts: Copy Command ID",
        ),
        command(
            "shortcuts.reset_binding",
            "Keyboard Shortcuts: Reset Keybinding",
        ),
        command(
            "shortcuts.show_same_keybindings",
            "Keyboard Shortcuts: Show Same Keybindings",
        ),
        command("git_log.focus_filter", "Git: Focus Log Filter"),
        command("git_log.open_commit_link", "Git: Open Commit on Remote"),
        command("git_panel.stage_row", "Git: Stage Selected Row"),
        command("git_panel.unstage_row", "Git: Unstage Selected Row"),
        command("git_panel.discard_row", "Git: Discard Selected Row"),
        command("commit_diff.next_change", "Commit Diff: Next Change"),
        command(
            "commit_diff.previous_change",
            "Commit Diff: Previous Change",
        ),
        command("commit_diff.collapse_all", "Commit Diff: Collapse All"),
        command("commit_diff.expand_all", "Commit Diff: Expand All"),
        command("commit_diff.toggle_section", "Commit Diff: Toggle Section"),
        command(
            "commit_diff.expand_hidden",
            "Commit Diff: Show Hidden Lines",
        ),
        command("ai_changes.apply_preview", "AI Changes: Apply Preview"),
        command("ai_changes.cancel_preview", "AI Changes: Cancel Preview"),
        command("ai_changes.accept_file", "AI Changes: Accept Selected File"),
        command("ai_changes.reject_file", "AI Changes: Reject Selected File"),
        command("search.replace_in_file", "Replace in Selected File"),
        command("search.dismiss_file", "Dismiss Selected File"),
    ];
    for (source, os) in [(DEFAULT_LINUX, Os::Linux), (DEFAULT_MACOS, Os::MacOs)] {
        let (layer, diagnostics) =
            KeymapLayer::parse_for(Path::new(DEFAULT_KEYMAP_PATH), source, None, os);
        assert_eq!(diagnostics, [], "{os:?}");
        let model = ShortcutsModel::from_layers(&[layer.unwrap()], &reach, os);

        // Next and previous change: a diff view's keys, and the same in a
        // commit diff, which clash with nothing.
        for (id, keys) in [
            ("diff.next_change", ["f7", "alt-f5"]),
            ("diff.previous_change", ["shift-f7", "alt-shift-f5"]),
        ] {
            let bound = row(model.rows(), id);
            let in_commit_diff: Vec<_> = (bound.bindings.iter())
                .filter(|binding| binding.when.as_deref() == Some("CommitDiffView"))
                .collect();
            let found: Vec<String> = (in_commit_diff.iter())
                .map(|binding| binding.keys.to_string())
                .collect();
            assert_eq!(found, keys, "{os:?} {id}");
            for binding in in_commit_diff {
                assert!(
                    !(binding.issues.iter())
                        .any(|issue| matches!(issue, ShortcutIssue::Conflict { .. })),
                    "{os:?} {id}: {:?}",
                    binding.issues
                );
            }
            let found = search(&model, "@keybinding:f7", true);
            assert!(
                found
                    .iter()
                    .any(|line| line.starts_with("diff.next_change: ")),
                "{os:?}: {found:?}"
            );
        }

        // The rest have no key: rows to bind them from, found by title.
        for info in &reach[2..] {
            let listed = row(model.rows(), &info.id);
            assert!(listed.known, "{os:?} {}", info.id);
            assert_eq!(listed.bindings.len(), 0, "{os:?} {}", info.id);
            let found = search(&model, &info.title, false);
            assert!(
                found
                    .iter()
                    .any(|line| line.starts_with(&format!("{}: ", info.id))),
                "{os:?} {}: {found:?}",
                info.id
            );
        }
    }
}
