// SPDX-License-Identifier: Apache-2.0

//! The restored windows wait for the first one's frame, then open behind it.

use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use fe_config::Settings;
use fe_config::recent::ProjectLocation;
use fe_gpui::EditorTheme;
use fe_workbench::Workbench;
use gpui::{Task, TestAppContext, WindowHandle, WindowOptions};
use kiln_platform::Capabilities;

use super::{FRAME_WAIT, open_after_first_frame};
use crate::{
    LaunchWindow, new_workbench_at, reopen,
    tests::{WATCH, wait_for, window_files},
};

/// The windows a launch with no argument opens after a session with four,
/// each on a folder of its own with a tab: the folder of window `n` holds
/// `n.txt`.
struct Saved {
    _dir: tempfile::TempDir,
    roots: Vec<PathBuf>,
    windows: Vec<LaunchWindow>,
}

fn init(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    cx.update(|cx| {
        fe_gpui::init(cx);
        fe_workbench::init(cx);
        cx.set_global(fe_workbench::ConfigDirOverride(None));
    });
}

/// A session in `session`, then `cx` as the launch after it quit.
fn saved_windows(session: &mut TestAppContext, cx: &mut TestAppContext) -> Saved {
    init(session);
    init(cx);
    WATCH.with(|w| w.set(Some(|_, _| None)));
    let dir = tempfile::tempdir().unwrap();
    let layouts = dir.path().join("layouts");
    let mut opened = Vec::new();
    let roots: Vec<PathBuf> = (0..4)
        .map(|n| {
            let root = dir.path().join(format!("root{n}"));
            fs::create_dir(&root).unwrap();
            let root = dunce::canonicalize(root).unwrap();
            let file = root.join(format!("{n}.txt"));
            fs::write(&file, "saved\n").unwrap();
            let store = fe_workbench::window_layouts(&layouts, Some(&root));
            let (layout, entry) = kiln::shell::layout::launch(&store, true).remove(0);
            let window = session.update(|cx| {
                let theme = EditorTheme::default_dark(cx);
                let location = Some(ProjectLocation::Local(root.clone()));
                cx.open_window(WindowOptions::default(), |window, cx| {
                    let settings = Settings::default();
                    new_workbench_at(location, &settings, theme, Some(layout), entry, window, cx)
                })
                .unwrap()
            });
            window
                .update(session, |workbench, window, cx| {
                    workbench.open_document(file.clone(), window, cx)
                })
                .unwrap();
            wait_for(session, |cx| {
                window_files(window, cx) == [vec![file.clone()]]
            });
            opened.push(window);
            root
        })
        .collect();
    session.update(kiln::shell::layout::mark_quitting);
    for window in opened {
        window
            .update(session, |_, window, _| window.remove_window())
            .unwrap();
    }
    session.run_until_parked();
    let windows = reopen::launch_windows_in(Some(layouts), None, true);
    assert_eq!(windows.len(), 4);
    Saved {
        _dir: dir,
        roots,
        windows,
    }
}

/// Opens the first of `windows` as the launch does, and has the rest wait
/// for it.
fn launch(
    mut windows: Vec<LaunchWindow>,
    cx: &mut TestAppContext,
) -> (WindowHandle<Workbench>, Task<()>) {
    let (root, layout, entry) = windows.remove(0);
    cx.update(|cx| {
        let settings = Arc::new(Settings::default());
        let theme = EditorTheme::default_dark(cx);
        let first = cx
            .open_window(WindowOptions::default(), |window, cx| {
                new_workbench_at(root, &settings, theme.clone(), layout, entry, window, cx)
            })
            .unwrap();
        let capabilities = Capabilities::current();
        let restored = open_after_first_frame(first, windows, settings, theme, capabilities, cx);
        (first, restored)
    })
}

/// The first window's next frame request.
fn frame(first: WindowHandle<Workbench>, cx: &mut TestAppContext) {
    first
        .update(cx, |_, window, cx| window.simulate_next_frame(cx))
        .unwrap();
    cx.run_until_parked();
}

/// The open windows on `root`.
fn windows_on(root: &Path, cx: &mut TestAppContext) -> Vec<WindowHandle<Workbench>> {
    (cx.windows().into_iter())
        .filter_map(|window| window.downcast::<Workbench>())
        .filter(|window| {
            window
                .read_with(cx, |workbench, _| workbench.root() == Some(root))
                .unwrap()
        })
        .collect()
}

/// All four windows are open, each with its saved tab.
fn assert_restored(roots: &[PathBuf], cx: &mut TestAppContext) {
    assert_eq!(cx.windows().len(), 4);
    for (n, root) in roots.iter().enumerate() {
        let window = windows_on(root, cx);
        assert_eq!(window.len(), 1, "{}", root.display());
        let file = vec![vec![root.join(format!("{n}.txt"))]];
        wait_for(cx, |cx| window_files(window[0], cx) == file);
    }
}

#[gpui::test]
fn restored_windows_open_after_the_first_frame(
    session: &mut TestAppContext,
    cx: &mut TestAppContext,
) {
    let saved = saved_windows(session, cx);
    let (first, restored) = launch(saved.windows, cx);
    restored.detach();
    cx.run_until_parked();
    cx.executor().advance_clock(FRAME_WAIT / 2);
    cx.run_until_parked();
    assert_eq!(cx.windows().len(), 1, "none before the first frame");
    frame(first, cx);
    assert_restored(&saved.roots, cx);
}

#[gpui::test]
fn restored_windows_open_without_a_frame_after_a_second(
    session: &mut TestAppContext,
    cx: &mut TestAppContext,
) {
    let saved = saved_windows(session, cx);
    let (_first, restored) = launch(saved.windows, cx);
    restored.detach();
    cx.run_until_parked();
    cx.executor()
        .advance_clock(FRAME_WAIT - Duration::from_millis(1));
    cx.run_until_parked();
    assert_eq!(cx.windows().len(), 1);
    cx.executor().advance_clock(Duration::from_millis(1));
    cx.run_until_parked();
    assert_eq!(FRAME_WAIT, Duration::from_secs(1));
    assert_restored(&saved.roots, cx);
}

#[gpui::test]
fn the_first_window_stays_active(session: &mut TestAppContext, cx: &mut TestAppContext) {
    let saved = saved_windows(session, cx);
    let (first, restored) = launch(saved.windows, cx);
    restored.detach();
    frame(first, cx);
    assert_eq!(cx.windows().len(), 4);
    let active = cx.update(|cx| cx.active_window());
    assert_eq!(
        active.map(|window| window.window_id()),
        Some(first.window_id())
    );
}

/// As main.rs serves handoffs: once the restored windows are open.
#[cfg(unix)]
#[gpui::test]
fn a_handoff_for_a_restored_folder_waits_for_its_window(
    session: &mut TestAppContext,
    cx: &mut TestAppContext,
) {
    use crate::cli::Target;
    use crate::ipc::{Handoff, Request};

    let saved = saved_windows(session, cx);
    cx.update(crate::wait::init);
    let root = saved.roots[2].clone();
    let handed = root.join("handed.txt");
    fs::write(&handed, "handed\n").unwrap();
    let (handoff, _client) = Handoff::pair(Request {
        targets: vec![Target {
            path: handed.clone(),
            line: None,
            col: None,
        }],
        new_window: false,
        wait: false,
        cwd: root.clone(),
        diff: None,
    });
    let (first, restored) = launch(saved.windows, cx);
    cx.update(|cx| {
        cx.spawn(async move |cx| {
            restored.await;
            cx.update(|cx| crate::wait::serve(handoff, cx, crate::open_window_at));
        })
        .detach();
    });
    cx.run_until_parked();
    assert_eq!(cx.windows().len(), 1, "no window of its own meanwhile");
    frame(first, cx);
    assert_eq!(cx.windows().len(), 4);
    let window = windows_on(&root, cx);
    assert_eq!(window.len(), 1);
    let files = vec![vec![root.join("2.txt"), handed]];
    wait_for(cx, |cx| window_files(window[0], cx) == files);
}
