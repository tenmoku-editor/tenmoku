//! [`ChangeSet`]: one batch of edits to a text, as participants send them.

use std::{ops::Range, sync::Arc};

use fe_buffer::{Bias, Edit, map_offset, normalize, normalize_newlines};
use fe_text::Text;

/// One batch of replacements to a text: byte ranges in that text's
/// coordinates, sorted and non-overlapping (they may touch), each with the
/// text that replaces it, in `\n` line endings. No edit is a no-op. Edits
/// apply as one batch, as
/// [`fe_buffer::Buffer::edit`] applies them, so an insertion at the end of
/// a replaced range lands after the replacement's text.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ChangeSet {
    edits: Vec<(Range<usize>, Arc<str>)>,
}

/// The most bytes a char takes in UTF-8.
const MAX_CHAR_LEN: usize = 4;

impl ChangeSet {
    /// Sorts `edits` and merges overlapping ones, as [`fe_buffer::Buffer::edit`]
    /// does a batch: a reversed range is taken end to start, line endings
    /// become `\n` ([`fe_buffer::normalize_newlines`]), and the batch is
    /// [normalised](fe_buffer::normalize). A buffer then applies it as it
    /// stands.
    pub fn new(edits: Vec<(Range<usize>, Arc<str>)>) -> Self {
        let edits = (edits.into_iter())
            .map(|(range, text)| {
                let (start, end) = (range.start.min(range.end), range.start.max(range.end));
                (start..end, normalize_newlines(text))
            })
            .collect();
        Self {
            edits: normalize(edits),
        }
    }

    /// The changeset of one [`fe_buffer::BufferEvent::Edited`] batch: each
    /// edit's old range, and the text at its new range in `after`, the text
    /// the batch left.
    pub fn from_batch(edits: &[Edit], after: &Text) -> Self {
        Self::new(
            edits
                .iter()
                .map(|edit| {
                    (
                        edit.old.clone(),
                        after.slice_to_string(edit.new.clone()).into(),
                    )
                })
                .collect(),
        )
    }

    pub fn edits(&self) -> &[(Range<usize>, Arc<str>)] {
        &self.edits
    }

    pub fn is_empty(&self) -> bool {
        self.edits.is_empty()
    }

    /// The bytes the edits insert.
    pub fn inserted_len(&self) -> usize {
        self.edits.iter().map(|(_, text)| text.len()).sum()
    }

    /// The bytes the edits replace.
    pub(crate) fn deleted_len(&self) -> usize {
        self.edits.iter().map(|(range, _)| range.len()).sum()
    }

    /// Whether every range lies within a text `len` bytes long.
    pub(crate) fn within(&self, len: usize) -> bool {
        self.edits.iter().all(|(range, _)| range.end <= len)
    }

    /// The length of a text `base_len` bytes long once this applies to it.
    pub fn len_after(&self, base_len: usize) -> usize {
        self.edits.iter().fold(base_len, |len, (range, text)| {
            len - range.len() + text.len()
        })
    }

    /// Whether every range lies within `text` and on its char boundaries, so
    /// this can apply to it.
    pub fn fits(&self, text: &Text) -> bool {
        self.within(text.len())
            && self.edits.iter().all(|(range, _)| {
                text.is_char_boundary(range.start) && text.is_char_boundary(range.end)
            })
    }

    /// `text` with these edits applied. They must [fit](Self::fits) it.
    pub fn apply(&self, text: &Text) -> Text {
        let mut text = text.clone();
        for (range, new_text) in self.edits.iter().rev() {
            text.replace(range.clone(), new_text);
        }
        text
    }

    /// Changesets that apply one after another, each inserting at most
    /// `max_inserted` bytes, which together make this one. Text is cut only
    /// at char boundaries.
    ///
    /// # Panics
    ///
    /// If `max_inserted` is less than 4, the most bytes a char takes, so
    /// some char could fit in no part.
    pub fn split(self, max_inserted: usize) -> Vec<ChangeSet> {
        assert!(
            max_inserted >= MAX_CHAR_LEN,
            "a part has to hold any char: {max_inserted} < {MAX_CHAR_LEN} bytes"
        );
        let mut parts = Vec::new();
        let mut part = Vec::new();
        let mut room = max_inserted;
        // The length the closed parts added, which moves the later edits.
        let mut shift = 0isize;
        // The length the open part adds.
        let mut part_shift = 0isize;
        for (mut range, text) in self.edits {
            let mut rest = &*text;
            loop {
                let at = |offset: usize| offset.strict_add_signed(shift);
                let mut cut = rest.len();
                if cut > room {
                    cut = rest.floor_char_boundary(room);
                    // Not even a char fits: an empty part has room for one.
                    if cut == 0 {
                        parts.push(ChangeSet::new(std::mem::take(&mut part)));
                        shift += std::mem::take(&mut part_shift);
                        room = max_inserted;
                        continue;
                    }
                }
                part.push((at(range.start)..at(range.end), rest[..cut].into()));
                part_shift += cut as isize - range.len() as isize;
                room -= cut;
                rest = &rest[cut..];
                if rest.is_empty() {
                    break;
                }
                // The part is full; the rest goes in at the end of what this
                // edit replaced, after the text that went in so far.
                parts.push(ChangeSet::new(std::mem::take(&mut part)));
                shift += std::mem::take(&mut part_shift);
                room = max_inserted;
                range = range.end..range.end;
            }
        }
        if !part.is_empty() {
            parts.push(ChangeSet::new(part));
        }
        parts
    }

    /// Where `offset` in the text this applies to lands once it has, as
    /// [`fe_buffer::map_offset`] maps it: `bias` picks the side of text
    /// inserted at it, and the end of a replaced range it was inside.
    pub fn map_offset(&self, offset: usize, bias: Bias) -> usize {
        map_offset(&self.buffer_edits(), offset, bias)
    }

    /// The edits as a buffer reports a batch, with each range in the text
    /// after it too.
    fn buffer_edits(&self) -> Vec<Edit> {
        let mut shift = 0isize;
        (self.edits.iter())
            .map(|(old, text)| {
                let start = old.start.strict_add_signed(shift);
                shift += text.len() as isize - old.len() as isize;
                Edit {
                    old: old.clone(),
                    new: start..start + text.len(),
                }
            })
            .collect()
    }

    /// The bytes this holds, as an authority's history counts them.
    pub(crate) fn weight(&self) -> usize {
        self.inserted_len() + self.edits.len() * size_of::<(Range<usize>, Arc<str>)>()
    }
}
