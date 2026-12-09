//! What the fe-collab tests share: changesets from literals, and random ones
//! over texts with CJK and emoji, on char boundaries.

use std::{ops::Range, sync::Arc};

use fe_collab::ChangeSet;
use proptest::prelude::*;

pub(crate) fn change(edits: &[(Range<usize>, &str)]) -> ChangeSet {
    ChangeSet::new(
        (edits.iter())
            .map(|(range, text)| (range.clone(), Arc::from(*text)))
            .collect(),
    )
}

/// Chars of one to four bytes: ASCII, accented Latin, CJK and emoji.
fn char_() -> impl Strategy<Value = char> {
    prop_oneof![
        Just('a'),
        Just('b'),
        Just('\n'),
        Just('é'),
        Just('世'),
        Just('界'),
        Just('🌍'),
        Just('😀'),
    ]
}

/// Up to `max` chars.
pub(crate) fn string(max: usize) -> impl Strategy<Value = String> {
    proptest::collection::vec(char_(), 0..max).prop_map(|chars| chars.into_iter().collect())
}

/// One to `max` raw edits, as char positions and lengths, and their text.
pub(crate) fn raw_edits(max: usize) -> impl Strategy<Value = Vec<((usize, usize), String)>> {
    proptest::collection::vec(
        ((any::<usize>(), prop_oneof![Just(0), 0..4usize]), string(4)),
        1..=max,
    )
}

/// `raw` as a changeset to `text`: each position is clipped to the text's
/// chars and turned into a byte offset, so edits fall on char boundaries.
pub(crate) fn changeset(text: &str, raw: &[((usize, usize), String)]) -> ChangeSet {
    let boundaries: Vec<usize> = (text.char_indices().map(|(ix, _)| ix))
        .chain([text.len()])
        .collect();
    let edits = (raw.iter())
        .map(|((start, len), new_text)| {
            let start = start % boundaries.len();
            let end = (start + len).min(boundaries.len() - 1);
            (
                boundaries[start]..boundaries[end],
                Arc::from(new_text.as_str()),
            )
        })
        .collect();
    ChangeSet::new(edits)
}
