// SPDX-License-Identifier: Apache-2.0

//! Matching a picker's query against its rows' labels as a subsequence,
//! ignoring case: [`subsequence`] for one label, [`matching`] for a list
//! of them. A [`crate::picker::FilteredRows`] holds rows and matches them so.

/// The char indices of `text` matching `query`'s chars, lowercase, in
/// order, ignoring case; `None` if they don't all match.
pub fn subsequence(query: &[char], text: &str) -> Option<Vec<usize>> {
    let mut wanted = query.iter().peekable();
    let mut indices = Vec::new();
    // A char can lowercase to several, as `İ` does: each may match.
    for (ix, ch) in text.chars().enumerate() {
        for lower in ch.to_lowercase() {
            if wanted.next_if(|&&want| want == lower).is_some() && indices.last() != Some(&ix) {
                indices.push(ix);
            }
        }
    }
    wanted.peek().is_none().then_some(indices)
}

/// The `(row, label)`s whose labels match `query` by [`subsequence`], in
/// their order, each as its row and the char indices of its label matched.
/// An empty query matches every label.
pub fn matching<'a>(
    query: &str,
    labels: impl IntoIterator<Item = (usize, &'a str)>,
) -> Vec<(usize, Vec<usize>)> {
    let query: Vec<char> = query.chars().flat_map(char::to_lowercase).collect();
    (labels.into_iter())
        .filter_map(|(row, label)| Some((row, subsequence(&query, label)?)))
        .collect()
}
