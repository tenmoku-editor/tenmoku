//! Notebook cells in a headless workbench (`notebook.rs`): headers, runs in
//! a real `python3` kernel, outputs under the cells, and what may not run.
//! Unix only, as the kernel's own tests: they need `python3` on the `PATH`.
#![cfg(unix)]

use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

use fe_command::{ContextFrame, ContextStack, Invocation, Value};
use fe_config::Settings;
use fe_editor::decorations::Tint;
use fe_gpui::{EditorView, HostBlockKind, SettingsEvent, commands::RunCommand};
use fe_lsp::{LaunchCancel, ServerIo, ServerLauncher, ServerSpec};
use gpui::{
    AppContext as _, Entity, Focusable as _, Modifiers, TestAppContext, VisualTestContext, point,
    px,
};

use crate::{
    Workbench, notebook, set_server_launcher, set_trust_file,
    tests::{draw, open_root, toasts},
};

/// Starts no language server: a trusted root with a `.py` file would start
/// the real Python one.
struct NoServers;

impl ServerLauncher for NoServers {
    fn launch(&self, _: &ServerSpec, _: &Path, _: &LaunchCancel) -> io::Result<ServerIo> {
        Err(io::Error::from(io::ErrorKind::Other))
    }
}

/// A workbench on a temporary root holding `name` with `text`, opened,
/// the root trusted if `trusted`.
pub(crate) struct Fixture<'a> {
    pub(crate) _root: tempfile::TempDir,
    pub(crate) _state: tempfile::TempDir,
    pub(crate) path: PathBuf,
    pub(crate) workbench: Entity<Workbench>,
    pub(crate) editor: Entity<EditorView>,
    pub(crate) cx: &'a mut VisualTestContext,
}

pub(crate) fn open<'a>(
    cx: &'a mut TestAppContext,
    name: &str,
    text: &str,
    trusted: bool,
) -> Fixture<'a> {
    // The kernel answers from threads of its own.
    cx.executor().allow_parking();
    let root_dir = tempfile::tempdir().unwrap();
    let root = dunce::canonicalize(root_dir.path()).unwrap();
    let path = root.join(name);
    fs::write(&path, text).unwrap();
    let state = tempfile::tempdir().unwrap();
    cx.update(|cx| {
        set_server_launcher(cx, Arc::new(NoServers));
        set_trust_file(cx, state.path().join("trust.toml"));
    });
    let (workbench, cx) = open_root(cx, &root);
    if trusted {
        workbench.update(cx, |workbench, cx| workbench.set_root_trust(true, cx));
    }
    let pane = workbench.read_with(cx, |workbench, _| workbench.pane().clone());
    let opened = path.clone();
    cx.update(|window, cx| pane.update(cx, |pane, cx| pane.open(opened, window, cx)));
    draw(cx);
    let editor = pane.read_with(cx, |pane, _| pane.active_editor().cloned().unwrap());
    cx.update(|window, cx| window.focus(&editor.focus_handle(cx), cx));
    draw(cx);
    if name.ends_with(".py") {
        let loaded = editor.clone();
        until(cx, "Python's syntax", |cx| {
            loaded.read_with(cx, |editor, _| editor.syntax().is_some())
        });
    }
    Fixture {
        _root: root_dir,
        _state: state,
        path,
        workbench,
        editor,
        cx,
    }
}

/// Draws until `done` holds; panics after 30 s, naming `what`. A kernel
/// starts in well under a second, but a loaded CI runner can be slow.
pub(crate) fn until(
    cx: &mut VisualTestContext,
    what: &str,
    mut done: impl FnMut(&mut VisualTestContext) -> bool,
) {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        draw(cx);
        if done(cx) {
            return;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        thread::sleep(Duration::from_millis(10));
    }
}

/// Lets the text hold still long enough for the cells to be parsed again.
pub(crate) fn settle(cx: &mut VisualTestContext) {
    cx.executor().advance_clock(Duration::from_millis(400));
    draw(cx);
}

/// The headers over `editor`'s rows: each one's row and item titles.
fn headers(editor: &Entity<EditorView>, cx: &mut VisualTestContext) -> Vec<(u32, Vec<String>)> {
    editor.update(cx, |editor, _| {
        let snapshot = editor.model().snapshot().clone();
        (editor.lens_providers().iter())
            .flat_map(|provider| provider.borrow_mut().lenses(&snapshot))
            .map(|lens| {
                let titles = lens
                    .items
                    .iter()
                    .map(|item| item.title.to_string())
                    .collect();
                (lens.row, titles)
            })
            .collect()
    })
}

/// The header's items' invocations over `row`.
fn header_invocations(
    editor: &Entity<EditorView>,
    row: u32,
    cx: &mut VisualTestContext,
) -> Vec<Option<Invocation>> {
    editor.update(cx, |editor, _| {
        let snapshot = editor.model().snapshot().clone();
        (editor.lens_providers().iter())
            .flat_map(|provider| provider.borrow_mut().lenses(&snapshot))
            .filter(|lens| lens.row == row)
            .flat_map(|lens| lens.items.into_iter().map(|item| item.invocation))
            .collect()
    })
}

/// An output block: the row it's above, its tint and its lines.
type Block = (u32, Tint, Vec<String>);

/// The notebook's output blocks in `editor`.
fn outputs(editor: &Entity<EditorView>, cx: &mut VisualTestContext) -> Vec<Block> {
    editor.read_with(cx, |editor, _| {
        (editor.blocks().iter())
            .filter(|block| block.id >> 48 == 0x6e62)
            .filter_map(|block| match &block.kind {
                HostBlockKind::Lines { lines, tint, .. } => {
                    let lines = lines.iter().map(ToString::to_string).collect();
                    Some((block.above, *tint, lines))
                }
                _ => None,
            })
            .collect()
    })
}

/// Every output line in `editor`, in order.
pub(crate) fn output_lines(editor: &Entity<EditorView>, cx: &mut VisualTestContext) -> Vec<String> {
    outputs(editor, cx)
        .into_iter()
        .flat_map(|(_, _, lines)| lines)
        .collect()
}

pub(crate) fn text(editor: &Entity<EditorView>, cx: &mut VisualTestContext) -> String {
    editor.read_with(cx, |editor, _| editor.model().text().to_string())
}

fn caret_row(editor: &Entity<EditorView>, cx: &mut VisualTestContext) -> u32 {
    editor.read_with(cx, |editor, _| {
        let model = editor.model();
        model
            .text()
            .offset_to_point(model.primary_selection().head())
            .row
    })
}

pub(crate) fn put_caret(editor: &Entity<EditorView>, row: u32, cx: &mut VisualTestContext) {
    editor.update(cx, |editor, cx| {
        let at = editor.model().text().row_start(row);
        editor.select_and_reveal(at..at, cx);
    });
    draw(cx);
}

/// Whether the focused editor's key context has the `notebook` flag.
fn flagged(cx: &mut VisualTestContext) -> bool {
    cx.update(|window, _| {
        (window.context_stack().iter()).any(|context| context.contains("notebook"))
    })
}

/// Runs `id` as from the editor, with `row` if given.
pub(crate) fn dispatch(id: &str, row: Option<u32>, cx: &mut VisualTestContext) {
    let mut invocation = Invocation::of(id).unwrap();
    if let Some(row) = row {
        invocation = invocation.args(Value::Object(
            [("row".to_owned(), row.into())].into_iter().collect(),
        ));
    }
    run(invocation, cx);
}

fn run(invocation: Invocation, cx: &mut VisualTestContext) {
    let context = ContextStack::new()
        .with(ContextFrame::new("workbench"))
        .with(ContextFrame::new("editor"));
    let run = RunCommand(invocation.context(context));
    cx.update(|window, cx| window.dispatch_action(Box::new(run), cx));
    draw(cx);
}

/// What the status bar's kernel item says, if it shows.
fn kernel_status(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) -> Option<String> {
    workbench.read_with(cx, |workbench, cx| {
        (workbench.status_bar().read(cx).items(cx).into_iter())
            .find(|item| item.id.as_ref() == "notebook.kernel")
            .map(|item| item.text.to_string())
    })
}

/// The labels the window's accessibility nodes carry.
fn labels(cx: &mut VisualTestContext) -> Vec<String> {
    let nodes = cx.update(|window, cx| fe_ui::nodes(window, cx));
    (nodes.into_iter())
        .filter(|node| node.role == fe_ui::Role::Label)
        .map(|node| node.label.to_string())
        .collect()
}

/// Waits until the parse after the editor opened has gated it.
pub(crate) fn gated(f: &mut Fixture) {
    let editor = f.editor.clone();
    until(f.cx, "the headers", |cx| !headers(&editor, cx).is_empty());
}

mod trust_revocation;

const TWO_CELLS: &str = "# %%\nx = 1\n\n# %% [markdown]\n# notes\n\n# %% Second\nprint(x + 1)\n";

#[gpui::test]
fn headers_only_for_python_files_with_markers(cx: &mut TestAppContext) {
    let mut f = open(cx, "cells.py", TWO_CELLS, true);
    gated(&mut f);
    let (editor, cx) = (f.editor.clone(), &mut *f.cx);
    let run = vec!["Run Cell".to_owned(), "Run Below".to_owned()];
    // A header above each code cell's marker; the markdown cell's has none.
    assert_eq!(headers(&editor, cx), [(0, run.clone()), (6, run.clone())]);
    let invocations = header_invocations(&editor, 6, cx);
    let args = Value::Object([("row".to_owned(), 6.into())].into_iter().collect());
    assert_eq!(
        invocations,
        [
            Some(
                Invocation::of("notebook.run_cell")
                    .unwrap()
                    .args(args.clone())
            ),
            Some(Invocation::of("notebook.run_below").unwrap().args(args)),
        ]
    );
    assert!(flagged(cx));
    assert!(!cx.update(|_, cx| notebook::any_kernel(cx)));

    // `editor.notebook_cells` off takes it all away, and on brings it back.
    let reload = |on: bool, cx: &mut VisualTestContext| {
        let mut before = Settings::default();
        before.editor.notebook_cells = !on;
        let mut after = Settings::default();
        after.editor.notebook_cells = on;
        let event = SettingsEvent {
            settings: Arc::new(after),
            previous: Arc::new(before),
            diagnostics: Vec::new(),
        };
        f.workbench
            .update(cx, |workbench, cx| workbench.reload_settings(&event, cx));
        draw(cx);
        draw(cx);
    };
    reload(false, cx);
    assert_eq!(headers(&editor, cx), []);
    assert!(!flagged(cx));
    dispatch("notebook.run_cell", Some(0), cx);
    assert!(!cx.update(|_, cx| notebook::any_kernel(cx)));
    reload(true, cx);
    assert_eq!(headers(&editor, cx), [(0, run.clone()), (6, run)]);
    assert!(flagged(cx));

    // Deleting every marker ends it.
    editor.update(cx, |editor, cx| {
        editor.edit_and_reveal(
            |model| {
                let text = model.text().to_string();
                let mut edits = Vec::new();
                for (at, _) in text.match_indices("# %%") {
                    edits.push((at..at + 4, "#".to_owned()));
                }
                edits
            },
            cx,
        );
    });
    settle(cx);
    assert_eq!(headers(&editor, cx), []);
    assert!(!flagged(cx));
}

#[gpui::test]
fn no_headers_without_markers_or_out_of_python(cx: &mut TestAppContext) {
    let f = open(cx, "plain.py", "x = 1\nprint(x)\n", true);
    let (editor, cx) = (f.editor.clone(), f.cx);
    settle(cx);
    assert_eq!(headers(&editor, cx), []);
    assert!(!flagged(cx));
    // A marker typed in turns it on.
    editor.update(cx, |editor, cx| {
        editor.edit_and_reveal(|_| vec![(0..0, "# %%\n".to_owned())], cx);
    });
    settle(cx);
    assert_eq!(headers(&editor, cx).len(), 1);
    assert!(flagged(cx));
}

#[gpui::test]
fn no_headers_in_a_text_file(cx: &mut TestAppContext) {
    let f = open(cx, "cells.txt", TWO_CELLS, true);
    let (editor, cx) = (f.editor.clone(), f.cx);
    settle(cx);
    assert_eq!(headers(&editor, cx), []);
    assert!(!flagged(cx));
    dispatch("notebook.run_cell", Some(0), cx);
    assert!(!cx.update(|_, cx| notebook::any_kernel(cx)));
}

const THREE_PRINTS: &str = "# %%\nprint('one')\n\n# %%\nprint('two')\n";

#[gpui::test]
fn shift_enter_runs_cell_and_advances(cx: &mut TestAppContext) {
    let mut f = open(cx, "cells.py", THREE_PRINTS, true);
    gated(&mut f);
    let (editor, cx) = (f.editor.clone(), &mut *f.cx);
    put_caret(&editor, 1, cx);
    cx.simulate_keystrokes("shift-enter");
    draw(cx);
    // The caret on the next cell's first row, at once.
    assert_eq!(caret_row(&editor, cx), 4);
    until(cx, "the first cell's output", |cx| {
        output_lines(&editor, cx) == ["one"]
    });
    // A screen reader reads it where it shows.
    assert!(labels(cx).contains(&"one".to_owned()), "{:?}", labels(cx));
    let workbench = f.workbench.clone();
    until(cx, "the kernel idle", |cx| {
        kernel_status(&workbench, cx).as_deref() == Some("Kernel: idle")
    });
    // Under the first cell: above the second's marker.
    assert_eq!(
        outputs(&editor, cx),
        [(3, Tint::Muted, vec!["one".to_owned()])]
    );
    assert!(
        cx.update(|_, cx| notebook::kernel_pid(&editor, cx))
            .is_some()
    );

    // At the last cell: a new cell after it, the caret in it.
    cx.simulate_keystrokes("shift-enter");
    draw(cx);
    assert_eq!(text(&editor, cx), [THREE_PRINTS, "\n# %%\n"].concat());
    assert_eq!(caret_row(&editor, cx), 7);
    until(cx, "the second cell's output", |cx| {
        output_lines(&editor, cx) == ["one", "two"]
    });
    let ran = outputs(&editor, cx);
    assert_eq!(ran[1], (6, Tint::Muted, vec!["two".to_owned()]));

    // In vim's normal mode too.
    cx.update(|_, cx| fe_gpui::set_vim_enabled(cx, true));
    draw(cx);
    editor.update(cx, |editor, cx| {
        editor.edit_and_reveal(
            |model| {
                let end = model.text().len();
                vec![(end..end, "print('three')\n".to_owned())]
            },
            cx,
        );
    });
    settle(cx);
    put_caret(&editor, 7, cx);
    assert_eq!(
        editor.read_with(cx, |editor, _| editor.vim_mode()),
        Some("normal")
    );
    cx.simulate_keystrokes("shift-enter");
    until(cx, "the third cell's output", |cx| {
        output_lines(&editor, cx) == ["one", "two", "three"]
    });

    // A file whose last character, with no line break after it, takes
    // more than one byte: the new cell goes after a line break of its own.
    let wide = "# %%\nx = 'caf\u{e9}'  # caf\u{e9}";
    let path = f.path.with_file_name("wide.py");
    fs::write(&path, wide).unwrap();
    let pane = f
        .workbench
        .read_with(cx, |workbench, _| workbench.pane().clone());
    cx.update(|window, cx| pane.update(cx, |pane, cx| pane.open(path, window, cx)));
    draw(cx);
    let editor = pane.read_with(cx, |pane, _| pane.active_editor().cloned().unwrap());
    let shown = editor.clone();
    until(cx, "the wide file's header", |cx| {
        !headers(&shown, cx).is_empty()
    });
    cx.update(|_, cx| fe_gpui::set_vim_enabled(cx, false));
    cx.update(|window, cx| window.focus(&editor.focus_handle(cx), cx));
    put_caret(&editor, 1, cx);
    cx.simulate_keystrokes("shift-enter");
    draw(cx);
    assert_eq!(text(&editor, cx), [wide, "\n\n# %%\n"].concat());
    assert_eq!(caret_row(&editor, cx), 4);
}

/// Cells 2 and 3 hold until the test creates `release` in the kernel's folder,
/// so that no load can carry the run past the state the test is waiting to see.
const FOUR_CELLS: &str = "# %%\nimport os, time\norder = []\n\n\
# %%\norder.append(2)\nwhile not os.path.exists('release'): time.sleep(0.01)\n\n\
# %%\norder.append(3)\nwhile not os.path.exists('release'): time.sleep(0.01)\n\n\
# %%\norder.append(4)\nprint(order)\n";

/// The state item a header shows after Run Cell and Run Below, if any.
fn state(editor: &Entity<EditorView>, row: u32, cx: &mut VisualTestContext) -> Option<String> {
    let header = headers(editor, cx).into_iter().find(|(at, _)| *at == row)?;
    header.1.get(2).cloned()
}

fn is_duration(title: &str) -> bool {
    let number = title
        .strip_suffix(" ms")
        .or_else(|| title.strip_suffix(" s"));
    number.is_some_and(|number| number.parse::<f64>().is_ok())
}

#[gpui::test]
fn run_below_queues_cells_in_order_and_shows_states(cx: &mut TestAppContext) {
    let mut f = open(cx, "cells.py", FOUR_CELLS, true);
    gated(&mut f);
    let (workbench, editor, cx) = (f.workbench.clone(), f.editor.clone(), &mut *f.cx);
    let rows = [0, 4, 8, 12];
    // Cell 1 first, so that the next run has `order` to append to.
    dispatch("notebook.run_cell", Some(rows[0]), cx);
    until(cx, "the first cell's run", |cx| {
        state(&editor, rows[0], cx).is_some_and(|s| is_duration(&s))
    });

    let below = header_invocations(&editor, rows[1], cx)[1].clone().unwrap();
    assert_eq!(below.command.as_str(), "notebook.run_below");
    run(below, cx);
    // The three wait their turn; the one before isn't asked.
    assert!(state(&editor, rows[0], cx).is_some_and(|s| is_duration(&s)));
    until(cx, "the second cell running", |cx| {
        state(&editor, rows[1], cx).as_deref() == Some("Running…")
    });
    assert_eq!(state(&editor, rows[2], cx).as_deref(), Some("Queued"));
    assert_eq!(
        kernel_status(&workbench, cx).as_deref(),
        Some("Kernel: busy")
    );
    assert_eq!(state(&editor, rows[3], cx).as_deref(), Some("Queued"));
    fs::write(f.path.parent().unwrap().join("release"), "").unwrap();
    until(cx, "the last cell's output", |cx| {
        output_lines(&editor, cx) == ["[2, 3, 4]"]
    });
    for row in &rows[1..] {
        let shown = state(&editor, *row, cx).unwrap();
        assert!(is_duration(&shown), "{shown}");
    }

    // Another file, another kernel.
    let root = f.path.parent().unwrap().to_owned();
    fs::write(root.join("batches.py"), BATCHES).unwrap();
    let pane = workbench.read_with(cx, |workbench, _| workbench.pane().clone());
    let batches = root.join("batches.py");
    cx.update(|window, cx| pane.update(cx, |pane, cx| pane.open(batches, window, cx)));
    draw(cx);
    let editor = pane.read_with(cx, |pane, _| pane.active_editor().cloned().unwrap());
    let shown = editor.clone();
    until(cx, "the headers", |cx| headers(&shown, cx).len() == 4);
    // Run twice before the kernel is up: the second run takes the first's
    // place, so the cell runs once.
    let twice = || {
        let args = Value::Object([("row".to_owned(), 0.into())].into_iter().collect());
        let context = ContextStack::new()
            .with(ContextFrame::new("workbench"))
            .with(ContextFrame::new("editor"));
        let invocation = Invocation::of("notebook.run_cell").unwrap().args(args);
        RunCommand(invocation.context(context))
    };
    cx.update(|window, cx| {
        window.dispatch_action(Box::new(twice()), cx);
        window.dispatch_action(Box::new(twice()), cx);
    });
    assert!(!cx.update(|_, cx| notebook::kernel_pid(&editor, cx).is_some()));
    until(cx, "the counting cell", |cx| {
        state(&editor, 0, cx).is_some_and(|s| is_duration(&s))
    });
    assert_eq!(output_lines(&editor, cx), ["1"]);

    // A failing cell stops the rest of its batch, before any of it runs,
    // and only its batch.
    dispatch("notebook.run_below", Some(5), cx);
    // The last cell again, in a batch of its own.
    dispatch("notebook.run_cell", Some(13), cx);
    until(cx, "the other batch's cell", |cx| {
        state(&editor, 13, cx).is_some_and(|s| is_duration(&s))
    });
    assert_eq!(state(&editor, 5, cx).as_deref(), Some("Failed"));
    assert_eq!(state(&editor, 10, cx), None);
    assert!(!root.join("ran.txt").exists());
    assert!(output_lines(&editor, cx).contains(&"other".to_owned()));

    // The failing cell run again while it runs: its first run's failure
    // still stops its batch.
    // The cell holds its running state while hold.txt exists, so the test
    // never races a transient state: it lets go once it has seen it.
    let hold = root.join("hold.txt");
    fs::write(&hold, "").unwrap();
    dispatch("notebook.run_below", Some(5), cx);
    until(cx, "the failing cell running", |cx| {
        state(&editor, 5, cx).as_deref() == Some("Running…")
    });
    dispatch("notebook.run_cell", Some(5), cx);
    fs::remove_file(&hold).unwrap();
    let status = |cx: &mut VisualTestContext| kernel_status(&workbench, cx);
    until(cx, "both runs done", |cx| {
        status(cx).as_deref() == Some("Kernel: idle")
            && state(&editor, 5, cx).as_deref() == Some("Failed")
    });
    assert!(!root.join("ran.txt").exists());
    assert_eq!(state(&editor, 10, cx), None);

    // Its marker deleted while it runs: the same.
    fs::write(&hold, "").unwrap();
    dispatch("notebook.run_below", Some(5), cx);
    until(cx, "the failing cell running again", |cx| {
        state(&editor, 5, cx).as_deref() == Some("Running…")
    });
    let marker = editor.read_with(cx, |editor, _| {
        let text = editor.model().text();
        text.row_start(5)..text.row_start(6)
    });
    editor.update(cx, |editor, cx| {
        editor.edit_and_reveal(|_| vec![(marker, String::new())], cx);
    });
    settle(cx);
    fs::remove_file(&hold).unwrap();
    until(cx, "the deleted cell's run done", |cx| {
        status(cx).as_deref() == Some("Kernel: idle")
    });
    // Long enough for a cell wrongly let through to have written.
    thread::sleep(Duration::from_millis(300));
    draw(cx);
    assert!(!root.join("ran.txt").exists());
}

const BATCHES: &str = "# %%\nhits = globals().get('hits', 0) + 1\nprint(hits)\n\n\n\
# %%\nimport os, time; end = time.time() + 60\nwhile os.path.exists('hold.txt') and time.time() < end: time.sleep(0.02)\nraise ValueError('stop')\n\n\
# %%\nopen('ran.txt', 'w').write('ran')\n\n\
# %%\nprint('other')\n";

const RAISES: &str = "# %%\ndef f():\n    return 1 / 0\n\n# %%\nf()\n";

#[gpui::test]
fn errors_render_with_clickable_traceback_rows(cx: &mut TestAppContext) {
    let mut f = open(cx, "cells.py", RAISES, true);
    gated(&mut f);
    let path = f.path.display().to_string();
    let (editor, cx) = (f.editor.clone(), &mut *f.cx);
    dispatch("notebook.run_all", None, cx);
    until(cx, "the error", |cx| {
        outputs(&editor, cx)
            .iter()
            .any(|(_, tint, _)| *tint == Tint::Error)
    });
    until(cx, "the failed state", |cx| {
        state(&editor, 4, cx).as_deref() == Some("Failed")
    });
    let blocks = outputs(&editor, cx);
    assert_eq!(blocks.len(), 1, "{blocks:?}");
    let (above, tint, lines) = &blocks[0];
    // After the last row.
    assert_eq!((*above, *tint), (7, Tint::Error));
    assert_eq!(lines[0], "ZeroDivisionError: division by zero");
    let frame = format!("  File \"{path}\", line 3, in f");
    let at = lines
        .iter()
        .position(|line| *line == frame)
        .unwrap_or_else(|| panic!("{lines:#?}"));
    // The exception's line shows once, first.
    assert_eq!(
        lines
            .iter()
            .filter(|line| line.starts_with("ZeroDivisionError"))
            .count(),
        1
    );

    // A screen reader reads the error's rows where they show.
    let read = labels(cx);
    assert!(
        read.contains(&"ZeroDivisionError: division by zero".to_owned()),
        "{read:?}"
    );
    assert!(read.contains(&frame), "{read:?}");

    // A click on that row goes to line 3.
    let id = editor.read_with(cx, |editor, _| {
        (editor.blocks().iter())
            .find(|block| block.id >> 48 == 0x6e62)
            .unwrap()
            .id
    });
    let left = editor.update(cx, |editor, _| editor.caret_bounds_at(0).unwrap().left());
    let found = (0..4000)
        .map(|y| point(left + px(8.), px(y as f32 / 2.)))
        .find(|position| {
            editor.read_with(cx, |editor, _| editor.host_line_at(*position))
                == Some((id, at as u32))
        });
    let position = found.expect("the traceback row is drawn");
    put_caret(&editor, 5, cx);
    cx.simulate_click(position, Modifiers::none());
    draw(cx);
    assert_eq!(caret_row(&editor, cx), 2);
}

const EDITED: &str = "# %%\na = 1\n\n# %%\nprint('b')\n\n# %%\nc = 3\n";

#[gpui::test]
fn outputs_follow_edits_and_go_stale(cx: &mut TestAppContext) {
    let mut f = open(cx, "cells.py", EDITED, true);
    gated(&mut f);
    let (editor, cx) = (f.editor.clone(), &mut *f.cx);
    dispatch("notebook.run_cell", Some(3), cx);
    until(cx, "the output", |cx| output_lines(&editor, cx) == ["b"]);
    until(cx, "the duration", |cx| {
        state(&editor, 3, cx).is_some_and(|s| is_duration(&s))
    });
    // Running wrote nothing to the buffer.
    assert_eq!(text(&editor, cx), EDITED);
    assert_eq!(
        outputs(&editor, cx),
        [(6, Tint::Muted, vec!["b".to_owned()])]
    );

    // Two rows above the cells, a preamble with no header: the headers and
    // the output move down with them, the output before any parse.
    editor.update(cx, |editor, cx| {
        editor.edit_and_reveal(|_| vec![(0..0, "import os\nimport sys\n".to_owned())], cx);
    });
    draw(cx);
    assert_eq!(
        outputs(&editor, cx),
        [(8, Tint::Muted, vec!["b".to_owned()])]
    );
    settle(cx);
    assert_eq!(
        headers(&editor, cx)
            .iter()
            .map(|(row, _)| *row)
            .collect::<Vec<_>>(),
        [2, 5, 8]
    );
    assert!(!headers(&editor, cx)[1].1.contains(&"Stale".to_owned()));

    // An edit inside it: stale, its output kept.
    let inside = editor.read_with(cx, |editor, _| editor.model().text().row_start(6) + 5);
    editor.update(cx, |editor, cx| {
        editor.edit_and_reveal(|_| vec![(inside..inside, " + 'c'".to_owned())], cx);
    });
    settle(cx);
    assert!(
        headers(&editor, cx)[1].1.contains(&"Stale".to_owned()),
        "{:?}",
        headers(&editor, cx)
    );
    assert_eq!(output_lines(&editor, cx), ["b"]);

    // A rerun cancelled before it starts leaves the output as it was:
    // stale, from its last run. The cell before it fails, which stops the
    // batch.
    let first = editor.read_with(cx, |editor, _| editor.model().text().row_start(3));
    editor.update(cx, |editor, cx| {
        editor.edit_and_reveal(|_| vec![(first..first + 5, "a = 1 / 0".to_owned())], cx);
    });
    settle(cx);
    dispatch("notebook.run_below", Some(2), cx);
    until(cx, "the first cell failed", |cx| {
        state(&editor, 2, cx).as_deref() == Some("Failed")
    });
    let second = headers(&editor, cx)[1].1.clone();
    assert!(is_duration(&second[2]), "{second:?}");
    assert_eq!(second[3], "Stale");
    let b = outputs(&editor, cx);
    assert!(b.contains(&(8, Tint::Muted, vec!["b".to_owned()])), "{b:?}");

    // Its marker line deleted: the cell goes, and its output.
    let marker = editor.read_with(cx, |editor, _| {
        let text = editor.model().text();
        text.row_start(5)..text.row_start(6)
    });
    editor.update(cx, |editor, cx| {
        editor.edit_and_reveal(|_| vec![(marker, String::new())], cx);
    });
    settle(cx);
    assert!(!output_lines(&editor, cx).contains(&"b".to_owned()));
    assert_eq!(headers(&editor, cx).len(), 2);
}

const RESTARTED: &str = "# %%\nx = 41\n\n# %%\nprint(x + 1)\n\n# %%\nimport time\nprint('start', flush=True)\ntime.sleep(30)\n";

#[gpui::test]
fn restart_clear_and_interrupt(cx: &mut TestAppContext) {
    let mut f = open(cx, "cells.py", RESTARTED, true);
    gated(&mut f);
    let (editor, cx) = (f.editor.clone(), &mut *f.cx);
    dispatch("notebook.run_cell", Some(0), cx);
    dispatch("notebook.run_cell", Some(3), cx);
    until(cx, "42", |cx| output_lines(&editor, cx) == ["42"]);
    let first = cx
        .update(|_, cx| notebook::kernel_pid(&editor, cx))
        .unwrap();

    // A fresh namespace: x is gone. The outputs stay, stale.
    dispatch("notebook.restart_kernel", None, cx);
    assert_eq!(cx.update(|_, cx| notebook::kernel_pid(&editor, cx)), None);
    assert_eq!(output_lines(&editor, cx), ["42"]);
    assert!(headers(&editor, cx)[1].1.contains(&"Stale".to_owned()));
    dispatch("notebook.run_cell", Some(3), cx);
    until(cx, "the NameError", |cx| {
        output_lines(&editor, cx).first().map(String::as_str)
            == Some("NameError: name 'x' is not defined")
    });
    let second = cx
        .update(|_, cx| notebook::kernel_pid(&editor, cx))
        .unwrap();
    assert_ne!(first, second);
    assert!(!headers(&editor, cx)[1].1.contains(&"Stale".to_owned()));

    // Clearing: the cell's, then all.
    dispatch("notebook.run_cell", Some(0), cx);
    dispatch("notebook.clear_cell_output", Some(3), cx);
    assert_eq!(output_lines(&editor, cx), Vec::<String>::new());
    dispatch("notebook.run_cell", Some(3), cx);
    until(cx, "42 again", |cx| output_lines(&editor, cx) == ["42"]);
    dispatch("notebook.clear_outputs", None, cx);
    assert_eq!(outputs(&editor, cx), []);

    // An interrupt ends the running cell.
    dispatch("notebook.run_cell", Some(6), cx);
    until(cx, "the cell started", |cx| {
        output_lines(&editor, cx) == ["start"]
    });
    dispatch("notebook.interrupt", None, cx);
    until(cx, "the KeyboardInterrupt", |cx| {
        output_lines(&editor, cx)
            .iter()
            .any(|line| line == "KeyboardInterrupt")
    });
    until(cx, "the cell failed", |cx| {
        state(&editor, 6, cx).as_deref() == Some("Failed")
    });
}

#[gpui::test]
fn untrusted_folder_and_untitled_buffer_do_not_run(cx: &mut TestAppContext) {
    let mut f = open(cx, "cells.py", THREE_PRINTS, false);
    gated(&mut f);
    let path = f.path.clone();
    let (workbench, editor, cx) = (f.workbench.clone(), f.editor.clone(), &mut *f.cx);
    let trust = vec!["Trust this folder to run cells".to_owned()];
    assert_eq!(headers(&editor, cx), [(0, trust.clone()), (3, trust)]);
    assert_eq!(
        header_invocations(&editor, 0, cx),
        [Some(Invocation::of("notebook.trust_folder").unwrap())]
    );
    dispatch("notebook.run_cell", Some(0), cx);
    // Refused at the last cell: no cell added, the caret where it was.
    put_caret(&editor, 4, cx);
    cx.simulate_keystrokes("shift-enter");
    draw(cx);
    assert_eq!(text(&editor, cx), THREE_PRINTS);
    assert_eq!(caret_row(&editor, cx), 4);
    assert!(!cx.update(|_, cx| notebook::any_kernel(cx)));
    assert_eq!(outputs(&editor, cx), []);
    let said = toasts(&workbench, cx);
    assert!(
        said.iter()
            .any(|toast| toast == "Trust this folder to run cells"),
        "{said:?}"
    );

    // The header asks whether to trust the folder, as opening one does;
    // trusting it brings the commands back.
    // The root's own question, asked as it opened: not trusted.
    assert!(cx.has_pending_prompt());
    cx.simulate_prompt_answer("Don't Trust");
    draw(cx);
    assert!(!cx.has_pending_prompt());
    let ask = |editor: &Entity<EditorView>, cx: &mut VisualTestContext| {
        let invocation = header_invocations(editor, 0, cx)[0].clone().unwrap();
        run(invocation, cx);
        until(cx, "the trust prompt", |cx| cx.has_pending_prompt());
        cx.simulate_prompt_answer("Trust Folder");
    };
    ask(&editor, cx);
    let run_cell = vec!["Run Cell".to_owned(), "Run Below".to_owned()];
    until(cx, "the trusted headers", |cx| {
        headers(&editor, cx).first().map(|h| &h.1) == Some(&run_cell)
    });
    let decided = |folder: &Path, cx: &mut VisualTestContext| {
        cx.update(|_, cx| kiln_shell::trust::decided(folder, cx))
    };
    let root = path.parent().unwrap().to_owned();
    assert_eq!(decided(&root, cx), Some(true));

    // A folder under the trusted root that is itself untrusted: as an
    // untrusted root.
    let sub = path.parent().unwrap().join("sub");
    fs::create_dir(&sub).unwrap();
    fs::write(sub.join("cells.py"), THREE_PRINTS).unwrap();
    cx.update(|_, cx| crate::trust::decide(&sub, false, cx));
    let pane = workbench.read_with(cx, |workbench, _| workbench.pane().clone());
    let nested = sub.join("cells.py");
    cx.update(|window, cx| pane.update(cx, |pane, cx| pane.open(nested, window, cx)));
    draw(cx);
    let inner = pane.read_with(cx, |pane, _| pane.active_editor().cloned().unwrap());
    let shown = inner.clone();
    until(cx, "the nested headers", |cx| {
        !headers(&shown, cx).is_empty()
    });
    let trust = vec!["Trust this folder to run cells".to_owned()];
    assert_eq!(
        headers(&inner, cx),
        [(0, trust.clone()), (3, trust.clone())]
    );
    dispatch("notebook.run_cell", Some(0), cx);
    assert!(!cx.update(|_, cx| notebook::any_kernel(cx)));
    // Its header asks about it, not the root.
    ask(&inner, cx);
    until(cx, "the nested folder trusted", |cx| {
        headers(&inner, cx).first().map(|h| &h.1) == Some(&run_cell)
    });
    assert_eq!(decided(&sub, cx), Some(true));

    // A file outside the root: its own folder is asked about.
    let outside = tempfile::tempdir().unwrap();
    let elsewhere = dunce::canonicalize(outside.path()).unwrap();
    fs::write(elsewhere.join("cells.py"), THREE_PRINTS).unwrap();
    let opened = elsewhere.join("cells.py");
    cx.update(|window, cx| pane.update(cx, |pane, cx| pane.open(opened, window, cx)));
    draw(cx);
    let away = pane.read_with(cx, |pane, _| pane.active_editor().cloned().unwrap());
    let shown = away.clone();
    until(cx, "the outside file's headers", |cx| {
        headers(&shown, cx).first().map(|h| &h.1) == Some(&trust)
    });
    ask(&away, cx);
    until(cx, "the outside folder trusted", |cx| {
        headers(&away, cx).first().map(|h| &h.1) == Some(&run_cell)
    });
    assert_eq!(decided(&elsewhere, cx), Some(true));

    // An untitled buffer: the commands don't run, and say why.
    dispatch("workbench.new_file", None, cx);
    let untitled = workbench.read_with(cx, |workbench, cx| {
        workbench.active_editor(cx).cloned().unwrap()
    });
    assert!(untitled.read_with(cx, |editor, _| editor.model().path().is_none()));
    untitled.update(cx, |editor, cx| {
        editor.set_language(Some("python"), cx);
        editor.edit_and_reveal(|_| vec![(0..0, "# %%\nprint(1)\n".to_owned())], cx);
    });
    let shown = untitled.clone();
    until(cx, "the untitled headers", |cx| {
        !headers(&shown, cx).is_empty()
    });
    assert_eq!(
        headers(&untitled, cx),
        [(
            0,
            vec![
                "Run Cell".into(),
                "Run Below".into(),
                "Save the file to run cells".into()
            ]
        )]
    );
    assert_eq!(header_invocations(&untitled, 0, cx), [None, None, None]);
    dispatch("notebook.run_cell", Some(0), cx);
    // Run and Advance at its last cell adds no cell either.
    cx.update(|window, cx| window.focus(&untitled.focus_handle(cx), cx));
    put_caret(&untitled, 1, cx);
    cx.simulate_keystrokes("shift-enter");
    draw(cx);
    assert_eq!(text(&untitled, cx), "# %%\nprint(1)\n");
    assert!(!cx.update(|_, cx| notebook::any_kernel(cx)));
    assert!(
        toasts(&workbench, cx)
            .iter()
            .any(|toast| toast == "Save the file to run cells")
    );

    // A kernel that dies fails the cells queued after, in one toast.
    let dies = path.with_file_name("dies.py");
    fs::write(&dies, DIES).unwrap();
    let pane = workbench.read_with(cx, |workbench, _| workbench.pane().clone());
    cx.update(|window, cx| pane.update(cx, |pane, cx| pane.open(dies, window, cx)));
    draw(cx);
    let editor = pane.read_with(cx, |pane, _| pane.active_editor().cloned().unwrap());
    let shown = editor.clone();
    until(cx, "the headers", |cx| headers(&shown, cx).len() == 4);
    dispatch("notebook.run_all", None, cx);
    until(cx, "the queued cells failed", |cx| {
        state(&editor, 4, cx).as_deref() == Some("Failed")
            && state(&editor, 7, cx).as_deref() == Some("Failed")
    });
    let died: Vec<String> = (toasts(&workbench, cx).into_iter())
        .filter(|toast| toast.contains("stopped"))
        .collect();
    assert_eq!(
        died,
        ["The Python kernel for dies.py stopped (exit code 3)"]
    );
    assert_eq!(
        kernel_status(&workbench, cx).as_deref(),
        Some("Kernel: dead")
    );
    // The next run starts another.
    dispatch("notebook.run_cell", Some(4), cx);
    until(cx, "a new kernel's output", |cx| {
        output_lines(&editor, cx) == ["1"]
    });

    // A run asked for once the kernel is dying, before its death is heard:
    // the cell's fork holds the kernel's output open, so it is dying for
    // two seconds (`notebook_kernel::READERS_GRACE`) before it says so.
    dispatch("notebook.run_cell", Some(10), cx);
    let deadline = Instant::now() + Duration::from_secs(30);
    while cx.update(|_, cx| notebook::kernel_alive(&editor, cx)) != Some(false) {
        assert!(Instant::now() < deadline, "the kernel never died");
        thread::sleep(Duration::from_millis(5));
        cx.run_until_parked();
    }
    assert_ne!(
        kernel_status(&workbench, cx).as_deref(),
        Some("Kernel: dead")
    );
    dispatch("notebook.run_cell", Some(7), cx);
    assert_eq!(state(&editor, 7, cx).as_deref(), Some("Queued"));
    until(cx, "the run after the death", |cx| {
        output_lines(&editor, cx).contains(&"2".to_owned())
    });
    assert_eq!(state(&editor, 10, cx).as_deref(), Some("Failed"));
    // Its death is said too, though another kernel had started: three
    // toasts show, so it waits its turn.
    let layer = workbench.read_with(cx, |workbench, _| workbench.toasts().clone());
    assert_eq!(layer.read_with(cx, |layer, _| layer.queue().waiting()), 1);

    // Run All asked for while it is dying again, whose first cell kills the
    // next kernel too: the rest fail with that one, none left waiting.
    dispatch("notebook.run_cell", Some(10), cx);
    let deadline = Instant::now() + Duration::from_secs(30);
    while cx.update(|_, cx| notebook::kernel_alive(&editor, cx)) != Some(false) {
        assert!(Instant::now() < deadline, "the kernel never died");
        thread::sleep(Duration::from_millis(5));
        cx.run_until_parked();
    }
    dispatch("notebook.run_all", None, cx);
    assert_eq!(state(&editor, 4, cx).as_deref(), Some("Queued"));
    until(cx, "the second death's cells failed", |cx| {
        [0, 4, 7, 10]
            .iter()
            .all(|row| state(&editor, *row, cx).as_deref() == Some("Failed"))
    });
    assert_eq!(
        kernel_status(&workbench, cx).as_deref(),
        Some("Kernel: dead")
    );

    // A folder trusted under a root that isn't: its file's header runs, and
    // so does the file, its kernel in its own folder.
    cx.update(|_, cx| crate::trust::decide(&root, false, cx));
    let nested = sub.join("cells.py");
    cx.update(|window, cx| pane.update(cx, |pane, cx| pane.open(nested, window, cx)));
    draw(cx);
    let inner = pane.read_with(cx, |pane, _| pane.active_editor().cloned().unwrap());
    assert_eq!(decided(&sub, cx), Some(true));
    assert_eq!(
        headers(&inner, cx).first().map(|h| h.1.clone()),
        Some(run_cell)
    );
    dispatch("notebook.run_cell", Some(0), cx);
    until(cx, "the trusted folder's run", |cx| {
        output_lines(&inner, cx) == ["one"]
    });
}

const DIES: &str = "# %%\nimport os\nos._exit(3)\n\n# %%\nprint(1)\n\n# %%\nprint(2)\n\n\
# %%\nimport os, time\nif os.fork() == 0:\n    os.setsid()\n    time.sleep(4)\n    os._exit(0)\nos._exit(4)\n";

#[gpui::test]
fn kernels_take_the_windows_python_environment(cx: &mut TestAppContext) {
    let mut f = open(
        cx,
        "cells.py",
        "# %%\nimport os\nprint(os.environ.get('NB_ENV'))\n",
        true,
    );
    gated(&mut f);
    // An environment whose python says where it is.
    let env = f.path.parent().unwrap().join("env");
    fs::create_dir_all(env.join("bin")).unwrap();
    let python = env.join("bin/python");
    fs::write(&python, "#!/bin/sh\nNB_ENV=project exec python3 \"$@\"\n").unwrap();
    let mut permissions = fs::metadata(&python).unwrap().permissions();
    std::os::unix::fs::PermissionsExt::set_mode(&mut permissions, 0o755);
    fs::set_permissions(&python, permissions).unwrap();
    // The window's settings name it, as a project's settings file would.
    let mut after = Settings::default();
    after.lsp.python_environment = Some("env".to_owned());
    let event = SettingsEvent {
        settings: Arc::new(after),
        previous: Arc::new(Settings::default()),
        diagnostics: Vec::new(),
    };
    let (workbench, editor, cx) = (f.workbench.clone(), f.editor.clone(), &mut *f.cx);
    workbench.update(cx, |workbench, cx| workbench.reload_settings(&event, cx));
    draw(cx);
    dispatch("notebook.run_cell", Some(0), cx);
    until(cx, "the cell's output", |cx| {
        !output_lines(&editor, cx).is_empty()
    });
    assert_eq!(output_lines(&editor, cx), ["project"]);
}

const REVOKED: &str = "# %%\nimport os, time\nprint(os.getcwd(), flush=True)\nwhile not os.path.exists('release'): time.sleep(0.01)\n\n\
# %%\nopen('after.txt', 'w').write('ran')\n";

/// Trust taken back stops the kernel: its waiting cells don't run, the
/// running one fails, whether the file's folder or the root the kernel
/// runs in is untrusted.
#[gpui::test]
fn revoking_trust_stops_the_kernel(cx: &mut TestAppContext) {
    let mut f = open(cx, "cells.py", REVOKED, true);
    gated(&mut f);
    let root = f.path.parent().unwrap().to_owned();
    let (editor, cx) = (f.editor.clone(), &mut *f.cx);
    let decide = |folder: &Path, trusted: bool, cx: &mut VisualTestContext| {
        cx.update(|_, cx| crate::trust::decide(folder, trusted, cx));
        draw(cx);
    };
    dispatch("notebook.run_below", Some(0), cx);
    until(cx, "the first cell running", |cx| {
        state(&editor, 0, cx).as_deref() == Some("Running…")
    });
    decide(&root, false, cx);
    assert_eq!(cx.update(|_, cx| notebook::kernel_pid(&editor, cx)), None);
    assert!(!cx.update(|_, cx| notebook::any_kernel(cx)));
    // Let a kernel left running finish, so a queued cell could still run.
    fs::write(root.join("release"), "").unwrap();
    // Long enough for a cell wrongly let through to have written.
    thread::sleep(Duration::from_millis(800));
    draw(cx);
    assert!(!root.join("after.txt").exists());
    // Trusted again, its header shows what became of the run: the running
    // cell failed, and so did the waiting one, which never ran.
    decide(&root, true, cx);
    assert_eq!(state(&editor, 0, cx).as_deref(), Some("Failed"));
    assert_eq!(state(&editor, 5, cx).as_deref(), Some("Failed"));

    // A file in a trusted folder under the root: its kernel runs in the
    // root while that's trusted, and stops when it no longer is.
    let sub = root.join("sub");
    fs::create_dir(&sub).unwrap();
    decide(&sub, true, cx);
    fs::write(sub.join("cells.py"), REVOKED).unwrap();
    let pane = f
        .workbench
        .read_with(cx, |workbench, _| workbench.pane().clone());
    let nested = sub.join("cells.py");
    cx.update(|window, cx| pane.update(cx, |pane, cx| pane.open(nested, window, cx)));
    draw(cx);
    let inner = pane.read_with(cx, |pane, _| pane.active_editor().cloned().unwrap());
    let shown = inner.clone();
    until(cx, "the nested headers", |cx| {
        headers(&shown, cx).len() == 2
    });
    // Let this one finish: its run is waited for below.
    fs::write(root.join("release"), "").unwrap();
    dispatch("notebook.run_cell", Some(0), cx);
    let cwd = |cx: &mut VisualTestContext| output_lines(&inner, cx).first().cloned();
    until(cx, "the cell's folder", |cx| cwd(cx).is_some());
    assert_eq!(cwd(cx), Some(root.display().to_string()));
    until(cx, "the first run done", |cx| {
        state(&inner, 0, cx).is_some_and(|s| is_duration(&s))
    });
    decide(&root, false, cx);
    assert_eq!(cx.update(|_, cx| notebook::kernel_pid(&inner, cx)), None);
    // The file's folder still trusted, it runs again, now there.
    dispatch("notebook.run_cell", Some(0), cx);
    until(cx, "the run in its own folder", |cx| {
        cwd(cx) == Some(sub.display().to_string())
    });

    // A file reached through a link under the trusted root, whose real
    // folder, outside it, is trusted on its own: taking that trust back
    // stops its kernel mid-batch, though the link's folder is still
    // trusted through the root.
    decide(&root, true, cx);
    // The linked file's cell must hold again.
    fs::remove_file(root.join("release")).unwrap();
    let outside = tempfile::tempdir().unwrap();
    let real = dunce::canonicalize(outside.path()).unwrap();
    decide(&real, true, cx);
    fs::write(real.join("cells.py"), REVOKED).unwrap();
    std::os::unix::fs::symlink(&real, root.join("link")).unwrap();
    let linked = root.join("link").join("cells.py");
    cx.update(|window, cx| pane.update(cx, |pane, cx| pane.open(linked, window, cx)));
    draw(cx);
    let via = pane.read_with(cx, |pane, _| pane.active_editor().cloned().unwrap());
    let shown = via.clone();
    until(cx, "the linked file's headers", |cx| {
        headers(&shown, cx).first().map(|h| h.1.len()) == Some(2)
    });
    dispatch("notebook.run_below", Some(0), cx);
    until(cx, "the linked file's first cell running", |cx| {
        state(&via, 0, cx).as_deref() == Some("Running…")
    });
    decide(&real, false, cx);
    assert_eq!(cx.update(|_, cx| notebook::kernel_pid(&via, cx)), None);
    // Release it wherever it runs, so the queued cell could still run.
    fs::write(root.join("release"), "").unwrap();
    fs::write(real.join("release"), "").unwrap();
    thread::sleep(Duration::from_millis(800));
    draw(cx);
    assert!(!root.join("after.txt").exists());
    assert!(!real.join("after.txt").exists());
}

/// The same file open in two windows, each with a buffer of its own: each
/// keeps its own cells and outputs, through edits in the other, and both
/// run in the file's one kernel.
#[gpui::test]
fn two_windows_keep_their_own_cells(cx: &mut TestAppContext) {
    let mut f = open(cx, "cells.py", THREE_PRINTS, true);
    gated(&mut f);
    let path = f.path.clone();
    let root = path.parent().unwrap().to_owned();
    let first = f.editor.clone();
    let launch = crate::Launch {
        root: Some(root),
        file: None,
    };
    let window = f.cx.update(|_, cx| {
        cx.open_window(Default::default(), move |window, cx| {
            cx.new(|cx| {
                let theme = fe_gpui::EditorTheme::default_dark(cx);
                let settings = fe_gpui::EditorSettings::default();
                Workbench::new(launch, theme, settings, window, cx)
            })
        })
        .unwrap()
    });
    let mut other = VisualTestContext::from_window(window.into(), f.cx);
    let workbench = window.root(&mut other).unwrap();
    let pane = workbench.read_with(&other, |workbench, _| workbench.pane().clone());
    let opened = path.clone();
    other.update(|window, cx| pane.update(cx, |pane, cx| pane.open(opened, window, cx)));
    draw(&mut other);
    let second = pane.read_with(&other, |pane, _| pane.active_editor().cloned().unwrap());
    let buffers = |cx: &mut VisualTestContext| {
        let one = first.read_with(cx, |editor, _| editor.model().buffer().id());
        let two = second.read_with(cx, |editor, _| editor.model().buffer().id());
        (one, two)
    };
    let (one, two) = buffers(&mut other);
    assert_ne!(one, two, "the windows share a buffer");
    let shown = second.clone();
    until(&mut other, "the second window's headers", |cx| {
        headers(&shown, cx).len() == 2
    });

    // Rows above the cells in the first: only its headers move.
    first.update(&mut other, |editor, cx| {
        editor.edit_and_reveal(|_| vec![(0..0, "a = 1\nb = 2\n".to_owned())], cx);
    });
    settle(&mut other);
    let rows = |editor: &Entity<EditorView>, cx: &mut VisualTestContext| {
        (headers(editor, cx).into_iter())
            .map(|(row, _)| row)
            .collect::<Vec<_>>()
    };
    assert_eq!(rows(&first, &mut other), [2, 5]);
    assert_eq!(rows(&second, &mut other), [0, 3]);

    // Each runs its second cell: its output under that cell, in its own
    // window, from the file's one kernel.
    let run_second = |row: u32, cx: &mut VisualTestContext| {
        let args = Value::Object([("row".to_owned(), row.into())].into_iter().collect());
        let context = ContextStack::new()
            .with(ContextFrame::new("workbench"))
            .with(ContextFrame::new("editor"));
        let invocation = Invocation::of("notebook.run_cell").unwrap().args(args);
        cx.update(|window, cx| {
            window.dispatch_action(Box::new(RunCommand(invocation.context(context))), cx)
        });
        draw(cx);
    };
    run_second(3, &mut other);
    until(&mut other, "the second window's output", |cx| {
        outputs(&second, cx) == [(6, Tint::Muted, vec!["two".to_owned()])]
    });
    assert_eq!(outputs(&first, &mut other), []);
    let kernel = other
        .update(|_, cx| notebook::kernel_pid(&second, cx))
        .unwrap();
    f.cx.update(|window, cx| window.focus(&first.focus_handle(cx), cx));
    run_second(5, f.cx);
    until(f.cx, "the first window's output", |cx| {
        outputs(&first, cx) == [(8, Tint::Muted, vec!["two".to_owned()])]
    });
    assert_eq!(
        f.cx.update(|_, cx| notebook::kernel_pid(&first, cx)),
        Some(kernel)
    );

    assert_eq!(
        outputs(&second, f.cx),
        [(6, Tint::Muted, vec!["two".to_owned()])]
    );

    // Clear All Outputs is the file's: both windows' go.
    dispatch("notebook.clear_outputs", None, f.cx);
    draw(&mut other);
    assert_eq!(outputs(&first, f.cx), []);
    assert_eq!(outputs(&second, &mut other), []);
}

#[test]
fn outputs_keep_to_30_rows_and_each_tint_to_a_block() {
    let rows = |blocks: &[(u64, Tint, Vec<String>)]| -> usize {
        blocks.iter().map(|(_, _, lines)| lines.len()).sum()
    };
    // 41 lines: 29 shown and a 30th saying how many more.
    let cut = notebook::output_blocks(40, 0, false);
    assert_eq!(rows(&cut), 30);
    assert_eq!(cut.last().unwrap().2.last().unwrap(), "… 12 more lines");
    // 30 lines: all of them, the error's in its tint.
    let whole = notebook::output_blocks(29, 0, false);
    assert_eq!(rows(&whole), 30);
    assert_eq!(whole.last().unwrap().1, Tint::Error);
    assert_eq!(whole.last().unwrap().2, ["ValueError: x"]);
    // Shown whole, a block for each run of one tint, however many, each
    // with an id of its own: the error last, in its tint.
    let runs = notebook::output_blocks(0, 140, true);
    assert_eq!(runs.len(), 141);
    let tints: Vec<Tint> = runs.iter().map(|(_, tint, _)| *tint).collect();
    assert!(
        tints[..140]
            .chunks(2)
            .all(|pair| pair == [Tint::Warning, Tint::Muted]),
        "{tints:?}"
    );
    assert_eq!(tints[140], Tint::Error);
    let mut ids: Vec<u64> = runs.iter().map(|(id, ..)| *id).collect();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), 141);
}

#[test]
fn stream_text_merges_and_overwrites() {
    assert_eq!(notebook::streamed(&["a", "b\nc"]), ["ab", "c"]);
    assert_eq!(
        notebook::streamed(&["10%\r", "50%\r", "done\n", "next"]),
        ["done", "next"]
    );
    assert_eq!(notebook::streamed(&["one\r\ntwo\n"]), ["one", "two"]);
    assert_eq!(
        notebook::streamed(&["\x1b[31mred\x1b[0m plain\n"]),
        ["red plain"]
    );
    // An escape cut across chunks.
    assert_eq!(notebook::streamed(&["\x1b[3", "1mred\n"]), ["red"]);
    assert_eq!(notebook::streamed(&["\x1b]0;title\x07text\n"]), ["text"]);
}

#[test]
fn traceback_rows_name_only_this_file() {
    let path = Path::new("/p/cells.py");
    let row = "  File \"/p/cells.py\", line 12, in f";
    assert_eq!(
        notebook::traceback_target(row, path),
        Some((11, 2..row.len() - 6))
    );
    let other = "  File \"/p/other.py\", line 12, in f";
    assert_eq!(notebook::traceback_target(other, path), None);
    assert_eq!(notebook::traceback_target("    return 1 / 0", path), None);
}
