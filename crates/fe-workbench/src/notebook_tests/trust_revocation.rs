//! Trust taken back from a kernel's folder stops it, and its running and
//! waiting cells fail with one toast (`notebook.rs`, `Hub::trust_changed`).

use std::{fs, path::Path, process::Command, thread, time::Duration};

use gpui::{TestAppContext, VisualTestContext};

use super::{dispatch, headers, open, output_lines, state, until};
use crate::tests::{draw, toasts};

/// A cell holding the kernel, then two that wait, each printing where it ran.
const QUEUED: &str = "# %%\nimport os, time\nprint(os.getcwd(), flush=True)\ntime.sleep(3)\n\n\
# %%\nimport os\nprint(os.getcwd())\n\n# %%\nimport os\nprint(os.getcwd())\n";

fn decide(folder: &Path, trusted: bool, cx: &mut VisualTestContext) {
    cx.update(|_, cx| crate::trust::decide(folder, trusted, cx));
    draw(cx);
}

fn stopped_toasts(f: &mut super::Fixture) -> usize {
    let workbench = f.workbench.clone();
    (toasts(&workbench, f.cx).into_iter())
        .filter(|message| message.contains("no longer trusted"))
        .count()
}

fn gone(pid: u32) -> bool {
    !Command::new("kill")
        .args(["-0", &pid.to_string()])
        .status()
        .unwrap()
        .success()
}

#[gpui::test]
fn revoking_the_kernels_root_stops_it_and_its_queue(cx: &mut TestAppContext) {
    let mut f = open(cx, "cells.py", "", true);
    let root = f.path.parent().unwrap().to_owned();
    let sub = root.join("sub");
    fs::create_dir(&sub).unwrap();
    fs::write(sub.join("cells.py"), QUEUED).unwrap();
    decide(&sub, true, f.cx);
    let pane = (f.workbench).read_with(f.cx, |workbench, _| workbench.pane().clone());
    let nested = sub.join("cells.py");
    f.cx.update(|window, cx| pane.update(cx, |pane, cx| pane.open(nested, window, cx)));
    draw(f.cx);
    let editor = pane.read_with(f.cx, |pane, _| pane.active_editor().cloned().unwrap());
    let shown = editor.clone();
    until(f.cx, "the nested headers", |cx| {
        headers(&shown, cx).len() == 3
    });

    dispatch("notebook.run_below", Some(0), f.cx);
    until(f.cx, "the first cell running", |cx| {
        state(&editor, 0, cx).as_deref() == Some("Running…")
    });
    // The kernel starts in the trusted root, not the child.
    let shown = editor.clone();
    until(f.cx, "the first cell's folder", |cx| {
        output_lines(&shown, cx).contains(&root.display().to_string())
    });
    let pid =
        f.cx.update(|_, cx| crate::notebook::kernel_pid(&editor, cx))
            .expect("a kernel");
    assert_eq!(
        state(&editor, 5, f.cx).as_deref(),
        Some("Queued"),
        "the second cell waits"
    );
    decide(&root, false, f.cx);

    until(f.cx, "the kernel to exit", |_| gone(pid));
    assert_eq!(
        f.cx.update(|_, cx| crate::notebook::kernel_pid(&editor, cx)),
        None
    );
    for row in [0, 5, 9] {
        assert_eq!(
            state(&editor, row, f.cx).as_deref(),
            Some("Failed"),
            "row {row}: {:?}",
            headers(&editor, f.cx)
        );
    }
    assert_eq!(stopped_toasts(&mut f), 1);

    // The child folder is trusted on its own: the next run starts there.
    dispatch("notebook.run_cell", Some(5), f.cx);
    let shown = editor.clone();
    until(f.cx, "the run in the child folder", |cx| {
        output_lines(&shown, cx).contains(&sub.display().to_string())
    });
    let fresh =
        f.cx.update(|_, cx| crate::notebook::kernel_pid(&editor, cx));
    assert!(fresh.is_some_and(|fresh| fresh != pid));
    assert_eq!(stopped_toasts(&mut f), 1);
}

#[gpui::test]
fn revoking_the_files_folder_stops_its_kernel(cx: &mut TestAppContext) {
    let mut f = open(cx, "cells.py", "", true);
    let root = f.path.parent().unwrap().to_owned();
    // The file's folder has no decision of its own: it inherits the root's.
    let sub = root.join("sub");
    fs::create_dir(&sub).unwrap();
    fs::write(sub.join("cells.py"), QUEUED).unwrap();
    let pane = (f.workbench).read_with(f.cx, |workbench, _| workbench.pane().clone());
    let nested = sub.join("cells.py");
    f.cx.update(|window, cx| pane.update(cx, |pane, cx| pane.open(nested, window, cx)));
    draw(f.cx);
    let editor = pane.read_with(f.cx, |pane, _| pane.active_editor().cloned().unwrap());
    let shown = editor.clone();
    until(f.cx, "the nested headers", |cx| {
        headers(&shown, cx).len() == 3
    });
    dispatch("notebook.run_below", Some(0), f.cx);
    until(f.cx, "the first cell running", |cx| {
        state(&editor, 0, cx).as_deref() == Some("Running…")
    });
    let pid =
        f.cx.update(|_, cx| crate::notebook::kernel_pid(&editor, cx))
            .expect("a kernel");
    decide(&root, false, f.cx);

    until(f.cx, "the kernel to exit", |_| gone(pid));
    assert_eq!(stopped_toasts(&mut f), 1);
    let titles = headers(&editor, f.cx);
    assert!(
        titles.iter().all(|(_, items)| items
            .iter()
            .any(|title| title.contains("Trust this folder"))),
        "headers: {titles:?}"
    );

    dispatch("notebook.run_cell", Some(5), f.cx);
    thread::sleep(Duration::from_millis(200));
    draw(f.cx);
    assert!(!f.cx.update(|_, cx| crate::notebook::any_kernel(cx)));
    // Trusted again, the header shows what became of the queue.
    decide(&root, true, f.cx);
    for row in [0, 5, 9] {
        assert_eq!(state(&editor, row, f.cx).as_deref(), Some("Failed"));
    }
}
