//! [`DiffView`]'s Syntax mode: the hunks are the line diff's, but inside
//! them only the tokens the other side has no match for are highlighted,
//! rows line up by the tokens they share, a row whose tokens all match (a
//! re-indented one, say) is untinted and has no glyph, and a hunk that only
//! changed layout reads `Formatting only`. The syntax diff runs off the main
//! thread after each line diff lands (`fe_structural`'s `syntax_diff`, then
//! `align`); until it lands, or when it can't be done (no language, too
//! large, too complex, too slow), the line diff shows, and in the latter case
//! the header says why.

use std::{
    ops::Range,
    sync::Arc,
    time::{Duration, Instant},
};

use fe_editor::{
    row_changes::{RowChange, RowChangeKind},
    text_diff::Side,
};
use fe_structural::{
    Fallback, Limits, SyntaxDiff,
    diff::{HunkRows, align},
    syntax_diff,
};
use gpui::{AppContext as _, Context, SharedString, Task};
use kiln_l10n::tr;

use super::{DiffView, Words, row_changes, side_ix, tinted_rows};

/// Switches between the line diff and the syntax diff.
pub const TOGGLE_SYNTAX: &str = "diff.toggle_syntax";

/// How long a syntax diff may run before the line diff stays.
const DEADLINE: Duration = Duration::from_secs(2);

/// The header's message for a syntax diff not done: `Syntax diff
/// unavailable: no language`, in the active locale.
pub fn syntax_unavailable(fallback: Fallback) -> SharedString {
    let reason = match fallback {
        Fallback::NoLanguage => "no-language",
        Fallback::TooLarge => "too-large",
        Fallback::ParseFailed => "parse-failed",
        Fallback::TooManyErrors => "too-many-errors",
        Fallback::GraphLimit => "too-complex",
        Fallback::OutOfTime => "timed-out",
    };
    tr!("gpui-diff-syntax-unavailable", reason = reason)
}

/// The en-US message for a file with no language, which the tests compare
/// with.
#[cfg(test)]
pub(crate) const NO_LANGUAGE: &str = "Syntax diff unavailable: no language for this file";

/// The view's Syntax mode: whether it's on, the syntax diff running, and
/// what the one shown says.
#[derive(Default)]
pub(super) struct SyntaxMode {
    /// Whether the hunks show the syntax diff.
    pub(super) on: bool,
    /// A syntax diff running off the main thread, of the line diff shown.
    pub(super) job: Option<Task<()>>,
    /// The right side's language the job or the diff shown was asked of:
    /// `None` before one was asked for.
    language: Option<Option<&'static str>>,
    /// Whether the fillers, tints and words show a syntax diff, not the
    /// line diff's.
    shown: bool,
    /// Each hunk's [`HunkRows::layout_only`] while one is shown.
    layout_only: Vec<bool>,
    /// Why the last syntax diff wasn't done: the header says so.
    fallback: Option<Fallback>,
    /// How many syntax diffs have landed, shown or not done.
    #[cfg(test)]
    pub(super) landed: usize,
}

/// A syntax diff turned into what the view shows: each hunk's rows, and each
/// side's novel tokens as its changed words.
pub(super) struct SyntaxRows {
    hunks: Vec<HunkRows>,
    words: [Words; 2],
}

impl SyntaxRows {
    /// The syntax diff of `texts` in the language called `language`, aligned
    /// in `hunks`, the line diff's: in the background, given up past
    /// [`DEADLINE`].
    fn new(
        language: &str,
        texts: &[Arc<str>; 2],
        hunks: &[(Range<u32>, Range<u32>)],
    ) -> Result<Self, Fallback> {
        let start = Instant::now();
        let language = fe_syntax::language_by_name(language).ok_or(Fallback::NoLanguage)?;
        let diff = syntax_diff(language, &texts[0], &texts[1], &Limits::default(), || {
            start.elapsed() > DEADLINE
        })?;
        let hunks = align(&texts[0], &texts[1], hunks, &diff);
        let words = [0, 1].map(|ix| novel_words(&texts[ix], &diff, &hunks, ix));
        Ok(Self { hunks, words })
    }
}

/// Side `ix`'s novel tokens on rows of `hunks` that hold one, as changed
/// words: each cut to the rows it's on, none whole.
fn novel_words(text: &str, diff: &SyntaxDiff, hunks: &[HunkRows], ix: usize) -> Words {
    let novel_rows: Vec<u32> = (hunks.iter())
        .flat_map(|hunk| hunk.novel_rows[ix].iter().copied())
        .collect();
    // Each row's start and end, its `\n` left out: a buffer's text, whose
    // rows only `\n` ends.
    let mut start = 0;
    let bounds: Vec<Range<usize>> = (text.split('\n'))
        .map(|row| {
            let bounds = start..start + row.len();
            start = bounds.end + 1;
            bounds
        })
        .collect();
    let mut words = Words::default();
    for range in &diff.novel[ix] {
        let first = bounds.partition_point(|row| row.end < range.start);
        for (row, bounds) in bounds.iter().enumerate().skip(first) {
            if bounds.start >= range.end {
                break;
            }
            let span = range.start.max(bounds.start)..range.end.min(bounds.end);
            if span.is_empty() || novel_rows.binary_search(&(row as u32)).is_err() {
                continue;
            }
            let span = span.start - bounds.start..span.end - bounds.start;
            words.spans.push((row as u32, span));
        }
    }
    words
}

/// Sorted `rows` as ranges, neighbours joined.
fn runs(rows: impl IntoIterator<Item = u32>) -> Vec<Range<u32>> {
    let mut out: Vec<Range<u32>> = Vec::new();
    for row in rows {
        match out.last_mut() {
            Some(last) if last.end == row => last.end += 1,
            _ => out.push(row..row + 1),
        }
    }
    out
}

impl DiffView {
    /// Whether the hunks show the syntax diff.
    pub fn is_syntax(&self) -> bool {
        self.syntax.on
    }

    /// `diff.toggle_syntax`: switches between the line diff and the syntax
    /// diff.
    pub fn toggle_syntax(&mut self, cx: &mut Context<Self>) {
        self.set_syntax(!self.syntax.on, cx);
    }

    /// Shows the syntax diff in the hunks, starting it at once with a line
    /// diff shown, or the line diff again.
    pub fn set_syntax(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.syntax.on == on {
            return;
        }
        self.syntax.on = on;
        match on {
            true if self.diffing.is_none() => self.start_syntax(cx),
            // The line diff's landing starts it.
            true => {}
            false => {
                let shown = self.syntax.shown;
                self.syntax = SyntaxMode::default();
                if shown {
                    self.show_line_rows(cx);
                }
            }
        }
        cx.notify();
    }

    /// Why the syntax diff isn't shown, in Syntax mode: in the header.
    pub(super) fn syntax_status(&self) -> Option<SharedString> {
        (self.syntax.fallback.filter(|_| self.syntax.on)).map(syntax_unavailable)
    }

    /// Whether hunk `n` changed only layout, as the syntax diff shown says.
    pub(super) fn layout_only(&self, n: usize) -> bool {
        self.syntax.layout_only.get(n).copied().unwrap_or(false)
    }

    /// Drops the syntax diff running: the line diff it was of is going.
    pub(super) fn drop_syntax_job(&mut self) {
        self.syntax.job = None;
    }

    /// The line diff just landed: what was shown of the last syntax diff is
    /// gone with it ([`DiffView::land`] painted the line diff's), and in
    /// Syntax mode a new one starts.
    pub(super) fn syntax_after_land(&mut self, cx: &mut Context<Self>) {
        self.syntax.shown = false;
        self.syntax.layout_only.clear();
        if self.syntax.on {
            self.start_syntax(cx);
        }
    }

    /// In Syntax mode, with a line diff shown, starts the syntax diff again
    /// if the right side's language has changed since it was asked for.
    pub(super) fn sync_syntax_language(&mut self, cx: &mut Context<Self>) {
        if !self.syntax.on || self.diffing.is_some() {
            return;
        }
        let language = self.views[1].read(cx).chosen_language;
        if self.syntax.language != Some(language) {
            self.start_syntax(cx);
        }
    }

    /// Starts the syntax diff of the texts the line diff shown is of, in the
    /// right side's language, dropping one running. Latest wins.
    fn start_syntax(&mut self, cx: &mut Context<Self>) {
        let language = self.views[1].read(cx).chosen_language;
        self.syntax.language = Some(language);
        self.syntax.job = None;
        if self.diff.hunks().is_empty() {
            // Nothing to show either way.
            self.syntax.fallback = None;
            return;
        }
        let Some(language) = language else {
            self.land_syntax(Err(Fallback::NoLanguage), cx);
            return;
        };
        let texts = self.texts.clone();
        let hunks: Vec<_> = (self.diff.hunks().iter())
            .map(|hunk| (hunk.left.clone(), hunk.right.clone()))
            .collect();
        let versions = self.versions;
        let diffing = cx.background_spawn(async move { SyntaxRows::new(language, &texts, &hunks) });
        self.syntax.job = Some(cx.spawn(async move |this, cx| {
            let rows = diffing.await;
            this.update(cx, |this, cx| {
                this.syntax.job = None;
                // Of the line diff shown, still in Syntax mode.
                if this.syntax.on && this.versions == versions && this.diffing.is_none() {
                    this.land_syntax(rows, cx);
                }
            })
            .ok();
        }));
    }

    /// Shows a syntax diff of the line diff shown, or the line diff with
    /// the reason there's none.
    fn land_syntax(&mut self, rows: Result<SyntaxRows, Fallback>, cx: &mut Context<Self>) {
        #[cfg(test)]
        {
            self.syntax.landed += 1;
        }
        match rows {
            Ok(rows) => {
                self.syntax.fallback = None;
                self.show_syntax_rows(rows, cx);
            }
            Err(fallback) => {
                self.syntax.fallback = Some(fallback);
                if self.syntax.shown {
                    self.show_line_rows(cx);
                }
            }
        }
        cx.notify();
    }

    /// Lines the hunks' rows up as `rows` says, tints the rows with a novel
    /// token and highlights those tokens.
    fn show_syntax_rows(&mut self, rows: SyntaxRows, cx: &mut Context<Self>) {
        let SyntaxRows { hunks, words } = rows;
        for (ix, hunk) in hunks.iter().enumerate() {
            self.diff.set_alignment(ix, Some(hunk.rows.clone()));
        }
        self.words = words.map(Arc::new);
        let tinted =
            [0, 1].map(|ix| runs(hunks.iter().flat_map(|hunk| hunk.novel_rows[ix].clone())));
        let changes = [Side::Left, Side::Right].map(|side| syntax_row_changes(self, &hunks, side));
        self.paint_sides(tinted, changes, cx);
        self.syntax.layout_only = hunks.iter().map(|hunk| hunk.layout_only).collect();
        self.syntax.shown = true;
        self.refold(cx);
        self.show_glyph_column(cx);
    }

    /// The line diff's alignment, words, tints and row changes back.
    fn show_line_rows(&mut self, cx: &mut Context<Self>) {
        for ix in 0..self.diff.hunks().len() {
            self.diff.set_alignment(ix, None);
        }
        self.words = self.line_words.clone();
        let tinted = [Side::Left, Side::Right].map(|side| tinted_rows(&self.diff, side));
        let changes = [Side::Left, Side::Right].map(|side| row_changes(&self.diff, side));
        self.paint_sides(tinted, changes, cx);
        self.syntax.layout_only.clear();
        self.syntax.shown = false;
        self.refold(cx);
        self.show_glyph_column(cx);
    }
}

/// `side`'s row changes in Syntax mode: in each hunk its rows with a novel
/// token, added where the other side has no rows in the hunk and modified
/// otherwise, and a deletion at a hunk it has no rows in whose other side
/// has a novel token.
fn syntax_row_changes(view: &DiffView, hunks: &[HunkRows], side: Side) -> Arc<[RowChange]> {
    let (ix, other) = (side_ix(side), 1 - side_ix(side));
    let other_side = [Side::Left, Side::Right][other];
    let mut out = Vec::new();
    for (hunk, rows) in view.diff.hunks().iter().zip(hunks) {
        let (own, theirs) = (hunk.range(side), hunk.range(other_side));
        if own.is_empty() {
            if !rows.novel_rows[other].is_empty() {
                out.push(RowChange {
                    rows: own.clone(),
                    kind: RowChangeKind::Deleted,
                });
            }
            continue;
        }
        let kind = match theirs.is_empty() {
            true => RowChangeKind::Added,
            false => RowChangeKind::Modified,
        };
        let novel = rows.novel_rows[ix].iter().copied();
        out.extend(runs(novel).into_iter().map(|rows| RowChange { rows, kind }));
    }
    out.into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn novel_tokens_are_cut_to_their_rows() {
        let text = "ab\ncd\nef";
        let diff = SyntaxDiff {
            novel: [vec![1..4, 6..8], Vec::new()],
            ..SyntaxDiff::default()
        };
        let hunk = |rows: Vec<u32>| HunkRows {
            novel_rows: [rows, Vec::new()],
            ..HunkRows::default()
        };
        let words = novel_words(text, &diff, &[hunk(vec![0, 1]), hunk(vec![2])], 0);
        assert_eq!(words.spans, [(0, 1..2), (1, 0..1), (2, 0..2)]);
        assert!(words.whole.is_empty());
        // A row with no novel token in a hunk gets none.
        let words = novel_words(text, &diff, &[hunk(vec![1])], 0);
        assert_eq!(words.spans, [(1, 0..1)]);
    }

    #[test]
    fn runs_join_neighbours() {
        assert_eq!(runs([1, 2, 3, 5, 7, 8]), [1..4, 5..6, 7..9]);
        assert_eq!(runs([]), Vec::<Range<u32>>::new());
    }
}
