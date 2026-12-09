//! `TextDiff::set_alignment`: a hunk's own row pairing moves its side-by-side
//! fillers and screen rows, and leaves staging alone.

use fe_editor::text_diff::RowPairs;
use fe_editor::{Hunk, Side, TextDiff};

/// Five rows, and the same five re-indented inside an added `if` block: one
/// hunk of all of them.
const LEFT: &str = "a\nb\nc\nd\ne\n";
const RIGHT: &str = "if x {\n    a\n    b\n    c\n    d\n    e\n}\n";

fn diff() -> TextDiff {
    let diff = TextDiff::new(LEFT, RIGHT);
    assert_eq!(
        diff.hunks(),
        [Hunk {
            left: 0..5,
            right: 0..7
        }]
    );
    diff
}

/// Each left row across from its re-indented right row.
fn pairing() -> RowPairs {
    let mut rows = vec![(None, Some(0))];
    rows.extend((0..5).map(|l| (Some(l), Some(l + 1))));
    rows.push((None, Some(6)));
    rows
}

fn aligned() -> TextDiff {
    let mut diff = diff();
    assert!(diff.set_alignment(0, Some(pairing())));
    diff
}

#[test]
fn aligned_filler_sits_at_the_added_row() {
    let mut diff = aligned();
    assert_eq!(diff.alignment(0), Some(&pairing()));
    assert_eq!(diff.fillers(Side::Left), [(0, 1), (5, 1)]);
    assert_eq!(diff.fillers(Side::Right), []);
    assert_eq!(diff.screen_row(Side::Left, 0), 1);
    assert_ne!(diff, self::diff());

    assert!(diff.set_alignment(0, None));
    assert_eq!(diff.alignment(0), None);
    assert_eq!(diff, self::diff());
}

#[test]
fn row_at_screen_round_trips() {
    let diff = aligned();
    // Both sides' rows, with the empty one after the last line break.
    for (side, rows) in [(Side::Left, 6), (Side::Right, 8)] {
        for screen in 0..8 {
            let (row, filler) = diff.row_at_screen(side, screen);
            assert!(row < rows);
            if filler {
                // The row below the fillers, which are one row each here.
                assert_eq!(diff.screen_row(side, row), screen + 1, "{side:?} {screen}");
            } else {
                assert_eq!(diff.screen_row(side, row), screen, "{side:?} {screen}");
            }
        }
    }
    let fillers: Vec<_> = (0..8)
        .filter(|&screen| diff.row_at_screen(Side::Left, screen).1)
        .collect();
    assert_eq!(fillers, [0, 6]);
}

#[test]
fn bad_pairing_is_refused() {
    let mut missing = pairing();
    missing.remove(3);
    let mut repeated = pairing();
    repeated.insert(3, repeated[3]);
    let mut out_of_order = pairing();
    out_of_order.swap(2, 3);
    let mut empty_pair = pairing();
    empty_pair.push((None, None));
    let mut outside = pairing();
    outside.push((Some(5), Some(7)));

    let mut diff = diff();
    let default = diff.fillers(Side::Left);
    assert_eq!(default, [(5, 2)]);
    for bad in [missing, repeated, out_of_order, empty_pair, outside] {
        assert!(!diff.set_alignment(0, Some(bad.clone())), "{bad:?}");
        assert_eq!(diff.alignment(0), None);
        assert_eq!(diff.fillers(Side::Left), default);
        assert_eq!(diff.fillers(Side::Right), []);
    }
    assert!(!diff.set_alignment(1, Some(pairing())));
    assert!(!diff.set_alignment(1, None));

    // A refusal keeps the pairing already set.
    let mut diff = aligned();
    assert!(!diff.set_alignment(0, Some(Vec::new())));
    assert_eq!(diff.alignment(0), Some(&pairing()));
}

#[test]
fn apply_ignores_alignment() {
    let (plain, aligned) = (diff(), aligned());
    assert_eq!(
        aligned.apply(LEFT, RIGHT, &[0]),
        plain.apply(LEFT, RIGHT, &[0])
    );
    assert_eq!(aligned.apply(LEFT, RIGHT, &[0]), RIGHT);
    for start in 0..8 {
        for end in start..=8 {
            assert_eq!(
                aligned.apply_rows(LEFT, RIGHT, start..end),
                plain.apply_rows(LEFT, RIGHT, start..end),
                "{start}..{end}"
            );
        }
    }
}
