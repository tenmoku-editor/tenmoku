//! `transform` against applying both orders: concurrent changes to one text
//! converge (TP1), with the first-applied change's insertions to the left;
//! and `split` cuts a changeset into parts that make the whole.

mod support;

use fe_collab::{ChangeSet, transform};
use fe_text::Text;
use proptest::prelude::*;
use support::{change, changeset, raw_edits, string};

/// Applies `a` then `b'`, and `b` then `a'`, checks they agree, and returns
/// the text.
fn both_orders(text: &str, a: &ChangeSet, b: &ChangeSet) -> String {
    let text = Text::new(text);
    let (a_after_b, b_after_a) = transform(a, b);
    let a_first = b_after_a.apply(&a.apply(&text)).to_string();
    let b_first = a_after_b.apply(&b.apply(&text)).to_string();
    assert_eq!(a_first, b_first, "TP1 for {a:?} and {b:?} on {text:?}");
    a_first
}

#[test]
fn concurrent_inserts_at_one_offset_put_the_first_applied_left() {
    let a = change(&[(1..1, "X")]);
    let b = change(&[(1..1, "Y")]);
    assert_eq!(both_orders("ab", &a, &b), "aXYb");
    assert_eq!(both_orders("ab", &b, &a), "aYXb");
    // A replacement's text goes in at its start, so the same holds there.
    let replace = change(&[(1..2, "Y")]);
    assert_eq!(both_orders("abc", &a, &replace), "aXYc");
    assert_eq!(both_orders("abc", &replace, &a), "aYXc");
}

#[test]
fn a_deletion_keeps_text_inserted_inside_it() {
    let delete = change(&[(1..5, "")]);
    let insert = change(&[(3..3, "X")]);
    assert_eq!(both_orders("abcdef", &delete, &insert), "aXf");
    assert_eq!(both_orders("abcdef", &insert, &delete), "aXf");
    let replace = change(&[(1..5, "R")]);
    assert_eq!(both_orders("abcdef", &replace, &insert), "aRXf");
    // At either end of the deletion, the insertion survives too.
    assert_eq!(
        both_orders("abcdef", &delete, &change(&[(1..1, "X")])),
        "aXf"
    );
    assert_eq!(
        both_orders("abcdef", &delete, &change(&[(5..5, "X")])),
        "aXf"
    );
}

#[test]
fn overlapping_deletions_delete_once() {
    let a = change(&[(1..4, "")]);
    let b = change(&[(2..5, "")]);
    assert_eq!(both_orders("abcdef", &a, &b), "af");
    let inside = change(&[(2..3, "")]);
    assert_eq!(both_orders("abcdef", &a, &inside), "aef");
    let both = change(&[(0..2, "P"), (4..6, "Q")]);
    assert_eq!(both_orders("abcdef", &both, &b), "PQ");
}

#[test]
fn split_composes_to_the_whole() {
    let text = Text::new("héllo, 世界 and 🌍🌎 again");
    let whole = change(&[
        (0..1, "😀😀"),
        (3..3, "ab世界cd"),
        (8..14, ""),
        (14..14, "🌏"),
        (19..27, "longer text"),
    ]);
    let expected = whole.apply(&text).to_string();
    for max in [4, 5, 6, 7, 9, 64] {
        let parts = whole.clone().split(max);
        let mut composed = text.clone();
        for part in &parts {
            assert!(part.fits(&composed), "{part:?} at most {max}");
            assert!(part.inserted_len() <= max, "{part:?} at most {max}");
            composed = part.apply(&composed);
        }
        assert_eq!(composed.to_string(), expected, "at most {max}");
    }
    assert_eq!(whole.clone().split(usize::MAX), [whole]);
}

#[test]
#[should_panic(expected = "a part has to hold any char")]
fn split_refuses_a_cap_too_small_for_a_char() {
    change(&[(0..0, "a")]).split(3);
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(2_048))]

    #[test]
    fn tp1_holds_for_random_changes(text in string(24), a in raw_edits(4), b in raw_edits(4)) {
        let a = changeset(&text, &a);
        let b = changeset(&text, &b);
        let base = Text::new(&text);
        let (a_after_b, b_after_a) = transform(&a, &b);
        let after_a = a.apply(&base);
        let after_b = b.apply(&base);
        prop_assert!(b_after_a.fits(&after_a), "{b_after_a:?} on {after_a:?}");
        prop_assert!(a_after_b.fits(&after_b), "{a_after_b:?} on {after_b:?}");
        prop_assert_eq!(
            b_after_a.apply(&after_a).to_string(),
            a_after_b.apply(&after_b).to_string()
        );
    }
}
