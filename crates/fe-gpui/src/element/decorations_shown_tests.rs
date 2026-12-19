//! What providers are asked for: the slices a frame shows, not the rows
//! whole, so none of a long row's unshaped text or a fold's hidden rows.

use std::{cell::RefCell, ops::Range, rc::Rc};

use fe_buffer::Buffer;
use fe_editor::{
    EditorModel,
    decorations::{Decoration, DecorationKind, DecorationProvider, GutterMark, Tint, overlaps},
};
use fe_test_support::draw_frame;
use gpui::{Entity, TestAppContext, VisualTestContext, px};

use crate::{EditorTheme, EditorView, init};

/// A provider handing out fixed decorations, noting each range it's asked
/// for.
#[derive(Default)]
struct Asked {
    items: Vec<Decoration>,
    queries: RefCell<Vec<Range<usize>>>,
}

impl DecorationProvider for Asked {
    fn decorations(
        &self,
        _: &fe_buffer::BufferSnapshot,
        range: Range<usize>,
        out: &mut Vec<Decoration>,
    ) {
        self.queries.borrow_mut().push(range.clone());
        let items = self.items.iter();
        out.extend(items.filter(|item| overlaps(&item.range, &range)).cloned());
    }
}

type Ranges = Vec<Range<usize>>;

/// An editor on `model` with an [`Asked`] handing out `items`, scrolled as
/// far right as `right` asks and drawn; with the queries of that frame, and
/// the slices it shows.
fn frame(
    mut model: EditorModel,
    items: Vec<Decoration>,
    right: f32,
    cx: &mut TestAppContext,
) -> (Entity<EditorView>, Ranges, Ranges, &mut VisualTestContext) {
    cx.update(init);
    let provider = Rc::new(RefCell::new(Asked {
        items,
        ..Asked::default()
    }));
    model.add_decoration_provider(provider.clone());
    let (view, cx) =
        cx.add_window_view(move |_, cx| EditorView::new(model, EditorTheme::default_dark(cx), cx));
    cx.run_until_parked();
    view.update(cx, |view, cx| {
        view.scroll.x = px(right);
        cx.notify();
    });
    draw_frame(cx);
    provider.borrow().queries.borrow_mut().clear();
    view.update(cx, |_, cx| cx.notify());
    draw_frame(cx);
    let queries = provider.borrow().queries.borrow().clone();
    let shown = view.read_with(cx, |view, _| {
        let layout = view.layout.as_ref().expect("drawn");
        layout.frame.rows.iter().map(|row| row.shown()).collect()
    });
    (view, queries, shown, cx)
}

/// Whether every one of `shown` is within one of `queries`.
fn covered(queries: &[Range<usize>], shown: &[Range<usize>]) -> bool {
    shown
        .iter()
        .all(|row| (queries.iter()).any(|query| query.start <= row.start && row.end <= query.end))
}

/// The bytes before the long row, and its length.
const HEAD: usize = 6;
const LONG: usize = 200 * 1024;

fn long_row() -> EditorModel {
    let text = format!("short\n{}\n", "y".repeat(LONG));
    let mut model = EditorModel::new(Buffer::new(&text), None);
    model.set_soft_wrap(false);
    model
}

#[gpui::test]
fn a_long_row_scrolled_right_is_asked_for_where_it_shows(cx: &mut TestAppContext) {
    // Past 64 KiB at any font's advance.
    let (_, queries, shown, _) = frame(long_row(), Vec::new(), 1_000_000., cx);
    let long = shown[1].clone();
    assert!(long.start > HEAD + 64 * 1024, "shown from {long:?}");
    assert!(covered(&queries, &shown), "{queries:?} over {shown:?}");
    // Of the long row's text, only the shown slice: before it, an empty
    // range at the row's start.
    for query in queries.iter().filter(|query| !query.is_empty()) {
        assert!(
            query.end <= HEAD || query.start >= long.start,
            "{query:?} of {queries:?}"
        );
    }
    assert!(queries.contains(&(HEAD..HEAD)), "{queries:?}");
}

#[gpui::test]
fn a_mark_at_a_scrolled_long_rows_start_is_still_placed(cx: &mut TestAppContext) {
    let mark = Decoration::new(
        HEAD..HEAD,
        DecorationKind::Gutter(GutterMark::Bar),
        Tint::Added,
    );
    let (view, _, _, cx) = frame(long_row(), vec![mark], 1_000_000., cx);
    let placed = view.read_with(cx, |view, _| {
        view.layout.as_ref().unwrap().decorations.placed.len()
    });
    assert_eq!(placed, 1);
}

/// More than fe-workbench log mode's `MAX_CALL_ROWS`.
const HIDDEN: u32 = 2_000;

fn folded() -> (String, EditorModel) {
    let text: String = (0..HIDDEN + 10).map(|row| format!("row {row}\n")).collect();
    let mut model = EditorModel::new(Buffer::new(&text), None);
    model.fold_rows(0..=HIDDEN);
    (text, model)
}

#[gpui::test]
fn the_rows_after_a_large_fold_are_asked_for_apart_from_it(cx: &mut TestAppContext) {
    let (text, model) = folded();
    let after = text.find(&format!("row {}\n", HIDDEN + 1)).unwrap();
    let (_, queries, shown, _) = frame(model, Vec::new(), 0., cx);
    assert!(covered(&queries, &shown), "{queries:?} over {shown:?}");
    // Each frame drawn asks for the header, then from the row after the
    // fold: nothing hidden.
    for frame in queries.chunks(2) {
        assert_eq!(frame[0], 0.."row 0".len(), "{queries:?}");
        assert_eq!(frame[1].start, after, "{queries:?}");
    }
}

#[gpui::test]
fn a_decoration_across_a_fold_is_placed_once_a_row(cx: &mut TestAppContext) {
    let (text, model) = folded();
    let band = Decoration::new(
        0..text.len(),
        DecorationKind::RowBackground,
        Tint::Information,
    );
    let (view, _, shown, cx) = frame(model, vec![band], 0., cx);
    let placed = view.read_with(cx, |view, _| {
        view.layout.as_ref().unwrap().decorations.placed.len()
    });
    // Each row but the empty one past the last line break, which the band
    // doesn't cover.
    assert_eq!(placed, shown.len() - 1);
}
