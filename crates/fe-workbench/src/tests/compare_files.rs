//! Comparing two files from the project tree's menu (T2321): Select for
//! Compare, then Compare with Selected on another file, opens a diff tab of
//! the two, the remembered one read-only on the left; Compare Selected does
//! the same for two selected files. Items that would do nothing are left out.

use std::{fs, path::PathBuf};

use fe_editor::text_diff::Side;
use fe_gpui::DiffView;
use fe_project::FsChange;
use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext};
use kiln_shell::PaneItem as _;

use super::{
    choose_menu_item as choose, click_row, click_row_with, draw, open_root, panel, right_click_row,
    rows, run_command,
};
use crate::{ProjectPanel, Workbench, workbench::git_diff::git_diff_tests::sides};

pub(super) const SELECT: &str = "project_panel.select_for_compare";
pub(super) const WITH_SELECTED: &str = "project_panel.compare_with_selected";
pub(super) const SELECTED: &str = "project_panel.compare_selected";

/// A workbench on a folder of `a.txt`, `b.txt` (its second row changed),
/// `c.txt` and a folder `d`, in an active window; its panel and root.
fn workbench(
    cx: &mut TestAppContext,
) -> (
    tempfile::TempDir,
    PathBuf,
    Entity<Workbench>,
    Entity<ProjectPanel>,
    &mut VisualTestContext,
) {
    let dir = tempfile::tempdir().unwrap();
    let root = dunce::canonicalize(dir.path()).unwrap();
    fs::write(root.join("a.txt"), "one\ntwo\nthree\n").unwrap();
    fs::write(root.join("b.txt"), "one\nTWO\nthree\n").unwrap();
    fs::write(root.join("c.txt"), "c\n").unwrap();
    fs::create_dir(root.join("d")).unwrap();
    fs::write(root.join("d/e.txt"), "e\n").unwrap();
    let (workbench, cx) = open_root(cx, &root);
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    let panel = panel(&workbench, cx);
    assert_eq!(rows(&panel, cx).len(), 4);
    (dir, root, workbench, panel, cx)
}

/// Which of the compare items the open menu offers.
pub(super) fn offered(
    panel: &Entity<ProjectPanel>,
    cx: &mut VisualTestContext,
) -> Vec<&'static str> {
    let menu = panel.read_with(cx, |panel, _| panel.menu_commands());
    let menu = menu.expect("the menu is open");
    [SELECT, WITH_SELECTED, SELECTED]
        .into_iter()
        .filter(|id| menu.contains(&Some(*id)))
        .collect()
}

/// Every diff view open in the workbench's panes.
fn diffs(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) -> Vec<Entity<DiffView>> {
    workbench.read_with(cx, |workbench, cx| {
        (workbench.panes(cx).iter())
            .flat_map(|pane| pane.read(cx).tabs().to_vec())
            .filter_map(|tab| tab.item().downcast_ref::<DiffView>().cloned())
            .collect()
    })
}

/// The active tab's diff view, if it's one.
fn active_diff(
    workbench: &Entity<Workbench>,
    cx: &mut VisualTestContext,
) -> Option<Entity<DiffView>> {
    workbench.read_with(cx, |workbench, cx| {
        let pane = workbench.pane().read(cx);
        pane.active_item()?.downcast_ref::<DiffView>().cloned()
    })
}

#[gpui::test]
fn compare_with_selected_opens_the_pair_once(cx: &mut TestAppContext) {
    let (_dir, root, workbench, panel, cx) = workbench(cx);

    // Nothing remembered: only Select for Compare.
    right_click_row(&panel, "a.txt", cx);
    assert_eq!(offered(&panel, cx), [SELECT]);
    choose("Select for Compare", cx);

    right_click_row(&panel, "b.txt", cx);
    assert_eq!(offered(&panel, cx), [SELECT, WITH_SELECTED]);
    choose("Compare with Selected", cx);
    draw(cx);

    let diff = active_diff(&workbench, cx).expect("the diff tab is shown");
    let title = diff.read_with(cx, |diff, cx| diff.tab_title(cx).to_string());
    assert_eq!(title, "b.txt (a.txt ↔ b.txt)");
    let [left, right] = sides(&diff, cx);
    let side = |editor: &Entity<fe_gpui::EditorView>, cx: &mut VisualTestContext| {
        editor.read_with(cx, |editor, _| {
            let model = editor.model();
            let text = model.buffer().text().to_string();
            (text, model.path().map(PathBuf::from), editor.is_read_only())
        })
    };
    assert_eq!(
        side(&left, cx),
        ("one\ntwo\nthree\n".to_owned(), None, true),
        "a.txt, read-only, path-less"
    );
    assert_eq!(
        side(&right, cx),
        (
            "one\nTWO\nthree\n".to_owned(),
            Some(root.join("b.txt")),
            false
        ),
        "b.txt's buffer, editable"
    );
    let changed: Vec<(u32, u32)> = diff.read_with(cx, |diff, _| {
        (diff.diff().hunks().iter())
            .map(|hunk| hunk.range(Side::Right))
            .map(|rows| (rows.start, rows.end))
            .collect()
    });
    assert_eq!(changed, [(1, 2)], "the second row is changed");

    // Asked again, with another tab showing: the same tab is shown.
    click_row(&panel, "c.txt", cx);
    draw(cx);
    assert_eq!(active_diff(&workbench, cx), None);
    right_click_row(&panel, "b.txt", cx);
    choose("Compare with Selected", cx);
    draw(cx);
    assert_eq!(active_diff(&workbench, cx).as_ref(), Some(&diff));
    assert_eq!(diffs(&workbench, cx).len(), 1, "no second tab");

    // Both selected: Compare Selected opens the same pair, the first row's
    // file on the left.
    click_row(&panel, "a.txt", cx);
    click_row_with(&panel, "b.txt", Modifiers::secondary_key(), cx);
    cx.run_until_parked();
    right_click_row(&panel, "b.txt", cx);
    assert!(offered(&panel, cx).contains(&SELECTED));
    choose("Compare Selected", cx);
    draw(cx);
    assert_eq!(active_diff(&workbench, cx).as_ref(), Some(&diff));
    assert_eq!(diffs(&workbench, cx), [diff]);
}

#[gpui::test]
fn the_menu_leaves_out_what_would_do_nothing(cx: &mut TestAppContext) {
    let (_dir, root, _workbench, panel, cx) = workbench(cx);

    // A folder gets none of them.
    right_click_row(&panel, "d", cx);
    assert_eq!(offered(&panel, cx), Vec::<&str>::new());

    // The remembered file's own menu: nothing to remember or compare anew.
    right_click_row(&panel, "a.txt", cx);
    choose("Select for Compare", cx);
    right_click_row(&panel, "a.txt", cx);
    assert_eq!(offered(&panel, cx), Vec::<&str>::new());
    right_click_row(&panel, "b.txt", cx);
    assert_eq!(offered(&panel, cx), [SELECT, WITH_SELECTED]);
    cx.simulate_keystrokes("escape");

    // Three selected: no Compare Selected.
    click_row(&panel, "a.txt", cx);
    click_row_with(&panel, "c.txt", Modifiers::shift(), cx);
    cx.run_until_parked();
    let selected = panel.read_with(cx, |panel, _| panel.selected_rows());
    assert_eq!(selected.len(), 3);
    right_click_row(&panel, "c.txt", cx);
    assert!(!offered(&panel, cx).contains(&SELECTED));
    cx.simulate_keystrokes("escape");

    // The remembered file deleted: no Compare with Selected.
    fs::remove_file(root.join("a.txt")).unwrap();
    let changes = [FsChange::Path(root.join("a.txt"))];
    panel.update(cx, |panel, cx| panel.apply_fs_changes(&changes, cx));
    cx.run_until_parked();
    click_row(&panel, "b.txt", cx);
    right_click_row(&panel, "b.txt", cx);
    assert_eq!(offered(&panel, cx), [SELECT]);
}

/// The active tab's title.
fn active_title(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) -> String {
    let diff = active_diff(workbench, cx).expect("a diff tab is shown");
    diff.read_with(cx, |diff, cx| diff.tab_title(cx).to_string())
}

/// Compare Selected on the two selected files, from `on`'s menu.
fn compare_selected(panel: &Entity<ProjectPanel>, on: &str, cx: &mut VisualTestContext) {
    cx.run_until_parked();
    let selected = panel.read_with(cx, |panel, _| panel.selected_rows());
    assert_eq!(
        selected.len(),
        2,
        "assertion: two selected, not {selected:?}"
    );
    right_click_row(panel, on, cx);
    choose("Compare Selected", cx);
    draw(cx);
}

/// Compare Selected puts the file selected first on the left, whatever the
/// list's order, the primary's moves or a range's direction (T2321 review
/// F4).
#[gpui::test]
fn compare_selected_puts_the_first_selected_on_the_left(cx: &mut TestAppContext) {
    let (_dir, _root, workbench, panel, cx) = workbench(cx);
    let cmd = Modifiers::secondary_key();
    click_row(&panel, "b.txt", cx);
    click_row_with(&panel, "a.txt", cmd, cx);
    compare_selected(&panel, "a.txt", cx);
    assert_eq!(active_title(&workbench, cx), "a.txt (b.txt ↔ a.txt)");

    // c.txt, the primary, leaves: b.txt becomes the primary, still first.
    click_row(&panel, "b.txt", cx);
    click_row_with(&panel, "a.txt", cmd, cx);
    click_row_with(&panel, "c.txt", cmd, cx);
    click_row_with(&panel, "c.txt", cmd, cx);
    compare_selected(&panel, "a.txt", cx);
    assert_eq!(active_title(&workbench, cx), "a.txt (b.txt ↔ a.txt)");

    // b.txt leaves and comes back: now after a.txt.
    click_row(&panel, "b.txt", cx);
    click_row_with(&panel, "a.txt", cmd, cx);
    click_row_with(&panel, "b.txt", cmd, cx);
    click_row_with(&panel, "b.txt", cmd, cx);
    compare_selected(&panel, "a.txt", cx);
    assert_eq!(active_title(&workbench, cx), "b.txt (a.txt ↔ b.txt)");

    // A range up from b.txt: b.txt, its anchor, first.
    click_row(&panel, "b.txt", cx);
    click_row_with(&panel, "a.txt", Modifiers::shift(), cx);
    compare_selected(&panel, "a.txt", cx);
    assert_eq!(active_title(&workbench, cx), "a.txt (b.txt ↔ a.txt)");
    assert_eq!(diffs(&workbench, cx).len(), 2, "each pair once");
}

/// The order holds whatever selected the rows before a cmd-click: here a
/// plain click on the row already shown, which reveals nothing (T2321
/// review r4 F4).
#[gpui::test]
fn cmd_clicks_after_a_plain_click_keep_the_order(cx: &mut TestAppContext) {
    let (_dir, _root, workbench, panel, cx) = workbench(cx);
    let cmd = Modifiers::secondary_key();
    click_row(&panel, "b.txt", cx);
    draw(cx);
    click_row_with(&panel, "a.txt", cmd, cx);
    click_row_with(&panel, "b.txt", cmd, cx);
    click_row(&panel, "b.txt", cx);
    click_row_with(&panel, "a.txt", cmd, cx);
    click_row_with(&panel, "c.txt", cmd, cx);
    click_row_with(&panel, "c.txt", cmd, cx);
    compare_selected(&panel, "a.txt", cx);
    assert_eq!(active_title(&workbench, cx), "a.txt (b.txt ↔ a.txt)");
}

/// Opens `left` against `right` as `tenmoku --diff` does, and a flag set
/// once it's done.
fn open_compare(
    workbench: &Entity<Workbench>,
    left: PathBuf,
    right: PathBuf,
    cx: &mut VisualTestContext,
) -> std::rc::Rc<std::cell::Cell<bool>> {
    let done = std::rc::Rc::new(std::cell::Cell::new(false));
    let flag = done.clone();
    cx.update(|window, cx| {
        let opening = workbench.update(cx, |workbench, cx| {
            workbench.open_compare(left, right, window, cx)
        });
        cx.spawn(async move |_| {
            opening.await;
            flag.set(true);
        })
        .detach();
    });
    done
}

/// A compare is found again after the window's root changes, its titles
/// no longer matching, though it changed while the files were read (T2321
/// review F1): asked again it's shown, not opened twice, and `--wait` sees
/// it open until it closes.
#[gpui::test]
fn a_compare_is_found_after_the_root_changes(cx: &mut TestAppContext) {
    let (_dir, root, workbench, _panel, cx) = workbench(cx);
    let (a, b) = (root.join("a.txt"), root.join("b.txt"));
    cx.update(|_, cx| Workbench::hold_git_work(cx));
    let opened = open_compare(&workbench, a.clone(), b.clone(), cx);
    cx.run_until_parked();
    cx.update(|window, cx| {
        workbench.update(cx, |workbench, cx| {
            workbench.set_root(root.join("d"), window, cx)
        })
    });
    cx.run_until_parked();
    cx.update(|_, cx| Workbench::release_git_work(0, cx));
    draw(cx);
    assert!(opened.get());
    assert_eq!(diffs(&workbench, cx).len(), 1);
    let open = |cx: &mut VisualTestContext| {
        workbench.read_with(cx, |workbench, cx| workbench.has_compare(&a, &b, cx))
    };
    assert!(open(cx), "--wait sees it");

    let done = open_compare(&workbench, a.clone(), b.clone(), cx);
    draw(cx);
    assert!(done.get());
    assert_eq!(diffs(&workbench, cx).len(), 1, "no second tab");
    run_command("workbench.close_tab", cx);
    assert_eq!(diffs(&workbench, cx), Vec::<Entity<DiffView>>::new());
    assert!(!open(cx), "--wait sees it closed");
}

/// Two asks for one pair while its files are still being read open one
/// tab, and both finish once it's open (T2321 review F3).
#[gpui::test]
fn two_asks_while_reading_open_one_tab(cx: &mut TestAppContext) {
    let (_dir, root, workbench, _panel, cx) = workbench(cx);
    let (a, b) = (root.join("a.txt"), root.join("b.txt"));
    cx.update(|_, cx| Workbench::hold_git_work(cx));
    let first = open_compare(&workbench, a.clone(), b.clone(), cx);
    cx.run_until_parked();
    let second = open_compare(&workbench, a, b, cx);
    cx.run_until_parked();
    assert_eq!(
        cx.update(|_, cx| Workbench::git_work_held(cx)),
        1,
        "one read"
    );
    assert!(!first.get() && !second.get());

    cx.update(|_, cx| Workbench::release_git_work(0, cx));
    draw(cx);
    assert!(first.get() && second.get());
    assert_eq!(diffs(&workbench, cx).len(), 1, "one tab");
    assert!(active_diff(&workbench, cx).is_some());
}

/// A remote window's tree offers no compare, and `tenmoku --diff` routed to
/// one says it can't, opening nothing: the compare reads this machine's
/// files, not the host's (T2321 review F2).
#[gpui::test]
fn a_remote_window_offers_and_opens_no_compare(cx: &mut TestAppContext) {
    let (workbench, cx, dir) = super::remote_no_ai::opened(cx, true);
    let root = dunce::canonicalize(dir.path()).unwrap();
    fs::write(root.join("b.rs"), "fn b() {}\n").unwrap();
    let panel = panel(&workbench, cx);
    draw(cx);
    right_click_row(&panel, "a.rs", cx);
    assert!(
        panel
            .read_with(cx, |panel, _| panel.menu_commands())
            .is_some()
    );
    assert_eq!(offered(&panel, cx), Vec::<&str>::new());
    cx.simulate_keystrokes("escape");

    let done = open_compare(&workbench, root.join("a.rs"), root.join("b.rs"), cx);
    draw(cx);
    assert!(done.get());
    assert_eq!(diffs(&workbench, cx), Vec::<Entity<DiffView>>::new());
    let notice = "Comparing files isn't available in remote windows yet";
    assert!(super::toasts(&workbench, cx).contains(&notice.to_owned()));
}

/// A second ask for a pair still being read shows it only if it's still the
/// last thing asked for: not over a newer compare, nor over a file opened
/// meanwhile (T2321 review F7).
#[gpui::test]
fn a_second_ask_shows_its_compare_only_if_still_current(cx: &mut TestAppContext) {
    let (_dir, root, workbench, panel, cx) = workbench(cx);
    let [a, b, c] = ["a.txt", "b.txt", "c.txt"].map(|name| root.join(name));
    // A tab placed in an empty pane is shown whatever asked for it.
    click_row(&panel, "c.txt", cx);
    draw(cx);
    cx.update(|_, cx| Workbench::hold_git_work(cx));
    open_compare(&workbench, a.clone(), b.clone(), cx);
    open_compare(&workbench, a.clone(), b.clone(), cx);
    open_compare(&workbench, a.clone(), c.clone(), cx);
    cx.run_until_parked();
    cx.update(|_, cx| Workbench::release_git_work(0, cx));
    draw(cx);
    assert_eq!(diffs(&workbench, cx).len(), 1);
    assert_eq!(
        active_diff(&workbench, cx),
        None,
        "a newer compare is pending"
    );
    cx.update(|_, cx| Workbench::release_git_work(0, cx));
    draw(cx);
    assert_eq!(active_title(&workbench, cx), "c.txt (a.txt ↔ c.txt)");

    // Asked twice, then a file is opened: it stays.
    open_compare(&workbench, b.clone(), c.clone(), cx);
    open_compare(&workbench, b, c, cx);
    cx.run_until_parked();
    click_row(&panel, "a.txt", cx);
    draw(cx);
    cx.update(|_, cx| Workbench::release_git_work(0, cx));
    draw(cx);
    assert_eq!(diffs(&workbench, cx).len(), 3);
    assert_eq!(active_diff(&workbench, cx), None, "a.txt stays shown");
}

/// A FIFO, which a read could block on, and a link to a device, whose read
/// never ends, are refused unread, from the tree as from `--diff` (T2321
/// review F8).
#[cfg(unix)]
#[gpui::test]
fn a_special_file_is_refused_unread(cx: &mut TestAppContext) {
    let (_dir, root, workbench, _panel, cx) = workbench(cx);
    let fifo = root.join("fifo");
    let made = std::process::Command::new("mkfifo")
        .arg(&fifo)
        .status()
        .unwrap();
    assert!(made.success());
    let zero = root.join("zero.txt");
    std::os::unix::fs::symlink("/dev/zero", &zero).unwrap();
    for special in [fifo, zero] {
        let done = open_compare(&workbench, special.clone(), root.join("b.txt"), cx);
        draw(cx);
        assert!(done.get(), "{special:?}");
        let notice = format!("Can't open {}: It isn't a regular file", special.display());
        assert!(super::toasts(&workbench, cx).contains(&notice), "{notice}");
    }
    assert_eq!(diffs(&workbench, cx), Vec::<Entity<DiffView>>::new());
}

#[gpui::test]
fn range_rows_join_in_order_from_the_anchor(cx: &mut TestAppContext) {
    let (_dir, _root, workbench, panel, cx) = workbench(cx);
    let cmd = Modifiers::secondary_key();

    // a.txt to c.txt joins a, b, c: a.txt leaving leaves b.txt first.
    click_row(&panel, "a.txt", cx);
    click_row_with(&panel, "c.txt", Modifiers::shift(), cx);
    click_row_with(&panel, "a.txt", cmd, cx);
    compare_selected(&panel, "b.txt", cx);
    assert_eq!(active_title(&workbench, cx), "c.txt (b.txt ↔ c.txt)");

    // A range up from c.txt joins c, b, a: c.txt leaving leaves b.txt first.
    click_row(&panel, "c.txt", cx);
    click_row_with(&panel, "a.txt", Modifiers::shift(), cx);
    click_row_with(&panel, "c.txt", cmd, cx);
    compare_selected(&panel, "a.txt", cx);
    assert_eq!(active_title(&workbench, cx), "a.txt (b.txt ↔ a.txt)");

    // Extending a range keeps the rows it had: a, b, then c.
    click_row(&panel, "a.txt", cx);
    click_row_with(&panel, "b.txt", Modifiers::shift(), cx);
    click_row_with(&panel, "c.txt", Modifiers::shift(), cx);
    click_row_with(&panel, "a.txt", cmd, cx);
    compare_selected(&panel, "b.txt", cx);
    assert_eq!(active_title(&workbench, cx), "c.txt (b.txt ↔ c.txt)");

    // A row deselected and selected again goes to the end: b, c, a, then
    // c.txt leaves.
    click_row(&panel, "a.txt", cx);
    click_row_with(&panel, "c.txt", Modifiers::shift(), cx);
    click_row_with(&panel, "a.txt", cmd, cx);
    click_row_with(&panel, "a.txt", cmd, cx);
    click_row_with(&panel, "c.txt", cmd, cx);
    compare_selected(&panel, "b.txt", cx);
    assert_eq!(active_title(&workbench, cx), "a.txt (b.txt ↔ a.txt)");
}
