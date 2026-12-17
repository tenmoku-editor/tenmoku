//! Comparing two folders from the project tree's menu and from Compare
//! Folders… (T2534): Select for Compare, Compare with Selected and Compare
//! Selected pair a folder only with a folder, and `diff.compare_folders`
//! asks the open panel for the left folder, then the right. Neither is
//! offered in a remote window.

use std::fs;

use fe_project::FsChange;
use gpui::{Focusable as _, Modifiers, TestAppContext, VisualTestContext};

use super::compare_files::{SELECT, SELECTED, WITH_SELECTED, offered};
use super::compare_folders::{active_view, folders, settle, title, views, workbench, write};
use super::{
    choose_menu_item as choose, click_row, click_row_with, panel, remote_no_ai, right_click_row,
    run_command, toasts,
};

/// The open panel's next answer: `path`, once its button is `button` and
/// it asks for one folder.
fn answer(button: &str, path: Option<&std::path::Path>, cx: &mut VisualTestContext) {
    // The panel is asked for from a task.
    cx.run_until_parked();
    assert!(
        cx.did_prompt_for_paths(),
        "the open panel shows for {button}"
    );
    let path = path.map(ToOwned::to_owned);
    let button = button.to_owned();
    cx.simulate_path_prompt_response(move |options| {
        assert_eq!(options.prompt.as_deref(), Some(button.as_str()));
        assert!(options.directories && !options.files && !options.multiple);
        path.map(|path| vec![path])
    });
    settle(cx);
}

#[gpui::test]
fn tree_pairs_folders(cx: &mut TestAppContext) {
    let (_dir, root, _left, _right) = folders();
    write(&root.join("a.txt"), b"a\n");
    let (workbench, cx) = workbench(cx, &root);
    let panel = panel(&workbench, cx);

    // A folder, another one shown: Select for Compare only.
    right_click_row(&panel, "l", cx);
    assert_eq!(offered(&panel, cx), [SELECT]);
    choose("Select for Compare", cx);

    // A file isn't paired with the folder remembered, nor a folder with a
    // file.
    right_click_row(&panel, "a.txt", cx);
    assert_eq!(offered(&panel, cx), [SELECT]);
    cx.simulate_keystrokes("escape");
    right_click_row(&panel, "r", cx);
    assert_eq!(offered(&panel, cx), [SELECT, WITH_SELECTED]);
    cx.simulate_keystrokes("escape");
    right_click_row(&panel, "a.txt", cx);
    choose("Select for Compare", cx);
    right_click_row(&panel, "r", cx);
    assert_eq!(offered(&panel, cx), [SELECT]);
    cx.simulate_keystrokes("escape");

    // Compare with Selected on a folder opens their folder compare.
    right_click_row(&panel, "l", cx);
    choose("Select for Compare", cx);
    right_click_row(&panel, "r", cx);
    choose("Compare with Selected", cx);
    settle(cx);
    let view = active_view(&workbench, cx).expect("the folder compare is shown");
    assert_eq!(title(&view, cx), "l ↔ r (4 files)");

    // A folder and a file selected: no Compare Selected.
    let cmd = Modifiers::secondary_key();
    click_row(&panel, "a.txt", cx);
    click_row_with(&panel, "l", cmd, cx);
    right_click_row(&panel, "l", cx);
    assert!(!offered(&panel, cx).contains(&SELECTED));
    cx.simulate_keystrokes("escape");

    // Two folders: compared, the one selected first on the left.
    click_row(&panel, "r", cx);
    click_row_with(&panel, "l", cmd, cx);
    right_click_row(&panel, "l", cx);
    assert!(offered(&panel, cx).contains(&SELECTED));
    choose("Compare Selected", cx);
    settle(cx);
    let view = active_view(&workbench, cx).expect("the folder compare is shown");
    assert_eq!(title(&view, cx), "r ↔ l (4 files)");
    assert_eq!(views(&workbench, cx).len(), 2);
}

#[gpui::test]
fn compare_folders_command(cx: &mut TestAppContext) {
    let (_dir, root, left, right) = folders();
    let (workbench, cx) = workbench(cx, &root);
    // Commands run where the focus is.
    cx.update(|window, cx| window.focus(&workbench.focus_handle(cx), cx));

    run_command("diff.compare_folders", cx);
    answer("Compare as Left", Some(&left), cx);
    answer("Compare as Right", Some(&right), cx);
    let view = active_view(&workbench, cx).expect("the folder compare is shown");
    assert_eq!(title(&view, cx), "l ↔ r (4 files)");

    // Cancelling the left folder asks for no right one and opens nothing.
    run_command("diff.compare_folders", cx);
    answer("Compare as Left", None, cx);
    assert!(!cx.did_prompt_for_paths());
    assert_eq!(views(&workbench, cx).len(), 1);
}

#[gpui::test]
fn compare_folders_not_offered_in_a_remote_window(cx: &mut TestAppContext) {
    let (workbench, cx, dir) = remote_no_ai::opened(cx, true);
    let ids = remote_no_ai::palette_ids(&workbench, cx);
    assert!(
        !ids.iter().any(|id| id == "diff.compare_folders"),
        "{ids:?}"
    );
    cx.simulate_keystrokes("escape");

    // Run anyway, it says it can't and asks for nothing.
    run_command("diff.compare_folders", cx);
    assert!(!cx.did_prompt_for_paths());
    let notice = "Comparing files isn't available in remote windows yet";
    assert!(toasts(&workbench, cx).contains(&notice.to_owned()));

    // The tree's folders offer no compare.
    let root = dunce::canonicalize(dir.path()).unwrap();
    fs::create_dir(root.join("x")).unwrap();
    fs::create_dir(root.join("y")).unwrap();
    let panel = panel(&workbench, cx);
    panel.update(cx, |panel, cx| {
        panel.apply_fs_changes(&[FsChange::Rescan], cx)
    });
    settle(cx);
    right_click_row(&panel, "x", cx);
    let menu = panel.read_with(cx, |panel, _| panel.menu_commands());
    assert!(menu.is_some(), "the menu is open");
    assert_eq!(offered(&panel, cx), Vec::<&str>::new());
}
