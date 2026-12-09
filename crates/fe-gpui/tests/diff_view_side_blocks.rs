//! Blocks a host adds to one side of a [`DiffView`]
//! ([`DiffView::set_side_blocks`]): they stay beside the diff's own, with a
//! filler as tall across, so the rows stay aligned.

use fe_buffer::Buffer;
use fe_editor::{EditorModel, decorations::Tint, text_diff::Side};
use fe_gpui::{
    DiffSide, DiffView, EditorSettings, EditorTheme, EditorView, HostBlock, HostBlockKind,
};
use fe_test_support::draw_then_park;
use gpui::{Entity, Focusable as _, TestAppContext, VisualTestContext};

fn rows(n: u32) -> String {
    (0..n).map(|row| format!("row {row}\n")).collect()
}

fn diff_view<'a>(
    left: &str,
    right: &str,
    cx: &'a mut TestAppContext,
) -> (Entity<DiffView>, &'a mut VisualTestContext) {
    diff_view_folding(left, right, false, cx)
}

fn diff_view_folding<'a>(
    left: &str,
    right: &str,
    folding: bool,
    cx: &'a mut TestAppContext,
) -> (Entity<DiffView>, &'a mut VisualTestContext) {
    let (left, right) = (left.to_owned(), right.to_owned());
    cx.update(|cx| {
        fe_gpui::init(cx);
        let theme = EditorTheme::default_dark(cx);
        fe_gpui::set_restore_style(cx, theme, EditorSettings::default());
    });
    let (diff, cx) = cx.add_window_view(|_, cx| {
        let left = DiffSide::new("HEAD", EditorModel::new(Buffer::new(&left), None)).read_only();
        let right = DiffSide::new("Work", EditorModel::new(Buffer::new(&right), None));
        DiffView::new("a.txt", left, right, cx).with_folding(folding)
    });
    cx.update(|window, cx| window.focus(&diff.focus_handle(cx), cx));
    for _ in 0..3 {
        draw_then_park(cx);
    }
    (diff, cx)
}

fn view(diff: &Entity<DiffView>, ix: usize, cx: &mut VisualTestContext) -> Entity<EditorView> {
    diff.read_with(cx, |diff, _| [diff.left(), diff.right()][ix].clone())
}

/// A three-row text block above `above`.
fn lines(above: u32, id: u64) -> HostBlock {
    HostBlock {
        above,
        rows: 3,
        kind: HostBlockKind::Lines {
            lines: vec!["a".into(), "b".into(), "c".into()],
            tint: Tint::Muted,
            words: Vec::new(),
        },
        id,
    }
}

/// `(above, rows)` of the blocks of `view` that are `filler` or not.
fn blocks_of(
    diff: &Entity<DiffView>,
    ix: usize,
    filler: bool,
    cx: &mut VisualTestContext,
) -> Vec<(u32, u32)> {
    let view = view(diff, ix, cx);
    view.read_with(cx, |view, _| {
        (view.blocks().iter())
            .filter(|block| (block.kind == HostBlockKind::Filler) == filler)
            .filter(|block| !matches!(block.kind, HostBlockKind::Reserve))
            .filter(|block| block.rows == 3 || filler)
            .map(|block| (block.above, block.rows))
            .collect()
    })
}

/// The window y of the start of `row` in side `ix`.
fn top(diff: &Entity<DiffView>, ix: usize, row: u32, cx: &mut VisualTestContext) -> f32 {
    let view = view(diff, ix, cx);
    let bounds = view.update(cx, |view, _| {
        let at = view.model().text().row_start(row);
        view.caret_bounds_at(at).expect("row in view")
    });
    f32::from(bounds.origin.y)
}

fn aligned(diff: &Entity<DiffView>, rows: &[u32], cx: &mut VisualTestContext) {
    for &row in rows {
        assert_eq!(top(diff, 0, row, cx), top(diff, 1, row, cx), "row {row}");
    }
}

/// Left and right rows that match across the hunk of [`hunked`].
fn aligned_across(diff: &Entity<DiffView>, cx: &mut VisualTestContext) {
    for (left, right) in [(0, 0), (1, 1), (5, 7), (7, 9)] {
        assert_eq!(top(diff, 0, left, cx), top(diff, 1, right, cx), "{left}");
    }
}

fn set(diff: &Entity<DiffView>, side: Side, blocks: Vec<HostBlock>, cx: &mut VisualTestContext) {
    diff.update(cx, |diff, cx| diff.set_side_blocks(side, blocks, cx));
    draw_then_park(cx);
}

#[gpui::test]
fn a_right_block_has_a_filler_across(cx: &mut TestAppContext) {
    let text = rows(12);
    let (diff, cx) = diff_view(&text, &text, cx);
    let before = top(&diff, 1, 8, cx);
    // After row 5.
    set(&diff, Side::Right, vec![lines(6, 1)], cx);
    assert_eq!(blocks_of(&diff, 1, false, cx), [(6, 3)]);
    assert_eq!(blocks_of(&diff, 0, true, cx), [(6, 3)]);
    assert!(top(&diff, 1, 8, cx) > before);
    aligned(&diff, &[0, 5, 6, 8, 11], cx);
    diff.update(cx, |diff, cx| diff.clear_side_blocks(Side::Right, cx));
    draw_then_park(cx);
    assert!(blocks_of(&diff, 0, true, cx).is_empty());
    assert_eq!(top(&diff, 1, 8, cx), before);
}

#[gpui::test]
fn a_left_block_mirrors_it(cx: &mut TestAppContext) {
    let text = rows(12);
    let (diff, cx) = diff_view(&text, &text, cx);
    set(&diff, Side::Left, vec![lines(6, 1)], cx);
    assert_eq!(blocks_of(&diff, 0, false, cx), [(6, 3)]);
    assert_eq!(blocks_of(&diff, 1, true, cx), [(6, 3)]);
    aligned(&diff, &[0, 5, 6, 8, 11], cx);
}

/// Left `row 0..8`, right with rows 2..5 replaced by five others.
fn hunked() -> (String, String) {
    let left = rows(8);
    let right = "row 0\nrow 1\nx 2\nx 3\nx 4\nx 5\nx 6\nrow 5\nrow 6\nrow 7\n".to_owned();
    (left, right)
}

#[gpui::test]
fn an_anchor_in_a_hunk_puts_the_filler_at_its_end(cx: &mut TestAppContext) {
    let (left, right) = hunked();
    let (diff, cx) = diff_view(&left, &right, cx);
    let hunk = diff.read_with(cx, |diff, _| diff.diff().hunks()[0].clone());
    assert_eq!((hunk.left.clone(), hunk.right.clone()), (2..5, 2..7));
    // After left row 2, inside the hunk.
    set(&diff, Side::Left, vec![lines(3, 1)], cx);
    assert_eq!(blocks_of(&diff, 1, true, cx), [(7, 3)]);
    aligned_across(&diff, cx);
    // And the same from the right: after row 3, inside.
    set(&diff, Side::Right, vec![lines(4, 1)], cx);
    set(&diff, Side::Left, Vec::new(), cx);
    assert_eq!(blocks_of(&diff, 0, true, cx).last(), Some(&(5, 3)));
    aligned_across(&diff, cx);
}

#[gpui::test]
fn blocks_survive_a_re_diff_and_the_inline_toggle(cx: &mut TestAppContext) {
    let text = rows(12);
    let (diff, cx) = diff_view(&text, &text, cx);
    set(&diff, Side::Right, vec![lines(6, 1)], cx);
    // An unrelated edit to the right model.
    let right = view(&diff, 1, cx);
    right.update(cx, |view, cx| {
        let at = view.model().text().row_start(10);
        view.model_mut().set_cursor(at);
        view.model_mut().insert("edited ");
        cx.notify();
    });
    for _ in 0..3 {
        draw_then_park(cx);
    }
    assert_eq!(blocks_of(&diff, 1, false, cx), [(6, 3)]);
    assert_eq!(blocks_of(&diff, 0, true, cx), [(6, 3)]);
    aligned(&diff, &[0, 6, 9], cx);
    // Inline: the right's block as is, a left one above the removed rows.
    set(&diff, Side::Left, vec![lines(2, 2)], cx);
    cx.update(|window, cx| diff.update(cx, |diff, cx| diff.set_inline(true, window, cx)));
    draw_then_park(cx);
    assert_eq!(blocks_of(&diff, 1, false, cx), [(2, 3), (6, 3)]);
    cx.update(|window, cx| diff.update(cx, |diff, cx| diff.set_inline(false, window, cx)));
    draw_then_park(cx);
    assert_eq!(blocks_of(&diff, 1, false, cx), [(6, 3)]);
    assert_eq!(blocks_of(&diff, 0, false, cx), [(2, 3)]);
    assert_eq!(blocks_of(&diff, 1, true, cx), [(2, 3)]);
    assert_eq!(blocks_of(&diff, 0, true, cx), [(6, 3)]);
}

#[gpui::test]
fn a_block_whose_row_is_gone_is_dropped(cx: &mut TestAppContext) {
    let text = rows(12);
    let (diff, cx) = diff_view(&text, &text, cx);
    set(&diff, Side::Right, vec![lines(6, 1), lines(12, 2)], cx);
    assert_eq!(blocks_of(&diff, 1, false, cx).len(), 2);
    // Cut the text to four rows.
    let right = view(&diff, 1, cx);
    right.update(cx, |view, cx| {
        let end = view.model().text().len();
        let start = view.model().text().row_start(4);
        view.model_mut().select_range(start..end, false);
        view.model_mut().insert("");
        cx.notify();
    });
    for _ in 0..3 {
        draw_then_park(cx);
    }
    assert!(blocks_of(&diff, 1, false, cx).is_empty());
    assert!(blocks_of(&diff, 0, true, cx).is_empty());
}

#[gpui::test]
fn a_block_on_rows_just_added_is_kept(cx: &mut TestAppContext) {
    let text = rows(12);
    let (diff, cx) = diff_view(&text, &text, cx);
    // Three rows added, the diff of them not yet landed: a block after the
    // last one is on a row the model has.
    let right = view(&diff, 1, cx);
    right.update(cx, |view, cx| {
        let end = view.model().text().len();
        view.model_mut().set_cursor(end);
        view.model_mut().insert("x\nx\nx\n");
        cx.notify();
    });
    set(&diff, Side::Right, vec![lines(15, 1)], cx);
    for _ in 0..3 {
        draw_then_park(cx);
    }
    assert_eq!(blocks_of(&diff, 1, false, cx), [(15, 3)]);
}

#[gpui::test]
fn a_block_in_a_folded_region_takes_no_screen_rows(cx: &mut TestAppContext) {
    let left = rows(60);
    let right = left.replacen("row 5\n", "five\n", 1);
    let (diff, cx) = diff_view_folding(&left, &right, true, cx);
    let before = diff.read_with(cx, |diff, _| diff.right_screen_row(55));
    // Inside the rows folded away, far from the change.
    set(&diff, Side::Right, vec![lines(30, 1)], cx);
    let after = diff.read_with(cx, |diff, _| diff.right_screen_row(55));
    assert_eq!(before, after);
    // As a left block's filler is.
    set(&diff, Side::Right, Vec::new(), cx);
    set(&diff, Side::Left, vec![lines(30, 1)], cx);
    assert_eq!(
        before,
        diff.read_with(cx, |diff, _| diff.right_screen_row(55))
    );
}

#[gpui::test]
fn inline_a_left_block_sits_beside_the_removed_row_it_follows(cx: &mut TestAppContext) {
    let (left, right) = hunked();
    let (diff, cx) = diff_view(&left, &right, cx);
    // After left rows 2 and 3 of the hunk's 2..5, the second given first.
    set(&diff, Side::Left, vec![lines(4, 2), lines(3, 1)], cx);
    cx.update(|window, cx| diff.update(cx, |diff, cx| diff.set_inline(true, window, cx)));
    draw_then_park(cx);
    let right = view(&diff, 1, cx);
    let shown: Vec<u32> = right.read_with(cx, |view, _| {
        (view.blocks().iter())
            .filter(|block| block.above == 2 && block.id < 1 << 33 || block.id >= 1 << 35)
            .map(|block| block.rows)
            .collect()
    });
    // One removed row, a block, one removed row, a block, the last.
    assert_eq!(shown, [1, 3, 1, 3, 1]);
}

#[gpui::test]
fn a_hosts_ids_are_not_taken_for_the_views_own(cx: &mut TestAppContext) {
    let (left, right) = hunked();
    let (diff, cx) = diff_view(&left, &right, cx);
    let reserve = |id| HostBlock {
        above: 1,
        rows: 2,
        kind: HostBlockKind::Reserve,
        id,
    };
    // Ids in the view's own ranges: a removed row's, a hunk header's.
    let mut text = lines(1, 0);
    text.id = 0;
    set(&diff, Side::Right, vec![text, reserve(1 << 33)], cx);
    cx.update(|window, cx| diff.update(cx, |diff, cx| diff.set_inline(true, window, cx)));
    draw_then_park(cx);
    let reserved = diff.read_with(cx, |diff, cx| diff.reserved_side_blocks(Side::Right, cx));
    assert_eq!(
        reserved.iter().map(|block| block.id).collect::<Vec<_>>(),
        [1 << 33]
    );
    // The hunk's header is still the view's: its label drawn.
    assert!(cx.debug_bounds("diff-hunk:1:0").is_some());
}
