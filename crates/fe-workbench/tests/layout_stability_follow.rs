//! What `layout_stability.rs` leaves between frames and outside the root:
//! the status bar's widest widths settle afresh after switches away and
//! back that no frame drew, a repository made above the root has the
//! tree's badge column before its statuses land, and a symlink `HEAD`
//! reserves one only as git takes it.

use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::{Mutex, MutexGuard},
    time::{Duration, Instant},
};

use fe_command::Invocation;
use fe_git::ChangeKind;
use fe_gpui::{EditorSettings, EditorTheme, EditorView, commands::RunCommand};
use fe_test_support::{draw, draw_refreshed};
use fe_workbench::{ConfigDirOverride, Launch, Pane, StatusItem, Workbench};
use gpui::{Bounds, Entity, Focusable as _, Pixels, TestAppContext, VisualTestContext};

static SERIAL: Mutex<()> = Mutex::new(());

/// Runs the rest of a test with no other of this binary running and
/// nothing in the environment naming a config directory.
fn serially() -> MutexGuard<'static, ()> {
    let guard = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    for var in [
        "TENMOKU_CONFIG_DIR",
        "FASTEDIT_CONFIG_DIR",
        "XDG_CONFIG_HOME",
        "HOME",
        "APPDATA",
        "USERPROFILE",
    ] {
        // SAFETY: every test takes the lock before it starts gpui, so no
        // other thread is running to read the environment.
        unsafe { std::env::remove_var(var) };
    }
    guard
}

/// A workbench on `root`, untrusted, so that neither a server nor git
/// runs, with no config directory, focused.
fn workbench<'a>(
    root: &Path,
    cx: &'a mut TestAppContext,
) -> (Entity<Workbench>, &'a mut VisualTestContext) {
    cx.update(|cx| {
        fe_gpui::init(cx);
        fe_workbench::init(cx);
        cx.set_global(ConfigDirOverride(None));
    });
    let launch = Launch {
        root: Some(root.to_owned()),
        file: None,
    };
    let (workbench, cx) = cx.add_window_view(move |window, cx| {
        let theme = EditorTheme::default_dark(cx);
        Workbench::new(launch, theme, EditorSettings::default(), window, cx)
    });
    cx.update(|window, cx| {
        window.activate_window();
        window.focus(&workbench.focus_handle(cx), cx);
    });
    draw_refreshed(cx);
    (workbench, cx)
}

/// Opens `path` in the active pane: its editor.
fn open(
    workbench: &Entity<Workbench>,
    path: &Path,
    cx: &mut VisualTestContext,
) -> Entity<EditorView> {
    let path = path.to_owned();
    cx.update(|window, cx| {
        workbench.update(cx, |workbench, cx| {
            workbench.open_document(path, window, cx)
        });
    });
    draw_refreshed(cx);
    workbench.read_with(cx, |workbench, cx| {
        workbench.active_editor(cx).expect("an editor").clone()
    })
}

fn active_pane(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) -> Entity<Pane> {
    workbench.read_with(cx, |workbench, cx| {
        workbench.workspace().read(cx).active_pane().clone()
    })
}

/// Puts `editor`'s caret at byte `at`, and draws.
fn caret(editor: &Entity<EditorView>, at: usize, cx: &mut VisualTestContext) {
    editor.update(cx, |view, cx| {
        view.model_mut().select_range(at..at, false);
        cx.notify();
    });
    draw(cx);
}

/// The widths of the cursor item's entry and of the slot it's drawn in.
fn cursor_widths(cx: &mut VisualTestContext) -> (Pixels, Pixels) {
    let mut width = |what: &str| {
        let selector: &'static str = format!("status-{what}:{}", StatusItem::CURSOR).leak();
        cx.debug_bounds(selector).expect(selector).size.width
    };
    (width("item"), width("slot"))
}

/// Has the cursor item in `editor` grow and narrow again, its slot staying
/// wide: the narrow entry's width.
fn widen_the_cursor(editor: &Entity<EditorView>, cx: &mut VisualTestContext) -> Pixels {
    let end = editor.read_with(cx, |view, _| view.model().text().to_string().len());
    caret(editor, end, cx);
    let (wide, _) = cursor_widths(cx);
    caret(editor, 0, cx);
    let (entry, slot) = cursor_widths(cx);
    assert!(entry < wide, "{entry:?} {wide:?}");
    assert_eq!(slot, wide, "the widest width is kept");
    entry
}

/// A file of many long lines, so its end's `Ln, Col` is far wider than its
/// start's.
fn long_file(dir: &Path, name: &str) -> PathBuf {
    let mut text = "\n".repeat(9999);
    text.push_str(&"x".repeat(200));
    let path = dir.join(name);
    fs::write(&path, text).unwrap();
    path
}

#[gpui::test]
fn a_tab_switched_away_and_back_between_frames_settles_widths_afresh(cx: &mut TestAppContext) {
    let _serial = serially();
    let dir = tempfile::tempdir().unwrap();
    let root = dunce::canonicalize(dir.path()).unwrap();
    let (a, b) = (long_file(&root, "a.txt"), long_file(&root, "b.txt"));
    let (workbench, cx) = workbench(&root, cx);
    open(&workbench, &b, cx);
    let editor = open(&workbench, &a, cx);
    let pane = active_pane(&workbench, cx);
    let narrow = widen_the_cursor(&editor, cx);

    // To `b.txt` and back in one update: no frame draws `b.txt`.
    cx.update(|window, cx| {
        pane.update(cx, |pane, cx| {
            let shown = pane.active().unwrap();
            pane.activate_at(1 - shown, window, cx);
            pane.activate_at(shown, window, cx);
        });
    });
    draw(cx);
    assert_eq!(cursor_widths(cx), (narrow, narrow));

    // Showing the tab shown again is no switch.
    let narrow = widen_the_cursor(&editor, cx);
    let wide = cursor_widths(cx).1;
    cx.update(|window, cx| {
        pane.update(cx, |pane, cx| {
            pane.activate_at(pane.active().unwrap(), window, cx);
            cx.notify();
        });
    });
    draw_refreshed(cx);
    assert_eq!(cursor_widths(cx), (narrow, wide));
}

#[gpui::test]
fn a_pane_switched_away_and_back_between_frames_settles_widths_afresh(cx: &mut TestAppContext) {
    let _serial = serially();
    let dir = tempfile::tempdir().unwrap();
    let root = dunce::canonicalize(dir.path()).unwrap();
    let a = long_file(&root, "a.txt");
    let (workbench, cx) = workbench(&root, cx);
    open(&workbench, &a, cx);
    let left = active_pane(&workbench, cx);
    let split = RunCommand(Invocation::of("pane.split_right").unwrap());
    cx.update(|window, cx| window.dispatch_action(Box::new(split), cx));
    draw_refreshed(cx);
    let right = active_pane(&workbench, cx);
    assert_ne!(left, right);
    let editor = right.read_with(cx, |pane, _| pane.active_editor().unwrap().clone());
    let narrow = widen_the_cursor(&editor, cx);

    cx.update(|window, cx| {
        let workspace = workbench.read(cx).workspace().clone();
        workspace.update(cx, |workspace, cx| {
            workspace.activate(left.clone(), window, cx);
            workspace.activate(right.clone(), window, cx);
        });
    });
    draw(cx);
    assert_eq!(cursor_widths(cx), (narrow, narrow));
}

/// Runs `git` in `dir`, with the developer's own config shut out.
fn git(dir: &Path, args: &[&str]) {
    let status = Command::new("git")
        .args(["-c", "init.defaultBranch=main"])
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .status()
        .expect("git runs");
    assert!(status.success(), "git {args:?}");
}

/// A file name long enough to be cut short in any panel.
fn long_name() -> String {
    format!("{}.txt", "a_rather_long_file_name_".repeat(8))
}

/// A folder `project` under `base` holding the long-named file.
fn project(base: &Path) -> PathBuf {
    let root = base.join("project");
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join(long_name()), "text\n").unwrap();
    root
}

/// The bounds of the long name's label, once drawn.
fn label(cx: &mut VisualTestContext) -> Bounds<Pixels> {
    let selector: &'static str = format!("tree-label:{}", long_name()).leak();
    draw(cx);
    cx.debug_bounds(selector).expect("the row")
}

fn has_badge_column(cx: &mut VisualTestContext) -> bool {
    let selector: &'static str = format!("tree-badge-column:{}", long_name()).leak();
    cx.debug_bounds(selector).is_some()
}

fn has_badge(cx: &mut VisualTestContext) -> bool {
    let selector: &'static str = format!("tree-badge:{}", long_name()).leak();
    cx.debug_bounds(selector).is_some()
}

/// Lets time pass, as the tree's asks about its repository need, until the
/// badge column is there, or gone: whether it got so.
fn column_becomes(there: bool, cx: &mut VisualTestContext) -> bool {
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        cx.executor().advance_clock(Duration::from_secs(1));
        draw(cx);
        if has_badge_column(cx) == there {
            return true;
        }
    }
    false
}

#[gpui::test]
fn a_repository_made_above_the_root_has_the_column_before_its_statuses(cx: &mut TestAppContext) {
    let _serial = serially();
    let dir = tempfile::tempdir().unwrap();
    let base = dunce::canonicalize(dir.path()).unwrap();
    let root = project(&base);
    let (workbench, cx) = workbench(&root, cx);
    let outside = label(cx);
    assert!(!has_badge_column(cx));

    // Nothing under the root changes, and no statuses come.
    git(&base, &["init", "-q"]);
    assert!(column_becomes(true, cx), "no column");
    let before = label(cx);
    assert!(before.right() < outside.right(), "{before:?} {outside:?}");

    let panel = workbench.read_with(cx, |workbench, _| workbench.panel().clone());
    panel.update(cx, |panel, cx| {
        panel.set_git_statuses([(PathBuf::from(long_name()), ChangeKind::Untracked)], cx)
    });
    draw_refreshed(cx);
    assert_eq!(label(cx), before, "the name moved");

    // And removed again, once no statuses show.
    panel.update(cx, |panel, cx| panel.set_git_statuses([], cx));
    fs::remove_dir_all(base.join(".git")).unwrap();
    assert!(column_becomes(false, cx), "the column stayed");
    assert_eq!(label(cx), outside);
}

/// A change under the root, before any poll or statuses, asks about the
/// repository ahead of the status refresh it starts.
#[gpui::test]
fn a_change_under_the_root_finds_a_repository_above_it_before_statuses(cx: &mut TestAppContext) {
    let _serial = serially();
    let dir = tempfile::tempdir().unwrap();
    let base = dunce::canonicalize(dir.path()).unwrap();
    let root = project(&base);
    let (workbench, cx) = workbench(&root, cx);
    let outside = label(cx);
    assert!(!has_badge_column(cx));

    git(&base, &["init", "-q"]);
    let panel = workbench.read_with(cx, |workbench, _| workbench.panel().clone());
    let touched = root.join(long_name());
    fs::write(&touched, "x").unwrap();
    panel.update(cx, |panel, cx| {
        panel.apply_fs_changes(&[fe_project::FsChange::Path(touched.clone())], cx)
    });
    // Far short of the poll's interval.
    for _ in 0..20 {
        cx.executor().advance_clock(Duration::from_millis(50));
        draw(cx);
    }
    assert!(has_badge_column(cx), "no column before the poll");
    let before = label(cx);
    assert!(before.right() < outside.right(), "{before:?} {outside:?}");

    panel.update(cx, |panel, cx| {
        panel.set_git_statuses([(PathBuf::from(long_name()), ChangeKind::Untracked)], cx)
    });
    draw_refreshed(cx);
    assert_eq!(label(cx), before, "the name moved");
}

/// Statuses that land first, with no poll or change before them: the
/// name sits left of the column its badge then fills.
#[gpui::test]
fn statuses_landing_first_wait_a_frame_for_the_column(cx: &mut TestAppContext) {
    let _serial = serially();
    let dir = tempfile::tempdir().unwrap();
    let base = dunce::canonicalize(dir.path()).unwrap();
    let root = project(&base);
    let (workbench, cx) = workbench(&root, cx);
    let outside = label(cx);
    git(&base, &["init", "-q"]);

    let panel = workbench.read_with(cx, |workbench, _| workbench.panel().clone());
    panel.update(cx, |panel, cx| {
        panel.set_git_statuses([(PathBuf::from(long_name()), ChangeKind::Untracked)], cx)
    });
    for _ in 0..3 {
        draw(cx);
    }
    assert!(has_badge(cx), "the status never showed");
    // Nothing moved as it landed: the name is where the column put it.
    let after = label(cx);
    assert!(after.right() < outside.right(), "{after:?} {outside:?}");
    let column_left = cx
        .debug_bounds(format!("tree-badge:{}", long_name()).leak())
        .unwrap()
        .left();
    assert!(after.right() <= column_left, "{after:?}");
}

/// Through a local window's own hosts: git takes a symlink `HEAD` only for
/// a target under `refs/`, there or not.
#[cfg(unix)]
#[gpui::test]
fn a_dangling_head_symlink_outside_refs_reserves_no_column(cx: &mut TestAppContext) {
    let _serial = serially();
    let dir = tempfile::tempdir().unwrap();
    let base = dunce::canonicalize(dir.path()).unwrap();
    let root = project(&base);
    for folder in [".git/objects", ".git/refs"] {
        fs::create_dir_all(root.join(folder)).unwrap();
    }
    let head = root.join(".git/HEAD");
    std::os::unix::fs::symlink("elsewhere/main", &head).unwrap();
    let (_workbench, cx) = workbench(&root, cx);
    label(cx);
    assert!(!has_badge_column(cx), "a column outside a repository");

    // An unborn branch's, which git takes.
    fs::remove_file(&head).unwrap();
    std::os::unix::fs::symlink("refs/heads/main", &head).unwrap();
    assert!(column_becomes(true, cx), "no column");
}
