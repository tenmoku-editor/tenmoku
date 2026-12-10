//! Other people's carets and selections (`EditorView::set_peer_cursors`):
//! drawn in their colours in the rects the view's own get, following
//! edits, with a name flag over the primary caret for three seconds after
//! it moves and while the pointer is over it, and taking no clicks.

use std::time::Duration;

use fe_buffer::{Buffer, Origin, ResolvedSelection};
use fe_editor::EditorModel;
use fe_gpui::{DrawnPeerCursors, EditorTheme, EditorView, FLAG_SHOWS, PeerCursor};
use fe_test_support::draw;
use gpui::{
    Bounds, Entity, Focusable as _, FontWeight, Hsla, Modifiers, Pixels, TestAppContext,
    VisualTestContext, hsla, point, px,
};

/// Row 2, `four five`, starts at [`ROW_2`].
const TEXT: &str = "zero\none two three\nfour five\nsix\nseven\neight\n";
const ROW_2: usize = 19;

const ADA: Hsla = Hsla {
    h: 0.6,
    s: 0.7,
    l: 0.5,
    a: 1.,
};

/// An editor on `text`, focused and drawn.
fn editor<'a>(
    text: &str,
    cx: &'a mut TestAppContext,
) -> (Entity<EditorView>, &'a mut VisualTestContext) {
    cx.update(fe_gpui::init);
    let text = text.to_owned();
    let (view, cx) = cx.add_window_view(move |_, cx| {
        let model = EditorModel::new(Buffer::new(&text), Some("notes.txt".into()));
        let mut theme = EditorTheme::default_dark(cx);
        theme.font_size = px(13.);
        EditorView::new(model, theme, cx)
    });
    cx.update(|window, cx| {
        window.activate_window();
        window.focus(&view.focus_handle(cx), cx);
    });
    draw(cx);
    (view, cx)
}

fn ada(selections: Vec<(usize, usize)>) -> PeerCursor {
    PeerCursor {
        id: 7,
        name: "Ada".into(),
        color: ADA,
        selections,
    }
}

/// Sets `cursors` at the buffer's version now, and draws.
fn set(view: &Entity<EditorView>, cursors: Vec<PeerCursor>, cx: &mut VisualTestContext) {
    view.update(cx, |view, cx| {
        let version = view.model().snapshot().version();
        view.set_peer_cursors(version, cursors, cx);
    });
    draw(cx);
}

fn drawn(view: &Entity<EditorView>, cx: &mut VisualTestContext) -> DrawnPeerCursors {
    view.read_with(cx, |view, _| view.drawn_peer_cursors())
}

fn caret_at(
    view: &Entity<EditorView>,
    offset: usize,
    cx: &mut VisualTestContext,
) -> Bounds<Pixels> {
    view.update(cx, |view, _| view.caret_bounds_at(offset))
        .expect("the caret's row is drawn")
}

/// Selects `range` as the view's own selection, and draws.
fn select(view: &Entity<EditorView>, range: std::ops::Range<usize>, cx: &mut VisualTestContext) {
    view.update(cx, |view, cx| {
        view.model_mut().set_selections([ResolvedSelection {
            range,
            reversed: false,
        }]);
        cx.notify();
    });
    draw(cx);
}

fn head(view: &Entity<EditorView>, cx: &mut VisualTestContext) -> usize {
    view.read_with(cx, |view, _| view.model().selections()[0].head())
}

#[gpui::test]
fn a_peer_caret_and_selection_are_drawn_in_its_colour(cx: &mut TestAppContext) {
    let (view, cx) = editor(TEXT, cx);
    // `four`, its head after it.
    let (anchor, head) = (ROW_2, ROW_2 + 4);
    set(&view, vec![ada(vec![(anchor, head)])], cx);
    let peers = drawn(&view, cx);
    let caret = caret_at(&view, head, cx);
    assert_eq!(
        peers.carets,
        [(7, caret, ADA)],
        "assertion: one caret at the head"
    );
    assert_eq!(peers.selections.len(), 1);
    let (id, rect, fill) = peers.selections[0];
    assert_eq!(id, 7);
    assert_eq!(
        fill,
        Hsla {
            a: 0x33 as f32 / 255.,
            ..ADA
        }
    );

    // The same selection as the view's own has the same rect.
    select(&view, anchor..head, cx);
    let own = view.read_with(cx, |view, _| view.drawn_selections());
    assert_eq!(own, [rect]);
    assert_eq!(drawn(&view, cx).selections, peers.selections);

    // The flag: the name, 11 px bold in the theme's ground on the colour.
    let flag = &peers.flags[0];
    assert_eq!(flag.name.as_ref(), "Ada");
    assert_eq!(flag.color, ADA);
    let ground = view.read_with(cx, |view, _| view.theme().background);
    assert_eq!(flag.text_color, ground);
    assert_eq!(
        (flag.font_size, flag.font_weight),
        (px(11.), FontWeight::BOLD)
    );
    assert_eq!(flag.bounds.left(), caret.left());
    assert_eq!(flag.bounds.bottom(), caret.top());
}

#[gpui::test]
fn peer_cursors_follow_edits(cx: &mut TestAppContext) {
    let (view, cx) = editor(TEXT, cx);
    set(&view, vec![ada(vec![(ROW_2 + 2, ROW_2 + 2)])], cx);
    let before = drawn(&view, cx).carets[0].1;

    view.update(cx, |view, cx| {
        view.model_mut().select_range(0..0, false);
        view.model_mut().insert("new\n");
        cx.notify();
    });
    draw(cx);
    let moved = ROW_2 + 2 + 4;
    let peers = view.read_with(cx, |view, _| view.peer_cursors());
    assert_eq!(peers[0].selections, [(moved, moved)]);
    let after = drawn(&view, cx).carets[0].1;
    assert_eq!(after, caret_at(&view, moved, cx));
    assert_eq!(after.left(), before.left());
    assert_eq!(after.top() - before.top(), before.size.height, "a row down");
}

#[gpui::test]
fn a_stale_version_is_ignored(cx: &mut TestAppContext) {
    let (view, cx) = editor(TEXT, cx);
    let old = view.read_with(cx, |view, _| view.model().snapshot().version());
    view.update(cx, |view, cx| {
        view.model_mut().select_range(0..0, false);
        view.model_mut().insert("new\n");
        cx.notify();
    });
    draw(cx);
    // An older version the buffer has: offsets follow its edits since.
    view.update(cx, |view, cx| {
        view.set_peer_cursors(old, vec![ada(vec![(ROW_2, ROW_2)])], cx)
    });
    draw(cx);
    let shown = view.read_with(cx, |view, _| view.peer_cursors());
    assert_eq!(shown[0].selections, [(ROW_2 + 4, ROW_2 + 4)]);
    let drawn_before = drawn(&view, cx);

    // A version the buffer never had changes nothing.
    view.update(cx, |view, cx| {
        let mut other = Buffer::new("");
        for _ in 0..50 {
            other.edit([(0..0, "x".to_string())], Origin::User);
        }
        view.set_peer_cursors(other.version(), vec![ada(vec![(0, 0)])], cx);
    });
    draw(cx);
    assert_eq!(view.read_with(cx, |view, _| view.peer_cursors()), shown);
    assert_eq!(drawn(&view, cx).carets, drawn_before.carets);
}

#[gpui::test]
fn the_flag_shows_after_a_move_and_hides_after_three_seconds(cx: &mut TestAppContext) {
    let (view, cx) = editor(TEXT, cx);
    let flags = |cx: &mut VisualTestContext| drawn(&view, cx).flags.len();
    let wait = |time: Duration, cx: &mut VisualTestContext| {
        cx.executor().advance_clock(time);
        draw(cx);
    };
    set(&view, vec![ada(vec![(ROW_2, ROW_2)])], cx);
    assert_eq!(flags(cx), 1, "assertion: a new peer's flag shows");
    wait(FLAG_SHOWS - Duration::from_millis(100), cx);
    assert_eq!(flags(cx), 1);
    wait(Duration::from_millis(200), cx);
    assert_eq!(flags(cx), 0, "assertion: hidden after three seconds");

    // The same heads again aren't a move; another head is.
    set(&view, vec![ada(vec![(ROW_2 + 4, ROW_2)])], cx);
    assert_eq!(flags(cx), 0);
    set(&view, vec![ada(vec![(ROW_2, ROW_2 + 4)])], cx);
    assert_eq!(flags(cx), 1, "assertion: a move shows it again");
    wait(FLAG_SHOWS, cx);
    assert_eq!(flags(cx), 0);

    // On hover, while the pointer is over the caret.
    let caret = drawn(&view, cx).carets[0].1;
    cx.simulate_mouse_move(caret.center(), None, Modifiers::none());
    draw(cx);
    assert_eq!(flags(cx), 1, "assertion: hovering the caret shows it");
    wait(FLAG_SHOWS * 2, cx);
    assert_eq!(flags(cx), 1);
    let away = point(caret.left() + px(60.), caret.top());
    cx.simulate_mouse_move(away, None, Modifiers::none());
    draw(cx);
    assert_eq!(flags(cx), 0, "assertion: hidden once the pointer leaves");
}

#[gpui::test]
fn the_flag_on_the_first_row_is_drawn_below_it(cx: &mut TestAppContext) {
    let (view, cx) = editor(TEXT, cx);
    set(&view, vec![ada(vec![(2, 2)])], cx);
    let peers = drawn(&view, cx);
    let (caret, flag) = (peers.carets[0].1, peers.flags[0].bounds);
    assert_eq!(flag.top(), caret.bottom(), "assertion: below the first row");
    assert_eq!(flag.left(), caret.left());
}

#[gpui::test]
fn clicks_pass_through_a_peer_caret(cx: &mut TestAppContext) {
    let (view, cx) = editor(TEXT, cx);
    let at = ROW_2 + 4;
    set(&view, vec![ada(vec![(at, at)])], cx);
    let peers = drawn(&view, cx);
    let (caret, flag) = (peers.carets[0].1, peers.flags[0].bounds);
    cx.simulate_click(caret.center(), Modifiers::none());
    draw(cx);
    assert_eq!(
        head(&view, cx),
        at,
        "assertion: the click puts the caret there"
    );

    // A click on the flag goes where it would without it.
    cx.simulate_click(flag.center(), Modifiers::none());
    draw(cx);
    let with_flag = head(&view, cx);
    view.update(cx, |view, cx| {
        view.model_mut().select_range(0..0, false);
        view.clear_peer_cursors(cx);
    });
    draw(cx);
    assert!(drawn(&view, cx).flags.is_empty());
    cx.simulate_click(flag.center(), Modifiers::none());
    draw(cx);
    assert_eq!(head(&view, cx), with_flag);
}

#[gpui::test]
fn a_wrapped_and_folded_peer_selection_matches_the_users_rects(cx: &mut TestAppContext) {
    // Row 1 wraps; rows 4 to 6 fold behind row 3.
    let long = "word ".repeat(400);
    let text = format!("zero\n{long}\ntwo\nthree\nfour\nfive\nsix\nseven\n");
    let (view, cx) = editor(&text, cx);
    view.update(cx, |view, cx| {
        view.model_mut().set_soft_wrap(true);
        view.model_mut().fold_rows(3..=6);
        cx.notify();
    });
    draw(cx);
    draw(cx);
    let offset = |row: usize| {
        text.split_inclusive('\n')
            .take(row)
            .map(str::len)
            .sum::<usize>()
    };
    // From inside the long row to inside row 7, past the fold.
    let (anchor, head) = (offset(1) + 1_000, offset(7) + 2);
    // Another peer's caret in the fold isn't drawn.
    let folded = offset(5) + 1;
    let ben = PeerCursor {
        id: 8,
        name: "Ben".into(),
        color: hsla(0.1, 0.8, 0.5, 1.),
        selections: vec![(folded, folded)],
    };
    set(&view, vec![ada(vec![(anchor, head)]), ben], cx);
    select(&view, anchor..head, cx);

    let peers = drawn(&view, cx);
    let rects: Vec<Bounds<Pixels>> = peers.selections.iter().map(|&(_, rect, _)| rect).collect();
    let own = view.read_with(cx, |view, _| view.drawn_selections());
    assert_eq!(rects, own, "assertion: the peer's rects are the view's own");
    let rows = |rects: &[Bounds<Pixels>]| {
        let mut tops: Vec<_> = rects.iter().map(|rect| rect.top()).collect();
        tops.dedup();
        tops.len()
    };
    // At least two wrapped rows of row 1, row 2, the fold's header, row 7.
    assert!(rows(&rects) >= 5, "wrapped: {rects:?}");
    assert_eq!(peers.carets, [(7, caret_at(&view, head, cx), ADA)]);
}

/// Typing at its caret is a move, though the edit carries the caret there
/// before the peer reports it (T2458 F1).
#[gpui::test]
fn typing_at_a_peer_caret_shows_its_flag_afresh(cx: &mut TestAppContext) {
    let (view, cx) = editor(TEXT, cx);
    let flags = |cx: &mut VisualTestContext| drawn(&view, cx).flags.len();
    set(&view, vec![ada(vec![(ROW_2, ROW_2)])], cx);
    cx.executor()
        .advance_clock(FLAG_SHOWS - Duration::from_millis(500));
    // The peer's `a` lands at its caret, then its caret after it.
    view.update(cx, |view, cx| {
        view.model_mut().select_range(ROW_2..ROW_2, false);
        view.model_mut().insert("a");
        cx.notify();
    });
    draw(cx);
    set(&view, vec![ada(vec![(ROW_2 + 1, ROW_2 + 1)])], cx);
    cx.executor().advance_clock(Duration::from_secs(1));
    draw(cx);
    assert_eq!(flags(cx), 1, "assertion: a fresh three seconds");
    cx.executor().advance_clock(FLAG_SHOWS);
    draw(cx);
    assert_eq!(flags(cx), 0);
}

/// Hover goes by where the carets are drawn now, under a still pointer
/// (T2458 F2).
#[gpui::test]
fn a_caret_moving_under_a_still_pointer_is_hovered_and_one_moving_away_is_not(
    cx: &mut TestAppContext,
) {
    let (view, cx) = editor(TEXT, cx);
    let flags = |cx: &mut VisualTestContext| drawn(&view, cx).flags.len();
    let wait = |cx: &mut VisualTestContext| {
        cx.executor()
            .advance_clock(FLAG_SHOWS + Duration::from_millis(100));
        draw(cx);
        draw(cx);
    };
    let (here, there) = (ROW_2 + 2, 2);
    let pointer = caret_at(&view, here, cx).center();
    cx.simulate_mouse_move(pointer, None, Modifiers::none());
    draw(cx);

    // Moved under the pointer: shown past its three seconds.
    set(&view, vec![ada(vec![(there, there)])], cx);
    wait(cx);
    assert_eq!(flags(cx), 0);
    set(&view, vec![ada(vec![(here, here)])], cx);
    wait(cx);
    assert_eq!(
        flags(cx),
        1,
        "assertion: the caret under the pointer is hovered"
    );

    // Moved away from it: hidden once its three seconds are up.
    set(&view, vec![ada(vec![(there, there)])], cx);
    wait(cx);
    assert_eq!(
        flags(cx),
        0,
        "assertion: the caret moved away isn't hovered"
    );
}

/// Only the text, where carets are drawn, hovers them: not the gutter
/// beside a caret at column 0 (T2458 F3).
#[gpui::test]
fn a_caret_is_hovered_over_the_text_only(cx: &mut TestAppContext) {
    let (view, cx) = editor(TEXT, cx);
    set(&view, vec![ada(vec![(ROW_2, ROW_2)])], cx);
    cx.executor().advance_clock(FLAG_SHOWS);
    draw(cx);
    let caret = drawn(&view, cx).carets[0].1;
    let over = |x: Pixels, cx: &mut VisualTestContext| {
        cx.simulate_mouse_move(point(x, caret.center().y), None, Modifiers::none());
        draw(cx);
        drawn(&view, cx).flags.len()
    };
    assert_eq!(
        over(caret.left() - px(2.), cx),
        0,
        "assertion: not over the gutter"
    );
    assert_eq!(over(caret.left() + px(1.), cx), 1);
}

/// A name wider than the text area is cut short to keep its flag inside
/// (T2458 F4).
#[gpui::test]
fn a_long_name_is_cut_to_fit_the_text_area(cx: &mut TestAppContext) {
    let (view, cx) = editor(TEXT, cx);
    let long = "Wide ".repeat(200);
    let peer = PeerCursor {
        name: long.clone().into(),
        ..ada(vec![(ROW_2, ROW_2)])
    };
    set(&view, vec![peer], cx);
    let peers = drawn(&view, cx);
    let flag = &peers.flags[0];
    let width = cx.update(|window, _| window.viewport_size().width);
    assert!(flag.bounds.right() <= width, "assertion: inside: {flag:?}");
    assert!(
        flag.bounds.left() >= peers.carets[0].1.left() - px(1.),
        "{flag:?}"
    );
    assert!(flag.name.ends_with('…'), "{:?}", flag.name);
    assert!(long.starts_with(flag.name.trim_end_matches('…')));
}
