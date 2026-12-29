//! Comparing two folders (T2532): `Workbench::open_folder_compare`, and
//! `Workbench::open_compare` given two folders, open the Graph's multi-file
//! diff over them, a section a differing file, titled `l ↔ r (N files)`
//! with a line counting them under the toolbar; Refresh walks them again.

use std::{
    fs,
    path::{Path, PathBuf},
};

use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext};
use kiln_shell::PaneItem as _;

use super::{draw, open_file, open_root, run_command, toasts};
use crate::{
    Workbench,
    workbench::git_commands::git_log::commit_diff_view::{CommitDiffView, Drawn, HeaderSeen},
};

pub(super) fn write(path: &Path, bytes: &[u8]) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap();
}

/// Part 1's folders, `l` and `r`, under a root ignoring `target/`:
/// `same.txt` the same, `changed.txt` and a binary `img.bin` different,
/// `only_l.txt` and `only_r.txt`, and an ignored `target/x` on both sides.
pub(super) fn folders() -> (tempfile::TempDir, PathBuf, PathBuf, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let root = dunce::canonicalize(dir.path()).unwrap();
    let (left, right) = (root.join("l"), root.join("r"));
    write(&root.join(".gitignore"), b"target/\n");
    write(&left.join("same.txt"), b"same\n");
    write(&right.join("same.txt"), b"same\n");
    write(&left.join("changed.txt"), b"before\n");
    write(&right.join("changed.txt"), b"after, and longer\n");
    write(&left.join("only_l.txt"), b"left\n");
    write(&right.join("only_r.txt"), b"right\n");
    write(&left.join("target/x"), b"left build\n");
    write(&right.join("target/x"), b"right build\n");
    write(&left.join("img.bin"), &[0, 159, 146, 150]);
    write(&right.join("img.bin"), &[0, 159, 146, 151]);
    (dir, root, left, right)
}

/// A workbench on `root`, in an active window.
pub(super) fn workbench<'a>(
    cx: &'a mut TestAppContext,
    root: &Path,
) -> (Entity<Workbench>, &'a mut VisualTestContext) {
    let (workbench, cx) = open_root(cx, root);
    cx.update(|window, _| window.activate_window());
    draw(cx);
    (workbench, cx)
}

pub(super) fn open_folders(
    workbench: &Entity<Workbench>,
    left: &Path,
    right: &Path,
    cx: &mut VisualTestContext,
) {
    let (left, right) = (left.to_owned(), right.to_owned());
    cx.update(|window, cx| {
        workbench.update(cx, |workbench, cx| {
            workbench.open_folder_compare(left, right, window, cx)
        })
    });
    settle(cx);
}

/// Lets the listing and the texts near the rows shown land, and draws them.
pub(super) fn settle(cx: &mut VisualTestContext) {
    for _ in 0..3 {
        draw(cx);
    }
}

/// Every multi-file diff view open in the workbench's panes.
pub(super) fn views(
    workbench: &Entity<Workbench>,
    cx: &mut VisualTestContext,
) -> Vec<Entity<CommitDiffView>> {
    workbench.read_with(cx, |workbench, cx| {
        (workbench.panes(cx).iter())
            .flat_map(|pane| pane.read(cx).tabs().to_vec())
            .filter_map(|tab| tab.item().downcast_ref::<CommitDiffView>().cloned())
            .collect()
    })
}

/// The active tab's multi-file diff view, if it's one.
pub(super) fn active_view(
    workbench: &Entity<Workbench>,
    cx: &mut VisualTestContext,
) -> Option<Entity<CommitDiffView>> {
    workbench.read_with(cx, |workbench, cx| {
        let pane = workbench.pane().read(cx);
        pane.active_item()?
            .downcast_ref::<CommitDiffView>()
            .cloned()
    })
}

/// Each section as `letter path`.
fn sections(view: &Entity<CommitDiffView>, cx: &mut VisualTestContext) -> Vec<String> {
    view.read_with(cx, |view, cx| {
        let diff = view.diff().read(cx);
        (diff.sections().iter())
            .map(|section| {
                let letter = match section.kind {
                    fe_git::ChangeKind::Added => 'A',
                    fe_git::ChangeKind::Deleted => 'D',
                    _ => 'M',
                };
                format!("{letter} {}", diff.display_path(&section.path))
            })
            .collect()
    })
}

/// The rows as last drawn, in order.
fn drawn(view: &Entity<CommitDiffView>, cx: &mut VisualTestContext) -> Vec<Drawn> {
    let seen = view.read_with(cx, |view, _| view.seen());
    seen.borrow().rows.values().cloned().collect()
}

fn header(view: &Entity<CommitDiffView>, name: &str, cx: &mut VisualTestContext) -> HeaderSeen {
    (drawn(view, cx).into_iter())
        .find_map(|row| match row {
            Drawn::Header(header) if header.name == name => Some(header),
            _ => None,
        })
        .unwrap_or_else(|| panic!("{name}'s header is drawn"))
}

/// The rows drawn under the header of `name`, until the next header.
fn rows_under(view: &Entity<CommitDiffView>, name: &str, cx: &mut VisualTestContext) -> Vec<Drawn> {
    let rows = drawn(view, cx);
    let at = (rows.iter())
        .position(|row| matches!(row, Drawn::Header(header) if header.name == name))
        .unwrap_or_else(|| panic!("{name}'s header is drawn"));
    (rows[at + 1..].iter())
        .take_while(|row| !matches!(row, Drawn::Header(_)))
        .cloned()
        .collect()
}

pub(super) fn title(view: &Entity<CommitDiffView>, cx: &mut VisualTestContext) -> String {
    view.read_with(cx, |view, cx| view.tab_title(cx).to_string())
}

fn summary(view: &Entity<CommitDiffView>, cx: &mut VisualTestContext) -> Option<String> {
    view.read_with(cx, |view, _| view.seen().borrow().summary.clone())
}

#[gpui::test]
fn open_folder_compare_shows_the_changed_files(cx: &mut TestAppContext) {
    let (_dir, root, left, right) = folders();
    let (workbench, cx) = workbench(cx, &root);

    open_folders(&workbench, &left, &right, cx);

    let view = active_view(&workbench, cx).expect("the folder compare is shown");
    assert_eq!(
        sections(&view, cx),
        ["M changed.txt", "M img.bin", "D only_l.txt", "A only_r.txt"],
        "target/x is ignored and same.txt the same"
    );
    assert_eq!(title(&view, cx), "l ↔ r (4 files)");
    assert_eq!(
        summary(&view, cx).as_deref(),
        Some("2 modified, 1 added, 1 deleted, 1 identical")
    );

    let changed = header(&view, "changed.txt", cx);
    let counts: Vec<&str> = (changed.counts.iter())
        .map(|(text, _)| text.as_str())
        .collect();
    assert_eq!(counts, ["+1", "-1"], "counted from its diff once read");
    assert_eq!(changed.letter, 'M');
    // A side's glyph and text; `None` for a filler.
    type Cell = Option<(Option<&'static str>, String)>;
    let cells: Vec<[Cell; 2]> = rows_under(&view, "changed.txt", cx)
        .into_iter()
        .filter_map(|row| match row {
            Drawn::Pair(cells) => Some(cells.map(|cell| cell.map(|cell| (cell.glyph, cell.text)))),
            _ => None,
        })
        .collect();
    assert_eq!(
        cells,
        [[
            Some((Some("\u{2212}"), "before".to_owned())),
            Some((Some("+"), "after, and longer".to_owned())),
        ]]
    );

    let image = header(&view, "img.bin", cx);
    assert_eq!(image.note.as_deref(), Some("Binary file not shown"));
    assert_eq!(rows_under(&view, "img.bin", cx), [], "its header alone");
    assert_eq!(header(&view, "only_l.txt", cx).letter, 'D');
    assert_eq!(header(&view, "only_r.txt", cx).letter, 'A');
}

#[gpui::test]
fn refresh_rewalks(cx: &mut TestAppContext) {
    let (_dir, root, left, right) = folders();
    let (workbench, cx) = workbench(cx, &root);
    open_folders(&workbench, &left, &right, cx);
    let view = active_view(&workbench, cx).expect("the folder compare is shown");
    let diff = view.read_with(cx, |view, _| view.diff().clone());
    diff.update(cx, |diff, cx| diff.set_collapsed(2, true, cx));
    settle(cx);
    assert!(header(&view, "only_l.txt", cx).collapsed);

    write(&right.join("new.txt"), b"new\n");
    let refresh = cx.debug_bounds("icon-button:commit-diff-refresh");
    let refresh = refresh.expect("Refresh is drawn");
    cx.simulate_click(refresh.center(), Modifiers::none());
    settle(cx);

    assert_eq!(
        sections(&view, cx),
        [
            "M changed.txt",
            "M img.bin",
            "A new.txt",
            "D only_l.txt",
            "A only_r.txt"
        ]
    );
    assert_eq!(title(&view, cx), "l ↔ r (5 files)");
    assert_eq!(
        summary(&view, cx).as_deref(),
        Some("2 modified, 2 added, 1 deleted, 1 identical")
    );
    assert!(header(&view, "only_l.txt", cx).collapsed, "still collapsed");
    assert!(!header(&view, "new.txt", cx).collapsed);

    // Asked again with another tab shown: the open one is shown.
    open_file(&workbench, &right.join("new.txt"), cx);
    assert_eq!(active_view(&workbench, cx), None);
    open_folders(&workbench, &left, &right, cx);
    assert_eq!(active_view(&workbench, cx), Some(view.clone()));
    assert_eq!(views(&workbench, cx), [view]);
}

#[gpui::test]
fn open_compare_takes_two_folders(cx: &mut TestAppContext) {
    let (_dir, root, left, right) = folders();
    let (workbench, cx) = workbench(cx, &root);
    let has = |cx: &mut VisualTestContext| {
        workbench.read_with(cx, |workbench, cx| workbench.has_compare(&left, &right, cx))
    };
    assert!(!has(cx));

    let (l, r) = (left.clone(), right.clone());
    cx.update(|window, cx| {
        workbench
            .update(cx, |workbench, cx| workbench.open_compare(l, r, window, cx))
            .detach()
    });
    settle(cx);

    let view = active_view(&workbench, cx).expect("the folder compare is shown");
    assert_eq!(title(&view, cx), "l ↔ r (4 files)");
    assert!(has(cx), "--wait sees it");
    let reversed =
        workbench.read_with(cx, |workbench, cx| workbench.has_compare(&right, &left, cx));
    assert!(!reversed, "another pair");
    run_command("workbench.close_tab", cx);
    assert!(views(&workbench, cx).is_empty());
    assert!(!has(cx), "--wait sees it closed");
}

#[gpui::test]
fn a_remote_window_refuses_two_folders(cx: &mut TestAppContext) {
    let (workbench, cx, dir) = super::remote_no_ai::opened(cx, true);
    let root = dunce::canonicalize(dir.path()).unwrap();
    let (left, right) = (root.join("l"), root.join("r"));
    write(&left.join("a.txt"), b"a\n");
    write(&right.join("a.txt"), b"b\n");
    draw(cx);

    cx.update(|window, cx| {
        workbench
            .update(cx, |workbench, cx| {
                workbench.open_compare(left.clone(), right.clone(), window, cx)
            })
            .detach()
    });
    settle(cx);

    assert!(views(&workbench, cx).is_empty());
    let notice = "Comparing files isn't available in remote windows yet";
    assert!(toasts(&workbench, cx).contains(&notice.to_owned()));
}

#[gpui::test]
fn too_many_files_fails(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let root = dunce::canonicalize(dir.path()).unwrap();
    let (left, right) = (root.join("l"), root.join("r"));
    fs::create_dir_all(&left).unwrap();
    fs::create_dir_all(&right).unwrap();
    for ix in 0..=crate::folder_compare::MAX_FILES {
        fs::File::create(left.join(ix.to_string())).unwrap();
    }
    let (workbench, cx) = workbench(cx, &root);

    open_folders(&workbench, &left, &right, cx);

    let view = active_view(&workbench, cx).expect("the folder compare is shown");
    let message = view.read_with(cx, |view, cx| {
        view.diff()
            .read(cx)
            .message()
            .map(|message| message.to_string())
    });
    assert_eq!(
        message.as_deref(),
        Some("Too many files to compare (over 20,000)")
    );
    assert_eq!(sections(&view, cx), Vec::<String>::new());
    assert_eq!(summary(&view, cx), None);
    assert_eq!(title(&view, cx), "l ↔ r");
}

/// A folder, or a folder above it, swapped for a symlink after the listing
/// isn't followed: the texts read are under the folders walked (T2531
/// review F2).
#[cfg(unix)]
#[gpui::test]
fn a_folder_swapped_for_a_symlink_is_not_followed(cx: &mut TestAppContext) {
    use crate::workbench::git_commands::git_log::commit_diff::Texts;
    use gpui::AppContext as _;
    for swap_above in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let root = dunce::canonicalize(dir.path()).unwrap();
        let (left, right) = (root.join("l"), root.join("up/r"));
        // Enough sections ahead of zz.txt that it's read only once scrolled to.
        for ix in 0..60 {
            write(&left.join(format!("a{ix:02}.txt")), b"left\n");
            write(&right.join(format!("a{ix:02}.txt")), b"right\n");
        }
        write(&left.join("zz.txt"), b"left\n");
        write(&right.join("zz.txt"), b"right\n");
        let elsewhere = root.join("elsewhere");
        write(&elsewhere.join("r/zz.txt"), b"elsewhere\n");

        let diff = cx.new(|cx| {
            crate::workbench::git_commands::git_log::commit_diff::CommitDiff::folders(
                left.clone(),
                right.clone(),
                cx,
            )
        });
        cx.run_until_parked();
        let zz = diff.read_with(cx, |diff, _| {
            let sections = diff.sections();
            assert_eq!(sections.len(), 61);
            assert!(matches!(sections[60].texts, Texts::Unread));
            diff.rows().len()
        });

        let (swapped, target) = match swap_above {
            true => (root.join("up"), elsewhere.clone()),
            false => (right.clone(), elsewhere.join("r")),
        };
        fs::rename(&swapped, root.join("moved")).unwrap();
        std::os::unix::fs::symlink(&target, &swapped).unwrap();
        diff.update(cx, |diff, cx| diff.set_viewport(zz - 2..zz, cx));
        cx.run_until_parked();

        diff.read_with(cx, |diff, _| match &diff.sections()[60].texts {
            Texts::Failed(_) => {}
            other => panic!("zz.txt read through the symlink ({swap_above}): {other:?}"),
        });
    }
}
