//! Discarding untracked files: they're moved to the Trash (the test trash
//! here), deleted only in a remote window, on repositories built with the
//! `git` CLI in temporary directories.

use std::{
    fs,
    path::{Path, PathBuf},
};

use fe_gpui::{EditorSettings, EditorTheme};
use fe_project::fs_ops::testing::trashed;
use gpui::{Entity, Focusable as _, TestAppContext, VisualTestContext};

use crate::{
    Launch, Workbench,
    tests::{draw, git, no_servers, ssh, toasts, trust},
};

/// A repository with `tracked.rs` and `sub/kept.rs` committed, then
/// `tracked.rs` changed and each of `untracked` added.
fn fixture(untracked: &[&str]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    git(root, &["init", "-q"]);
    fs::create_dir(root.join("sub")).unwrap();
    fs::write(root.join("sub/kept.rs"), "kept\n").unwrap();
    fs::write(root.join("tracked.rs"), "index\n").unwrap();
    git(root, &["add", "."]);
    git(root, &["commit", "-q", "-m", "init"]);
    fs::write(root.join("tracked.rs"), "working\n").unwrap();
    for name in untracked {
        fs::write(root.join(name), "new\n").unwrap();
    }
    dir
}

/// A trusted window of a workbench rooted at `root`, on this machine or,
/// if `remote`, as if on an ssh host.
fn window<'a>(
    cx: &'a mut TestAppContext,
    root: &Path,
    remote: bool,
) -> (Entity<Workbench>, &'a mut VisualTestContext) {
    cx.update(|cx| {
        fe_gpui::init(cx);
        crate::init(cx);
    });
    cx.update(no_servers);
    let location = remote.then(|| ssh(root));
    let launch = Launch {
        root: Some(root.to_owned()),
        file: None,
    };
    let (workbench, cx) = cx.add_window_view(move |window, cx| {
        let theme = EditorTheme::default_dark(cx);
        let settings = EditorSettings::default();
        match location {
            Some(location) => {
                let hosts = crate::local_hosts();
                Workbench::with_location(launch, Some(location), hosts, theme, settings, window, cx)
            }
            None => Workbench::new(launch, theme, settings, window, cx),
        }
    });
    cx.update(|window, _| window.activate_window());
    cx.update(|window, cx| window.focus(&workbench.focus_handle(cx), cx));
    draw(cx);
    trust(&workbench, cx);
    (workbench, cx)
}

/// Asks to discard `names`, files under `root`: the question and detail.
fn ask(
    workbench: &Entity<Workbench>,
    root: &Path,
    names: &[&str],
    cx: &mut VisualTestContext,
) -> (String, String) {
    let paths: Vec<PathBuf> = names.iter().map(|name| root.join(name)).collect();
    cx.update(|window, cx| {
        workbench.update(cx, |workbench, cx| {
            workbench.discard(paths, None, window, cx)
        })
    });
    draw(cx);
    cx.pending_prompt().expect("a question")
}

fn answer(button: &str, cx: &mut VisualTestContext) {
    cx.simulate_prompt_answer(button);
    draw(cx);
}

#[gpui::test]
fn untracked_file_goes_to_the_trash(cx: &mut TestAppContext) {
    // A name no other test trashes: the test trash is the process's.
    let name = "discard_one.rs";
    let dir = fixture(&[name]);
    let root = dir.path();
    let (workbench, cx) = window(cx, root, false);

    let asked = ask(&workbench, root, &[name], cx);
    assert_eq!(asked, (format!("Move {name} to the Trash?"), String::new()));
    answer("Cancel", cx);
    assert!(root.join(name).exists());

    ask(&workbench, root, &[name], cx);
    answer("Move to Trash", cx);
    assert!(!root.join(name).exists());
    let [found] = &trashed(name)[..] else {
        panic!("{:?}", trashed(name));
    };
    assert_eq!(fs::read_to_string(found).unwrap(), "new\n");
    assert_eq!(toasts(&workbench, cx), Vec::<String>::new());
}

#[gpui::test]
fn a_mix_restores_tracked_files_and_trashes_untracked_ones(cx: &mut TestAppContext) {
    let names = ["discard_mix_a.rs", "sub/discard_mix_b.rs"];
    let dir = fixture(&names);
    let root = dir.path();
    let (workbench, cx) = window(cx, root, false);

    let asked = ask(&workbench, root, &["tracked.rs", names[0], names[1]], cx);
    let question = "Discard changes in 3 files, moving untracked ones to the Trash?";
    assert_eq!(asked, (question.to_owned(), String::new()));
    answer("Move to Trash", cx);
    assert_eq!(
        fs::read_to_string(root.join("tracked.rs")).unwrap(),
        "index\n"
    );
    for name in names {
        assert!(!root.join(name).exists(), "{name}");
        let name = Path::new(name).file_name().unwrap();
        assert_eq!(trashed(name).len(), 1, "{name:?}");
    }
    assert_eq!(toasts(&workbench, cx), Vec::<String>::new());
}

#[gpui::test]
fn several_untracked_files_are_asked_about_together(cx: &mut TestAppContext) {
    let names = ["discard_two_a.rs", "discard_two_b.rs"];
    let dir = fixture(&names);
    let root = dir.path();
    let (workbench, cx) = window(cx, root, false);

    let asked = ask(&workbench, root, &names, cx);
    assert_eq!(
        asked,
        ("Move 2 files to the Trash?".to_owned(), String::new())
    );
    answer("Move to Trash", cx);
    for name in names {
        assert!(!root.join(name).exists(), "{name}");
        assert_eq!(trashed(name).len(), 1, "{name}");
    }
}

/// A folder that can't be written in: its files can't be moved out.
#[cfg(unix)]
#[gpui::test]
fn a_failed_trash_says_so_and_leaves_the_file(cx: &mut TestAppContext) {
    use std::os::unix::fs::PermissionsExt as _;

    let name = "sub/discard_stuck.rs";
    let dir = fixture(&[name]);
    let root = dir.path();
    let (workbench, cx) = window(cx, root, false);
    ask(&workbench, root, &[name], cx);

    let mode = |mode| fs::set_permissions(root.join("sub"), fs::Permissions::from_mode(mode));
    mode(0o555).unwrap();
    answer("Move to Trash", cx);
    mode(0o755).unwrap();

    assert_eq!(fs::read_to_string(root.join(name)).unwrap(), "new\n");
    assert!(trashed("discard_stuck.rs").is_empty());
    let shown = toasts(&workbench, cx);
    assert!(
        matches!(&shown[..], [toast] if toast.starts_with("Can't move to the Trash: ")),
        "{shown:?}"
    );
}

#[gpui::test]
fn a_remote_window_deletes(cx: &mut TestAppContext) {
    let name = "discard_remote.rs";
    let dir = fixture(&[name]);
    // As the remote location names it.
    let root = dunce::canonicalize(dir.path()).unwrap();
    let (workbench, cx) = window(cx, &root, true);

    let asked = ask(&workbench, &root, &[name], cx);
    assert_eq!(
        asked,
        (
            format!("Are you sure you want to DELETE {name}?"),
            "This is IRREVERSIBLE! This file will be FOREVER LOST if you proceed.".to_owned()
        )
    );
    answer("Delete File", cx);
    assert!(!root.join(name).exists());
    assert!(trashed(name).is_empty());
}

/// An untracked link discarded is the link: what it points to stays, and a
/// dangling one goes too.
#[cfg(unix)]
#[gpui::test]
fn an_untracked_link_is_trashed_not_its_target(cx: &mut TestAppContext) {
    let names = ["discard_link.rs", "discard_dangling.rs"];
    let dir = fixture(&[]);
    let root = dir.path();
    let outside = tempfile::tempdir().unwrap();
    let target = outside.path().join("target.rs");
    fs::write(&target, "outside\n").unwrap();
    std::os::unix::fs::symlink(&target, root.join(names[0])).unwrap();
    std::os::unix::fs::symlink("nowhere", root.join(names[1])).unwrap();
    let (workbench, cx) = window(cx, root, false);

    ask(&workbench, root, &names, cx);
    answer("Move to Trash", cx);
    for name in names {
        assert!(root.join(name).symlink_metadata().is_err(), "{name}");
        assert_eq!(trashed(name).len(), 1, "{name}");
    }
    assert_eq!(fs::read_to_string(&target).unwrap(), "outside\n");
    assert_eq!(toasts(&workbench, cx), Vec::<String>::new());
}
