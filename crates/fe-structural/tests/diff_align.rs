//! Rows inside each line hunk, paired by the syntax diff's matched tokens.

use std::ops::Range;

use fe_structural::{
    Limits, SyntaxDiff,
    diff::{HunkRows, align},
    syntax_diff,
};

fn diff_of(left: &str, right: &str) -> SyntaxDiff {
    let rust = fe_syntax::language_by_name("rust").expect("a default feature of fe-syntax");
    syntax_diff(rust, left, right, &Limits::default(), || false).expect("no fallback")
}

/// The hunks' rows, each hunk's checked to cover its ranges once, in order.
fn aligned(left: &str, right: &str, hunks: &[(Range<u32>, Range<u32>)]) -> Vec<HunkRows> {
    checked(align(left, right, hunks, &diff_of(left, right)), hunks)
}

fn checked(rows: Vec<HunkRows>, hunks: &[(Range<u32>, Range<u32>)]) -> Vec<HunkRows> {
    assert_eq!(rows.len(), hunks.len());
    for (hunk, (left, right)) in rows.iter().zip(hunks) {
        assert!(!hunk.rows.contains(&(None, None)));
        let lefts: Vec<u32> = hunk.rows.iter().filter_map(|pair| pair.0).collect();
        let rights: Vec<u32> = hunk.rows.iter().filter_map(|pair| pair.1).collect();
        assert_eq!(lefts, left.clone().collect::<Vec<_>>(), "{hunk:?}");
        assert_eq!(rights, right.clone().collect::<Vec<_>>(), "{hunk:?}");
    }
    rows
}

fn both(left: u32, right: u32) -> (Option<u32>, Option<u32>) {
    (Some(left), Some(right))
}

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

const STRUCT: &str = "fn f() {
    S {
        a: 1,
        b: 2,
        d: 4,
        e: 5,
    };
}
";

const STRUCT_EDITED: &str = "fn f() {
    S {
        a: 10,
        b: 2,
        c: 3,
        d: 40,
        e: 5,
    };
}
";

#[test]
fn wrapped_block_pairs_its_reindented_rows() {
    let hunks = aligned(BLOCK, WRAPPED, &[(1..6, 1..8)]);
    assert_eq!(
        hunks[0].rows,
        [
            (None, Some(1)),
            both(1, 2),
            both(2, 3),
            both(3, 4),
            both(4, 5),
            both(5, 6),
            (None, Some(7)),
        ]
    );
    assert_eq!(hunks[0].novel_rows, [Vec::<u32>::new(), vec![1, 7]]);
    assert!(!hunks[0].layout_only);
}

#[test]
fn split_arguments_are_layout_only() {
    let hunks = aligned(CALL, SPLIT, &[(1..2, 1..6)]);
    assert_eq!(hunks[0].novel_rows, [Vec::<u32>::new(), Vec::new()]);
    assert!(hunks[0].layout_only);
}

#[test]
fn added_row_in_modified_hunk_sits_where_it_belongs() {
    let hunks = aligned(STRUCT, STRUCT_EDITED, &[(2..5, 2..6)]);
    assert_eq!(
        hunks[0].rows,
        [both(2, 2), both(3, 3), (None, Some(4)), both(4, 5)]
    );
    assert_eq!(hunks[0].novel_rows, [vec![2, 4], vec![2, 4, 5]]);
    assert!(!hunks[0].layout_only);
}

#[test]
fn rows_cover_the_hunk_exactly_once() {
    // `aligned` checks the cover.
    aligned(BLOCK, WRAPPED, &[(1..6, 1..8)]);
    aligned(CALL, SPLIT, &[(1..2, 1..6)]);
    aligned(STRUCT, STRUCT_EDITED, &[(2..5, 2..6)]);
    // Hunks a side has no rows in, at the start and past the end.
    let hunks = aligned(
        "a();\n",
        "b();\na();\nc();\n",
        &[(0..0, 0..1), (2..2, 3..4)],
    );
    assert_eq!(hunks[0].rows, [(None, Some(0))]);
    assert_eq!(hunks[1].rows, [(None, Some(3))]);
}

#[test]
fn a_hunk_with_no_votes_pads_the_shorter_side_at_the_end() {
    let hunks = aligned(
        "fn f() {\n    a\n}\n",
        "fn f() {\n    b\n    c\n}\n",
        &[(1..2, 1..3)],
    );
    assert_eq!(hunks[0].rows, [both(1, 1), (None, Some(2))]);
    assert_eq!(hunks[0].novel_rows, [vec![1], vec![1, 2]]);
}

#[test]
fn every_line_ending_splits_rows() {
    for ending in ["\r\n", "\r"] {
        let [left, right] = [BLOCK, WRAPPED].map(|text| text.replace('\n', ending));
        let hunks = aligned(&left, &right, &[(1..6, 1..8)]);
        assert_eq!(hunks[0].rows[1], both(1, 2), "{ending:?}");
        assert_eq!(hunks[0].rows[5], both(5, 6), "{ending:?}");
        assert_eq!(
            hunks[0].novel_rows,
            [Vec::<u32>::new(), vec![1, 7]],
            "{ending:?}"
        );
    }
}

#[test]
fn a_comment_over_several_rows_pairs_each_of_them() {
    let left = "fn f() {\n    /* a\n       b\n       c */\n}\n";
    let right = "fn f() {\n    if x {\n        /* a\n           b\n           c */\n    }\n}\n";
    let hunks = aligned(left, right, &[(1..4, 1..6)]);
    assert_eq!(
        hunks[0].rows,
        [
            (None, Some(1)),
            both(1, 2),
            both(2, 3),
            both(3, 4),
            (None, Some(5)),
        ]
    );
}

#[test]
fn a_token_matched_outside_its_hunk_is_not_layout() {
    // The line diff takes the first `x` out, the syntax diff the second.
    let (left, right) = ("x\nx\n", "x\n");
    let diff = SyntaxDiff {
        novel: [std::iter::once(2..3).collect(), Vec::new()],
        matched: vec![(0..1, 0..1)],
        replaced: Vec::new(),
    };
    let hunks = [(0..1, 0..0)];
    let rows = checked(align(left, right, &hunks, &diff), &hunks);
    assert_eq!(rows[0].novel_rows, [Vec::<u32>::new(), Vec::new()]);
    assert!(!rows[0].layout_only);
}
