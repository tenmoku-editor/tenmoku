// SPDX-License-Identifier: Apache-2.0

//! A folder symlink along a path an app lists with
//! [`kiln::Config::extension_files`] is part of what's checked: pointing it
//! elsewhere is a change the app hears of, even when no file it leads to
//! changes, between empty folders or between folders whose files are the
//! same files.
#![cfg(unix)]

use std::{cell::Cell, fs, os::unix::fs::symlink, path::Path, rc::Rc};

use gpui::TestAppContext;
use kiln::{
    Config,
    core::{ApiVersion, extension::MANIFEST_FILE},
    platform::config::{BatchSender, batch_channel},
};

mod notes {
    kiln::commands!(
        notes,
        [
            /// New Note
            NewNote,
        ]
    );
}

/// An app with one extension, `acme.one`, in `root`, listing `listed`,
/// counting the calls to `on_extensions`.
fn app(root: &Path, listed: &'static str) -> (Config, BatchSender, Rc<Cell<usize>>) {
    let dir = root.join("one");
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join(MANIFEST_FILE),
        "id = \"acme.one\"\nname = \"one\"\nversion = \"1.0.0\"\nlicense = \"MIT\"\n\n\
         [engine]\nnotes = \"1.0\"\n",
    )
    .unwrap();
    let calls = Rc::new(Cell::new(0));
    let (sender, batches) = batch_channel();
    let config = Config::new("com.example.Notes", "Notes")
        .commands(notes::register)
        .extensions(root, "notes", ApiVersion { major: 1, minor: 0 })
        .extension_files(move |_| vec![listed.into()])
        .on_extensions({
            let calls = calls.clone();
            move |_, _| calls.set(calls.get() + 1)
        })
        .watch_with(batches);
    (config, sender, calls)
}

/// Points the symlink `link` at `target`.
fn relink(link: &Path, target: &Path) {
    let _ = fs::remove_file(link);
    symlink(target, link).unwrap();
}

/// Sends a batch naming `root`, as the watcher would, and lets it settle:
/// the calls to `on_extensions` so far.
fn reload(
    root: &Path,
    sender: &BatchSender,
    calls: &Cell<usize>,
    cx: &mut TestAppContext,
) -> usize {
    sender.send(vec![root.to_owned()]);
    cx.run_until_parked();
    calls.get()
}

#[gpui::test]
fn a_link_between_empty_folders_is_a_change(cx: &mut TestAppContext) {
    let state = tempfile::tempdir().unwrap();
    let root = state.path().join("extensions");
    let (config, sender, calls) = app(&root, "mods/pkg");
    let mods = root.join("one/mods");
    fs::create_dir_all(mods.join("empty1")).unwrap();
    fs::create_dir_all(mods.join("empty2")).unwrap();
    relink(&mods.join("pkg"), &mods.join("empty1"));
    cx.update(|cx| kiln::init(cx, config));
    cx.run_until_parked();
    assert_eq!(calls.get(), 1);

    // Nothing changed: nothing's called.
    assert_eq!(reload(&root, &sender, &calls, cx), 1);

    // Pointed at another empty folder, nothing it leads to is a file, yet
    // it's a change.
    relink(&mods.join("pkg"), &mods.join("empty2"));
    assert_eq!(reload(&root, &sender, &calls, cx), 2);
    // And that's the new baseline.
    assert_eq!(reload(&root, &sender, &calls, cx), 2);
    // Pointed back, a change again.
    relink(&mods.join("pkg"), &mods.join("empty1"));
    assert_eq!(reload(&root, &sender, &calls, cx), 3);
}

#[gpui::test]
fn a_link_between_folders_of_the_same_files_is_a_change(cx: &mut TestAppContext) {
    let state = tempfile::tempdir().unwrap();
    let root = state.path().join("extensions");
    // The listed file through the link is the same canonical file either way.
    let (config, sender, calls) = app(&root, "mods/pkg/m.py");
    let mods = root.join("one/mods");
    fs::create_dir_all(mods.join("shared")).unwrap();
    fs::write(mods.join("shared/m.py"), "M = 1\n").unwrap();
    for folder in ["same1", "same2"] {
        fs::create_dir_all(mods.join(folder)).unwrap();
        symlink(mods.join("shared/m.py"), mods.join(folder).join("m.py")).unwrap();
    }
    relink(&mods.join("pkg"), &mods.join("same1"));
    cx.update(|cx| kiln::init(cx, config));
    cx.run_until_parked();
    assert_eq!(calls.get(), 1);
    assert_eq!(reload(&root, &sender, &calls, cx), 1);

    relink(&mods.join("pkg"), &mods.join("same2"));
    assert_eq!(reload(&root, &sender, &calls, cx), 2);
    assert_eq!(reload(&root, &sender, &calls, cx), 2);
}

#[gpui::test]
fn a_link_inside_a_links_target_is_part_of_the_check(cx: &mut TestAppContext) {
    let state = tempfile::tempdir().unwrap();
    let root = state.path().join("extensions");
    // `pkg` leads to `targets/current`, itself a link, relative, to an
    // empty folder: only resolving `pkg` reaches it.
    let (config, sender, calls) = app(&root, "mods/pkg");
    let mods = root.join("one/mods");
    for folder in ["empty1", "empty2", "targets"] {
        fs::create_dir_all(mods.join(folder)).unwrap();
    }
    symlink("../empty1", mods.join("targets/current")).unwrap();
    symlink("targets/current", mods.join("pkg")).unwrap();
    cx.update(|cx| kiln::init(cx, config));
    cx.run_until_parked();
    assert_eq!(calls.get(), 1);
    assert_eq!(reload(&root, &sender, &calls, cx), 1);

    // The inner link pointed elsewhere.
    fs::remove_file(mods.join("targets/current")).unwrap();
    symlink("../empty2", mods.join("targets/current")).unwrap();
    assert_eq!(reload(&root, &sender, &calls, cx), 2);
    // Pointed at the same folder another way: a different mapping, a change.
    fs::remove_file(mods.join("targets/current")).unwrap();
    symlink("./../empty2", mods.join("targets/current")).unwrap();
    assert_eq!(reload(&root, &sender, &calls, cx), 3);
    assert_eq!(reload(&root, &sender, &calls, cx), 3);

    // A loop ends.
    fs::remove_file(mods.join("targets/current")).unwrap();
    symlink("current", mods.join("targets/current")).unwrap();
    assert_eq!(reload(&root, &sender, &calls, cx), 4);
}

#[gpui::test]
fn a_link_leading_outside_the_extension_is_part_of_the_check(cx: &mut TestAppContext) {
    let state = tempfile::tempdir().unwrap();
    let root = state.path().join("extensions");
    let (config, sender, calls) = app(&root, "mods/out");
    let mods = root.join("one/mods");
    fs::create_dir_all(&mods).unwrap();
    let elsewhere = state.path().join("elsewhere");
    for folder in ["one", "two"] {
        fs::create_dir_all(elsewhere.join(folder)).unwrap();
    }
    relink(&mods.join("out"), &elsewhere.join("one"));
    cx.update(|cx| kiln::init(cx, config));
    cx.run_until_parked();
    assert_eq!(calls.get(), 1);
    assert_eq!(reload(&root, &sender, &calls, cx), 1);

    relink(&mods.join("out"), &elsewhere.join("two"));
    assert_eq!(reload(&root, &sender, &calls, cx), 2);
}

#[test]
fn every_mapping_on_the_way_is_listed() {
    let state = tempfile::tempdir().unwrap();
    let dir = state.path();
    fs::create_dir_all(dir.join("real/inner")).unwrap();
    fs::create_dir_all(dir.join("hop")).unwrap();
    symlink("../real", dir.join("hop/real")).unwrap();
    symlink("hop/real", dir.join("a")).unwrap();
    symlink("inner", dir.join("real/in")).unwrap();
    let links = kiln::extensions::symlinks_along(dir, Path::new("a/in"));
    assert_eq!(
        links,
        [
            (dir.join("a"), "hop/real".into()),
            (dir.join("hop/real"), "../real".into()),
            (dir.join("real/in"), "inner".into()),
        ]
    );
    // A loop stops.
    symlink("loop", dir.join("loop")).unwrap();
    let looped = kiln::extensions::symlinks_along(dir, Path::new("loop/x"));
    assert!(looped.len() <= 41, "{}", looped.len());
}
