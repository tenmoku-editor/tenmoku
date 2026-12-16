//! [`DiffView`]'s inline mode (VS Code's inline diff editor): only the
//! right side shows, each hunk's removed left rows a tinted block above the
//! right row that takes their place, their changed words highlighted. Switching modes keeps the right side's
//! caret, selection and top row.

use std::ops::Range;

use fe_editor::{
    decorations::Tint,
    text_diff::{Side, TextDiff},
};
use gpui::{Context, Focusable as _, SharedString, Window, px};

use super::{DiffView, Words, caret_row, row_offset};
use crate::commands::{HostBlock, HostBlockKind};

/// Below this window width a newly opened [`DiffView`] starts inline.
pub(super) const NARROW: f32 = 900.;

/// Inline, the screen row right row `row` shows on, nothing hidden: the
/// row plus the removed rows above it.
#[cfg(test)]
pub(super) fn screen_row(diff: &TextDiff, row: u32) -> u32 {
    row + (diff.removed_above().into_iter())
        .take_while(|&(above, _)| above <= row)
        .map(|(_, removed)| removed.len() as u32)
        .sum::<u32>()
}

/// The right row paired with left row `row`: in a hunk, the same row in it
/// (its last, past the end); outside one, the row at the same distance from
/// the hunks around.
pub(super) fn paired_right_row(diff: &TextDiff, row: u32) -> u32 {
    if let Some(hunk) = diff.hunk_at(Side::Left, row).map(|at| &diff.hunks()[at])
        && hunk.left.contains(&row)
    {
        let last = hunk.right.end.saturating_sub(1).max(hunk.right.start);
        return (hunk.right.start + (row - hunk.left.start)).min(last);
    }
    let shift: i64 = (diff.hunks().iter())
        .filter(|hunk| hunk.left.end <= row)
        .map(|hunk| hunk.right.len() as i64 - hunk.left.len() as i64)
        .sum();
    (i64::from(row) + shift).max(0) as u32
}

/// The right row a left block above left row `above` sits above inline: for
/// one after rows a hunk removed, the hunk's row, so it follows the removed
/// rows there; otherwise the row at the same distance from the hunks.
pub(super) fn left_block_row(diff: &TextDiff, above: u32) -> u32 {
    let in_hunk =
        (diff.hunks().iter()).find(|hunk| hunk.left.start < above && above <= hunk.left.end);
    match in_hunk {
        Some(hunk) => hunk.right.start,
        None => super::other_row(diff, Side::Left, above),
    }
}

/// The first id of the pieces a removed block is split into.
const SPLIT_IDS: u64 = 1 << 31;

/// `removed` ([`removed_blocks`]) with the host's blocks of the left side
/// among its rows: one after left rows inside a hunk splits the hunk's
/// removed rows there, so it sits beside the row it follows; the others
/// follow the removed rows of the hunk they come after, or are placed as
/// the rows they map to ([`left_block_row`]). A removed block is split too
/// where its rows go from `tinted`, the left rows the diff shown tints, to
/// not: a row that isn't, one whose tokens the syntax diff matched all of,
/// is drawn on no band ([`Tint::DiffUnchanged`]), not a removed one, and has
/// no `−`.
pub(super) fn with_left_blocks(
    diff: &TextDiff,
    removed: Vec<HostBlock>,
    left: Vec<HostBlock>,
    tinted: &[Range<u32>],
) -> Vec<HostBlock> {
    let is_tinted = |row: u32| {
        let at = tinted.partition_point(|rows| rows.end <= row);
        tinted.get(at).is_some_and(|rows| rows.contains(&row))
    };
    let ranges: Vec<_> = diff
        .removed_above()
        .into_iter()
        .map(|(_, rows)| rows)
        .collect();
    let mut used = vec![false; left.len()];
    let (mut out, mut splits) = (Vec::new(), 0);
    for (block, range) in removed.into_iter().zip(ranges) {
        let HostBlockKind::Lines { lines, tint, words } = &block.kind else {
            out.push(block);
            continue;
        };
        let tint_at = |at: usize| match is_tinted(range.start + at as u32) {
            true => *tint,
            false => Tint::DiffUnchanged,
        };
        let mut inside: Vec<usize> = (0..left.len())
            .filter(|&n| range.start < left[n].above && left[n].above < range.end)
            .collect();
        inside.sort_by_key(|&n| left[n].above);
        // Where a piece ends: before a host's block, or where the tint changes.
        let mut cuts: Vec<usize> = (inside.iter())
            .map(|&n| (left[n].above - range.start) as usize)
            .chain((1..lines.len()).filter(|&at| tint_at(at) != tint_at(at - 1)))
            .collect();
        cuts.sort_unstable();
        cuts.dedup();
        if cuts.is_empty() {
            let kind = HostBlockKind::Lines {
                lines: lines.clone(),
                tint: tint_at(0),
                words: words.clone(),
            };
            out.push(HostBlock { kind, ..block });
            continue;
        }
        let piece = |from: usize, to: usize, id: u64| HostBlock {
            above: block.above,
            rows: (to - from) as u32,
            kind: HostBlockKind::Lines {
                lines: lines[from..to].to_vec(),
                tint: tint_at(from),
                words: words
                    .get(from.min(words.len())..to.min(words.len()))
                    .unwrap_or_default()
                    .to_vec(),
            },
            id,
        };
        let mut hosts = inside.into_iter().peekable();
        let mut cursor = 0;
        for at in cuts.into_iter().chain([lines.len()]) {
            let id = if cursor == 0 {
                block.id
            } else {
                splits += 1;
                SPLIT_IDS + splits
            };
            out.push(piece(cursor, at, id));
            cursor = at;
            while let Some(n) = hosts.next_if(|&n| (left[n].above - range.start) as usize == at) {
                used[n] = true;
                out.push(HostBlock {
                    above: block.above,
                    ..left[n].clone()
                });
            }
        }
    }
    for (block, used) in left.into_iter().zip(used) {
        if !used {
            out.push(HostBlock {
                above: left_block_row(diff, block.above),
                ..block
            });
        }
    }
    out
}

/// The blocks of removed rows above the right side, from the left text,
/// their changed words (`words`, the left side's) highlighted.
pub(super) fn removed_blocks(diff: &TextDiff, left: &str, words: &Words) -> Vec<HostBlock> {
    let rows = split_rows(left);
    (diff.removed_above().into_iter().enumerate())
        .map(|(id, (above, removed))| {
            let lines: Vec<_> = (removed.clone())
                .map(|row| rows.get(row as usize).copied().unwrap_or(""))
                .collect();
            let words = (removed.clone().zip(&lines))
                .map(|(row, line)| words.of_row(row, line.len()))
                .collect();
            HostBlock {
                above,
                rows: removed.len() as u32,
                kind: HostBlockKind::Lines {
                    lines: (lines.into_iter())
                        .map(|line| SharedString::from(line.to_owned()))
                        .collect(),
                    tint: Tint::DiffRemoved,
                    words,
                },
                id: id as u64,
            }
        })
        .collect()
}

/// `text`'s rows without their endings: `\r\n`, `\r` and `\n` all end one,
/// as the diff and the editor split them.
fn split_rows(text: &str) -> Vec<&str> {
    let bytes = text.as_bytes();
    let (mut rows, mut start, mut i) = (Vec::new(), 0, 0);
    while i < bytes.len() {
        let ending = match bytes[i] {
            b'\r' if bytes.get(i + 1) == Some(&b'\n') => 2,
            b'\r' | b'\n' => 1,
            _ => 0,
        };
        if ending > 0 {
            rows.push(&text[start..i]);
            start = i + ending;
        }
        i += ending.max(1);
    }
    rows.push(&text[start..]);
    rows
}

impl DiffView {
    /// Whether the view shows the right side alone, removed rows inline.
    pub fn is_inline(&self) -> bool {
        self.inline
    }

    /// `diff.toggle_inline`: switches between side by side and inline.
    pub fn toggle_inline(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.set_inline(!self.inline, window, cx);
    }

    /// Shows the view inline or side by side, as the user's choice: it
    /// stays so when the window is narrow. The right side keeps its caret,
    /// selection and top row, and the focus.
    pub fn set_inline(&mut self, inline: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.chosen = true;
        if self.inline == inline {
            return;
        }
        let left_focused = self.views[0].focus_handle(cx).is_focused(window);
        if inline && left_focused {
            let row = self.views[0].read_with(cx, |view, _| caret_row(view.model()));
            let row = paired_right_row(&self.diff, row);
            self.views[1].update(cx, |view, cx| {
                let at = row_offset(view.model().text(), row);
                view.select_and_reveal(at..at, cx);
            });
        }
        // The top row, and how far into it, in the mode left.
        let top = self.views[1].read(cx).scroll_top();
        let whole = top.floor();
        let (row, block) = self.right_screen_rows().row_at_screen(whole as u32);
        let part = if block { 0. } else { top - whole };
        self.inline = inline;
        self.show_blocks(cx);
        let screen = self.right_screen_rows().screen_row(row);
        let top = screen as f32 + part;
        for view in &self.views {
            view.update(cx, |view, cx| view.set_scroll_top(top, cx));
        }
        window.focus(&self.views[1].focus_handle(cx), cx);
        cx.notify();
    }

    /// A newly opened view in a window under [`NARROW`] starts inline,
    /// unless the host or user chose a mode first.
    pub(super) fn start_narrow(&mut self, window: &Window, cx: &mut Context<Self>) {
        if !std::mem::replace(&mut self.sized, true)
            && !self.chosen
            && window.viewport_size().width < px(NARROW)
        {
            self.inline = true;
            self.show_blocks(cx);
        }
    }
}
