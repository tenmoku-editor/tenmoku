#![allow(clippy::single_range_in_vec_init)]

//! A [`DiffView`]'s Syntax mode: the Lines | Syntax switch and
//! `diff.toggle_syntax`; only novel tokens highlighted, rows lined up by the
//! tokens they share, re-indented rows untinted and without a glyph; a
//! layout-only hunk's header reading `Formatting only`; the line diff kept,
//! with a message, when there's no syntax diff; and an edit redoing it.

use fe_buffer::Buffer;
use fe_command::Invocation;
use fe_test_support::{draw_frame, draw_then_park};
use gpui::{Modifiers, Pixels, TestAppContext, VisualTestContext, px};

use super::*;
use crate::init;

const BLOCK: &str = "fn f() {
    let a = one();
    let b = two(a);
    let c = three(a, b);
    print(c);
    done();
}
";

const WRAPPED: &str = "fn f() {
    if ok {
        let a = one();
        let b = two(a);
        let c = three(a, b);
        print(c);
        done();
    }
}
";

const CALL: &str = "fn f() {
    g(a, b, c);
}
";

const SPLIT: &str = "fn f() {
    g(
        a,
        b,
        c
    );
}
";

const CALLS: &str = "fn f() {
    a(1);
    b(2);
    c(3);
}
";

/// [`CALLS`] wrapped, its first and last arguments changed: one line hunk.
const CALLS_EDITED: &str = "fn f() {
    if x {
        a(10);
        b(2);
        c(30);
    }
}
";

/// A focused diff view of `left`, read-only, against `right`, editable and
/// named `name`, side by side, drawn.
fn diff_view<'a>(
    name: &'static str,
    left: &str,
    right: &str,
    cx: &'a mut TestAppContext,
) -> (Entity<DiffView>, &'a mut VisualTestContext) {
    cx.update(init);
    let left = EditorModel::new(Buffer::new(left), None);
    let right = EditorModel::new(Buffer::new(right), Some(name.into()));
    let (diff, cx) = cx.add_window_view(move |_, cx| {
        let left = DiffSide::new("Index", left).read_only();
        DiffView::new(name, left, DiffSide::new("Working Tree", right), cx)
    });
    cx.update(|window, cx| {
        window.focus(&diff.focus_handle(cx), cx);
        diff.update(cx, |diff, cx| diff.set_inline(false, window, cx));
    });
    draw_then_park(cx);
    (diff, cx)
}

/// Syntax mode on, the syntax diff landed and drawn.
fn syntax_on(diff: &Entity<DiffView>, cx: &mut VisualTestContext) {
    diff.update(cx, |diff, cx| diff.set_syntax(true, cx));
    draw_then_park(cx);
    draw_then_park(cx);
}

/// Runs `command` as the action its binding dispatches.
fn dispatch(command: &str, cx: &mut VisualTestContext) {
    let invocation = Invocation::of(command).unwrap();
    cx.update(|window, cx| window.dispatch_action(Box::new(RunCommand(invocation)), cx));
    draw_then_park(cx);
    draw_then_park(cx);
}

fn side(diff: &Entity<DiffView>, ix: usize, cx: &mut VisualTestContext) -> Entity<EditorView> {
    diff.read_with(cx, |diff, _| diff.views[ix].clone())
}

/// The model's highlights, as the text each covers.
fn words(diff: &Entity<DiffView>, ix: usize, cx: &mut VisualTestContext) -> Vec<String> {
    side(diff, ix, cx).read_with(cx, |view, _| {
        let text = view.model().text();
        (view.model().decorations(0..text.len()).into_iter())
            .filter(|item| item.kind == DecorationKind::Highlight)
            .map(|item| text.slice_to_string(item.range))
            .collect()
    })
}

/// The rows each row background covers.
fn tinted(diff: &Entity<DiffView>, ix: usize, cx: &mut VisualTestContext) -> Vec<Range<u32>> {
    side(diff, ix, cx).read_with(cx, |view, _| {
        let model = view.model();
        let text = model.text();
        (model.decorations(0..text.len()).into_iter())
            .filter(|item| item.kind == DecorationKind::RowBackground)
            .map(|item| {
                let rows = item.covered_rows(text);
                *rows.start()..rows.end() + 1
            })
            .collect()
    })
}

/// The window y the last frame painted buffer row `row` of side `ix` at.
fn row_y(diff: &Entity<DiffView>, ix: usize, row: u32, cx: &mut VisualTestContext) -> Pixels {
    side(diff, ix, cx).read_with(cx, |view, _| {
        let layout = view.layout.as_ref().expect("drawn");
        let frame = &layout.frame;
        let shown = (frame.rows.iter())
            .find(|shown| shown.buffer_row == row)
            .expect("row in view");
        layout.origin.y + px(frame.row_top(shown.row))
    })
}

/// The rows of side `ix` the last frame drew a glyph on.
fn glyph_rows(diff: &Entity<DiffView>, ix: usize, cx: &mut VisualTestContext) -> Vec<u32> {
    let tops: Vec<Pixels> = diff.read_with(cx, |diff, cx| {
        (diff.drawn_glyphs(ix, cx).into_iter())
            .map(|(_, bounds)| bounds.top())
            .collect()
    });
    let rows = side(diff, ix, cx).read_with(cx, |view, _| view.model().text().row_count());
    (0..rows)
        .filter(|&row| tops.contains(&row_y(diff, ix, row, cx)))
        .collect()
}

fn status(diff: &Entity<DiffView>, cx: &mut VisualTestContext) -> Option<SharedString> {
    diff.read_with(cx, |diff, _| diff.status())
}

#[gpui::test]
fn toggle_switches_modes(cx: &mut TestAppContext) {
    let (diff, cx) = diff_view("a.rs", BLOCK, WRAPPED, cx);
    let line_words = [0, 1].map(|ix| words(&diff, ix, cx));
    assert!(!diff.read_with(cx, |diff, _| diff.is_syntax()));

    // The command.
    dispatch(TOGGLE_SYNTAX, cx);
    assert!(diff.read_with(cx, |diff, _| diff.is_syntax()));
    assert_eq!(words(&diff, 1, cx), ["if", "ok", "{", "}"]);
    assert_ne!(words(&diff, 1, cx), line_words[1]);
    dispatch(TOGGLE_SYNTAX, cx);
    assert!(!diff.read_with(cx, |diff, _| diff.is_syntax()));
    assert_eq!([0, 1].map(|ix| words(&diff, ix, cx)), line_words);

    // The switch, its Syntax segment and then its Lines one.
    let syntax = cx.debug_bounds("segment:Syntax").expect("the switch drawn");
    cx.simulate_click(syntax.center(), Modifiers::none());
    draw_then_park(cx);
    draw_then_park(cx);
    assert!(diff.read_with(cx, |diff, _| diff.is_syntax()));
    assert_eq!(words(&diff, 1, cx), ["if", "ok", "{", "}"]);
    let lines = cx.debug_bounds("segment:Lines").expect("the switch drawn");
    cx.simulate_click(lines.center(), Modifiers::none());
    draw_then_park(cx);
    assert!(!diff.read_with(cx, |diff, _| diff.is_syntax()));
    assert_eq!([0, 1].map(|ix| words(&diff, ix, cx)), line_words);
}

#[gpui::test]
fn wrapped_block_highlights_only_the_wrapper(cx: &mut TestAppContext) {
    let (diff, cx) = diff_view("a.rs", BLOCK, WRAPPED, cx);
    // The line diff tints the whole hunk.
    assert_eq!(tinted(&diff, 1, cx), [1..8]);
    syntax_on(&diff, cx);
    assert_eq!(words(&diff, 1, cx), ["if", "ok", "{", "}"]);
    assert_eq!(words(&diff, 0, cx), Vec::<String>::new());
    // Only the wrapper's rows tinted and marked.
    assert_eq!(tinted(&diff, 1, cx), [1..2, 7..8]);
    assert_eq!(tinted(&diff, 0, cx), Vec::<Range<u32>>::new());
    assert_eq!(glyph_rows(&diff, 1, cx), [1, 7]);
    assert_eq!(glyph_rows(&diff, 0, cx), Vec::<u32>::new());
    // Each re-indented row across from its original.
    for row in 1..6 {
        assert_eq!(
            row_y(&diff, 0, row, cx),
            row_y(&diff, 1, row + 1, cx),
            "{row}"
        );
    }
    // The left's closing brace too, past the hunk.
    assert_eq!(row_y(&diff, 0, 6, cx), row_y(&diff, 1, 8, cx));
    // Its row changes too.
    let changes = side(&diff, 1, cx).read_with(cx, |view, _| view.model().row_changes());
    let rows: Vec<_> = changes.iter().map(|change| change.rows.clone()).collect();
    assert_eq!(rows, [1..2, 7..8]);
}

#[gpui::test]
fn split_arguments_read_formatting_only(cx: &mut TestAppContext) {
    let (diff, cx) = diff_view("a.rs", CALL, SPLIT, cx);
    let header =
        |cx: &mut VisualTestContext| diff.read_with(cx, |diff, cx| diff.hunk_header(0, cx));
    assert_ne!(header(cx).as_deref(), Some("Formatting only"));
    syntax_on(&diff, cx);
    let header = header(cx).expect("a hunk");
    assert!(header.ends_with("Formatting only"), "{header}");
    assert!(!header.contains("change"), "{header}");
    for ix in 0..2 {
        assert_eq!(tinted(&diff, ix, cx), Vec::<Range<u32>>::new(), "side {ix}");
        assert_eq!(words(&diff, ix, cx), Vec::<String>::new(), "side {ix}");
        assert_eq!(glyph_rows(&diff, ix, cx), Vec::<u32>::new(), "side {ix}");
    }
    // Back to Lines, the count again.
    diff.update(cx, |diff, cx| diff.set_syntax(false, cx));
    draw_then_park(cx);
    let header = diff.read_with(cx, |diff, cx| diff.hunk_header(0, cx));
    assert!(!header.expect("a hunk").contains("Formatting only"));
}

#[gpui::test]
fn no_language_falls_back_with_a_message(cx: &mut TestAppContext) {
    let (diff, cx) = diff_view("a.txt", BLOCK, WRAPPED, cx);
    let line_words = [0, 1].map(|ix| words(&diff, ix, cx));
    let line_tints = [0, 1].map(|ix| tinted(&diff, ix, cx));
    assert_eq!(status(&diff, cx), None);
    syntax_on(&diff, cx);
    assert!(diff.read_with(cx, |diff, _| diff.is_syntax()));
    assert_eq!([0, 1].map(|ix| words(&diff, ix, cx)), line_words);
    assert_eq!([0, 1].map(|ix| tinted(&diff, ix, cx)), line_tints);
    assert_eq!(status(&diff, cx).as_deref(), Some(syntax::NO_LANGUAGE));
    // Drawn in the header.
    let drawn = cx.debug_bounds("diff-header-right").is_some();
    assert!(drawn);
    // Gone with Lines.
    diff.update(cx, |diff, cx| diff.set_syntax(false, cx));
    assert_eq!(status(&diff, cx), None);
}

#[gpui::test]
fn edit_redoes_the_syntax_diff(cx: &mut TestAppContext) {
    let (diff, cx) = diff_view("a.rs", BLOCK, WRAPPED, cx);
    syntax_on(&diff, cx);
    assert_eq!(words(&diff, 1, cx), ["if", "ok", "{", "}"]);
    let landed = |cx: &mut VisualTestContext| diff.read_with(cx, |diff, _| diff.syntax.landed);
    let before = landed(cx);
    // `ok` becomes `set`, then `ready`, a frame apart: each frame diffs the
    // lines again and starts a syntax diff, the second dropping the first
    // before it lands.
    let right = side(&diff, 1, cx);
    let replace = |from: &str, to: &str, cx: &mut VisualTestContext| {
        right.update(cx, |view, cx| {
            let text = view.model().text().to_string();
            let at = text.find(from).unwrap();
            let model = view.model_mut();
            model.select_range(at..at + from.len(), false);
            model.insert(to);
            cx.notify();
        });
        draw_frame(cx);
    };
    replace("ok", "set", cx);
    // The line diff of the edit shows, its syntax diff not landed.
    assert_eq!(landed(cx), before);
    assert!(diff.read_with(cx, |diff, _| diff.syntax.job.is_some()));
    replace("set", "ready", cx);
    draw_then_park(cx);
    draw_then_park(cx);
    assert_eq!(landed(cx), before + 1);
    assert_eq!(words(&diff, 1, cx), ["if", "ready", "{", "}"]);
    assert_eq!(tinted(&diff, 1, cx), [1..2, 7..8]);
    // The rows still lined up.
    assert_eq!(row_y(&diff, 0, 1, cx), row_y(&diff, 1, 2, cx));
}

/// Inline, the right side's removed blocks (not hunk headers or label rows),
/// top to bottom: each one's lines and tint.
fn removed_blocks(diff: &Entity<DiffView>, cx: &mut VisualTestContext) -> Vec<(Vec<String>, Tint)> {
    side(diff, 1, cx).read_with(cx, |view, _| {
        (view.blocks().iter())
            .filter(|block| block.id < super::fold::HEADER_IDS)
            .filter_map(|block| match &block.kind {
                HostBlockKind::Lines { lines, tint, .. } => {
                    Some((lines.iter().map(ToString::to_string).collect(), *tint))
                }
                _ => None,
            })
            .collect()
    })
}

/// How many `−` the right side's gutter drew, inline.
fn removed_glyphs(diff: &Entity<DiffView>, cx: &mut VisualTestContext) -> usize {
    diff.read_with(cx, |diff, cx| {
        (diff.drawn_glyphs(1, cx).into_iter())
            .filter(|(glyph, _)| *glyph == Glyph::Removed)
            .count()
    })
}

/// Inline, the alpha of the band each removed block was painted on, top to
/// bottom: 0 for none.
fn painted_bands(diff: &Entity<DiffView>, cx: &mut VisualTestContext) -> Vec<f32> {
    side(diff, 1, cx).read_with(cx, |view, _| {
        let mut blocks: Vec<_> = (view.painted_blocks.iter())
            .filter(|block| block.id < super::fold::HEADER_IDS)
            .filter_map(|block| Some((block.bounds.top(), block.band?.a)))
            .collect();
        blocks.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
        blocks.into_iter().map(|(_, alpha)| alpha).collect()
    })
}

fn inline(diff: &Entity<DiffView>, cx: &mut VisualTestContext) {
    cx.update(|window, cx| diff.update(cx, |diff, cx| diff.set_inline(true, window, cx)));
    draw_then_park(cx);
}

#[gpui::test]
fn inline_formatting_only_rows_are_muted_and_unmarked(cx: &mut TestAppContext) {
    // T922 F1: the removed call, split across rows on the right, matches
    // token for token.
    let (diff, cx) = diff_view("a.rs", CALL, SPLIT, cx);
    syntax_on(&diff, cx);
    inline(&diff, cx);
    assert_eq!(
        removed_blocks(&diff, cx),
        [(vec!["    g(a, b, c);".to_string()], Tint::DiffUnchanged)]
    );
    assert_eq!(removed_glyphs(&diff, cx), 0);
    // Painted on no band, its text still drawn.
    assert_eq!(painted_bands(&diff, cx), [0.]);
    let lines = side(&diff, 1, cx).read_with(cx, |view, _| {
        (view.painted_blocks.iter())
            .filter(|block| block.id < super::fold::HEADER_IDS)
            .flat_map(|block| block.lines.iter().map(|(text, _)| text.clone()))
            .collect::<Vec<_>>()
    });
    assert_eq!(lines, ["    g(a, b, c);"]);
    // Lines draws it removed and marked.
    diff.update(cx, |diff, cx| diff.set_syntax(false, cx));
    draw_then_park(cx);
    assert_eq!(removed_blocks(&diff, cx)[0].1, Tint::DiffRemoved);
    assert_eq!(removed_glyphs(&diff, cx), 1);
    assert!(painted_bands(&diff, cx)[0] > 0.);
}

#[gpui::test]
fn inline_reindented_rows_are_muted_and_unmarked(cx: &mut TestAppContext) {
    let (diff, cx) = diff_view("a.rs", BLOCK, WRAPPED, cx);
    syntax_on(&diff, cx);
    inline(&diff, cx);
    let blocks = removed_blocks(&diff, cx);
    assert_eq!(blocks.len(), 1, "{blocks:?}");
    assert_eq!(blocks[0].0.len(), 5);
    assert_eq!(blocks[0].1, Tint::DiffUnchanged);
    assert_eq!(removed_glyphs(&diff, cx), 0);
    assert_eq!(painted_bands(&diff, cx), [0.]);
    // The wrapper's rows on the right still marked.
    assert_eq!(glyph_rows(&diff, 1, cx), [1, 7]);
}

#[gpui::test]
fn inline_removed_block_splits_where_its_tint_changes(cx: &mut TestAppContext) {
    // Left rows 1 and 3 hold a novel token (`1`, `3`), row 2 (`b(2);`) none.
    let (diff, cx) = diff_view("a.rs", CALLS, CALLS_EDITED, cx);
    syntax_on(&diff, cx);
    inline(&diff, cx);
    let row = |text: &str| vec![text.to_string()];
    assert_eq!(
        removed_blocks(&diff, cx),
        [
            (row("    a(1);"), Tint::DiffRemoved),
            (row("    b(2);"), Tint::DiffUnchanged),
            (row("    c(3);"), Tint::DiffRemoved),
        ]
    );
    assert_eq!(removed_glyphs(&diff, cx), 2);
    let bands = painted_bands(&diff, cx);
    assert_eq!(bands.len(), 3, "{bands:?}");
    assert!(
        bands[0] > 0. && bands[1] == 0. && bands[2] > 0.,
        "{bands:?}"
    );
    // The novel tokens still highlighted in the removed rows.
    let words = side(&diff, 1, cx).read_with(cx, |view, _| {
        (view.blocks().iter())
            .filter(|block| block.id < super::fold::HEADER_IDS)
            .filter_map(|block| match &block.kind {
                HostBlockKind::Lines { words, .. } => Some(words.clone()),
                _ => None,
            })
            .collect::<Vec<_>>()
    });
    assert_eq!(words, [vec![vec![6..7]], vec![vec![]], vec![vec![6..7]]]);
}

#[gpui::test]
fn navigation_keeps_the_fallback_reason(cx: &mut TestAppContext) {
    // T922 F2: wrapping past the last change says so beside the reason.
    let (diff, cx) = diff_view("a.txt", BLOCK, WRAPPED, cx);
    syntax_on(&diff, cx);
    dispatch(NEXT_CHANGE, cx);
    dispatch(NEXT_CHANGE, cx);
    let status = status(&diff, cx).expect("a status");
    assert!(status.contains(WRAPPED_TO_FIRST), "{status}");
    assert!(status.contains(syntax::NO_LANGUAGE), "{status}");
}
