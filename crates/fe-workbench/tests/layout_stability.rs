//! Layout is final on the first frame (T2119 motion 5): the status bar's
//! items never shuffle as the caret moves, a selection comes and goes or
//! the language server starts, and a project tree row in a git repository
//! keeps its name's bounds and ellipsis as statuses land, following a
//! repository made or removed while it shows.
//!
//! Each test compares element bounds before and after, by the bar's
//! `status-item:{id}` and the tree's `tree-label:{name}` debug selectors.

use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
    process::Command,
    sync::{Arc, Mutex, MutexGuard},
    time::{Duration, Instant},
};

use fe_git::ChangeKind;
use fe_gpui::{EditorSettings, EditorTheme, EditorView};
use fe_host::FsChange;
use fe_lsp::{
    LaunchCancel, ManualClock, ServerIo, ServerLauncher, ServerSpec,
    fake::{FakeLauncher, FakeServer, Script},
};
use fe_test_support::{draw, draw_refreshed};
use fe_workbench::{ConfigDirOverride, Launch, StatusItem, Workbench};
use gpui::{Bounds, Entity, Focusable as _, Pixels, TestAppContext, VisualTestContext, px};
use lsp_types::{MessageType, ShowMessageParams, notification::ShowMessage};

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

/// gopls on a fake, every other server not found.
struct Gopls(Arc<FakeLauncher>);

impl ServerLauncher for Gopls {
    fn launch(
        &self,
        spec: &ServerSpec,
        root: &Path,
        cancel: &LaunchCancel,
    ) -> io::Result<ServerIo> {
        match spec.name.as_str() {
            "gopls" => self.0.launch(spec, root, cancel),
            _ => Err(io::Error::new(io::ErrorKind::NotFound, "no such file")),
        }
    }
}

/// A workbench on `root`, its root trusted unless it's `None`, with no
/// config directory and gopls on `gopls`, focused.
fn workbench<'a>(
    root: Option<&Path>,
    gopls: &FakeServer,
    cx: &'a mut TestAppContext,
) -> (Entity<Workbench>, &'a mut VisualTestContext) {
    // Server threads wake the workbench's event loop.
    cx.executor().allow_parking();
    let launcher = Arc::new(Gopls(gopls.launcher()));
    cx.update(|cx| {
        fe_gpui::init(cx);
        fe_workbench::init(cx);
        fe_workbench::set_server_launcher(cx, launcher);
        cx.set_global(ConfigDirOverride(None));
    });
    let launch = Launch {
        root: root.map(Path::to_owned),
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

/// Trusts the workbench's root, so its language servers start.
fn trust(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) {
    workbench.update(cx, |workbench, cx| workbench.set_root_trust(true, cx));
    draw_refreshed(cx);
}

/// Opens `path` in the active pane, focused: its editor.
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
    let editor = workbench.read_with(cx, |workbench, cx| {
        workbench.active_editor(cx).expect("an editor").clone()
    });
    cx.update(|window, cx| window.focus(&editor.focus_handle(cx), cx));
    draw(cx);
    editor
}

/// Draws until `done` holds, waiting a little between frames for the
/// server's thread. Panics after 30 s, naming `what`.
fn until(what: &str, cx: &mut VisualTestContext, done: impl Fn(&mut VisualTestContext) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        draw(cx);
        if done(cx) {
            return;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// The language server's item's id (fe-workbench's `lsp::ITEM`).
const LSP: &str = "lsp";

/// Every item the bar may draw, by id: the built-in ones, the language
/// server's, the problem counts', the operation's and the bell's.
fn item_ids() -> Vec<&'static str> {
    vec![
        StatusItem::VIM_MODE,
        StatusItem::VIM_RECORDING,
        StatusItem::VIM_MESSAGE,
        StatusItem::CURSOR,
        StatusItem::INDENT,
        StatusItem::ENCODING,
        StatusItem::LINE_ENDING,
        StatusItem::LANGUAGE,
        StatusItem::AGENTS,
        StatusItem::NOTIFICATIONS,
        LSP,
        "problems",
        "problems.warnings",
        "config.problems",
        "status-operation",
    ]
}

/// The bounds of each item the last frame drew, by id.
fn drawn_items(cx: &mut VisualTestContext) -> BTreeMap<&'static str, Bounds<Pixels>> {
    (item_ids().into_iter())
        .filter_map(|id| {
            // `debug_bounds` takes a `&'static str`.
            let selector: &'static str = format!("status-item:{id}").leak();
            Some((id, cx.debug_bounds(selector)?))
        })
        .collect()
}

/// `items` less `id`'s.
fn others(
    mut items: BTreeMap<&'static str, Bounds<Pixels>>,
    id: &str,
) -> BTreeMap<&'static str, Bounds<Pixels>> {
    items.remove(id);
    items
}

/// A Go file 10000 lines long, its last line 130 characters.
fn long_go_file(dir: &Path) -> PathBuf {
    let mut text = String::from("package main\n");
    for _ in 1..9999 {
        text.push_str("//\n");
    }
    text.push_str(&format!("// {}\n", "x".repeat(127)));
    let path = dir.join("main.go");
    fs::write(&path, text).unwrap();
    path
}

/// The byte offset of 1-based `line` and `column` in `editor`'s text.
fn offset(
    editor: &Entity<EditorView>,
    line: usize,
    column: usize,
    cx: &VisualTestContext,
) -> usize {
    editor.read_with(cx, |view, _| {
        let text = view.model().text().to_string();
        let start: usize = (text.split_inclusive('\n').take(line - 1))
            .map(str::len)
            .sum();
        start + column - 1
    })
}

#[gpui::test]
fn the_caret_and_a_selection_move_no_item_but_by_the_cursors_first_growth(cx: &mut TestAppContext) {
    let _serial = serially();
    let dir = tempfile::tempdir().unwrap();
    let root = dunce::canonicalize(dir.path()).unwrap();
    let file = long_go_file(&root);
    // Never ready: its item stays left of the cursor's, where the
    // cursor's narrowing would move it.
    let gopls = FakeServer::new(Script {
        initialize: fe_lsp::fake::InitializeReply::Never,
        ..Script::default()
    });
    let (workbench, cx) = workbench(Some(&root), &gopls, cx);
    trust(&workbench, cx);
    let editor = open(&workbench, &file, cx);
    until("the language server's item", cx, |cx| {
        drawn_items(cx).contains_key(LSP)
    });

    let far = offset(&editor, 10000, 120, cx);
    let line_start = offset(&editor, 10000, 1, cx);
    // Each step: where the caret goes, and the selection it makes.
    let steps = [
        ("10000:120", far..far),
        ("1:1", 0..0),
        ("10000:120 again", far..far),
        ("1:1 again", 0..0),
        ("a selection", line_start..far),
        ("no selection", far..far),
        ("1:1 at last", 0..0),
        ("the selection again", line_start..far),
        ("1:1 once more", 0..0),
    ];
    let mut widest = drawn_items(cx)[StatusItem::CURSOR].size.width;
    let mut settled = others(drawn_items(cx), StatusItem::CURSOR);
    let mut grew = 0;
    for (step, range) in steps {
        editor.update(cx, |view, cx| {
            view.model_mut().select_range(range, false);
            cx.notify();
        });
        draw(cx);
        let items = drawn_items(cx);
        let width = items[StatusItem::CURSOR].size.width;
        let now = others(items, StatusItem::CURSOR);
        if width > widest {
            // Its first growth to this width may move its neighbours.
            widest = width;
            settled = now;
            grew += 1;
            continue;
        }
        assert_eq!(now, settled, "{step}: an item moved");
    }
    // Out to 10000:120, then out further with the selection.
    assert_eq!(grew, 2);
    let first = others(drawn_items(cx), StatusItem::CURSOR);
    assert!(first.contains_key(LSP), "{first:?}");
}

#[gpui::test]
fn the_language_server_starting_then_ready_then_failing_moves_no_other_item(
    cx: &mut TestAppContext,
) {
    let _serial = serially();
    let dir = tempfile::tempdir().unwrap();
    let root = dunce::canonicalize(dir.path()).unwrap();
    let file = root.join("main.go");
    fs::write(&file, "package main\n\nfunc main() {}\n").unwrap();
    // `initialize` answered once the test moves the fake's clock.
    let clock = Arc::new(ManualClock::new());
    let gopls = FakeServer::with_clock(
        Script {
            initialize_delay: Duration::from_secs(60),
            ..Script::default()
        },
        clock.clone(),
    );
    let (workbench, cx) = workbench(Some(&root), &gopls, cx);
    trust(&workbench, cx);
    open(&workbench, &file, cx);

    until("the server to be starting", cx, |cx| {
        drawn_items(cx).contains_key(LSP)
    });
    let starting = others(drawn_items(cx), LSP);
    assert!(starting.contains_key(StatusItem::CURSOR), "{starting:?}");

    // The status item can appear before the fake receives initialize.
    until("the initialize delay to be armed", cx, |_| {
        clock.sleeping().contains(&Duration::from_secs(60))
    });
    clock.advance(Duration::from_secs(61));
    until("the server to be ready", cx, |cx| {
        !drawn_items(cx).contains_key(LSP)
    });
    assert_eq!(drawn_items(cx), starting, "ready: an item moved");

    gopls.notify::<ShowMessage>(ShowMessageParams {
        typ: MessageType::ERROR,
        message: "gopls: failed to load the workspace's packages".into(),
    });
    until("the server's error", cx, |cx| {
        drawn_items(cx).contains_key(LSP)
    });
    assert_eq!(
        others(drawn_items(cx), LSP),
        starting,
        "an error: an item moved"
    );
}

/// A file name long enough to be cut short in any panel.
fn long_name() -> String {
    format!("{}.txt", "a_rather_long_file_name_".repeat(8))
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

/// The bounds of `name`'s row's label, once drawn.
fn label(name: &str, cx: &mut VisualTestContext) -> Bounds<Pixels> {
    let selector: &'static str = format!("tree-label:{name}").leak();
    until("the row", cx, |cx| cx.debug_bounds(selector).is_some());
    cx.debug_bounds(selector).unwrap()
}

fn badge_column(name: &str, cx: &mut VisualTestContext) -> Option<Bounds<Pixels>> {
    cx.debug_bounds(format!("tree-badge-column:{name}").leak())
}

#[gpui::test]
fn a_tree_row_in_a_repository_keeps_its_name_as_statuses_land(cx: &mut TestAppContext) {
    let _serial = serially();
    let dir = tempfile::tempdir().unwrap();
    let base = dunce::canonicalize(dir.path()).unwrap();
    let name = long_name();
    let (plain, repo) = (base.join("plain"), base.join("repo"));
    for root in [&plain, &repo] {
        fs::create_dir(root).unwrap();
        fs::write(root.join(&name), "text\n").unwrap();
    }
    git(&repo, &["init", "-q"]);
    // A `.git` that isn't git's makes no repository.
    fs::write(plain.join(".git"), "not a repository\n").unwrap();
    // Untrusted, so git reads nothing: the test hands the panel statuses.
    let gopls = FakeServer::new(Script::default());
    let (workbench, cx) = workbench(Some(&plain), &gopls, cx);

    // Outside a repository, no column is kept.
    let outside = label(&name, cx);
    assert_eq!(badge_column(&name, cx), None);

    cx.update(|window, cx| {
        workbench.update(cx, |workbench, cx| {
            workbench.set_root(repo.clone(), window, cx)
        })
    });
    draw_refreshed(cx);
    until("the repository's tree", cx, |cx| {
        badge_column(&name, cx).is_some()
    });
    let before = label(&name, cx);
    let column = badge_column(&name, cx).unwrap();
    assert!(column.size.width >= fe_ui::BADGE_COLUMN, "{column:?}");
    assert!(before.right() <= column.left(), "{before:?} {column:?}");
    assert!(before.right() < outside.right(), "{before:?} {outside:?}");
    // Cut short: far narrower than its 200 characters.
    assert!(before.size.width < px(600.), "{before:?}");

    let panel = workbench.read_with(cx, |workbench, _| workbench.panel().clone());
    panel.update(cx, |panel, cx| {
        panel.set_git_statuses([(PathBuf::from(&name), ChangeKind::Modified)], cx)
    });
    draw_refreshed(cx);
    let badge = cx
        .debug_bounds(format!("tree-badge:{name}").leak())
        .expect("the status's badge");
    assert_eq!(label(&name, cx), before, "the name moved");
    assert_eq!(badge_column(&name, cx), None);
    assert_eq!(badge.left(), column.left(), "{badge:?} {column:?}");
}

#[gpui::test]
fn a_repository_made_then_removed_while_the_tree_shows_keeps_then_frees_the_column(
    cx: &mut TestAppContext,
) {
    let _serial = serially();
    let dir = tempfile::tempdir().unwrap();
    let root = dunce::canonicalize(dir.path()).unwrap().join("project");
    let name = long_name();
    fs::create_dir(&root).unwrap();
    fs::write(root.join(&name), "text\n").unwrap();
    // An empty `.git` folder is no repository.
    fs::create_dir(root.join(".git")).unwrap();
    let gopls = FakeServer::new(Script::default());
    let (workbench, cx) = workbench(Some(&root), &gopls, cx);
    let outside = label(&name, cx);
    assert_eq!(badge_column(&name, cx), None);

    // Tests have no watcher: the test hands the panel its batches.
    let panel = workbench.read_with(cx, |workbench, _| workbench.panel().clone());
    let changed = |path: PathBuf, cx: &mut VisualTestContext| {
        panel.update(cx, |panel, cx| {
            panel.apply_fs_changes(&[FsChange::Path(path)], cx)
        });
        draw_refreshed(cx);
    };
    // Statuses say git found a repository, as one made above the root
    // would, unwatched: the column comes with them, in the same frame.
    panel.update(cx, |panel, cx| {
        panel.set_git_statuses([(PathBuf::from("other.txt"), ChangeKind::Added)], cx)
    });
    draw(cx);
    assert!(
        badge_column(&name, cx).is_some(),
        "the column with statuses"
    );
    panel.update(cx, |panel, cx| panel.set_git_statuses([], cx));
    until("the column gone with them", cx, |cx| {
        badge_column(&name, cx).is_none()
    });

    fs::remove_dir(root.join(".git")).unwrap();
    git(&root, &["init", "-q"]);
    changed(root.join(".git/HEAD"), cx);
    until("the column", cx, |cx| badge_column(&name, cx).is_some());
    let column = badge_column(&name, cx).unwrap();
    assert!(label(&name, cx).right() <= column.left());

    fs::remove_dir_all(root.join(".git")).unwrap();
    changed(root.join(".git"), cx);
    until("the column gone", cx, |cx| {
        badge_column(&name, cx).is_none()
    });
    assert_eq!(label(&name, cx), outside);
}

#[gpui::test]
fn a_repository_answer_asked_before_statuses_land_never_drops_the_column(cx: &mut TestAppContext) {
    let _serial = serially();
    let dir = tempfile::tempdir().unwrap();
    let base = dunce::canonicalize(dir.path()).unwrap();
    let name = long_name();
    let (repo, plain) = (base.join("repo"), base.join("plain"));
    for root in [&repo, &plain] {
        fs::create_dir(root).unwrap();
        fs::write(root.join(&name), "text\n").unwrap();
    }
    git(&repo, &["init", "-q"]);
    let gopls = FakeServer::new(Script::default());
    let (workbench, cx) = workbench(Some(&repo), &gopls, cx);
    label(&name, cx);
    until("the column", cx, |cx| badge_column(&name, cx).is_some());
    let statuses = || [(PathBuf::from("other.txt"), ChangeKind::Added)];

    // A check asked as `.git` goes, still out as statuses land: its "none"
    // comes after them, and is dropped.
    fs::remove_dir_all(repo.join(".git")).unwrap();
    let panel = workbench.read_with(cx, |workbench, _| workbench.panel().clone());
    panel.update(cx, |panel, cx| {
        panel.apply_fs_changes(&[FsChange::Path(repo.join(".git"))], cx);
        panel.set_git_statuses(statuses(), cx);
    });
    draw_refreshed(cx);
    assert!(badge_column(&name, cx).is_some(), "an older check's none");

    // The check that comes with the tree, asked as it opens, likewise.
    cx.update(|window, cx| {
        workbench.update(cx, |workbench, cx| {
            workbench.set_root(plain.clone(), window, cx);
            (workbench.panel()).update(cx, |panel, cx| panel.set_git_statuses(statuses(), cx));
        })
    });
    draw_refreshed(cx);
    label(&name, cx);
    assert!(
        badge_column(&name, cx).is_some(),
        "the opening check's none"
    );
}

#[cfg(unix)]
#[gpui::test]
fn a_symlinked_root_is_in_the_repository_its_target_is_in(cx: &mut TestAppContext) {
    let _serial = serially();
    let dir = tempfile::tempdir().unwrap();
    let base = dunce::canonicalize(dir.path()).unwrap();
    let name = long_name();
    let (repo, outside) = (base.join("repo"), base.join("outside"));
    for folder in [repo.join("sub"), outside.clone()] {
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join(&name), "text\n").unwrap();
    }
    git(&repo, &["init", "-q"]);
    // Into the repository from outside it, and out of it from inside.
    let (link_in, link_out) = (base.join("link_in"), repo.join("link_out"));
    std::os::unix::fs::symlink(repo.join("sub"), &link_in).unwrap();
    std::os::unix::fs::symlink(&outside, &link_out).unwrap();

    let gopls = FakeServer::new(Script::default());
    let (workbench, cx) = workbench(Some(&link_in), &gopls, cx);
    // The column's there on the tree's first frame, before any status.
    let before = label(&name, cx);
    let column = badge_column(&name, cx).expect("the column before statuses");
    assert!(before.right() <= column.left(), "{before:?} {column:?}");
    let panel = workbench.read_with(cx, |workbench, _| workbench.panel().clone());
    panel.update(cx, |panel, cx| {
        panel.set_git_statuses([(PathBuf::from(&name), ChangeKind::Modified)], cx)
    });
    draw_refreshed(cx);
    assert_eq!(label(&name, cx), before, "the name moved");

    cx.update(|window, cx| {
        workbench.update(cx, |workbench, cx| {
            workbench.set_root(link_out.clone(), window, cx)
        })
    });
    draw_refreshed(cx);
    label(&name, cx);
    assert_eq!(
        badge_column(&name, cx),
        None,
        "a column outside a repository"
    );
}
