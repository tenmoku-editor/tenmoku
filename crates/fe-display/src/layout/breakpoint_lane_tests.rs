//! The breakpoint lane, the gutter's first column, left of the line numbers
//! ([`Gutter::breakpoint_lane`], [`Frame::breakpoint_lane`]), against the
//! fake monospace measurer of [`crate::layout::tests`].

use fe_buffer::Buffer;

use crate::layout::{
    tests::{CELL, LINE, Line, Mono, WIDTH, rect},
    *,
};

const TEXT: &str = "a {\n  x\n}\nz";

/// Lays out [`TEXT`] in a 400 × 200 editor with `gutter`'s columns, after an
/// annotation column `annotation` wide.
fn lay_out(gutter: &Gutter, annotation: f32) -> Frame<Line> {
    let buffer = Buffer::new(TEXT);
    let display = DisplayMap::new(buffer.current(), 4);
    let selections = [ResolvedSelection {
        range: 0..0,
        reversed: false,
    }];
    let input = FrameInput {
        display: &display,
        tab_size: 4,
        selections: &selections,
        primary_head: 0,
        scroll: Vec2::default(),
        autoscroll: false,
        width: WIDTH,
        height: 200.,
        line_height: LINE,
        em: CELL,
        styles: FrameStyles {
            text: "text",
            line_number: "number",
            active_line_number: "active",
        },
    };
    let (blocks, mut long_rows) = (BlockMap::default(), LongRows::default());
    layout_frame_with_gutter_and_hints(
        &input,
        gutter,
        annotation,
        &blocks,
        None,
        &[],
        &mut Mono,
        &mut long_rows,
        &mut Mono,
        |_| Vec::new(),
        |rows: Range<u32>| rows.filter(|row| *row == 0).collect(),
    )
}

fn with_lane(lane: f32) -> Gutter {
    Gutter {
        breakpoint_lane: lane,
        ..Gutter::ems(CELL)
    }
}

#[test]
fn the_ems_gutter_has_no_lane() {
    let frame = lay_out(&Gutter::ems(CELL), 0.);
    assert_eq!(frame.breakpoint_lane, rect(0., 0., 0., 200.));
}

#[test]
fn the_lane_is_left_of_the_numbers_and_widens_the_gutter() {
    let plain = lay_out(&Gutter::ems(CELL), 0.);
    let frame = lay_out(&with_lane(16.), 0.);
    assert_eq!(frame.breakpoint_lane, rect(0., 0., 16., 200.));
    assert_eq!(
        with_lane(16.).width(4, CELL),
        Gutter::ems(CELL).width(4, CELL) + 16.
    );
    // Everything right of the lane moves right by its width.
    assert_eq!(frame.text_left, plain.text_left + 16.);
    for (column, was) in [
        (frame.problem_column, plain.problem_column),
        (frame.fold_column, plain.fold_column),
        (frame.change_lane, plain.change_lane),
    ] {
        assert_eq!(column.x, was.x + 16.);
        assert_eq!(column.width, was.width);
    }
    assert_eq!(frame.line_numbers.len(), plain.line_numbers.len());
    for ((origin, _), (was, _)) in frame.line_numbers.iter().zip(&plain.line_numbers) {
        assert_eq!(origin.x, was.x + 16.);
        assert_eq!(origin.y, was.y);
        // Every number ends clear of the lane.
        assert!(origin.x >= frame.breakpoint_lane.x + frame.breakpoint_lane.width);
    }
}

#[test]
fn the_lane_follows_an_annotation_column() {
    let frame = lay_out(&with_lane(16.), 30.);
    assert_eq!(frame.annotation_column, rect(0., 0., 30., 200.));
    assert_eq!(frame.breakpoint_lane, rect(30., 0., 16., 200.));
}
