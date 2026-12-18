//! fastedit's command catalog, [`crate::command_catalog`], built from
//! kiln's recorded commands and the registries left: it knows every
//! command the default keymaps bind and the default menus name, on macOS
//! and on Linux, with no app; and the command palette, which lists the
//! typed commands itself and the rest from [`crate::command_list`], lists
//! what it always has.

use std::path::Path;

use fe_buffer::Buffer;
use fe_command::{CommandId, CommandMeta, ContextFrame, ContextStack, Value};
use fe_gpui::{EditorSettings, EditorTheme};
use fe_keymap::{DEFAULT_KEYMAP_PATH, ItemKind, KeymapLayer};
use gpui::{Entity, Focusable as _, TestAppContext, VisualTestContext};
use kiln_shell::{
    Picker,
    command_palette::{COMMAND_PALETTE, CommandPalette},
};

use crate::{Launch, Workbench};

/// The commands `keymap`, a default keymap as resolved for one platform,
/// binds, with their args.
fn bound(keymap: &str) -> Vec<(CommandId, Value)> {
    let (layer, diagnostics) = KeymapLayer::parse(Path::new(DEFAULT_KEYMAP_PATH), keymap, None);
    assert_eq!(diagnostics, []);
    (layer
        .expect("the default keymap parses")
        .entries
        .into_iter())
    .filter_map(|entry| Some((entry.command?, entry.args)))
    .collect()
}

/// The commands the default menus, as on one platform, name: their items'
/// and their alternatives'.
fn named(bar: Option<fe_keymap::MenuBar>) -> Vec<(CommandId, Value)> {
    let bar = bar.expect("the default menus parse");
    let mut named = Vec::new();
    for item in bar.menus.iter().flat_map(|menu| &menu.items) {
        if let ItemKind::Command(command) = &item.kind {
            named.push((command.command.clone(), command.args.clone()));
            for alternative in &command.alternatives {
                named.push((alternative.command.clone(), alternative.args.clone()));
            }
        }
    }
    named
}

/// The commands of `commands` that `crate::command_catalog()` doesn't
/// take, with why.
fn unchecked(commands: &[(CommandId, Value)]) -> Vec<String> {
    let catalog = crate::command_catalog();
    (commands.iter())
        .filter_map(|(id, args)| {
            let checked = catalog.check(id, args);
            checked
                .err()
                .map(|error| format!("{id} {args:?}: {error:?}"))
        })
        .collect()
}

#[test]
fn the_default_keymaps_commands_check_with_no_app() {
    for (os, keymap) in [
        ("macOS", fe_keymap::DEFAULT_MACOS),
        ("Linux", fe_keymap::DEFAULT_LINUX),
    ] {
        let commands = bound(keymap);
        assert!(commands.len() > 100, "{os}: {} bindings", commands.len());
        assert_eq!(unchecked(&commands), Vec::<String>::new(), "{os}");
    }
}

#[test]
fn the_default_menus_commands_check_with_no_app() {
    let (macos, macos_diagnostics) = fe_keymap::default_menus_macos(None);
    let (linux, linux_diagnostics) = fe_keymap::default_menus_linux(None);
    assert_eq!(macos_diagnostics, []);
    assert_eq!(linux_diagnostics, []);
    for (os, commands) in [("macOS", named(macos)), ("Linux", named(linux))] {
        assert!(commands.len() > 50, "{os}: {} items", commands.len());
        assert_eq!(unchecked(&commands), Vec::<String>::new(), "{os}");
    }
}

/// Checked against the catalog, the default keymaps and menus load whole,
/// on both platforms: none of their entries is dropped as unknown.
#[test]
fn the_default_keymaps_and_menus_load_whole_against_the_catalog() {
    let catalog = crate::command_catalog();
    for keymap in [fe_keymap::DEFAULT_MACOS, fe_keymap::DEFAULT_LINUX] {
        let path = Path::new(DEFAULT_KEYMAP_PATH);
        let (layer, diagnostics) = KeymapLayer::parse(path, keymap, Some(&*catalog));
        assert_eq!(diagnostics, []);
        let unchecked = KeymapLayer::parse(path, keymap, None).0.unwrap();
        assert_eq!(layer.unwrap().entries.len(), unchecked.entries.len());
    }
    let (_, diagnostics) = fe_keymap::default_menus_macos(Some(&*catalog));
    assert_eq!(diagnostics, []);
    let (_, diagnostics) = fe_keymap::default_menus_linux(Some(&*catalog));
    assert_eq!(diagnostics, []);
}

/// The registries left name one typed command of the workbench's,
/// `project_panel.reveal_active`, for the project panel to pass on; the
/// palette's list leaves it to the typed ones, so no family that moved to
/// `#[kiln::command]` is listed from a registry. Each registry's other
/// commands are in the list once, and the editor's once in each context.
#[test]
fn the_palette_list_holds_no_typed_command() {
    let typed = kiln::recorded_catalog("fe_workbench");
    let is_typed = |id: &CommandId| typed.check(id, &Value::Null).is_ok();
    let registries: Vec<CommandMeta> = (crate::search_panel::registry().commands())
        .chain(crate::commit_box_registry().commands())
        .chain(crate::project_panel::registry().commands())
        .chain(crate::status_bar::registry().commands())
        .cloned()
        .collect();
    let named: Vec<&str> = (registries.iter())
        .filter(|meta| is_typed(&meta.id))
        .map(|meta| meta.id.as_str())
        .collect();
    assert_eq!(named, ["project_panel.reveal_active"]);
    let list = crate::command_list();
    let listed: Vec<&str> = (list.iter())
        .filter(|meta| is_typed(&meta.id))
        .map(|meta| meta.id.as_str())
        .collect();
    assert_eq!(listed, Vec::<&str>::new());
    for meta in registries.iter().filter(|meta| !is_typed(&meta.id)) {
        let times = list.iter().filter(|listed| listed.id == meta.id).count();
        assert_eq!(times, 1, "{}", meta.id);
    }
    for (ix, meta) in list.iter().enumerate() {
        let again = (list[ix + 1..].iter())
            .any(|later| later.id == meta.id && later.context == meta.context);
        assert!(!again, "{} is listed twice", meta.id);
    }
}

/// A workbench on a temporary folder with `a.txt` open and focused.
pub(crate) fn opened(
    cx: &mut TestAppContext,
) -> (tempfile::TempDir, Entity<Workbench>, &mut VisualTestContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.txt");
    cx.update(|cx| {
        fe_gpui::init(cx);
        crate::init(cx);
    });
    let launch = Launch {
        root: Some(dir.path().to_owned()),
        file: Some((path, Some(Buffer::new("alpha\n").into()))),
    };
    let (workbench, cx) = cx.add_window_view(move |window, cx| {
        let theme = EditorTheme::default_dark(cx);
        Workbench::new(launch, theme, EditorSettings::default(), window, cx)
    });
    cx.update(|window, cx| window.focus(&workbench.focus_handle(cx), cx));
    draw(cx);
    (dir, workbench, cx)
}

pub(crate) fn draw(cx: &mut VisualTestContext) {
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
}

/// The command IDs the palette lists, opened where focus is now, then
/// closed.
pub(crate) fn listed(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) -> Vec<String> {
    cx.simulate_keystrokes("cmd-shift-p");
    draw(cx);
    let picker: Entity<Picker<CommandPalette>> = workbench.read_with(cx, |workbench, cx| {
        let layer = workbench.shell().read(cx).modals().read(cx);
        assert_eq!(layer.modal(), Some(COMMAND_PALETTE));
        layer.modal_view().unwrap().clone().downcast().unwrap()
    });
    let mut ids: Vec<String> = picker.read_with(cx, |picker, _| {
        (picker.delegate.matches().iter())
            .map(|entry| entry.id.to_string())
            .collect()
    });
    cx.simulate_keystrokes("escape");
    draw(cx);
    ids.sort();
    ids
}

/// The palette, in a test window, still lists every command it listed at
/// the base, with the editor focused and with the project panel focused:
/// the typed commands kiln lists, and the registries' and the editor's,
/// from [`crate::command_list`].
#[gpui::test]
fn the_palette_lists_what_it_listed(cx: &mut TestAppContext) {
    let (_dir, workbench, cx) = opened(cx);
    let in_editor = listed(&workbench, cx);
    cx.simulate_keystrokes("cmd-shift-e");
    draw(cx);
    let panel = workbench.read_with(cx, |workbench, _| workbench.panel().clone());
    assert!(cx.update(|window, cx| panel.focus_handle(cx).is_focused(window)));
    let in_panel = listed(&workbench, cx);
    for (focused, listed, expected) in [
        (
            "the editor",
            &in_editor,
            [LISTED_ANYWHERE, LISTED_IN_THE_EDITOR],
        ),
        (
            "the project panel",
            &in_panel,
            [LISTED_ANYWHERE, LISTED_IN_THE_PROJECT_PANEL],
        ),
    ] {
        let missing: Vec<&str> = (expected.concat().into_iter())
            .filter(|id| !listed.iter().any(|listed| listed == id))
            .collect();
        assert_eq!(missing, Vec::<&str>::new(), "with {focused} focused");
    }
}

/// The IDs the palette listed at the base both with the editor focused and
/// with the project panel focused.
const LISTED_ANYWHERE: &[&str] = &[
    "agent.diff_lane_file",
    "agent.show_audit_log",
    "ai.changes_accept_all",
    "ai.changes_reject_all",
    "ai.changes_revert",
    "ai.show_changes",
    "app.check_for_updates",
    "app.hide",
    "app.hide_others",
    "app.quit",
    "app.set_up",
    "app.show_all",
    "app.show_whats_new",
    "bookmarks.add_named",
    "bookmarks.clear_all",
    "bookmarks.clear_file",
    "bookmarks.list",
    "bookmarks.next",
    "bookmarks.previous",
    "bookmarks.show",
    "bookmarks.toggle",
    "chat.review_latest_changes",
    "clipboard.clear_history",
    "clipboard.show_history",
    "database.add_sqlite",
    "database.copy_name",
    "database.open_table",
    "database.refresh",
    "database.remove",
    "database.rename",
    "database.show",
    "database.toggle_production",
    "database.toggle_read_only",
    "debug.continue",
    "debug.evaluate",
    "debug.frame_down",
    "debug.frame_up",
    "debug.hover",
    "debug.pause",
    "debug.remove_all_breakpoints",
    "debug.rerun_last",
    "debug.restart",
    "debug.run_to_cursor",
    "debug.show_console",
    "debug.show_log",
    "debug.show_panels",
    "debug.show_session",
    "debug.start",
    "debug.start_with_args",
    "debug.step_into",
    "debug.step_out",
    "debug.step_over",
    "debug.stop",
    "debug.test_at_cursor",
    "debug.toggle_breakpoint",
    "debug.toggle_breakpoint_enabled",
    "diagnostics.next",
    "diagnostics.previous",
    "diff.compare_file",
    "diff.compare_folders",
    "dock.focus_next_panel_group",
    "dock.grow",
    "dock.join_panel_groups",
    "dock.move_panel_to_next_group",
    "dock.move_panel_to_previous_group",
    "dock.move_sidebar_left",
    "dock.move_sidebar_right",
    "dock.move_tool_window_to_bottom_panel",
    "dock.move_tool_window_to_sidebar",
    "dock.show_project",
    "dock.shrink",
    "dock.split_panel_right",
    "dock.toggle",
    "find.show_replace",
    "git.accept_all_both",
    "git.accept_all_current",
    "git.accept_all_incoming",
    "git.accept_both",
    "git.accept_current",
    "git.accept_incoming",
    "git.blame_line",
    "git.commit",
    "git.commit_amend",
    "git.compare_conflict",
    "git.create_branch",
    "git.diff_head",
    "git.diff_index",
    "git.discard_file",
    "git.fetch",
    "git.file_history",
    "git.log",
    "git.log_all",
    "git.next_change",
    "git.next_conflict",
    "git.open_line_commit",
    "git.previous_change",
    "git.previous_conflict",
    "git.pull",
    "git.push",
    "git.push_force_with_lease",
    "git.refresh",
    "git.reset_buffer",
    "git.revert_hunk",
    "git.show_changes",
    "git.stage_file",
    "git.stage_hunk",
    "git.stash",
    "git.stash_apply",
    "git.stash_include_untracked",
    "git.stash_pop",
    "git.switch_branch",
    "git.toggle_blame_annotations",
    "git.toggle_line_blame",
    "git.unstage_file",
    "git.unstage_hunk",
    "github.clear_token",
    "github.set_token",
    "go_to_line.toggle",
    "help.open_documentation",
    "help.open_keyboard_shortcuts",
    "help.report_issue",
    "hierarchy.toggle_direction",
    "language.select",
    "lsp.restart",
    "lsp.show_log",
    "memory.show",
    "menu_bar.open",
    "nav.back",
    "nav.find_references",
    "nav.forward",
    "nav.goto_declaration",
    "nav.goto_definition",
    "nav.goto_implementation",
    "nav.goto_type_definition",
    "nav.show_call_hierarchy",
    "nav.show_type_hierarchy",
    "nav.workspace_symbols",
    "outline.show",
    "pane.close",
    "pane.equalize",
    "pane.focus_down",
    "pane.focus_group1",
    "pane.focus_group2",
    "pane.focus_group3",
    "pane.focus_group4",
    "pane.focus_left",
    "pane.focus_next",
    "pane.focus_previous",
    "pane.focus_right",
    "pane.focus_up",
    "pane.grow_height",
    "pane.grow_width",
    "pane.move_tab_down",
    "pane.move_tab_left",
    "pane.move_tab_right",
    "pane.move_tab_up",
    "pane.shrink_height",
    "pane.shrink_width",
    "pane.split_down",
    "pane.split_right",
    "pr.refresh",
    "pr.show_panel",
    "problems.show",
    "project_panel.reveal_active",
    "quick_open.toggle",
    "remote.open",
    "results.copy_rows_csv",
    "results.copy_rows_json",
    "results.copy_rows_tsv",
    "results.export",
    "search.ask_codebase",
    "search.replace_all",
    "search.show",
    "search.show_replace",
    "spell.toggle",
    "sql.cancel",
    "sql.clear_history",
    "sql.history",
    "tasks.rerun_last",
    "tasks.run",
    "tasks.run_build",
    "terminal.close",
    "terminal.find",
    "terminal.move_to_bottom",
    "terminal.move_to_left",
    "terminal.move_to_right",
    "terminal.new",
    "terminal.new_with_profile",
    "terminal.next",
    "terminal.previous",
    "terminal.rename",
    "terminal.toggle",
    "theme.select",
    "toast.dismiss_all",
    "view.toggle_breadcrumbs",
    "view.toggle_status_bar",
    "vim.key",
    "vim.toggle",
    "window.close",
    "window.minimize",
    "window.new",
    "window.toggle_fullscreen",
    "window.zoom",
    "workbench.change_encoding",
    "workbench.change_line_ending",
    "workbench.clear_plugin_data",
    "workbench.clear_recent",
    "workbench.close_all_editors",
    "workbench.close_folder",
    "workbench.close_group_editors",
    "workbench.close_other_tabs",
    "workbench.close_saved",
    "workbench.close_tab",
    "workbench.copy_active_file_path",
    "workbench.copy_active_file_relative_path",
    "workbench.copy_reference",
    "workbench.install_extension",
    "workbench.install_plugin_from_registry",
    "workbench.keep_editor",
    "workbench.last_editor_in_group",
    "workbench.link_extension_folder",
    "workbench.manage_trust",
    "workbench.new_file",
    "workbench.next_tab",
    "workbench.open_editor_at_index1",
    "workbench.open_editor_at_index2",
    "workbench.open_editor_at_index3",
    "workbench.open_editor_at_index4",
    "workbench.open_editor_at_index5",
    "workbench.open_editor_at_index6",
    "workbench.open_editor_at_index7",
    "workbench.open_editor_at_index8",
    "workbench.open_editor_at_index9",
    "workbench.open_file",
    "workbench.open_folder",
    "workbench.open_folder_in_new_window",
    "workbench.open_keyboard_shortcuts",
    "workbench.open_keyboard_shortcuts_json",
    "workbench.open_recent",
    "workbench.open_settings",
    "workbench.open_settings_ui",
    "workbench.previous_tab",
    "workbench.reopen_closed_editor",
    "workbench.reopen_with_encoding",
    "workbench.reveal_active_file_in_os",
    "workbench.revoke_plugin_grants",
    "workbench.save_all",
    "workbench.save_as",
    "workbench.save_without_formatting",
    "workbench.save_with_encoding",
    "workbench.show_config_problems",
    "workbench.show_extensions",
    "workbench.show_plugin_log",
    "workbench.toggle_zen_mode",
    "workbench.trust_folder",
    "workbench.uninstall_plugin",
    "workbench.untrust_folder",
];

/// The IDs it listed at the base only with the editor focused.
const LISTED_IN_THE_EDITOR: &[&str] = &[
    "editor.add_caret_at_next_occurrence",
    "editor.add_carets_at_all_occurrences",
    "editor.add_cursor_above",
    "editor.add_cursor_below",
    "editor.backspace",
    "editor.column_select_down",
    "editor.column_select_left",
    "editor.column_select_right",
    "editor.column_select_up",
    "editor.convert_indentation_to_spaces",
    "editor.convert_indentation_to_tabs",
    "editor.copy",
    "editor.cut",
    "editor.delete",
    "editor.cursor_redo",
    "diff.compare_saved",
    "timeline.show",
    "editor.cursor_undo",
    "editor.delete_duplicate_lines",
    "editor.delete_rows",
    "editor.delete_word_left",
    "editor.delete_word_right",
    "editor.delete_subword_left",
    "editor.delete_subword_right",
    "editor.delete_all_left",
    "editor.delete_all_right",
    "editor.transpose_letters",
    "editor.detect_indentation",
    "editor.copy_rows_up",
    "editor.duplicate_rows",
    "editor.expand_selection",
    "editor.fold",
    "editor.fold_all",
    "editor.go_to_bracket",
    "editor.fold_level_1",
    "editor.fold_level_2",
    "editor.fold_level_3",
    "editor.fold_level_4",
    "editor.fold_level_5",
    "editor.fold_level_6",
    "editor.fold_level_7",
    "editor.fold_recursively",
    "editor.go_to_last_edit_location",
    "editor.indent",
    "editor.insert_line_above",
    "editor.insert_line_below",
    "editor.move_document_end",
    "editor.move_document_start",
    "editor.move_last_selection_to_next_find_match",
    "editor.move_down",
    "editor.move_left",
    "editor.move_line_end",
    "editor.move_line_start",
    "editor.move_right",
    "editor.join_lines",
    "editor.trim_trailing_whitespace",
    "editor.move_rows_down",
    "editor.move_rows_up",
    "editor.move_up",
    "editor.move_word_left",
    "editor.move_word_right",
    "editor.move_subword_left",
    "editor.move_subword_right",
    "editor.newline",
    "editor.open_link",
    "editor.outdent",
    "editor.page_down",
    "editor.page_up",
    "editor.paste",
    "editor.peek_definition",
    "editor.peek_references",
    "editor.redo",
    "editor.save",
    "editor.select_all",
    "editor.select_all_occurrences",
    "editor.select_document_end",
    "editor.select_document_start",
    "editor.select_down",
    "editor.select_left",
    "editor.select_line_end",
    "editor.select_line_start",
    "editor.select_next_occurrence",
    "editor.select_page_down",
    "editor.select_page_up",
    "editor.select_right",
    "editor.select_up",
    "editor.select_word_left",
    "editor.select_word_right",
    "editor.select_subword_left",
    "editor.select_subword_right",
    "editor.set_end_of_line_crlf",
    "editor.set_end_of_line_lf",
    "editor.show_hover",
    "editor.show_signature_help",
    "editor.shrink_selection",
    "editor.single_selection",
    "editor.sort_lines_ascending",
    "editor.sort_lines_descending",
    "editor.split_selection_into_lines",
    "editor.tab",
    "editor.transform_lowercase",
    "editor.transform_titlecase",
    "editor.transform_uppercase",
    "editor.toggle_block_comment",
    "editor.toggle_comment",
    "editor.toggle_reading_mode",
    "editor.toggle_soft_wrap",
    "editor.trigger_completion",
    "editor.undo",
    "editor.unfold",
    "editor.unfold_all",
    "editor.unfold_recursively",
    "find.next",
    "find.previous",
    "find.show",
    "ai.inline_edit",
    "lsp.code_actions",
    "lsp.format_document",
    "lsp.format_selection",
    "lsp.rename",
    "markdown.show_preview",
    "markdown.show_preview_to_side",
    "markdown.toggle_preview",
    "spell.add_word",
    "spell.ignore_word",
    "spell.next",
    "spell.previous",
    "spell.suggest",
    "vim.normal_resume",
];

/// The IDs it listed at the base only with the project panel focused.
const LISTED_IN_THE_PROJECT_PANEL: &[&str] = &[
    "project_panel.collapse_or_parent",
    "project_panel.compare_selected",
    "project_panel.compare_with_selected",
    "project_panel.copy_path",
    "project_panel.copy_relative_path",
    "project_panel.delete",
    "project_panel.duplicate",
    "project_panel.expand_or_first_child",
    "project_panel.find_in_folder",
    "project_panel.new_file",
    "project_panel.new_folder",
    "project_panel.open",
    "project_panel.open_in_terminal",
    "project_panel.open_to_side",
    "project_panel.rename",
    "project_panel.reveal_in_os",
    "project_panel.select_first",
    "project_panel.select_for_compare",
    "project_panel.select_last",
    "project_panel.select_next",
    "project_panel.select_prev",
];

/// The case commands are registered with these IDs and titles.
#[test]
fn the_case_transform_commands_have_their_ids_and_titles() {
    let registry = fe_editor::commands::registry();
    for (id, title) in [
        ("editor.transform_uppercase", "Transform to Uppercase"),
        ("editor.transform_lowercase", "Transform to Lowercase"),
        ("editor.transform_titlecase", "Transform to Title Case"),
    ] {
        let meta = registry.commands().find(|meta| meta.id.as_str() == id);
        assert_eq!(
            meta.map(|meta| meta.title.to_string()),
            Some(title.to_string()),
            "{id}"
        );
    }
}

/// The sort and dedupe line commands are registered with these IDs and titles.
#[test]
fn the_line_sort_commands_have_their_ids_and_titles() {
    let registry = fe_editor::commands::registry();
    for (id, title) in [
        ("editor.sort_lines_ascending", "Sort Lines Ascending"),
        ("editor.sort_lines_descending", "Sort Lines Descending"),
        ("editor.delete_duplicate_lines", "Delete Duplicate Lines"),
        ("editor.join_lines", "Join Lines"),
        ("editor.delete_all_left", "Delete All Left"),
        ("editor.delete_all_right", "Delete All Right"),
        ("editor.delete_word_right", "Delete Word Right"),
        ("editor.transpose_letters", "Transpose Letters"),
        ("editor.insert_line_below", "Insert Line Below"),
        ("editor.insert_line_above", "Insert Line Above"),
        ("editor.copy_rows_up", "Copy Rows Up"),
        (
            "editor.trim_trailing_whitespace",
            "Trim Trailing Whitespace",
        ),
    ] {
        let meta = registry.commands().find(|meta| meta.id.as_str() == id);
        assert_eq!(
            meta.map(|meta| meta.title.to_string()),
            Some(title.to_string()),
            "{id}"
        );
    }
}

/// The image viewer's zoom commands, bound in its key context, are in the
/// catalog and the palette's list, which shows them where the viewer has
/// the focus.
#[test]
fn the_image_viewers_zoom_commands_are_cataloged_and_listed() {
    let ids = [
        "image.zoom_in",
        "image.zoom_out",
        "image.zoom_fit",
        "image.zoom_actual",
    ];
    let catalog = crate::command_catalog();
    let list = crate::command_list();
    for id in ids {
        let command = CommandId::parse(id).unwrap();
        assert_eq!(catalog.check(&command, &Value::Null), Ok(()), "{id}");
        let listed: Vec<_> = list.iter().filter(|meta| meta.id == command).collect();
        assert_eq!(listed.len(), 1, "{id}");
        assert!(listed[0].context.is_some(), "{id} is listed in a context");
    }
}

/// Open as Text and Open as Image, which swap an SVG's viewer tab and
/// editor tab, are typed commands in the catalog.
#[test]
fn the_svg_view_as_text_commands_are_cataloged() {
    let catalog = crate::command_catalog();
    for id in ["image.open_as_text", "image.open_as_image"] {
        let command = CommandId::parse(id).unwrap();
        assert_eq!(catalog.check(&command, &Value::Null), Ok(()), "{id}");
    }
}

/// Preserve Case's commands, the find bar's typed one and the search
/// panel's, are in the catalog with their titles and contexts.
#[test]
fn the_preserve_case_commands_are_in_the_catalog() {
    let catalog = crate::command_catalog();
    for id in ["find.toggle_preserve_case", "search.toggle_preserve_case"] {
        let command = CommandId::parse(id).unwrap();
        assert_eq!(catalog.check(&command, &Value::Null), Ok(()), "{id}");
    }
    let registry = crate::search_panel::registry();
    let meta = (registry.commands()).find(|meta| meta.id.as_str() == "search.toggle_preserve_case");
    let meta = meta.expect("search.toggle_preserve_case");
    assert_eq!(meta.title.to_string(), "Toggle Preserve Case");
    assert_eq!(
        meta.context.as_ref().map(ToString::to_string).as_deref(),
        Some("search_panel")
    );
}

/// The search panel's Structural toggle is a command, in the catalog with
/// its title from search.ftl and the panel's context, and no default key
/// binds it.
#[test]
fn structural_toggle_is_a_command_search_toggle_structural() {
    let id = "search.toggle_structural";
    let command = CommandId::parse(id).unwrap();
    assert_eq!(
        crate::command_catalog().check(&command, &Value::Null),
        Ok(())
    );
    let registry = crate::search_panel::registry();
    let meta = (registry.commands()).find(|meta| meta.id.as_str() == id);
    let meta = meta.expect("search.toggle_structural");
    assert_eq!(meta.title.to_string(), "Toggle Structural Search");
    assert_eq!(
        meta.context.as_ref().map(ToString::to_string).as_deref(),
        Some("search_panel")
    );
    assert_eq!(
        kiln_l10n::message("command-search-toggle_structural"),
        "Toggle Structural Search"
    );
    for keymap in [fe_keymap::DEFAULT_MACOS, fe_keymap::DEFAULT_LINUX] {
        assert!(!bound(keymap).iter().any(|(bound, _)| *bound == command));
    }
}

/// The end of line commands are registered with these IDs and titles.
#[test]
fn the_end_of_line_commands_have_their_ids_and_titles() {
    let registry = fe_editor::commands::registry();
    for (id, title) in [
        (
            "editor.set_end_of_line_lf",
            "Change End of Line Sequence to LF",
        ),
        (
            "editor.set_end_of_line_crlf",
            "Change End of Line Sequence to CRLF",
        ),
    ] {
        let meta = registry.commands().find(|meta| meta.id.as_str() == id);
        assert_eq!(
            meta.map(|meta| meta.title.to_string()),
            Some(title.to_string()),
            "{id}"
        );
    }
}

/// The indentation commands are registered with these IDs and titles.
#[test]
fn the_indentation_commands_have_their_ids_and_titles() {
    let registry = fe_editor::commands::registry();
    for (id, title) in [
        (
            "editor.convert_indentation_to_spaces",
            "Convert Indentation to Spaces",
        ),
        (
            "editor.convert_indentation_to_tabs",
            "Convert Indentation to Tabs",
        ),
        (
            "editor.detect_indentation",
            "Detect Indentation from Content",
        ),
    ] {
        let meta = registry.commands().find(|meta| meta.id.as_str() == id);
        assert_eq!(
            meta.map(|meta| meta.title.to_string()),
            Some(title.to_string()),
            "{id}"
        );
    }
}

/// The fold level and recursive fold commands are registered with these IDs
/// and titles.
#[test]
fn the_fold_level_commands_have_their_ids_and_titles() {
    let registry = fe_editor::commands::registry();
    let levels = (1..=7).map(|level| {
        (
            format!("editor.fold_level_{level}"),
            format!("Fold Level {level}"),
        )
    });
    let recursive = [
        ("editor.fold_recursively", "Fold Recursively"),
        ("editor.unfold_recursively", "Unfold Recursively"),
    ]
    .map(|(id, title)| (id.to_string(), title.to_string()));
    for (id, title) in levels.chain(recursive) {
        let meta = registry.commands().find(|meta| meta.id.as_str() == id);
        assert_eq!(meta.map(|meta| meta.title.to_string()), Some(title), "{id}");
    }
}

/// Go to Last Edit Location is registered with this ID and title.
#[test]
fn go_to_last_edit_location_has_its_id_and_title() {
    let registry = fe_editor::commands::registry();
    let id = "editor.go_to_last_edit_location";
    let meta = registry.commands().find(|meta| meta.id.as_str() == id);
    assert_eq!(
        meta.map(|meta| meta.title.to_string()).as_deref(),
        Some("Go to Last Edit Location")
    );
}

/// The keyboard reach commands of A11Y-16a are in the catalog, and the
/// palette lists those for the editor and the window's chrome with the
/// editor focused; a toast's own keys' commands are for its context and
/// not the palette's.
#[gpui::test]
fn the_keyboard_reach_commands_are_cataloged_and_listed(cx: &mut TestAppContext) {
    let listed_ids = [
        "editor.apply_inlay_hint",
        "lsp.run_lens",
        "pane.reorder_tab_left",
        "pane.reorder_tab_right",
        "toast.focus",
        "workbench.pick_breadcrumb_path",
        "workbench.pick_breadcrumb_symbol",
    ];
    let in_toast = [
        "toast.next_button",
        "toast.previous_button",
        "toast.dismiss",
    ];
    let catalog = crate::command_catalog();
    for id in listed_ids.iter().chain(&in_toast) {
        let command = CommandId::parse(id).unwrap();
        assert_eq!(catalog.check(&command, &Value::Null), Ok(()), "{id}");
    }
    let (_dir, workbench, cx) = opened(cx);
    let in_editor = listed(&workbench, cx);
    for id in listed_ids {
        assert!(
            in_editor.iter().any(|listed| listed == id),
            "{id} is listed"
        );
    }
    for id in in_toast {
        assert!(!in_editor.iter().any(|listed| listed == id), "{id} isn't");
    }
}

/// The keyboard reach commands of A11Y-16b are in the catalog, and none is
/// listed with the editor focused: each is for its panel's context.
#[gpui::test]
fn the_panel_reach_commands_are_cataloged_for_their_panels(cx: &mut TestAppContext) {
    let ids = [
        "ai_changes.accept_file",
        "ai_changes.apply_preview",
        "ai_changes.cancel_preview",
        "ai_changes.reject_file",
        "commit_diff.collapse_all",
        "commit_diff.expand_all",
        "commit_diff.expand_hidden",
        "commit_diff.next_change",
        "commit_diff.previous_change",
        "commit_diff.toggle_section",
        "git_log.focus_filter",
        "git_log.open_commit_link",
        "git_panel.discard_row",
        "git_panel.stage_row",
        "git_panel.unstage_row",
        "search.dismiss_file",
        "search.replace_in_file",
        "settings.add_list_item",
        "settings.remove_list_item",
        "settings.reset_to_default",
        "settings.switch_scope",
        "shortcuts.copy_command_id",
        "shortcuts.reset_binding",
        "shortcuts.show_same_keybindings",
    ];
    let catalog = crate::command_catalog();
    for id in ids {
        let command = CommandId::parse(id).unwrap();
        assert_eq!(catalog.check(&command, &Value::Null), Ok(()), "{id}");
    }
    let (_dir, workbench, cx) = opened(cx);
    let in_editor = listed(&workbench, cx);
    for id in ids {
        assert!(!in_editor.iter().any(|listed| listed == id), "{id} isn't");
    }
}

/// The csv commands: `csv.toggle_table_mode` (`csv_table.rs`),
/// `csv.show_table_to_side` and `csv.toggle_table` (`csv_table_view.rs`).
const CSV_COMMANDS: &[&str] = &[
    "csv.toggle_table_mode",
    "csv.show_table_to_side",
    "csv.toggle_table",
];

/// The csv commands are cataloged, and the palette lists them with a csv
/// editor focused, never a plain text one.
#[gpui::test]
fn the_csv_command_is_cataloged_and_listed_in_csv_editors(cx: &mut TestAppContext) {
    for id in CSV_COMMANDS {
        let command = CommandId::parse(id).unwrap();
        assert_eq!(
            crate::command_catalog().check(&command, &Value::Null),
            Ok(()),
            "{id}"
        );
    }
    let (dir, workbench, cx) = opened(cx);
    crate::tests::csv_opens_as_table::set_open_as_table(&workbench, false, cx);
    let in_text = listed(&workbench, cx);
    for id in CSV_COMMANDS {
        assert!(!in_text.iter().any(|listed| listed == id), "{id}");
    }

    let path = dir.path().join("a.csv");
    std::fs::write(&path, "id,name\n1,a\n").unwrap();
    let pane = workbench.read_with(cx, |workbench, _| workbench.pane().clone());
    cx.update(|window, cx| pane.update(cx, |pane, cx| pane.open(path, window, cx)));
    draw(cx);
    let in_csv = listed(&workbench, cx);
    for id in CSV_COMMANDS {
        assert!(in_csv.iter().any(|listed| listed == id), "{id}");
    }
}

/// Emmet: Expand Abbreviation (`emmet.rs`), whose title and context
/// `typed_command_ids_tests`' `MOVED` pins, is cataloged, and the palette
/// lists it with an editor focused, not the project panel.
#[gpui::test]
fn emmet_expand_abbreviation_is_cataloged_and_listed_in_editors(cx: &mut TestAppContext) {
    let id = "emmet.expand_abbreviation";
    let command = CommandId::parse(id).unwrap();
    assert_eq!(
        crate::command_catalog().check(&command, &Value::Null),
        Ok(())
    );
    let (_dir, workbench, cx) = opened(cx);
    assert!(listed(&workbench, cx).iter().any(|listed| listed == id));
    cx.simulate_keystrokes("cmd-shift-e");
    draw(cx);
    assert!(!listed(&workbench, cx).iter().any(|listed| listed == id));
}

/// Emmet: Wrap with Abbreviation (`emmet_wrap.rs`) is cataloged.
#[test]
fn emmet_wrap_with_abbreviation_is_cataloged() {
    let command = CommandId::parse("emmet.wrap_with_abbreviation").unwrap();
    assert_eq!(
        crate::command_catalog().check(&command, &Value::Null),
        Ok(())
    );
}

/// Emmet: Expand Abbreviation or Tab, which Tab runs in an editor with the
/// `emmet` flag, is cataloged.
#[test]
fn emmet_expand_or_tab_is_cataloged() {
    let command = CommandId::parse("emmet.expand_or_tab").unwrap();
    assert_eq!(
        crate::command_catalog().check(&command, &Value::Null),
        Ok(())
    );
}

/// The notebook commands (`notebook.rs`), whose titles and contexts
/// `typed_command_ids_tests`' `MOVED` pins.
const NOTEBOOK_COMMANDS: &[&str] = &[
    "notebook.run_cell",
    "notebook.run_cell_and_advance",
    "notebook.run_below",
    "notebook.run_all",
    "notebook.interrupt",
    "notebook.restart_kernel",
    "notebook.clear_outputs",
    "notebook.clear_cell_output",
    "notebook.show_all_output",
    "notebook.trust_folder",
];

/// The notebook commands are cataloged; the
/// default keymaps bind shift-enter and ctrl-enter to them in that context
/// only, on both platforms, and there they win over the editor's own
/// ctrl-enter (Insert Line Below, off macOS), which every other editor
/// keeps.
#[test]
fn the_notebook_commands_are_cataloged_and_bound_in_notebooks() {
    let catalog = crate::command_catalog();
    for id in NOTEBOOK_COMMANDS {
        let command = CommandId::parse(id).unwrap();
        assert_eq!(catalog.check(&command, &Value::Null), Ok(()), "{id}");
    }
    for (os, source) in [
        ("macOS", fe_keymap::DEFAULT_MACOS),
        ("Linux", fe_keymap::DEFAULT_LINUX),
    ] {
        let (layer, diagnostics) = KeymapLayer::parse(Path::new(DEFAULT_KEYMAP_PATH), source, None);
        assert_eq!(diagnostics, []);
        let layer = layer.unwrap();
        let notebook: Vec<(String, String, String)> = (layer.entries.iter())
            .filter(|entry| {
                (entry.command.as_ref()).is_some_and(|id| id.as_str().starts_with("notebook."))
            })
            .map(|entry| {
                let context = entry.context.as_ref().map(ToString::to_string);
                (
                    entry.keys.to_string(),
                    entry.command.as_ref().unwrap().to_string(),
                    context.unwrap_or_default(),
                )
            })
            .collect();
        let expected = [
            ("shift-enter", "notebook.run_cell_and_advance"),
            ("ctrl-enter", "notebook.run_cell"),
        ]
        .map(|(keys, command)| {
            (
                keys.to_owned(),
                command.to_owned(),
                "editor && notebook".to_owned(),
            )
        });
        assert_eq!(notebook, expected, "{os}");

        let keymap = fe_keymap::Keymap::from_layers([layer]);
        let run = |keys: &str, editor: ContextFrame| {
            let stack: ContextStack = [ContextFrame::new("workbench"), editor]
                .into_iter()
                .collect();
            let keystroke: fe_keymap::Keystroke = keys.parse().unwrap();
            (keymap.lookup(&keystroke, &stack)).map(|invocation| invocation.command.to_string())
        };
        let notebook = || ContextFrame::new("editor").flag("notebook");
        let vim_normal = || notebook().flag("vim.enabled").set("vim.mode", "normal");
        assert_eq!(
            run("shift-enter", notebook()).as_deref(),
            Some("notebook.run_cell_and_advance"),
            "{os}"
        );
        assert_eq!(
            run("ctrl-enter", notebook()).as_deref(),
            Some("notebook.run_cell"),
            "{os}"
        );
        assert_eq!(
            run("shift-enter", vim_normal()).as_deref(),
            Some("notebook.run_cell_and_advance"),
            "{os}"
        );
        assert_eq!(
            run("ctrl-enter", vim_normal()).as_deref(),
            Some("notebook.run_cell"),
            "{os}"
        );
        // Every other editor keeps what it had.
        let insert_below = (os == "Linux").then_some("editor.insert_line_below");
        assert_eq!(
            run("ctrl-enter", ContextFrame::new("editor")).as_deref(),
            insert_below,
            "{os}"
        );
        assert_eq!(
            run("shift-enter", ContextFrame::new("editor")),
            None,
            "{os}"
        );
    }
}
