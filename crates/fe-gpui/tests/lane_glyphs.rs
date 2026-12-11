//! A host's glyphs in the breakpoint lane (T2316,
//! `EditorView::set_lane_glyphs`): a Run, Stop or Bookmark glyph per row,
//! centred in the 16 px lane left of the line numbers, following edits; a
//! click on one calls the host's `on_click` and nothing else, where a
//! click on the number still toggles a breakpoint; a breakpoint on the row
//! draws instead; each glyph is a node named by its label. Read back
//! through `drawn_gutter` and kiln-ui's recorded nodes.

use std::{cell::RefCell, rc::Rc};

use fe_buffer::{Buffer, ResolvedSelection};
use fe_editor::EditorModel;
use fe_gpui::{
    BreakpointHandlers, BreakpointMark, BreakpointMenuItem, BreakpointState, DrawnGutter,
    EditorTheme, EditorView, LaneGlyph, LaneGlyphClick, LaneGlyphKind,
};
use fe_test_support::draw_then_park;
use gpui::{
    Entity, Focusable as _, Modifiers, MouseButton, Pixels, Point, TestAppContext,
    VisualTestContext, accesskit::Action, point, px,
};

/// Twelve rows: `fn f`, ten calls and a closing brace.
fn text() -> String {
    let mut text = String::from("fn f() {\n");
    for n in 0..10 {
        text.push_str(&format!("    call_{n}();\n"));
    }
    text.push_str("}\n");
    text
}

/// A focused Rust editor on [`text`] at 13 px, the caret at the end of
/// row 1, drawn.
fn editor(cx: &mut TestAppContext) -> (Entity<EditorView>, &mut VisualTestContext) {
    cx.update(fe_gpui::init);
    let (view, cx) = cx.add_window_view(move |_, cx| {
        let text = text();
        let mut model = EditorModel::new(Buffer::new(&text), Some("main.rs".into()));
        let caret = text.find("();").unwrap() + 3;
        model.set_selections(vec![ResolvedSelection {
            range: caret..caret,
            reversed: false,
        }]);
        let mut theme = EditorTheme::default_dark(cx);
        theme.font_size = px(13.);
        EditorView::new(model, theme, cx)
    });
    cx.update(|window, cx| {
        window.activate_window();
        window.focus(&view.focus_handle(cx), cx);
    });
    cx.run_until_parked();
    draw_then_park(cx);
    (view, cx)
}

fn drawn(view: &Entity<EditorView>, cx: &mut VisualTestContext) -> DrawnGutter {
    view.read_with(cx, |view, _| view.drawn_gutter().expect("drawn").clone())
}

fn glyph(row: u32, kind: LaneGlyphKind, label: &str) -> LaneGlyph {
    LaneGlyph {
        row,
        kind,
        label: label.to_owned().into(),
    }
}

/// Run on row 2 and Bookmark on row 4; a Stop after them on row 2 too,
/// which the Run hides.
fn glyphs() -> Vec<LaneGlyph> {
    vec![
        glyph(2, LaneGlyphKind::Run, "Send request GET /users"),
        glyph(4, LaneGlyphKind::Bookmark, "Bookmark: setup"),
        glyph(2, LaneGlyphKind::Stop, "Stop"),
    ]
}

/// Sets [`glyphs`] with `on_click`, if given, and draws.
fn set_glyphs(
    view: &Entity<EditorView>,
    on_click: Option<LaneGlyphClick>,
    cx: &mut VisualTestContext,
) {
    view.update(cx, |view, cx| {
        let version = view.model().snapshot().version();
        view.set_lane_glyphs(version, glyphs(), on_click, cx);
    });
    draw_then_park(cx);
}

/// Each `(index, row)` an `on_click` was called with.
type Clicks = Rc<RefCell<Vec<(usize, u32)>>>;

/// An `on_click` recording each `(index, row)` it's called with.
fn recorder() -> (LaneGlyphClick, Clicks) {
    let clicks: Clicks = Rc::default();
    let sink = clicks.clone();
    let on_click: LaneGlyphClick = Rc::new(move |index, row, _, _| {
        sink.borrow_mut().push((index, row));
    });
    (on_click, clicks)
}

/// Handlers that keep a set of enabled breakpoints as a host's store
/// would, showing it on each toggle; the rows toggled, in order.
fn breakpoint_host(view: &Entity<EditorView>, cx: &mut VisualTestContext) -> Rc<RefCell<Vec<u32>>> {
    let toggled = Rc::new(RefCell::new(Vec::new()));
    let set: Rc<RefCell<Vec<u32>>> = Rc::default();
    let handle = view.downgrade();
    let handlers = BreakpointHandlers {
        on_toggle: Rc::new({
            let toggled = toggled.clone();
            move |row, _, cx| {
                toggled.borrow_mut().push(row);
                let mut rows = set.borrow_mut();
                match rows.iter().position(|r| *r == row) {
                    Some(at) => {
                        rows.remove(at);
                    }
                    None => rows.push(row),
                }
                let marks = (rows.iter())
                    .map(|&row| BreakpointMark {
                        row,
                        breakpoint: Some(BreakpointState::Enabled),
                        frame: None,
                        target: None,
                    })
                    .collect();
                (handle.update(cx, |view, cx| {
                    let version = view.model().snapshot().version();
                    view.set_breakpoints(version, marks, cx);
                }))
                .ok();
            }
        }),
        menu: Rc::new(|_, _| Vec::<BreakpointMenuItem>::new()),
    };
    view.update(cx, |view, cx| {
        view.set_breakpoint_handlers(Some(handlers), cx)
    });
    draw_then_park(cx);
    toggled
}

/// The glyphs drawn, as `(row, kind)`.
fn kinds(drawn: &DrawnGutter) -> Vec<(u32, LaneGlyphKind)> {
    (drawn.lane_glyphs.iter())
        .map(|drawn| (drawn.row, drawn.kind))
        .collect()
}

/// The middle of the glyph drawn on buffer row `row`.
fn glyph_at(view: &Entity<EditorView>, row: u32, cx: &mut VisualTestContext) -> Point<Pixels> {
    let drawn = drawn(view, cx);
    let glyph = (drawn.lane_glyphs.iter()).find(|glyph| glyph.row == row);
    glyph.expect("a glyph on the row").bounds.center()
}

/// The middle of buffer row `row`'s line number.
fn number_at(view: &Entity<EditorView>, row: u32, cx: &mut VisualTestContext) -> Point<Pixels> {
    let x = drawn(view, cx).columns[1].center().x;
    let y = view.update(cx, |view, _| {
        let offset = view.model().text().row_start(row);
        view.caret_bounds_at(offset)
            .expect("row in view")
            .center()
            .y
    });
    point(x, y)
}

fn caret(view: &Entity<EditorView>, cx: &mut VisualTestContext) -> usize {
    view.read_with(cx, |view, _| view.model().primary_selection().head())
}

fn click(at: Point<Pixels>, cx: &mut VisualTestContext) {
    cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
    draw_then_park(cx);
}

/// C1: Run on row 2 and Bookmark on row 4 draw centred in the lane, a
/// breakpoint's dot across; a line inserted above moves them to rows 3 and
/// 5; every row still draws its number.
#[gpui::test]
fn glyphs_draw_in_the_lane_and_follow_edits(cx: &mut TestAppContext) {
    let (view, cx) = editor(cx);
    let before = drawn(&view, cx);
    set_glyphs(&view, None, cx);
    let drawn = drawn(&view, cx);
    assert_eq!(drawn.columns, before.columns, "the gutter doesn't move");
    assert_eq!(drawn.numbers, before.numbers, "every number draws");
    assert_eq!(
        kinds(&drawn),
        [(2, LaneGlyphKind::Run), (4, LaneGlyphKind::Bookmark)],
        "the first glyph on row 2 shows"
    );
    let lane = drawn.lane;
    assert_eq!(f32::from(lane.size.width), 16.);
    assert_eq!(lane.right(), drawn.columns[0].left(), "left of the numbers");
    let theme = view.read_with(cx, |view, _| view.theme().clone());
    for glyph in &drawn.lane_glyphs {
        // A breakpoint's dot: 12 px, 2 px in from the lane's left.
        let x = f32::from(glyph.bounds.left() - lane.left());
        let side = (
            f32::from(glyph.bounds.size.width),
            f32::from(glyph.bounds.size.height),
        );
        assert_eq!((x, side), (2., (12., 12.)), "{glyph:?}");
        assert_eq!(glyph.bounds.center().x, lane.center().x, "{glyph:?}");
        let row = view.update(cx, |view, _| {
            let offset = view.model().text().row_start(glyph.row);
            view.caret_bounds_at(offset).unwrap()
        });
        let middle = f32::from(glyph.bounds.center().y - row.center().y);
        assert!(middle.abs() <= 0.5, "{glyph:?} on {row:?}");
        let color = match glyph.kind {
            LaneGlyphKind::Bookmark => theme.cursor,
            _ => theme.debug_frame_arrow,
        };
        assert_eq!(glyph.color, color, "{glyph:?}");
    }

    view.update(cx, |view, cx| {
        view.model_mut().select_range(0..0, false);
        view.model_mut().insert("// above\n");
        cx.notify();
    });
    draw_then_park(cx);
    let moved = self::drawn(&view, cx);
    assert_eq!(
        kinds(&moved),
        [(3, LaneGlyphKind::Run), (5, LaneGlyphKind::Bookmark)]
    );
    let rows: Vec<u32> = view.read_with(cx, |view, _| {
        view.lane_glyphs().iter().map(|glyph| glyph.row).collect()
    });
    assert_eq!(rows, [3, 5, 3], "in the host's order, moved");
    assert_eq!(moved.numbers, (0..=13).collect::<Vec<u32>>());

    // Without a gutter, nothing draws.
    view.update(cx, |view, cx| view.set_gutter(false, cx));
    draw_then_park(cx);
    assert_eq!(self::drawn(&view, cx).lane_glyphs, []);
}

/// C2: with breakpoint handlers and `on_click`, a click on the Run glyph
/// calls `on_click(0, 2)` once and nothing else; a click on row 2's
/// number still toggles a breakpoint.
#[gpui::test]
fn a_click_runs_the_hosts_callback_not_a_breakpoint(cx: &mut TestAppContext) {
    let (view, cx) = editor(cx);
    let toggled = breakpoint_host(&view, cx);
    let (on_click, clicks) = recorder();
    set_glyphs(&view, Some(on_click), cx);
    let before = caret(&view, cx);

    click(glyph_at(&view, 2, cx), cx);
    assert_eq!(*clicks.borrow(), [(0, 2)]);
    assert_eq!(*toggled.borrow(), [] as [u32; 0], "no breakpoint toggles");
    assert_eq!(caret(&view, cx), before, "the carets stay");
    let selection = view.read_with(cx, |view, _| view.model().selections().len());
    assert_eq!(selection, 1);

    click(number_at(&view, 2, cx), cx);
    assert_eq!(*toggled.borrow(), [2]);
    assert_eq!(*clicks.borrow(), [(0, 2)], "the host isn't called");
    assert_eq!(caret(&view, cx), before);
}

/// C3: a breakpoint on a glyph's row draws its dot and no glyph; without
/// `on_click`, a click on a Bookmark glyph toggles a breakpoint as before.
#[gpui::test]
fn breakpoints_draw_over_glyphs(cx: &mut TestAppContext) {
    let (view, cx) = editor(cx);
    let toggled = breakpoint_host(&view, cx);
    set_glyphs(&view, None, cx);
    let at = glyph_at(&view, 4, cx);
    let slot = (self::drawn(&view, cx).lane_glyphs.iter())
        .find(|glyph| glyph.row == 4)
        .map(|glyph| glyph.bounds);

    click(at, cx);
    assert_eq!(*toggled.borrow(), [4], "a click on the Bookmark toggles");
    let drawn = drawn(&view, cx);
    let dots: Vec<u32> = drawn.breakpoints.iter().map(|dot| dot.row).collect();
    assert_eq!(dots, [4]);
    assert_eq!(
        kinds(&drawn),
        [(2, LaneGlyphKind::Run)],
        "the dot draws instead"
    );
    assert_eq!(
        Some(drawn.breakpoints[0].bounds),
        slot,
        "in the glyph's slot"
    );

    click(at, cx);
    assert_eq!(*toggled.borrow(), [4, 4]);
    assert_eq!(
        kinds(&self::drawn(&view, cx)),
        [(2, LaneGlyphKind::Run), (4, LaneGlyphKind::Bookmark)],
        "the glyph is back"
    );
}

/// C4: each glyph in view is a node named by its label: a Button with
/// Click, which calls `on_click`, when there is one, else a Label.
#[gpui::test]
fn glyphs_are_named_buttons(cx: &mut TestAppContext) {
    let (view, cx) = editor(cx);
    let (on_click, clicks) = recorder();
    set_glyphs(&view, Some(on_click), cx);
    let node = |index: usize, cx: &mut VisualTestContext| {
        let id = EditorView::lane_glyph_id(index);
        let nodes = cx.update(|window, cx| fe_ui::nodes(window, cx));
        (nodes.into_iter())
            .find(|node| node.id == id)
            .map(|node| (node.role, node.label.to_string()))
    };
    let actions = |index: usize, cx: &mut VisualTestContext| {
        let id = EditorView::lane_glyph_id(index);
        let registered = cx.update(|window, cx| fe_ui::actions(window, cx));
        (registered.into_iter())
            .find(|node| node.id == id)
            .map(|node| node.actions)
            .unwrap_or_default()
    };
    assert_eq!(
        node(0, cx),
        Some((fe_ui::Role::Button, "Send request GET /users".into()))
    );
    assert_eq!(
        node(1, cx),
        Some((fe_ui::Role::Button, "Bookmark: setup".into()))
    );
    assert_eq!(node(2, cx), None, "the hidden Stop has none");
    assert_eq!(actions(0, cx), [Action::Click]);
    assert_eq!(actions(1, cx), [Action::Click]);

    // A screen reader's Click calls the host, as a click does.
    let id = EditorView::lane_glyph_id(1);
    let performed = cx.update(|window, cx| fe_ui::perform(window, &id, Action::Click, cx));
    assert!(performed);
    cx.run_until_parked();
    assert_eq!(*clicks.borrow(), [(1, 4)]);

    // Without `on_click`, Labels with nothing to press.
    set_glyphs(&view, None, cx);
    assert_eq!(
        node(0, cx),
        Some((fe_ui::Role::Label, "Send request GET /users".into()))
    );
    assert_eq!(
        node(1, cx),
        Some((fe_ui::Role::Label, "Bookmark: setup".into()))
    );
    assert_eq!(actions(0, cx), []);
    assert_eq!(actions(1, cx), []);
}
