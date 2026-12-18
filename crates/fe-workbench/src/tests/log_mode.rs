//! Log mode in the editor (`log_mode.rs`) in a real workbench, on a paused
//! clock: entry by name and by content, the toggle, level colours and the
//! frame budget.

use std::{path::Path, time::Duration};

use fe_buffer::Buffer;
use fe_editor::decorations::{DecorationKind, DecorationProvider as _};
use fe_gpui::EditorView;
use fe_logstyle::{FRAME_BUDGET, Styler, names};
use gpui::{Entity, TestAppContext, VisualTestContext};

use super::reassigned_underline::{open, settle, workbench, write};
use super::{draw, run_command_in};
use crate::{
    Workbench,
    log_mode::{self, by_name},
};

const LOG: &str = "\
2026-12-18T10:00:00Z INFO server started on port 8080
2026-12-18T10:00:01Z ERROR failed to open /var/lib/app/state
";

/// Each log colour over `editor`'s text: the text and the name it's drawn
/// in.
fn colours(editor: &Entity<EditorView>, cx: &mut VisualTestContext) -> Vec<(String, String)> {
    editor.read_with(cx, |view, _| {
        let model = view.model();
        let text = model.text().to_string();
        (model.decorations(0..text.len()).into_iter())
            .filter_map(|decoration| match decoration.kind {
                DecorationKind::Foreground(name) if name.starts_with("log.") => {
                    Some((text[decoration.range].to_owned(), name.to_string()))
                }
                _ => None,
            })
            .collect()
    })
}

/// The styler `editor` has, if it's in log mode.
fn styler(
    workbench: &Entity<Workbench>,
    editor: &Entity<EditorView>,
    cx: &mut VisualTestContext,
) -> Option<Styler> {
    cx.read(|cx| {
        let styles = log_mode::styles_of(workbench, editor, cx).expect("the editor is followed");
        styles.borrow().styler().cloned()
    })
}

/// Whether the focused editor's key context has the `log` flag.
fn flagged(cx: &mut VisualTestContext) -> bool {
    cx.update(|window, _| {
        (window.context_stack().iter()).any(|context| context.contains(log_mode::FLAG))
    })
}

/// Runs `log.toggle_log_mode` from the focused editor and lets it land.
fn toggle(cx: &mut VisualTestContext) {
    run_command_in("log.toggle_log_mode", &["workbench", "editor"], cx);
    settle(cx);
}

fn pair(text: &str, name: &str) -> (String, String) {
    (text.to_owned(), name.to_owned())
}

#[gpui::test]
fn a_log_file_opens_styled(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = write(&dir, "server.log", LOG);
    let (workbench, cx) = workbench(cx);
    let editor = open(&workbench, &path, cx);
    assert_eq!(styler(&workbench, &editor, cx), Some(Styler::Generic));
    assert!(flagged(cx));

    let colours = colours(&editor, cx);
    // An info row: its tokens in their colours.
    for expected in [
        pair("2026-12-18T10:00:00Z", names::TIMESTAMP),
        pair("INFO", names::LEVEL_INFO),
        pair("8080", names::NUMBER),
    ] {
        assert!(colours.contains(&expected), "{expected:?} in {colours:?}");
    }
    // An error row: whole in the error colour but for its timestamp.
    let error = &colours[colours
        .iter()
        .position(|(text, _)| text == "2026-12-18T10:00:01Z")
        .expect("the error row's timestamp")..];
    assert_eq!(
        error,
        [
            pair("2026-12-18T10:00:01Z", names::TIMESTAMP),
            pair(
                " ERROR failed to open /var/lib/app/state",
                names::LEVEL_ERROR
            ),
        ]
    );
}

#[gpui::test]
fn a_plain_text_file_under_a_logs_directory_enters_log_mode_by_name(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("logs")).unwrap();
    // Nothing in it a log by content would need.
    let text = "server started on port 8080\nwarning: disk at 91%\n";
    let under = write(&dir, "logs/worker", text);
    let elsewhere = write(&dir, "worker", text);
    let (workbench, cx) = workbench(cx);

    let editor = open(&workbench, &under, cx);
    assert!(
        editor.read_with(cx, |view, _| view.syntax().is_none()),
        "Plain Text"
    );
    assert_eq!(styler(&workbench, &editor, cx), Some(Styler::Generic));
    assert!(colours(&editor, cx).contains(&pair("warning: disk at 91%", names::LEVEL_WARNING)));

    let editor = open(&workbench, &elsewhere, cx);
    assert_eq!(styler(&workbench, &editor, cx), None);
    assert_eq!(colours(&editor, cx), []);
    assert!(!flagged(cx));
}

#[test]
fn the_names_that_enter_log_mode() {
    for name in [
        "app.log",
        "APP.LOG",
        "app.log.1",
        "app.log.2026-12-18",
        "catalina.out",
        "nohup.out",
        "syslog",
        "messages",
        "kern.log",
        "/var/log/nginx/access",
        "/srv/app/logs/worker",
    ] {
        assert!(by_name(Path::new(name)), "{name}");
    }
    for name in [
        "app.log.gz",
        "app.log.1.gz",
        "app.logger",
        "notes.txt",
        "catalog",
        "/srv/blog/post",
        "messages.txt",
        "logs",
        // Compressed rotations aren't text, under a log directory too.
        "/var/log/app.log.1.gz",
        "/var/log/syslog.2.gz",
        "/srv/app/logs/worker.zst",
    ] {
        assert!(!by_name(Path::new(name)), "{name}");
    }
}

#[gpui::test]
fn a_plain_text_log_is_detected_by_content_off_the_ui_thread(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let text = "\
time=2026-12-18T10:00:00Z level=info msg=\"started\" port=8080
time=2026-12-18T10:00:01Z level=error msg=\"failed\" path=/var/lib/app
";
    let path = write(&dir, "events.txt", text);
    let (workbench, cx) = workbench(cx);
    let pane = workbench.read_with(cx, |workbench, _| workbench.pane().clone());
    cx.update(|window, cx| pane.update(cx, |pane, cx| pane.open(path, window, cx)));
    draw(cx);
    let editor = workbench
        .read_with(cx, |workbench, cx| workbench.active_editor(cx).cloned())
        .expect("the file is shown");
    // Opened and drawn, the clock still: the sample waits for the rest, and
    // is read on a background thread after it.
    assert!(
        editor.read_with(cx, |view, _| view.syntax().is_none()),
        "Plain Text"
    );
    assert_eq!(styler(&workbench, &editor, cx), None);
    assert_eq!(colours(&editor, cx), []);

    settle(cx);
    assert_eq!(styler(&workbench, &editor, cx), Some(Styler::Logfmt));
    assert!(flagged(cx));
    let colours = colours(&editor, cx);
    assert!(colours.contains(&pair("level", names::KEY)), "{colours:?}");
    assert!(
        colours.contains(&pair("info", names::LEVEL_INFO)),
        "{colours:?}"
    );
}

#[gpui::test]
fn a_rs_file_is_not_detected(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    // The same lines as a Plain Text log, but Rust.
    let text = "\
time=2026-12-18T10:00:00Z level=info msg=\"started\" port=8080
time=2026-12-18T10:00:01Z level=error msg=\"failed\" path=/var/lib/app
";
    let path = write(&dir, "main.rs", text);
    let (workbench, cx) = workbench(cx);
    let editor = open(&workbench, &path, cx);
    assert!(
        editor.read_with(cx, |view, _| view.syntax().is_some()),
        "Rust"
    );
    assert_eq!(styler(&workbench, &editor, cx), None);
    assert_eq!(colours(&editor, cx), []);
    assert!(!flagged(cx));
}

#[gpui::test]
fn toggle_log_mode_clears_and_restores_the_decorations(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = write(&dir, "server.log", LOG);
    let (workbench, cx) = workbench(cx);
    let editor = open(&workbench, &path, cx);
    let styled = colours(&editor, cx);
    assert!(!styled.is_empty());
    assert!(flagged(cx));

    toggle(cx);
    assert_eq!(styler(&workbench, &editor, cx), None);
    assert_eq!(colours(&editor, cx), []);
    assert!(!flagged(cx));
    // Off stays off through an edit.
    editor.update(cx, |view, _| view.model_mut().set_cursor(0));
    cx.simulate_input("x");
    settle(cx);
    assert_eq!(colours(&editor, cx), []);
    cx.simulate_keystrokes("backspace");
    settle(cx);

    toggle(cx);
    assert_eq!(colours(&editor, cx), styled);
    assert!(flagged(cx));

    // On, too, in a file that isn't a log: the generic layer.
    let plain = write(&dir, "notes.txt", "warning: disk at 91%\n");
    let editor = open(&workbench, &plain, cx);
    assert_eq!(colours(&editor, cx), []);
    toggle(cx);
    assert_eq!(styler(&workbench, &editor, cx), Some(Styler::Generic));
    assert_eq!(
        colours(&editor, cx),
        [pair("warning: disk at 91%", names::LEVEL_WARNING)]
    );
}

/// Runs `log.toggle_log_mode` from the focused editor, drawn but with the
/// clock still, so its rest isn't over.
fn toggle_within_the_rest(cx: &mut VisualTestContext) {
    run_command_in("log.toggle_log_mode", &["workbench", "editor"], cx);
    draw(cx);
}

#[gpui::test]
fn a_second_toggle_within_the_rest_undoes_the_first(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workbench, cx) = workbench(cx);

    // On by name, its styler found: off and back on before either lands.
    let log = write(&dir, "server.log", LOG);
    let editor = open(&workbench, &log, cx);
    let styled = colours(&editor, cx);
    toggle_within_the_rest(cx);
    toggle_within_the_rest(cx);
    settle(cx);
    assert_eq!(colours(&editor, cx), styled);
    assert!(flagged(cx));

    // Off, in a file that isn't a log: on and back off.
    let plain = write(&dir, "notes.txt", "warning: disk at 91%\n");
    let editor = open(&workbench, &plain, cx);
    toggle_within_the_rest(cx);
    toggle_within_the_rest(cx);
    settle(cx);
    assert_eq!(styler(&workbench, &editor, cx), None);
    assert_eq!(colours(&editor, cx), []);
    assert!(!flagged(cx));

    // On by name, opened and drawn, its styler not found yet: one toggle
    // turns it off.
    let other = write(&dir, "worker.log", LOG);
    let pane = workbench.read_with(cx, |workbench, _| workbench.pane().clone());
    cx.update(|window, cx| pane.update(cx, |pane, cx| pane.open(other, window, cx)));
    draw(cx);
    let editor = workbench
        .read_with(cx, |workbench, cx| workbench.active_editor(cx).cloned())
        .expect("the file is shown");
    toggle_within_the_rest(cx);
    settle(cx);
    assert_eq!(styler(&workbench, &editor, cx), None);
    assert!(!flagged(cx));
}

#[gpui::test]
fn toggles_while_a_language_loads_take_effect_at_once(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = write(&dir, "server.log", LOG);
    let (workbench, cx) = workbench(cx);
    let editor = open(&workbench, &path, cx);
    let styled = colours(&editor, cx);
    assert!(!styled.is_empty());

    // A language that isn't loaded yet starts loading; the toggles run
    // before it's done, with nothing else let run between them.
    let loading =
        |cx: &mut VisualTestContext| editor.read_with(cx, |view, _| view.is_loading_language());
    let toggle_now = |cx: &mut VisualTestContext| {
        workbench.update(cx, |workbench, cx| workbench.toggle_log_mode(cx));
    };
    editor.update(cx, |view, cx| view.set_language(Some("rust"), cx));
    assert!(loading(cx));
    toggle_now(cx);
    assert!(loading(cx));
    assert_eq!(styler(&workbench, &editor, cx), None, "off at once");
    assert_eq!(colours(&editor, cx), []);

    // The second undoes the first: on, as by name, whatever the language.
    toggle_now(cx);
    assert!(loading(cx));
    settle(cx);
    assert!(!loading(cx));
    assert_eq!(styler(&workbench, &editor, cx), Some(Styler::Generic));
    assert!(colours(&editor, cx).contains(&pair("INFO", names::LEVEL_INFO)));
    assert!(flagged(cx));
}

#[gpui::test]
fn each_side_of_a_diff_toggles_on_its_own(cx: &mut TestAppContext) {
    use crate::tests::find_bar::{editor, opened, pane, run};
    use fe_gpui::DiffView;
    use gpui::Focusable as _;

    let (_dir, workbench, cx) = opened(cx, &[("server.log", LOG)]);
    let tab = editor(&pane(&workbench, cx), cx);
    cx.update(|window, cx| window.focus(&tab.focus_handle(cx), cx));
    tab.update(cx, |view, _| view.model_mut().set_cursor(0));
    cx.simulate_input("x");
    settle(cx);
    let source = colours(&tab, cx);
    assert!(!source.is_empty());

    // Compare with Saved: the saved text on the left, the buffer on the
    // right, each followed, and styled.
    run("diff.compare_saved", cx);
    settle(cx);
    let diff = workbench.read_with(cx, |workbench, cx| {
        let pane = workbench.pane().read(cx);
        (pane.active_item()).and_then(|item| item.downcast_ref::<DiffView>().cloned())
    });
    let diff = diff.expect("a diff view is shown");
    let [left, right] = diff.read_with(cx, |diff, _| [diff.left().clone(), diff.right().clone()]);
    assert!(!colours(&left, cx).is_empty());
    assert!(!colours(&right, cx).is_empty());

    // The working side, focused, turns off alone.
    cx.update(|window, cx| window.focus(&right.focus_handle(cx), cx));
    draw(cx);
    toggle(cx);
    assert_eq!(colours(&right, cx), []);
    assert!(!colours(&left, cx).is_empty());
    assert_eq!(colours(&tab, cx), source);

    // Then the saved side, focused.
    cx.update(|window, cx| window.focus(&left.focus_handle(cx), cx));
    draw(cx);
    toggle(cx);
    assert_eq!(colours(&left, cx), []);
    assert_eq!(colours(&right, cx), []);
    assert_eq!(colours(&tab, cx), source);

    // And the working side back on.
    cx.update(|window, cx| window.focus(&right.focus_handle(cx), cx));
    draw(cx);
    toggle(cx);
    assert!(!colours(&right, cx).is_empty());
    assert_eq!(colours(&left, cx), []);
}

#[gpui::test]
fn a_search_across_a_language_load_is_made_again_after_it(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let logfmt = "\
time=2026-12-18T10:00:00Z level=info msg=\"started\" port=8080
time=2026-12-18T10:00:01Z level=error msg=\"failed\" path=/var/lib/app
";
    let path = write(&dir, "events.txt", logfmt);
    let (workbench, cx) = workbench(cx);
    let editor = open(&workbench, &path, cx);
    assert_eq!(styler(&workbench, &editor, cx), Some(Styler::Logfmt));

    // Its text becomes JSON lines, and its search rests; meanwhile a
    // language starts loading, and Plain Text is chosen again, the entry
    // the search was for.
    let json =
        "{\"level\":\"info\",\"msg\":\"started\"}\n{\"level\":\"error\",\"msg\":\"failed\"}\n";
    editor.update(cx, |view, cx| {
        view.model_mut().select_all();
        view.model_mut().insert(json);
        cx.notify();
    });
    draw(cx);
    editor.update(cx, |view, cx| view.set_language(Some("rust"), cx));
    draw(cx);
    cx.executor().advance_clock(crate::csv_table::REST);
    draw(cx);
    editor.update(cx, |view, cx| view.set_language(None, cx));
    settle(cx);
    assert_eq!(styler(&workbench, &editor, cx), Some(Styler::JsonLines));
}

#[gpui::test]
fn a_search_refused_as_it_lands_is_over(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = write(
        &dir,
        "events.txt",
        "time=1 level=info msg=started port=8080\n",
    );
    let (workbench, cx) = workbench(cx);
    let editor = open(&workbench, &path, cx);
    assert_eq!(styler(&workbench, &editor, cx), Some(Styler::Logfmt));
    cx.simulate_input("x");
    draw(cx);
    assert!(cx.read(|cx| log_mode::searching(&workbench, &editor, cx)));

    // A search lands for an entry the editor no longer has, and is refused:
    // it's over all the same, so it can't stand in for the next.
    cx.update(|_, cx| log_mode::land_refused(&workbench, &editor, cx));
    assert!(!cx.read(|cx| log_mode::searching(&workbench, &editor, cx)));
    assert_eq!(styler(&workbench, &editor, cx), Some(Styler::Logfmt));
    settle(cx);
    assert!(!cx.read(|cx| log_mode::searching(&workbench, &editor, cx)));
    assert_eq!(styler(&workbench, &editor, cx), Some(Styler::Logfmt));
}

#[test]
fn a_long_rows_window_starting_inside_a_character_keeps_its_tokens_in_place() {
    // Three-byte characters, a number among them, past the cap: a window
    // asked for from any byte lands its edges inside characters.
    let filler = "日本語 ".repeat(1_200);
    let row = format!("{filler}error 4242 {filler}");
    let number = row.find("4242").unwrap();
    let snapshot = Buffer::new(&row).snapshot();
    let (styles, _) = log_mode::provider(Styler::Generic);
    for asked_from in number - 300..number - 280 {
        let mut out = Vec::new();
        styles.decorations(&snapshot, asked_from..asked_from + 600, &mut out);
        for item in &out {
            assert!(row.is_char_boundary(item.range.start), "{:?}", item.range);
            assert!(row.is_char_boundary(item.range.end), "{:?}", item.range);
        }
        let numbers: Vec<&str> = (out.iter())
            .filter(|item| item.kind == DecorationKind::Foreground(names::NUMBER.into()))
            .map(|item| &row[item.range.clone()])
            .collect();
        assert_eq!(numbers, ["4242"], "asked from {asked_from}");
    }

    // An error row over the cap is drawn whole in the error colour, from
    // the window's char-boundary start to its end.
    let row = format!("ERROR {filler}");
    let snapshot = Buffer::new(&row).snapshot();
    let (styles, _) = log_mode::provider(Styler::Generic);
    let asked = 5_001..5_601;
    let mut out = Vec::new();
    styles.decorations(&snapshot, asked.clone(), &mut out);
    let filled: Vec<_> = out.iter().map(|item| item.range.clone()).collect();
    assert_eq!(filled.len(), 1, "{filled:?}");
    assert!(row.is_char_boundary(filled[0].start) && row.is_char_boundary(filled[0].end));
    assert!(filled[0].start <= asked.start && asked.end <= filled[0].end);
}

#[gpui::test]
fn the_log_command_is_cataloged_and_listed_in_editors(cx: &mut TestAppContext) {
    use crate::command_catalog_tests::{draw, listed, opened};
    use fe_command::{CommandId, Value};

    let id = "log.toggle_log_mode";
    let command = CommandId::parse(id).unwrap();
    assert_eq!(
        crate::command_catalog().check(&command, &Value::Null),
        Ok(())
    );
    // In any editor, a log or not, but not the project panel.
    let (_dir, workbench, cx) = opened(cx);
    assert!(listed(&workbench, cx).iter().any(|listed| listed == id));
    cx.simulate_keystrokes("cmd-shift-e");
    draw(cx);
    assert!(!listed(&workbench, cx).iter().any(|listed| listed == id));
}

/// A frame's worth of typical log rows, 60 of them.
fn frame_of_rows(rows: usize) -> String {
    (0..rows)
        .map(|row| {
            format!(
                "2026-12-18T10:00:{:02}.{row:03}Z INFO [worker-{row}] GET /api/v1/items/{row} \
                 from 10.0.0.{row}:443 took {row}.5 ms request_id=6f1c2a7e-8d4b-4c1a-9e2f-{row:012} \
                 \"user agent\" 0x{row:04x}\n",
                row % 60
            )
        })
        .collect()
}

/// How long `text` takes to style afresh in one frame, fastest of five.
fn frame_cost(text: &str) -> Duration {
    let snapshot = Buffer::new(text).snapshot();
    (0..5)
        .map(|_| {
            let (styles, _) = log_mode::provider(Styler::Generic);
            let mut out = Vec::new();
            let start = std::time::Instant::now();
            styles.decorations(&snapshot, 0..text.len(), &mut out);
            start.elapsed()
        })
        .min()
        .unwrap()
}

/// The most rows a frame may style, if the fastest of them takes
/// `row_cost`: those within the budget, and the one it was on when the
/// budget ran out. Halved, as a single run can beat the fastest of five;
/// slower under load only means fewer rows.
fn rows_within_budget(row_cost: Duration) -> usize {
    (FRAME_BUDGET.as_nanos() / (row_cost.as_nanos() / 2).max(1)) as usize + 1
}

#[test]
fn styling_a_frame_of_60_rows_stays_under_2_ms() {
    let text = frame_of_rows(60);
    let snapshot = Buffer::new(&text).snapshot();
    let rows = |out: &[fe_editor::decorations::Decoration]| {
        let mut rows: Vec<u32> = (out.iter())
            .map(|item| snapshot.text().offset_to_point(item.range.start).row)
            .collect();
        rows.dedup();
        rows.len()
    };
    if cfg!(debug_assertions) {
        // Unoptimised, a frame may not fit 60 rows: each stops once it has
        // spent the budget, past it by the row it was on at most, and the
        // frames it asks for style the rest.
        let most = rows_within_budget(frame_cost(&frame_of_rows(1)));
        let (styles, asked) = log_mode::provider(Styler::Generic);
        let mut out = Vec::new();
        for frame in 1..=61 {
            out.clear();
            styles.decorations(&snapshot, 0..text.len(), &mut out);
            assert!(
                styles.styled() <= most,
                "frame {frame}: {}",
                styles.styled()
            );
            if asked.try_recv().is_err() {
                break;
            }
        }
        assert_eq!(rows(&out), 60);
    } else {
        // Optimised: one frame styles all 60 rows, afresh, within the
        // budget, and asks for no other.
        let mut fastest = Duration::MAX;
        for _ in 0..5 {
            let (styles, asked) = log_mode::provider(Styler::Generic);
            let mut out = Vec::new();
            let start = std::time::Instant::now();
            styles.decorations(&snapshot, 0..text.len(), &mut out);
            fastest = fastest.min(start.elapsed());
            assert_eq!(rows(&out), 60);
            assert_eq!(styles.deferred(), 0);
            assert!(asked.try_recv().is_err());
        }
        eprintln!("a frame of 60 rows styled in {fastest:?}");
        assert!(fastest < FRAME_BUDGET, "{fastest:?}");
    }
}

#[test]
fn a_frame_over_budget_asks_for_another_which_styles_the_rest() {
    // 60 rows of 8 KiB of tokens: more than one frame's styling.
    let row = "10.0.0.1:80 \"a\" 0x1f 42 ".repeat(8 * 1024 / 24);
    let most = rows_within_budget(frame_cost(&row));
    let text = (0..60).map(|_| format!("{row}\n")).collect::<String>();
    let snapshot = Buffer::new(&text).snapshot();
    let (styles, asked) = log_mode::provider(Styler::Generic);
    let rows_styled = |out: &[fe_editor::decorations::Decoration]| {
        let text = snapshot.text();
        let mut rows: Vec<u32> = (out.iter())
            .map(|item| text.offset_to_point(item.range.start).row)
            .collect();
        rows.dedup();
        rows.len()
    };
    let mut frames = 0;
    let styled = loop {
        frames += 1;
        let mut out = Vec::new();
        styles.decorations(&snapshot, 0..text.len(), &mut out);
        assert!(styles.styled() >= 1, "frame {frames} styles a row at least");
        assert!(
            styles.styled() <= most,
            "frame {frames}: {}",
            styles.styled()
        );
        if asked.try_recv().is_err() {
            break rows_styled(&out);
        }
        // The rows, and the empty one after the last line break.
        assert!(frames <= 61, "frame {frames} asks for another");
    };
    assert_eq!(
        styled, 60,
        "a frame that asks for no other has every row styled"
    );
    assert!(frames > 1, "60 dense 8 KiB rows take more than one frame");
    assert_eq!(styles.deferred(), frames - 1);
}
