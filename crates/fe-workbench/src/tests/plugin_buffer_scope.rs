//! The buffers plugins reach ([`crate::plugin_bridge::open_editors`]): only
//! those of a file inside a trusted window's root, where it leads, and the
//! untitled ones of a trusted window, as a plugin's `fs` grant reaches only
//! those roots. Any other has no id, so a plugin can't read or edit it and
//! hears none of its events; untrusting a root takes its buffers' ids away
//! as closing them does.

use std::{
    fs,
    path::{Path, PathBuf},
};

use fe_gpui::EditorView;
use gpui::{Entity, TestAppContext, VisualTestContext};
use kiln_plugin::{events::HostEvent, limits::Limits};

use super::{draw, open_root, open_trusted_root, run_command};
use crate::{
    Workbench,
    plugin_bridge::{open_editors, snapshot},
    plugin_events::{self, Inbox},
};

/// A folder holding `name`.
fn folder(name: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join(name), format!("{name}\n")).unwrap();
    dir
}

/// Opens `path` in `workbench`'s active pane.
fn open(workbench: &Entity<Workbench>, path: PathBuf, cx: &mut VisualTestContext) {
    let pane = cx.update(|_, cx| workbench.read(cx).pane().clone());
    cx.update(|window, cx| pane.update(cx, |pane, cx| pane.open(path, window, cx)));
    draw(cx);
}

/// The buffers plugins reach: each one's id and the file of the editor
/// listed for it, if it has one.
fn listed(cx: &mut VisualTestContext) -> Vec<(u64, Option<PathBuf>)> {
    // Outside the window's update, where its workbench can be read.
    cx.cx.update(|cx| {
        (open_editors(cx).into_iter())
            .map(|(id, _, editor)| (id, path(&editor, cx)))
            .collect()
    })
}

fn path(editor: &Entity<EditorView>, cx: &gpui::App) -> Option<PathBuf> {
    editor.read(cx).model().path().map(Path::to_owned)
}

fn set_trust(workbench: &Entity<Workbench>, trusted: bool, cx: &mut VisualTestContext) {
    cx.update(|_, cx| workbench.update(cx, |workbench, cx| workbench.set_root_trust(trusted, cx)));
    draw(cx);
}

#[gpui::test]
fn a_buffer_outside_a_trusted_root_is_not_listed_to_plugins(cx: &mut TestAppContext) {
    let root = folder("in.rs");
    let elsewhere = folder("out.rs");
    let (workbench, cx) = open_trusted_root(cx, root.path());
    let inside = root.path().join("in.rs");
    open(&workbench, inside.clone(), cx);
    open(&workbench, elsewhere.path().join("out.rs"), cx);
    let tabs = cx.update(|_, cx| workbench.read(cx).file_editors(cx).len());
    assert_eq!(tabs, 2);

    let paths: Vec<_> = listed(cx).into_iter().map(|(_, path)| path).collect();
    assert_eq!(paths, [Some(inside)]);
}

#[gpui::test]
fn an_untrusted_windows_buffers_are_not_listed(cx: &mut TestAppContext) {
    let root = folder("a.txt");
    let (workbench, cx) = open_root(cx, root.path());
    open(&workbench, root.path().join("a.txt"), cx);
    run_command("workbench.new_file", cx);
    let tabs = cx.update(|_, cx| workbench.read(cx).file_editors(cx).len());
    assert_eq!(tabs, 2);

    assert_eq!(listed(cx), []);
}

#[gpui::test]
fn an_untitled_buffer_of_a_trusted_window_is_listed(cx: &mut TestAppContext) {
    let root = folder("a.txt");
    let (workbench, cx) = open_trusted_root(cx, root.path());
    open(&workbench, root.path().join("a.txt"), cx);
    run_command("workbench.new_file", cx);
    let tabs = cx.update(|_, cx| workbench.read(cx).file_editors(cx).len());
    assert_eq!(tabs, 2);

    let paths: Vec<_> = listed(cx).into_iter().map(|(_, path)| path).collect();
    assert_eq!(paths, [Some(root.path().join("a.txt")), None]);
}

#[cfg(unix)]
#[gpui::test]
fn a_symlink_out_of_a_trusted_root_is_not_listed(cx: &mut TestAppContext) {
    let root = folder("a.txt");
    let elsewhere = folder("secret.txt");
    let link = root.path().join("link.txt");
    std::os::unix::fs::symlink(elsewhere.path().join("secret.txt"), &link).unwrap();
    let (workbench, cx) = open_trusted_root(cx, root.path());
    open(&workbench, link, cx);
    open(&workbench, root.path().join("a.txt"), cx);
    let tabs = cx.update(|_, cx| workbench.read(cx).file_editors(cx).len());
    assert_eq!(tabs, 2);

    let paths: Vec<_> = listed(cx).into_iter().map(|(_, path)| path).collect();
    assert_eq!(paths, [Some(root.path().join("a.txt"))]);
}

#[gpui::test]
fn untrusting_a_root_drops_its_buffers_ids(cx: &mut TestAppContext) {
    let root = folder("a.txt");
    let (workbench, cx) = open_trusted_root(cx, root.path());
    open(&workbench, root.path().join("a.txt"), cx);
    let [(id, _)] = <[_; 1]>::try_from(listed(cx)).unwrap();
    assert!(cx.cx.update(|cx| snapshot(id, cx)).is_some());
    // A plugin following the buffers, which heard of it as opened.
    let inbox = Inbox::new(&Limits::default());
    cx.cx.update(|cx| plugin_events::add(inbox.clone(), cx));
    draw(cx);
    let opened =
        |event: &HostEvent| matches!(event, HostEvent::BufferOpened(opened) if opened.buffer == id);
    assert!(inbox.pushed().iter().any(opened), "{:?}", inbox.pushed());

    // Untrusted, it's closed to plugins, and its id reads nothing.
    set_trust(&workbench, false, cx);
    let closed =
        |event: &HostEvent| matches!(event, HostEvent::BufferClosed(closed) if *closed == id);
    assert!(inbox.pushed().iter().any(closed), "{:?}", inbox.pushed());
    assert_eq!(listed(cx), []);
    assert!(cx.cx.update(|cx| snapshot(id, cx)).is_none());

    // Trusted again, it's a buffer plugins never had.
    set_trust(&workbench, true, cx);
    let [(again, _)] = <[_; 1]>::try_from(listed(cx)).unwrap();
    assert_ne!(again, id);
    let reopened = |event: &HostEvent| matches!(event, HostEvent::BufferOpened(opened) if opened.buffer == again);
    assert!(inbox.pushed().iter().any(reopened), "{:?}", inbox.pushed());
    inbox.close();
}

#[gpui::test]
fn a_buffer_saved_outside_the_workspace_leaves_it(cx: &mut TestAppContext) {
    let root = folder("a.txt");
    let elsewhere = tempfile::tempdir().unwrap();
    let (workbench, cx) = open_trusted_root(cx, root.path());
    open(&workbench, root.path().join("a.txt"), cx);
    let [(id, _)] = <[_; 1]>::try_from(listed(cx)).unwrap();
    let editor = cx.update(|_, cx| workbench.read(cx).file_editors(cx)[0].clone());
    let inbox = Inbox::new(&Limits::default());
    cx.cx.update(|cx| plugin_events::add(inbox.clone(), cx));
    draw(cx);
    let save_as = |path: PathBuf, cx: &mut VisualTestContext| {
        cx.update(|window, cx| {
            editor.update(cx, |view, cx| view.save_as(path, window, cx).detach());
        });
        draw(cx);
    };

    // Saved outside every trusted root: closed to plugins, its save not
    // told of, and its id reads nothing.
    let outside = elsewhere.path().join("a.txt");
    save_as(outside.clone(), cx);
    assert_eq!(fs::read_to_string(&outside).unwrap(), "a.txt\n");
    let pushed = inbox.pushed();
    let closed =
        |event: &HostEvent| matches!(event, HostEvent::BufferClosed(closed) if *closed == id);
    assert!(pushed.iter().any(closed), "{pushed:?}");
    let saved = |event: &HostEvent| matches!(event, HostEvent::BufferSaved(_));
    assert!(!pushed.iter().any(saved), "{pushed:?}");
    assert_eq!(listed(cx), []);
    assert!(cx.cx.update(|cx| snapshot(id, cx)).is_none());

    // Saved back inside the root, it's a buffer plugins never had.
    let inside = root.path().join("b.txt");
    save_as(inside.clone(), cx);
    let [(again, path)] = <[_; 1]>::try_from(listed(cx)).unwrap();
    assert_ne!(again, id);
    assert_eq!(path, Some(inside));
    let opened = |event: &HostEvent| matches!(event, HostEvent::BufferOpened(opened) if opened.buffer == again);
    assert!(inbox.pushed().iter().any(opened), "{:?}", inbox.pushed());
    inbox.close();
}

/// Whether `inbox`'s plugin was told of a change to buffer `id`.
fn told_of_a_change(inbox: &Inbox, id: u64) -> bool {
    (inbox.pushed().iter())
        .any(|event| matches!(event, HostEvent::BufferChanged(change) if change.buffer == id))
}

/// Types `text` at the start of `editor`'s buffer.
fn type_in(editor: &Entity<EditorView>, text: &str, cx: &mut gpui::App) {
    editor.update(cx, |view, cx| {
        view.model_mut().set_cursor(0);
        view.model_mut().insert(text);
        cx.notify();
    });
}

#[gpui::test]
fn an_edit_as_its_root_is_untrusted_is_not_sent(cx: &mut TestAppContext) {
    let root = folder("a.txt");
    let (workbench, cx) = open_trusted_root(cx, root.path());
    open(&workbench, root.path().join("a.txt"), cx);
    let [(id, _)] = <[_; 1]>::try_from(listed(cx)).unwrap();
    let editor = cx.update(|_, cx| workbench.read(cx).file_editors(cx)[0].clone());
    let inbox = Inbox::new(&Limits::default());
    cx.cx.update(|cx| plugin_events::add(inbox.clone(), cx));
    draw(cx);
    cx.cx.update(|cx| type_in(&editor, "x", cx));
    draw(cx);
    assert!(told_of_a_change(&inbox, id), "{:?}", inbox.pushed());

    // Untrusted, and typed in before the buffers are followed again: the
    // edit isn't told of.
    let before = inbox.pushed().len();
    cx.cx.update(|cx| {
        workbench.update(cx, |workbench, cx| workbench.set_root_trust(false, cx));
        type_in(&editor, "y", cx);
    });
    draw(cx);
    let after = &inbox.pushed()[before..];
    let changed = |event: &HostEvent| matches!(event, HostEvent::BufferChanged(_));
    assert!(!after.iter().any(changed), "{after:?}");
    let closed =
        |event: &HostEvent| matches!(event, HostEvent::BufferClosed(closed) if *closed == id);
    assert!(after.iter().any(closed), "{after:?}");
    inbox.close();
}

#[cfg(unix)]
#[gpui::test]
fn a_symlink_retargeted_out_of_the_root_takes_its_buffer_out(cx: &mut TestAppContext) {
    let root = folder("a.txt");
    let elsewhere = folder("a.txt");
    let link = root.path().join("link");
    std::os::unix::fs::symlink(root.path().join("a.txt"), &link).unwrap();
    let (workbench, cx) = open_trusted_root(cx, root.path());
    open(&workbench, link.clone(), cx);
    let [(id, _)] = <[_; 1]>::try_from(listed(cx)).unwrap();
    let editor = cx.update(|_, cx| workbench.read(cx).file_editors(cx)[0].clone());
    let inbox = Inbox::new(&Limits::default());
    cx.cx.update(|cx| plugin_events::add(inbox.clone(), cx));
    draw(cx);

    // Retargeted out of the root: the edit isn't told of, the id reads
    // nothing, and the buffer isn't listed.
    fs::remove_file(&link).unwrap();
    std::os::unix::fs::symlink(elsewhere.path().join("a.txt"), &link).unwrap();
    cx.cx.update(|cx| type_in(&editor, "x", cx));
    draw(cx);
    assert!(!told_of_a_change(&inbox, id), "{:?}", inbox.pushed());
    assert!(cx.cx.update(|cx| snapshot(id, cx)).is_none());
    assert_eq!(listed(cx), []);
    inbox.close();
}

/// Retargets the symlink `link` to `target`, and hands `workbench`'s project
/// panel the watcher's batch of it, as the watcher would.
#[cfg(unix)]
fn retarget(workbench: &Entity<Workbench>, link: &Path, target: &Path, cx: &mut VisualTestContext) {
    fs::remove_file(link).unwrap();
    std::os::unix::fs::symlink(target, link).unwrap();
    let panel = cx.update(|_, cx| workbench.read(cx).panel().clone());
    let changes = [fe_host::FsChange::Path(link.to_owned())];
    cx.update(|_, cx| panel.update(cx, |panel, cx| panel.apply_fs_changes(&changes, cx)));
    draw(cx);
}

#[cfg(unix)]
#[gpui::test]
fn a_symlink_retargeted_with_no_edit_closes_its_buffer(cx: &mut TestAppContext) {
    let root = folder("a.txt");
    let elsewhere = folder("a.txt");
    let link = root.path().join("link");
    std::os::unix::fs::symlink(root.path().join("a.txt"), &link).unwrap();
    let (workbench, cx) = open_trusted_root(cx, root.path());
    open(&workbench, link.clone(), cx);
    let [(id, _)] = <[_; 1]>::try_from(listed(cx)).unwrap();
    let inbox = Inbox::new(&Limits::default());
    cx.cx.update(|cx| plugin_events::add(inbox.clone(), cx));
    draw(cx);

    // Out of the root, untouched: closed to plugins once the watcher says.
    retarget(&workbench, &link, &elsewhere.path().join("a.txt"), cx);
    let closed =
        |event: &HostEvent| matches!(event, HostEvent::BufferClosed(closed) if *closed == id);
    assert!(inbox.pushed().iter().any(closed), "{:?}", inbox.pushed());
    inbox.close();
}

#[cfg(unix)]
#[gpui::test]
fn an_id_replaced_between_syncs_is_closed_and_opened_again(cx: &mut TestAppContext) {
    let root = folder("a.txt");
    let elsewhere = folder("a.txt");
    let link = root.path().join("link");
    let inside = root.path().join("a.txt");
    std::os::unix::fs::symlink(&inside, &link).unwrap();
    let (workbench, cx) = open_trusted_root(cx, root.path());
    open(&workbench, link.clone(), cx);
    let [(id, _)] = <[_; 1]>::try_from(listed(cx)).unwrap();
    let editor = cx.update(|_, cx| workbench.read(cx).file_editors(cx)[0].clone());
    let inbox = Inbox::new(&Limits::default());
    cx.cx.update(|cx| plugin_events::add(inbox.clone(), cx));
    draw(cx);

    // Out of the root and back, read by a plugin each time, before the
    // buffers are followed again: its id is replaced.
    let again = cx.cx.update(|cx| {
        fs::remove_file(&link).unwrap();
        std::os::unix::fs::symlink(elsewhere.path().join("a.txt"), &link).unwrap();
        assert!(open_editors(cx).is_empty());
        fs::remove_file(&link).unwrap();
        std::os::unix::fs::symlink(&inside, &link).unwrap();
        let [(again, ..)] = <[_; 1]>::try_from(open_editors(cx)).unwrap();
        again
    });
    assert_ne!(again, id);
    draw(cx);
    cx.cx.update(|cx| type_in(&editor, "x", cx));
    draw(cx);

    // The plugin hears the old id closed and the new one opened, and each
    // change names a buffer it was told is open.
    let pushed = inbox.pushed();
    let closed = pushed
        .iter()
        .position(|event| matches!(event, HostEvent::BufferClosed(closed) if *closed == id));
    let opened = pushed.iter().position(
        |event| matches!(event, HostEvent::BufferOpened(opened) if opened.buffer == again),
    );
    assert!(closed.is_some() && closed < opened, "{pushed:?}");
    let changed = pushed.iter().position(
        |event| matches!(event, HostEvent::BufferChanged(change) if change.buffer == again),
    );
    assert!(changed.is_some() && opened < changed, "{pushed:?}");
    let strays = |event: &HostEvent| matches!(event, HostEvent::BufferChanged(change) if change.buffer != again);
    assert!(!pushed.iter().any(strays), "{pushed:?}");
    inbox.close();
}

#[cfg(unix)]
#[gpui::test]
fn a_link_outside_the_root_retargeted_closes_its_buffer(cx: &mut TestAppContext) {
    // `root/link` leads through `ext/b`, outside the root and its watcher,
    // back to `root/a.txt`.
    let root = folder("a.txt");
    let ext = tempfile::tempdir().unwrap();
    let elsewhere = folder("a.txt");
    let b = ext.path().join("b");
    std::os::unix::fs::symlink(root.path().join("a.txt"), &b).unwrap();
    let link = root.path().join("link");
    std::os::unix::fs::symlink(&b, &link).unwrap();
    fs::write(root.path().join("c.txt"), "c\n").unwrap();
    let (workbench, cx) = open_trusted_root(cx, root.path());
    open(&workbench, link.clone(), cx);
    let id = cx.update(|_, cx| workbench.read(cx).file_editors(cx)[0].clone());
    let id = cx
        .cx
        .update(|cx| crate::plugin_bridge::buffer_id(&id, cx))
        .unwrap();
    // Another file's tab in front: the link's editor, hidden, doesn't notify.
    open(&workbench, root.path().join("c.txt"), cx);
    assert_eq!(listed(cx).len(), 2);
    let inbox = Inbox::new(&Limits::default());
    cx.cx.update(|cx| plugin_events::add(inbox.clone(), cx));
    draw(cx);
    // What opening started on timers (a debounced highlight, say) is done,
    // so that nothing but the check that runs every few seconds follows.
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(5));
    draw(cx);

    // `ext/b` retargeted out of the root: no editor of it notifies, no
    // watcher of the root hears of it, and yet the buffer is closed to
    // plugins within a few seconds.
    fs::remove_file(&b).unwrap();
    std::os::unix::fs::symlink(elsewhere.path().join("a.txt"), &b).unwrap();
    draw(cx);
    let closed =
        |event: &HostEvent| matches!(event, HostEvent::BufferClosed(closed) if *closed == id);
    assert!(!inbox.pushed().iter().any(closed), "{:?}", inbox.pushed());
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(5));
    draw(cx);
    assert!(inbox.pushed().iter().any(closed), "{:?}", inbox.pushed());
    inbox.close();
}

#[cfg(unix)]
#[gpui::test]
fn a_link_retargeted_into_the_root_listed_before_the_poll_is_followed(cx: &mut TestAppContext) {
    // `ext/link`, outside the root and its watcher, leads outside it too.
    let root = folder("a.txt");
    let elsewhere = folder("out.txt");
    let ext = tempfile::tempdir().unwrap();
    let link = ext.path().join("link");
    std::os::unix::fs::symlink(elsewhere.path().join("out.txt"), &link).unwrap();
    let (workbench, cx) = open_trusted_root(cx, root.path());
    open(&workbench, link.clone(), cx);
    let editor = cx.update(|_, cx| workbench.read(cx).file_editors(cx)[0].clone());
    let inbox = Inbox::new(&Limits::default());
    cx.cx.update(|cx| plugin_events::add(inbox.clone(), cx));
    draw(cx);
    assert_eq!(listed(cx), []);

    // Retargeted into the root, and listed by a plugin before the recheck.
    fs::remove_file(&link).unwrap();
    std::os::unix::fs::symlink(root.path().join("a.txt"), &link).unwrap();
    let [(id, _)] = <[_; 1]>::try_from(listed(cx)).unwrap();
    draw(cx);
    let opened =
        |event: &HostEvent| matches!(event, HostEvent::BufferOpened(opened) if opened.buffer == id);
    assert!(inbox.pushed().iter().any(opened), "{:?}", inbox.pushed());

    cx.cx.update(|cx| type_in(&editor, "x", cx));
    draw(cx);
    assert!(told_of_a_change(&inbox, id), "{:?}", inbox.pushed());
    inbox.close();
}

#[gpui::test]
fn a_trusted_remote_root_reaches_no_local_buffer(cx: &mut TestAppContext) {
    // A remote window on `remote`'s path at the ssh host `neon`, trusted;
    // its root names a folder there, not this machine's folder of that path.
    // Remote LSP path resolution wakes the executor from a host thread.
    cx.executor().allow_parking();
    super::trust_remote_roots_for_test();
    let remote = folder("y.txt");
    fs::write(remote.path().join("x.txt"), "x\n").unwrap();
    let local = folder("a.txt");
    let mut app = cx.clone();
    let (workbench, cx) = open_trusted_root(cx, local.path());
    open(&workbench, local.path().join("a.txt"), cx);
    // This machine's file of the remote root's path, in the local window.
    open(&workbench, remote.path().join("x.txt"), cx);
    let path = remote.path().to_owned();
    let location = super::ssh(&path);
    let launch = crate::Launch {
        root: Some(path),
        file: None,
    };
    let (far, far_cx) = app.add_window_view(move |window, cx| {
        let theme = fe_gpui::EditorTheme::default_dark(cx);
        let settings = fe_gpui::EditorSettings::default();
        let hosts = crate::local_hosts();
        Workbench::with_location(launch, Some(location), hosts, theme, settings, window, cx)
    });
    far.update(far_cx, |far, cx| far.set_root_trust(true, cx));
    draw(far_cx);
    open(&far, remote.path().join("y.txt"), far_cx);
    assert!(far.read_with(far_cx, |far, cx| far.root_trusted() && far.is_remote(cx)));
    assert_eq!(
        far.read_with(far_cx, |far, cx| far.file_editors(cx).len()),
        1
    );
    draw(cx);

    // Only the local root's own file: neither this machine's file under the
    // remote root's path nor the remote window's editor.
    let paths: Vec<_> = listed(cx).into_iter().map(|(_, path)| path).collect();
    assert_eq!(paths, [Some(local.path().join("a.txt"))]);
}
