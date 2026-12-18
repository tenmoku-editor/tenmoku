//! A commit's change to all its files as one model, for the view that shows
//! it as one scrolling list, as VS Code's multi-file diff editor does: a
//! section a changed file, in the commit's file order ([`Repo::commit_files`],
//! against its first parent), each with its change's kind, its path (and a
//! rename's old one), its lines added and removed ([`Repo::commit_stats`]),
//! its two texts (the left empty for an added file, the right for a deleted
//! one), their row diff ([`TextDiff`]) and whether it's collapsed. The Graph
//! hands a commit to it ([`Workbench::open_commit_diff`]), and its view
//! ([`commit_diff_view`]) shows it.
//!
//! The model lays its sections out as rows ([`Row`]): each section's header,
//! then, unless it's collapsed, its diff in one column as `git diff` shows
//! it: each hunk's removed rows then its added rows, [`CONTEXT_ROWS`]
//! unchanged rows kept around each as the diff view keeps them, and the rest
//! of each unchanged run folded into one row saying how many it hides
//! ([`Line::Hidden`]). A text's empty last row, after its last line break,
//! isn't one.
//!
//! The files and counts are read on the background executor when the model
//! is made; until they land it has no rows and says `Loading…`, or the error
//! ([`CommitDiff::message`]). The texts are read and diffed a section at a
//! time on the background executor too, at most [`READS`] at once, and only
//! for sections within [`NEAR`] rows of the rows the view shows
//! ([`CommitDiff::set_viewport`]), nearest first, so a commit of hundreds of
//! files lays out without reading them all. Until its texts land a section
//! shows one `Loading…` row under its header; a failed read shows one muted
//! error row. A binary file (one git counts no lines of, or whose blob reads
//! as binary) or one over the diff view's limit ([`MAX_DIFF_BYTES`]) is its
//! header alone, saying it's not shown.
//!
//! Collapsing a section keeps its header and drops its rows; a collapsed
//! section's texts aren't read until it's expanded. Which sections are
//! collapsed is kept by path, through [`CommitDiff::reload`] and showing the
//! same commit again ([`CommitDiff::show`]).
//!
//! Its source may instead be two folders ([`CommitDiff::folders`]): then the
//! sections are their differing files, as [`compare_folders`] lists them on
//! the background executor (over [`MAX_FILES`] in a folder, an error and no
//! sections), each path relative to both, and their texts are read from
//! disk, each section's lines added and removed counted from its diff once
//! read. The listing also counts the identical files ([`CommitDiff::summary`]).
//!
//! Or it may be a range ([`CommitDiff::range`]): a pull request's, the
//! merge base of its base and head against its head, as GitHub shows its
//! files changed. Its sections are [`Repo::range_files`]' with
//! [`Repo::range_stats`]' counts, the left text read at the base and the
//! right at the head. Until its owner ([`OpenPullRequest`]) has fetched
//! the two ([`CommitDiff::set_range`]) it has no sections and says what
//! it's waiting for, or why it failed ([`CommitDiff::set_waiting`],
//! [`CommitDiff::set_failed`]).
//!
//! A range's review threads ([`CommitDiff::set_threads`], a pull
//! request's) lay out among its rows: each under the row of its `line` on
//! its side ([`Row::ThreadHeader`] then a row a wrapped line of each
//! comment's text, [`Row::ThreadLine`], a further comment's after its
//! author's [`Row::ThreadAuthor`]), a thread on several lines under its
//! last. A thread on a row folded away unfolds the rows around it: a
//! comment is never hidden. A resolved thread is its header alone until
//! it's expanded ([`CommitDiff::toggle_thread`]). The threads with no row
//! to sit under (outdated ones, those on the whole file, and any whose
//! row the diff doesn't have) are one [`Row::Outdated`] under the
//! section's header, which expands to them ([`CommitDiff::toggle_outdated`]).
//! Comments wrap at the columns the view gives
//! ([`CommitDiff::set_wrap_columns`]). Which threads and sections are
//! expanded is kept by thread id and path, through [`CommitDiff::reload`],
//! [`CommitDiff::show`] and the threads read again.
//!
//! [`OpenPullRequest`]: super::commit_diff_view::pull_request::OpenPullRequest
//! [`compare_folders`]: crate::folder_compare::compare_folders
//! [`MAX_FILES`]: crate::folder_compare::MAX_FILES
//!
//! [`Workbench::open_commit_diff`]: crate::Workbench::open_commit_diff
//! [`commit_diff_view`]: super::commit_diff_view

use std::{
    collections::{HashMap, HashSet},
    io::Read as _,
    ops::Range,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use fe_buffer::Text;
use fe_syntax::Outline;

use fe_editor::text_diff::{HunkKind, MAX_DIFF_BYTES, Side, TextDiff};
use fe_forge::{ReviewThread, Side as ThreadSide, Subject};
use fe_git::{ChangeKind, CommitFile, CommitStats, LogCommit, Repo};
use fe_gpui::diff_view::{CONTEXT_ROWS, crumb};
use gpui::{AppContext as _, Context, SharedString};
use kiln_l10n::tr;
use unicode_width::{UnicodeWidthChar as _, UnicodeWidthStr as _};

use crate::{
    folder_compare::{self, CompareError, Comparison},
    git::GitTrust,
    workbench::git_commands::{commit_rows, git_untrusted},
};

/// The sections' texts read at once.
pub(crate) const READS: usize = 4;

/// How many rows beyond the viewport's either end a section's texts are
/// read for.
pub(crate) const NEAR: usize = 40;

/// What a section, or the whole commit, shows until it's read: `Loading…`.
pub(crate) fn loading() -> SharedString {
    tr!("workbench-diff-loading")
}

/// [`loading`] in en-US, which the tests compare with.
#[cfg(test)]
pub(crate) const LOADING: &str = "Loading…";

/// Why a section shows no diff, after its header.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NotShown {
    /// Git counts no lines of it, or a side's blob reads as binary.
    Binary,
    /// A side is over [`MAX_DIFF_BYTES`].
    TooLarge,
}

impl NotShown {
    /// In the active locale.
    pub(crate) fn text(self) -> SharedString {
        match self {
            NotShown::Binary => tr!("workbench-diff-binary-not-shown"),
            NotShown::TooLarge => tr!("workbench-diff-large-not-shown"),
        }
    }
}

/// One text of a section, split into rows as [`TextDiff`] splits it, less
/// the empty row after a last line break.
#[derive(Clone, Debug, Default)]
pub(crate) struct SideText {
    text: String,
    /// Each row's bytes, its line break left out.
    rows: Vec<Range<usize>>,
}

impl SideText {
    fn new(text: String) -> Self {
        let bytes = text.as_bytes();
        let (mut rows, mut start, mut ix) = (Vec::new(), 0, 0);
        while ix < bytes.len() {
            let width = match (bytes[ix], bytes.get(ix + 1)) {
                (b'\r', Some(b'\n')) => 2,
                (b'\r' | b'\n', _) => 1,
                _ => 0,
            };
            if width == 0 {
                ix += 1;
                continue;
            }
            rows.push(start..ix);
            ix += width;
            start = ix;
        }
        if start < bytes.len() {
            rows.push(start..bytes.len());
        }
        Self { text, rows }
    }

    pub(crate) fn text(&self) -> &str {
        &self.text
    }

    /// Its rows joined by `\n`, then a row both sides end with so [`TextDiff`]
    /// has no synthetic row (after a last line break, or in an empty text)
    /// to match a real blank one; its hunks keep to this side's rows.
    fn joined(&self) -> String {
        let rows = (0..self.row_count()).map(|row| self.row(row));
        rows.chain(["\0end"]).collect::<Vec<_>>().join("\n")
    }

    /// How many rows it shows.
    pub(crate) fn row_count(&self) -> u32 {
        self.rows.len() as u32
    }

    /// Row `row`'s text, without its line break.
    pub(crate) fn row(&self, row: u32) -> &str {
        (self.rows.get(row as usize)).map_or("", |bytes| &self.text[bytes.clone()])
    }
}

/// A row of a section's diff, in rows of each side.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Line {
    /// A row both sides have.
    Same { left: u32, right: u32 },
    /// A left row the commit removed.
    Removed(u32),
    /// A right row the commit added.
    Added(u32),
    /// Unchanged rows folded away, as many on each side.
    Hidden { left: Range<u32>, right: Range<u32> },
}

/// A section's texts and the rows of their diff.
#[derive(Clone, Debug)]
pub(crate) struct Diffed {
    pub(crate) left: SideText,
    pub(crate) right: SideText,
    pub(crate) lines: Vec<Line>,
    /// Each side's changed words within the paired rows of its modified
    /// hunks, by row ([`InlineDiff::changed_spans`]), the view tinting
    /// them darker than the row; a pair over the caps has none.
    ///
    /// [`InlineDiff::changed_spans`]: fe_editor::inline_diff::InlineDiff::changed_spans
    pub(crate) words: [HashMap<u32, Vec<Range<usize>>>; 2],
    /// The symbols around each hunk shown, in order, outermost first
    /// (`impl Foo › bar`), as [`hunk_symbols`] finds them: `None` for one
    /// in no symbol, or with no outline.
    pub(crate) symbols: Vec<Option<String>>,
}

impl Diffed {
    /// The diff of `left` and `right`, the texts of the file at `path`
    /// before and after.
    pub(crate) fn new(left: String, right: String, path: &Path) -> Self {
        let rows = [left.as_str(), right.as_str()].map(|text| SideText::new(text.to_owned()));
        // Diff the physical rows alone: TextDiff's synthetic row after a last
        // line break (or in an empty text) could match a real blank row and
        // lose its change.
        let [joined_left, joined_right] = rows.each_ref().map(SideText::joined);
        let diff = TextDiff::new(&joined_left, &joined_right);
        let words = words(&diff, &joined_left, &joined_right);
        let lines = lines(&diff, rows.each_ref().map(SideText::row_count));
        let symbols = hunk_symbols(
            &diff,
            [&left, &right],
            rows.each_ref().map(SideText::row_count),
            path,
        );
        let [left, right] = rows;
        Self {
            left,
            right,
            lines,
            words,
            symbols,
        }
    }

    /// Its lines added and removed.
    fn counts(&self) -> (u32, u32) {
        let count = |changed: fn(&Line) -> bool| self.lines.iter().filter(|l| changed(l)).count();
        (
            count(|line| matches!(line, Line::Added(_))) as u32,
            count(|line| matches!(line, Line::Removed(_))) as u32,
        )
    }

    /// Line `line`'s text: a row's, or how many rows it hides.
    pub(crate) fn line_text(&self, line: &Line) -> String {
        match line {
            Line::Same { left, .. } | Line::Removed(left) => self.left.row(*left).to_owned(),
            Line::Added(right) => self.right.row(*right).to_owned(),
            Line::Hidden { left, .. } => {
                tr!("workbench-diff-hidden-lines", count = left.len()).to_string()
            }
        }
    }
}

/// Each side's changed words in `diff` of `left` and `right`: see
/// [`Diffed::words`].
fn words(diff: &TextDiff, left: &str, right: &str) -> [HashMap<u32, Vec<Range<usize>>>; 2] {
    let inline = diff.inline(left, right);
    let mut words: [HashMap<u32, Vec<Range<usize>>>; 2] = Default::default();
    for hunk in diff.hunks() {
        if hunk.kind() != HunkKind::Modified {
            continue;
        }
        let paired = hunk.left.len().min(hunk.right.len()) as u32;
        for (ix, side) in [(0, Side::Left), (1, Side::Right)] {
            let start = hunk.range(side).start;
            for row in start..start + paired {
                let spans = inline.changed_spans(side, row);
                if !spans.is_empty() {
                    words[ix].insert(row, spans.to_vec());
                }
            }
        }
    }
    words
}

/// How long a side's text is parsed for its outline, on the background
/// executor, before its hunks go unnamed.
const PARSE_BUDGET: Duration = Duration::from_millis(500);

/// The symbols around each hunk of `diff` of `texts` (left, right) that
/// [`lines`] shows, in order: those around its first row on a side it has
/// rows on, the right's, else for a modified hunk the left's, in that
/// side's outline as the file at
/// `path`'s language has it ([`crumb`]). Each side is
/// parsed only if a hunk asks for it.
fn hunk_symbols(
    diff: &TextDiff,
    texts: [&str; 2],
    rows: [u32; 2],
    path: &Path,
) -> Vec<Option<String>> {
    let mut outlines: [Option<Option<(Text, Outline)>>; 2] = [None, None];
    let mut symbols = Vec::new();
    for hunk in diff.hunks() {
        // As `lines` shows them: none for a hunk with no rows to show.
        let shown = hunk.left.start.min(rows[0])..hunk.left.end.min(rows[0]);
        let added = hunk.right.start.min(rows[1])..hunk.right.end.min(rows[1]);
        if shown.is_empty() && added.is_empty() {
            continue;
        }
        // Only a side with rows in the hunk: rows added or removed just
        // above a symbol aren't in it.
        let sides = [(1, &hunk.right), (0, &hunk.left)];
        let order = (sides.into_iter()).filter(|(_, rows)| !rows.is_empty());
        let mut symbol = None;
        for (ix, _) in order {
            let found = outlines[ix].get_or_insert_with(|| outline_of(texts[ix], path));
            let row = hunk.range([Side::Left, Side::Right][ix]).start;
            symbol = (found.as_ref()).and_then(|(text, outline)| crumb(outline, text, row));
            if symbol.is_some() {
                break;
            }
        }
        symbols.push(symbol);
    }
    symbols
}

/// `text`'s outline as the file at `path`'s language has it, parsed within
/// [`PARSE_BUDGET`], and the text it's of: `None` for a language with no
/// outline, or none known.
fn outline_of(text: &str, path: &Path) -> Option<(Text, Outline)> {
    let start = &text[..text.floor_char_boundary(DETECT_BYTES)];
    let language = fe_syntax::detect_language_name(Some(path), start)?;
    let language = fe_syntax::language_by_name(language)?;
    if !fe_syntax::outline_supported(language.name()) {
        return None;
    }
    let buffer = fe_buffer::Buffer::new(text);
    let snapshot = buffer.snapshot();
    let mut syntax = fe_syntax::Syntax::new(language, &snapshot);
    if !syntax.parse_within(PARSE_BUDGET) {
        return None;
    }
    let outline = fe_syntax::outline(&syntax).ok()?;
    Some((snapshot.text().clone(), outline))
}

/// How much of a text its language is detected from, as an editor detects
/// it.
const DETECT_BYTES: usize = 512;

/// The rows of the diff `diff` of texts of `rows` rows (left, right): see
/// the module docs.
fn lines(diff: &TextDiff, rows: [u32; 2]) -> Vec<Line> {
    let mut lines = Vec::new();
    let (mut left, mut right) = (0, 0);
    let hunks = diff.hunks();
    for (ix, hunk) in hunks.iter().enumerate() {
        let len = hunk.left.start.min(rows[0]).saturating_sub(left);
        unchanged(&mut lines, (left, right), len, [ix > 0, true]);
        let removed = hunk.left.start..hunk.left.end.min(rows[0]);
        lines.extend(removed.map(Line::Removed));
        let added = hunk.right.start..hunk.right.end.min(rows[1]);
        lines.extend(added.map(Line::Added));
        (left, right) = (hunk.left.end, hunk.right.end);
    }
    let tail = rows[0]
        .saturating_sub(left)
        .min(rows[1].saturating_sub(right));
    unchanged(&mut lines, (left, right), tail, [!hunks.is_empty(), false]);
    lines
}

/// Adds the rows of the `len` unchanged rows from `(left, right)`, a hunk
/// above and below them as `hunks` says: those next to a hunk, the rest
/// folded.
fn unchanged(lines: &mut Vec<Line>, (left, right): (u32, u32), len: u32, hunks: [bool; 2]) {
    let [head, foot] = hunks.map(|hunk| if hunk { CONTEXT_ROWS } else { 0 });
    let right_of = |row: u32| row - left + right;
    let same = |rows: Range<u32>| {
        rows.map(move |row| Line::Same {
            left: row,
            right: right_of(row),
        })
    };
    if len <= head + foot {
        return lines.extend(same(left..left + len));
    }
    lines.extend(same(left..left + head));
    let hidden = left + head..left + len - foot;
    lines.push(Line::Hidden {
        right: right_of(hidden.start)..right_of(hidden.end),
        left: hidden,
    });
    lines.extend(same(left + len - foot..left + len));
}

/// `lines` with the rows of each `(side, row)` of `keep` that a fold hides
/// shown, [`CONTEXT_ROWS`] around each with it, the rest of the fold still
/// folded: `None` if no fold hides one.
fn unfolded(lines: &[Line], keep: &[(ThreadSide, u32)]) -> Option<Vec<Line>> {
    let context = CONTEXT_ROWS as usize;
    let mut out = Vec::with_capacity(lines.len());
    let mut changed = false;
    for line in lines {
        let Line::Hidden { left, right } = line else {
            out.push(line.clone());
            continue;
        };
        let len = left.len();
        let mut shown = vec![false; len];
        for &(side, row) in keep {
            let rows = match side {
                ThreadSide::Left => left,
                ThreadSide::Right => right,
            };
            if rows.contains(&row) {
                let at = (row - rows.start) as usize;
                shown[at.saturating_sub(context)..(at + context + 1).min(len)].fill(true);
            }
        }
        if !shown.contains(&true) {
            out.push(line.clone());
            continue;
        }
        changed = true;
        let mut at = 0;
        while at < len {
            let run = shown[at];
            let end = (at..len).find(|&ix| shown[ix] != run).unwrap_or(len);
            let (l, r, n) = (
                left.start + at as u32,
                right.start + at as u32,
                (end - at) as u32,
            );
            match run {
                true => out.extend((0..n).map(|ix| Line::Same {
                    left: l + ix,
                    right: r + ix,
                })),
                false => out.push(Line::Hidden {
                    left: l..l + n,
                    right: r..r + n,
                }),
            }
            at = end;
        }
    }
    changed.then_some(out)
}

/// How many columns a tab in a comment takes.
const COMMENT_TAB: usize = 4;

/// `text` wrapped at `columns`: a row a line of it, each wrapped at a run
/// of spaces (which the break drops), a word wider than `columns` broken
/// where it reaches them. Spaces elsewhere stay as written, so indented
/// code keeps its shape; a tab is [`COMMENT_TAB`] spaces. Its blank lines
/// at either end aren't rows, nor are spaces at a line's end.
pub(crate) fn wrap(text: &str, columns: usize) -> Vec<String> {
    let columns = columns.max(1);
    let lines: Vec<&str> = text.lines().collect();
    let blank = |line: &&str| line.trim().is_empty();
    let (Some(first), Some(last)) = (
        lines.iter().position(|line| !blank(line)),
        lines.iter().rposition(|line| !blank(line)),
    ) else {
        return Vec::new();
    };
    let mut rows = Vec::new();
    for line in &lines[first..=last] {
        let line = line.trim_end().replace('\t', &" ".repeat(COMMENT_TAB));
        wrap_line(&line, columns, &mut rows);
    }
    rows
}

/// `line`, tabs as spaces, wrapped at `columns` into `rows`: see [`wrap`].
fn wrap_line(line: &str, columns: usize, rows: &mut Vec<String>) {
    let (mut row, mut width, mut words) = (String::new(), 0, false);
    let mut rest = line;
    while !rest.is_empty() {
        // The next run of spaces, then the word after it.
        let after = rest.trim_start_matches(' ');
        let gap = &rest[..rest.len() - after.len()];
        let (word, next) = after.split_at(after.find(' ').unwrap_or(after.len()));
        rest = next;
        let wide = word.width();
        if words && width + gap.len() + wide > columns {
            rows.push(std::mem::take(&mut row));
            width = 0;
        } else {
            row.push_str(gap);
            width += gap.len();
        }
        words = true;
        if width + wide <= columns {
            row.push_str(word);
            width += wide;
            continue;
        }
        for ch in word.chars() {
            let ch_width = ch.width().unwrap_or(0);
            if width > 0 && width + ch_width > columns {
                rows.push(std::mem::take(&mut row));
                width = 0;
            }
            row.push(ch);
            width += ch_width;
        }
    }
    rows.push(row);
}

/// Threads under rows, by the row's side and index.
type ThreadsByRow = HashMap<(ThreadSide, u32), Vec<usize>>;

/// The columns comments wrap at until the view says.
const WRAP_COLUMNS: usize = 80;

/// What a section's texts are.
#[derive(Debug)]
pub(crate) enum Texts {
    /// Not asked for yet.
    Unread,
    /// Being read by the request numbered so.
    Loading(u64),
    Failed(String),
    NotShown(NotShown),
    Read(Arc<Diffed>),
}

/// One changed file's section.
#[derive(Debug)]
pub(crate) struct Section {
    /// Absolute: the file's path in the commit (for a deletion, the path it
    /// had). Two folders': relative to both.
    pub(crate) path: PathBuf,
    /// Absolute: its path in the first parent, when the commit renamed it.
    pub(crate) from: Option<PathBuf>,
    pub(crate) kind: ChangeKind,
    /// Lines added and removed, once read; `None` for a binary file.
    pub(crate) counts: Option<(u32, u32)>,
    pub(crate) texts: Texts,
}

/// A row of the layout.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Row {
    /// Section `0`'s header.
    Header(usize),
    /// Section `0`'s texts aren't read yet.
    Loading(usize),
    /// Section `0`'s texts couldn't be read: its muted error row.
    Failed(usize),
    /// Line `1` of section `0`'s [`Diffed::lines`].
    Line(usize, usize),
    /// Section `0`'s threads with no row to sit under: how many comments,
    /// a click expanding them.
    Outdated(usize),
    /// The header of thread `1` ([`CommitDiff::threads`]) of section `0`.
    ThreadHeader(usize, usize),
    /// The author's line of comment `2` of thread `1` of section `0`, a
    /// comment after the first.
    ThreadAuthor(usize, usize, usize),
    /// Wrapped line `3` of comment `2` of thread `1` of section `0`.
    ThreadLine(usize, usize, usize, usize),
}

impl Row {
    /// The section it's in.
    pub(crate) fn section(self) -> usize {
        match self {
            Row::Header(ix)
            | Row::Loading(ix)
            | Row::Failed(ix)
            | Row::Line(ix, _)
            | Row::Outdated(ix)
            | Row::ThreadHeader(ix, _)
            | Row::ThreadAuthor(ix, ..)
            | Row::ThreadLine(ix, ..) => ix,
        }
    }

    /// The thread it's a row of, if it's one's.
    pub(crate) fn thread(self) -> Option<usize> {
        match self {
            Row::ThreadHeader(_, thread)
            | Row::ThreadAuthor(_, thread, _)
            | Row::ThreadLine(_, thread, ..) => Some(thread),
            _ => None,
        }
    }
}

/// A thread header's parts, as [`CommitDiff::thread_header`] gives them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ThreadHeader {
    /// A resolved thread, collapsed: `Resolved · author: first line…`.
    Collapsed(String),
    /// Its first comment's author, then the rest, muted: how long ago,
    /// `Resolved` if it is, how many replies, an outdated one's `was line
    /// 41`.
    Open {
        author: String,
        ago: String,
        resolved: bool,
        rest: Vec<String>,
    },
}

/// Where the commit's files are.
#[derive(Debug, PartialEq, Eq)]
enum Listing {
    /// A range's commits aren't known yet: what it's waiting for.
    Waiting(String),
    /// Being read by the request numbered so.
    Loading(u64),
    Failed(String),
    Read,
}

/// What a section's read found.
enum Read {
    Texts(Box<Diffed>),
    NotShown(NotShown),
}

/// What a diff's files and texts are read from.
enum Source {
    /// A commit, read from `repo` while `trust` holds: the root's trust as
    /// the diff opened. Once it's revoked, or with none, nothing more is
    /// read, git being the folder's own program.
    Commit {
        repo: Arc<Repo>,
        commit: LogCommit,
        trust: Option<GitTrust>,
    },
    /// A range, read from `repo` while `trust` holds as a commit is:
    /// its two commits, left (the base) then right (the head), once known,
    /// and its title.
    Range {
        range: Option<(Arc<Repo>, [String; 2])>,
        title: String,
        trust: Option<GitTrust>,
    },
    /// Two folders, left then right, as asked for, read from disk.
    Folders {
        folders: [PathBuf; 2],
        /// As the last listing resolved them, the texts read under them.
        roots: Option<Arc<[PathBuf; 2]>>,
        /// The identical files the last listing found.
        identical: usize,
        /// Set to stop the listing under way.
        cancel: Arc<AtomicBool>,
    },
}

/// The two commits a git source's files and texts are read between.
#[derive(Clone)]
enum Revs {
    /// A commit, against its first parent, if it has one.
    Commit { id: String, parent: Option<String> },
    /// Two commits as they are, left then right.
    Range { left: String, right: String },
}

impl Revs {
    /// Their files, and their counts if they can be read. Blocks on git.
    fn files(&self, repo: &Repo) -> (Result<Vec<CommitFile>, String>, Option<CommitStats>) {
        let (files, stats) = match self {
            Revs::Commit { id, .. } => (repo.commit_files(id), repo.commit_stats(id)),
            Revs::Range { left, right } => {
                (repo.range_files(left, right), repo.range_stats(left, right))
            }
        };
        (files.map_err(|error| error.to_string()), stats.ok())
    }

    /// The left commit, if any, then the right.
    fn sides(&self) -> (Option<&str>, &str) {
        match self {
            Revs::Commit { id, parent } => (parent.as_deref(), id),
            Revs::Range { left, right } => (Some(left), right),
        }
    }
}

/// Two folders' differing files by kind, and their identical files.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Summary {
    pub(crate) modified: usize,
    pub(crate) added: usize,
    pub(crate) deleted: usize,
    pub(crate) identical: usize,
}

/// A commit's multi-file diff, or two folders': see the module docs.
pub(crate) struct CommitDiff {
    source: Source,
    listing: Listing,
    sections: Vec<Section>,
    /// The collapsed sections' paths.
    collapsed: HashSet<PathBuf>,
    rows: Vec<Row>,
    /// Each section's rows in `rows`.
    spans: Vec<Range<usize>>,
    /// The rows the view shows.
    viewport: Range<usize>,
    /// The sections' reads under way, those of earlier loads still running
    /// included.
    reading: usize,
    /// The last read's number: only the one a `Loading` names lands.
    requests: u64,
    /// A range's review threads, in the forge's order.
    threads: Vec<ReviewThread>,
    /// Each thread's comments' texts, wrapped, by thread then comment.
    wrapped: Vec<Vec<Vec<String>>>,
    /// The columns comments wrap at.
    wrap_columns: usize,
    /// The side each thread laid out under a row is on, by thread; the
    /// threads listed under their section's header have none.
    sides: HashMap<usize, ThreadSide>,
    /// The resolved threads expanded, by id.
    expanded: HashSet<String>,
    /// The sections whose threads with no row are expanded, by path.
    outdated_open: HashSet<PathBuf>,
    /// Counts each change of the threads, for the view to keep its top
    /// row where it was as their rows come and go.
    threads_changed: u64,
    /// The sections whose reads were started, in order.
    #[cfg(test)]
    started: Vec<usize>,
}

impl CommitDiff {
    /// The diff of `commit`, read from `repo`, under test.
    #[cfg(test)]
    pub(crate) fn new(repo: Arc<Repo>, commit: LogCommit, cx: &mut Context<Self>) -> Self {
        Self::trusted(repo, commit, Some(GitTrust::new()), cx)
    }

    /// The diff of `commit`, read from `repo` while `trust` holds.
    pub(crate) fn trusted(
        repo: Arc<Repo>,
        commit: LogCommit,
        trust: Option<GitTrust>,
        cx: &mut Context<Self>,
    ) -> Self {
        let source = Source::Commit {
            repo,
            commit,
            trust,
        };
        Self::of(source, cx)
    }

    /// A range's diff, titled `title`, read while `trust` holds: no
    /// sections, saying `waiting`, until its commits are set
    /// ([`CommitDiff::set_range`]).
    pub(crate) fn range(
        title: String,
        waiting: String,
        trust: Option<GitTrust>,
        cx: &mut Context<Self>,
    ) -> Self {
        let source = Source::Range {
            range: None,
            title,
            trust,
        };
        let mut diff = Self::of(source, cx);
        diff.listing = Listing::Waiting(waiting);
        diff
    }

    /// A range's: reads the files between `left` and `right` in `repo`,
    /// the sections collapsed staying so. Not for another source.
    pub(crate) fn set_range(
        &mut self,
        repo: Arc<Repo>,
        [left, right]: [String; 2],
        cx: &mut Context<Self>,
    ) {
        let Source::Range { range, .. } = &mut self.source else {
            return;
        };
        *range = Some((repo, [left, right]));
        self.load(cx);
    }

    /// A range's: drops its sections, saying `waiting` until it's set
    /// again. Not for another source.
    pub(crate) fn set_waiting(&mut self, waiting: String, cx: &mut Context<Self>) {
        self.set_unlisted(Listing::Waiting(waiting), cx);
    }

    /// A range's: drops its sections, saying `error`. Not for another
    /// source.
    pub(crate) fn set_failed(&mut self, error: String, cx: &mut Context<Self>) {
        self.set_unlisted(Listing::Failed(error), cx);
    }

    fn set_unlisted(&mut self, listing: Listing, cx: &mut Context<Self>) {
        let Source::Range { range, .. } = &mut self.source else {
            return;
        };
        *range = None;
        // A listing under way no longer lands, nor do texts being read.
        self.listing = listing;
        self.sections.clear();
        self.relayout();
        cx.notify();
    }

    /// A range's: titles it `title`.
    pub(crate) fn set_title(&mut self, title: String, cx: &mut Context<Self>) {
        if let Source::Range { title: shown, .. } = &mut self.source {
            *shown = title;
            cx.notify();
        }
    }

    /// The diff of folder `left` with folder `right`, read from disk.
    pub(crate) fn folders(left: PathBuf, right: PathBuf, cx: &mut Context<Self>) -> Self {
        let source = Source::Folders {
            folders: [left, right],
            roots: None,
            identical: 0,
            cancel: Arc::default(),
        };
        Self::of(source, cx)
    }

    fn of(source: Source, cx: &mut Context<Self>) -> Self {
        let mut diff = Self {
            source,
            listing: Listing::Read,
            sections: Vec::new(),
            collapsed: HashSet::new(),
            rows: Vec::new(),
            spans: Vec::new(),
            viewport: 0..0,
            reading: 0,
            requests: 0,
            threads: Vec::new(),
            wrapped: Vec::new(),
            wrap_columns: WRAP_COLUMNS,
            sides: HashMap::new(),
            expanded: HashSet::new(),
            outdated_open: HashSet::new(),
            threads_changed: 0,
            #[cfg(test)]
            started: Vec::new(),
        };
        diff.load(cx);
        diff
    }

    /// Whether its texts may still be read: a commit's while the root's
    /// trust holds, git being the folder's own program.
    fn trusted_now(&self) -> bool {
        match &self.source {
            Source::Commit { trust, .. } | Source::Range { trust, .. } => {
                trust.as_ref().is_some_and(GitTrust::is_live)
            }
            Source::Folders { .. } => true,
        }
    }

    /// Shows `commit` instead, read again; the sections collapsed stay so
    /// if it's the same commit. Not for two folders'.
    pub(crate) fn show(&mut self, commit: LogCommit, cx: &mut Context<Self>) {
        let Source::Commit { commit: shown, .. } = &mut self.source else {
            return;
        };
        if commit.commit.id != shown.commit.id {
            self.collapsed.clear();
        }
        *shown = commit;
        self.load(cx);
    }

    /// Reads the files and texts again, the sections collapsed staying so:
    /// two folders are walked again.
    pub(crate) fn reload(&mut self, cx: &mut Context<Self>) {
        self.load(cx);
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        // A range not yet known says why.
        if let Source::Range { range: None, .. } = &self.source {
            return cx.notify();
        }
        self.requests += 1;
        let request = self.requests;
        self.listing = Listing::Loading(request);
        self.sections.clear();
        self.relayout();
        let Some((repo, revs, trust)) = self.git_source() else {
            return self.load_folders(request, cx);
        };
        if !self.trusted_now() {
            self.listing = Listing::Failed(git_untrusted());
            return cx.notify();
        }
        #[cfg(test)]
        let gate = crate::workbench::git_stage::test_gate(cx);
        let read = cx.background_spawn(async move {
            #[cfg(test)]
            gate.await;
            if !trust.as_ref().is_some_and(GitTrust::is_live) {
                return (Err(git_untrusted()), None);
            }
            revs.files(&repo)
        });
        cx.spawn(async move |diff, cx| {
            let (files, stats) = read.await;
            (diff.update(cx, |diff, cx| diff.land_files(request, files, stats, cx))).ok();
        })
        .detach();
        cx.notify();
    }

    /// A commit's or a known range's repository, commits and trust: `None`
    /// for two folders', or a range not yet known.
    fn git_source(&self) -> Option<(Arc<Repo>, Revs, Option<GitTrust>)> {
        match &self.source {
            Source::Commit {
                repo,
                commit,
                trust,
            } => {
                let revs = Revs::Commit {
                    id: commit.commit.id.clone(),
                    parent: commit.parents.first().cloned(),
                };
                Some((repo.clone(), revs, trust.clone()))
            }
            Source::Range {
                range: Some((repo, [left, right])),
                trust,
                ..
            } => {
                let revs = Revs::Range {
                    left: left.clone(),
                    right: right.clone(),
                };
                Some((repo.clone(), revs, trust.clone()))
            }
            Source::Range { range: None, .. } | Source::Folders { .. } => None,
        }
    }

    /// Walks the two folders for request `request` on the background
    /// executor, stopping the walk of an earlier one.
    fn load_folders(&mut self, request: u64, cx: &mut Context<Self>) {
        let Source::Folders {
            folders, cancel, ..
        } = &mut self.source
        else {
            return;
        };
        cancel.store(true, Ordering::Relaxed);
        *cancel = Arc::default();
        let (cancel, [left, right]) = (cancel.clone(), folders.clone());
        let read =
            cx.background_spawn(
                async move { folder_compare::compare_folders(&left, &right, &cancel) },
            );
        cx.spawn(async move |diff, cx| {
            let listed = read.await;
            (diff.update(cx, |diff, cx| diff.land_folders(request, listed, cx))).ok();
        })
        .detach();
        cx.notify();
    }

    /// Makes a section of each differing file request `request` listed, if
    /// it's still the last.
    fn land_folders(
        &mut self,
        request: u64,
        listed: Result<Comparison, CompareError>,
        cx: &mut Context<Self>,
    ) {
        if self.listing != Listing::Loading(request) {
            return;
        }
        let Source::Folders {
            roots, identical, ..
        } = &mut self.source
        else {
            return;
        };
        let comparison = match listed {
            Ok(comparison) => comparison,
            // A later load's, which lands instead.
            Err(CompareError::Cancelled) => return,
            Err(CompareError::TooManyFiles) => {
                self.listing = Listing::Failed(tr!("workbench-diff-too-many-files").to_string());
                return cx.notify();
            }
        };
        *roots = Some(Arc::new(comparison.roots));
        *identical = comparison.identical;
        self.sections = (comparison.entries.into_iter())
            .map(|entry| Section {
                path: entry.path,
                from: None,
                kind: entry.kind,
                counts: None,
                texts: Texts::Unread,
            })
            .collect();
        self.listing = Listing::Read;
        self.relayout();
        self.schedule(cx);
        cx.notify();
    }

    /// Makes a section of each file read by request `request`, if it's
    /// still the last, with its counts in `stats`.
    fn land_files(
        &mut self,
        request: u64,
        files: Result<Vec<CommitFile>, String>,
        stats: Option<CommitStats>,
        cx: &mut Context<Self>,
    ) {
        if self.listing != Listing::Loading(request) {
            return;
        }
        let files = match files {
            Ok(files) => files,
            Err(error) => {
                self.listing = Listing::Failed(error);
                return cx.notify();
            }
        };
        let stats = stats.map(|stats| stats.files).unwrap_or_default();
        self.sections = (files.into_iter())
            .map(|file| {
                let stat = stats.iter().find(|stat| stat.path == file.path);
                let counts = stat.and_then(|stat| Some((stat.added?, stat.removed?)));
                let binary = stat.is_some() && counts.is_none();
                Section {
                    texts: match binary {
                        true => Texts::NotShown(NotShown::Binary),
                        false => Texts::Unread,
                    },
                    path: file.path,
                    from: file.from,
                    kind: file.kind,
                    counts,
                }
            })
            .collect();
        self.listing = Listing::Read;
        self.relayout();
        self.schedule(cx);
        cx.notify();
    }

    /// Notes that the view shows `rows` of the layout, reading the texts of
    /// the sections near them.
    pub(crate) fn set_viewport(&mut self, rows: Range<usize>, cx: &mut Context<Self>) {
        self.viewport = rows;
        self.schedule(cx);
    }

    /// Starts reading the texts of the unread, expanded sections within
    /// [`NEAR`] rows of the viewport, nearest first, while fewer than
    /// [`READS`] are under way.
    fn schedule(&mut self, cx: &mut Context<Self>) {
        if self.reading >= READS {
            return;
        }
        let (top, bottom) = (
            self.viewport.start,
            self.viewport.end.max(self.viewport.start + 1),
        );
        let mut near: Vec<(usize, usize)> = (self.spans.iter().enumerate())
            .filter(|&(ix, _)| {
                matches!(self.sections[ix].texts, Texts::Unread) && !self.is_collapsed(ix)
            })
            .map(|(ix, span)| {
                let distance =
                    (top.saturating_sub(span.end - 1)).max(span.start.saturating_sub(bottom - 1));
                (distance, ix)
            })
            .filter(|&(distance, _)| distance <= NEAR)
            .collect();
        near.sort_unstable();
        for (_, ix) in near.into_iter().take(READS - self.reading) {
            self.read_texts(ix, cx);
        }
    }

    /// Reads and diffs section `ix`'s texts on the background executor:
    /// not once the root's trust is revoked.
    fn read_texts(&mut self, ix: usize, cx: &mut Context<Self>) {
        if !self.trusted_now() {
            return;
        }
        self.requests += 1;
        let request = self.requests;
        self.reading += 1;
        #[cfg(test)]
        self.started.push(ix);
        let section = &mut self.sections[ix];
        section.texts = Texts::Loading(request);
        let file = CommitFile {
            path: section.path.clone(),
            from: section.from.clone(),
            kind: section.kind,
        };
        let read = match (self.git_source(), &self.source) {
            (Some((repo, revs, trust)), _) => {
                #[cfg(test)]
                let gate = crate::workbench::git_stage::test_gate(cx);
                cx.background_spawn(async move {
                    #[cfg(test)]
                    gate.await;
                    if !trust.as_ref().is_some_and(GitTrust::is_live) {
                        return Err(git_untrusted());
                    }
                    let (left, right) = revs.sides();
                    read(&repo, right, left, &file)
                })
            }
            (None, Source::Folders { roots, .. }) => {
                // Listed, so walked.
                let roots = roots.clone().expect("the folders are walked");
                cx.background_spawn(async move { read_folders(&roots, &file) })
            }
            // A range not yet known has no sections to read.
            (None, _) => return,
        };
        cx.spawn(async move |diff, cx| {
            let read = read.await;
            (diff.update(cx, |diff, cx| diff.land_texts(ix, request, read, cx))).ok();
        })
        .detach();
    }

    /// Notes section `ix`'s texts as request `request` read them, if it's
    /// still the one reading them.
    fn land_texts(
        &mut self,
        ix: usize,
        request: u64,
        read: Result<Read, String>,
        cx: &mut Context<Self>,
    ) {
        // Its slot frees whether or not it's still wanted: reads outlive a
        // reload, and still count against [`READS`].
        self.reading -= 1;
        let current = (self.sections.get(ix))
            .is_some_and(|section| matches!(section.texts, Texts::Loading(at) if at == request));
        if !current {
            return self.schedule(cx);
        }
        let folders = matches!(self.source, Source::Folders { .. });
        let section = &mut self.sections[ix];
        if let (Ok(Read::Texts(diffed)), true) = (&read, folders) {
            // A folder has no stats: its counts are its diff's.
            section.counts = Some(diffed.counts());
        }
        let keep = self.kept_rows(ix);
        let section = &mut self.sections[ix];
        section.texts = match read {
            Ok(Read::Texts(mut diffed)) => {
                if let Some(lines) = unfolded(&diffed.lines, &keep) {
                    diffed.lines = lines;
                }
                Texts::Read(Arc::from(diffed))
            }
            Ok(Read::NotShown(why)) => Texts::NotShown(why),
            Err(error) => Texts::Failed(error),
        };
        self.relayout();
        self.schedule(cx);
        cx.notify();
    }

    /// Lays the sections out as rows: see the module docs.
    fn relayout(&mut self) {
        let mut rows = std::mem::take(&mut self.rows);
        rows.clear();
        self.spans.clear();
        self.sides.clear();
        let threads = self.threads_by_section();
        for (ix, section) in self.sections.iter().enumerate() {
            let start = rows.len();
            rows.push(Row::Header(ix));
            if !self.collapsed.contains(&section.path) {
                let mine = threads.get(&ix).map_or(&[][..], Vec::as_slice);
                let (inline, listed) = self.place(section, mine);
                if !listed.is_empty() {
                    rows.push(Row::Outdated(ix));
                    if self.outdated_open.contains(&section.path) {
                        for &thread in &listed {
                            self.thread_rows(&mut rows, ix, thread);
                        }
                    }
                }
                match &section.texts {
                    Texts::Unread | Texts::Loading(_) => rows.push(Row::Loading(ix)),
                    Texts::Failed(_) => rows.push(Row::Failed(ix)),
                    Texts::NotShown(_) => {}
                    Texts::Read(diffed) => {
                        for (at, line) in diffed.lines.iter().enumerate() {
                            rows.push(Row::Line(ix, at));
                            let under = match *line {
                                Line::Same { left, right } => [
                                    Some((ThreadSide::Left, left)),
                                    Some((ThreadSide::Right, right)),
                                ],
                                Line::Removed(left) => [Some((ThreadSide::Left, left)), None],
                                Line::Added(right) => [Some((ThreadSide::Right, right)), None],
                                Line::Hidden { .. } => [None, None],
                            };
                            for key in under.into_iter().flatten() {
                                for &thread in inline.get(&key).into_iter().flatten() {
                                    self.sides.insert(thread, key.0);
                                    self.thread_rows(&mut rows, ix, thread);
                                }
                            }
                        }
                    }
                }
            }
            self.spans.push(start..rows.len());
        }
        self.rows = rows;
    }

    /// The threads of each section, by section, in the forge's order.
    fn threads_by_section(&self) -> HashMap<usize, Vec<usize>> {
        let mut by_section: HashMap<usize, Vec<usize>> = HashMap::new();
        if self.threads.is_empty() {
            return by_section;
        }
        let paths: HashMap<&Path, usize> = (self.sections.iter().enumerate())
            .map(|(ix, section)| (section.path.as_path(), ix))
            .collect();
        for (thread, of) in self.threads.iter().enumerate() {
            let path = self.thread_path(of);
            if let Some(&ix) = paths.get(path.as_path()) {
                by_section.entry(ix).or_default().push(thread);
            }
        }
        by_section
    }

    /// Thread `thread`'s file's path as a section has it.
    fn thread_path(&self, thread: &ReviewThread) -> PathBuf {
        match &self.source {
            Source::Range {
                range: Some((repo, _)),
                ..
            } => repo.workdir().join(&thread.path),
            _ => PathBuf::from(&thread.path),
        }
    }

    /// Where `section`'s threads `threads` go: those under a row, by the
    /// row's side and index, and those listed under its header. Until its
    /// texts are read, a thread on a line is neither.
    fn place(&self, section: &Section, threads: &[usize]) -> (ThreadsByRow, Vec<usize>) {
        let (mut inline, mut listed) = (HashMap::<_, Vec<usize>>::new(), Vec::new());
        if threads.is_empty() {
            return (inline, listed);
        }
        let shown: Option<HashSet<(ThreadSide, u32)>> = match &section.texts {
            Texts::Read(diffed) => Some(
                (diffed.lines.iter())
                    .flat_map(|line| match *line {
                        Line::Same { left, right } => [
                            Some((ThreadSide::Left, left)),
                            Some((ThreadSide::Right, right)),
                        ],
                        Line::Removed(left) => [Some((ThreadSide::Left, left)), None],
                        Line::Added(right) => [Some((ThreadSide::Right, right)), None],
                        Line::Hidden { .. } => [None, None],
                    })
                    .flatten()
                    .collect(),
            ),
            Texts::Unread | Texts::Loading(_) => None,
            Texts::Failed(_) | Texts::NotShown(_) => Some(HashSet::new()),
        };
        for &thread in threads {
            match (thread_row(&self.threads[thread]), &shown) {
                (Some(key), Some(shown)) if shown.contains(&key) => {
                    inline.entry(key).or_default().push(thread)
                }
                // Not read yet: under its row once it is.
                (Some(_), None) => {}
                _ => listed.push(thread),
            }
        }
        (inline, listed)
    }

    /// Adds thread `thread`'s rows, of section `ix`, to `rows`: its
    /// header, then, unless it's resolved and collapsed, its comments.
    fn thread_rows(&self, rows: &mut Vec<Row>, ix: usize, thread: usize) {
        rows.push(Row::ThreadHeader(ix, thread));
        if !self.thread_open(thread) {
            return;
        }
        let wrapped = self.wrapped.get(thread).map_or(&[][..], Vec::as_slice);
        for (comment, lines) in wrapped.iter().enumerate() {
            if comment > 0 {
                rows.push(Row::ThreadAuthor(ix, thread, comment));
            }
            rows.extend((0..lines.len()).map(|line| Row::ThreadLine(ix, thread, comment, line)));
        }
    }

    /// A range's: shows `threads`, its pull request's review threads,
    /// among its rows; the threads expanded staying so.
    pub(crate) fn set_threads(&mut self, threads: Vec<ReviewThread>, cx: &mut Context<Self>) {
        if !matches!(self.source, Source::Range { .. })
            || (threads.is_empty() && self.threads.is_empty())
        {
            return;
        }
        self.threads = threads;
        self.rewrap();
        // A thread on a row folded away unfolds it.
        for ix in 0..self.sections.len() {
            let keep = self.kept_rows(ix);
            if let Texts::Read(diffed) = &mut self.sections[ix].texts
                && let Some(lines) = unfolded(&diffed.lines, &keep)
            {
                Arc::make_mut(diffed).lines = lines;
            }
        }
        self.threads_changed += 1;
        self.relayout();
        cx.notify();
    }

    /// The rows of section `ix`'s threads, by side, that a fold mustn't
    /// hide.
    fn kept_rows(&self, ix: usize) -> Vec<(ThreadSide, u32)> {
        let Some(section) = self.sections.get(ix) else {
            return Vec::new();
        };
        (self.threads.iter())
            .filter(|thread| self.thread_path(thread) == section.path)
            .filter_map(thread_row)
            .collect()
    }

    /// Wraps every comment's text at the columns set.
    fn rewrap(&mut self) {
        let columns = self.wrap_columns;
        self.wrapped = (self.threads.iter())
            .map(|thread| {
                (thread.comments.iter())
                    .map(|comment| wrap(&comment.body, columns))
                    .collect()
            })
            .collect();
    }

    /// Wraps comments at `columns`, the width the view gives a side.
    pub(crate) fn set_wrap_columns(&mut self, columns: usize, cx: &mut Context<Self>) {
        let columns = columns.max(1);
        if columns == self.wrap_columns {
            return;
        }
        self.wrap_columns = columns;
        if self.threads.is_empty() {
            return;
        }
        self.rewrap();
        self.threads_changed += 1;
        self.relayout();
        cx.notify();
    }

    /// The threads, in the forge's order: [`Row`]'s thread indexes.
    pub(crate) fn threads(&self) -> &[ReviewThread] {
        &self.threads
    }

    /// The side thread `thread` is under a row on, as last laid out:
    /// `None` for one listed under its section's header, or not laid out.
    pub(crate) fn thread_side(&self, thread: usize) -> Option<ThreadSide> {
        self.sides.get(&thread).copied()
    }

    /// Counts each change of the threads' rows.
    pub(crate) fn threads_changed(&self) -> u64 {
        self.threads_changed
    }

    /// Whether thread `thread` shows its comments: not if it's resolved
    /// and not expanded.
    pub(crate) fn thread_open(&self, thread: usize) -> bool {
        (self.threads.get(thread))
            .is_some_and(|thread| !thread.resolved || self.expanded.contains(&thread.id))
    }

    /// Expands resolved thread `thread`, or collapses it.
    pub(crate) fn toggle_thread(&mut self, thread: usize, cx: &mut Context<Self>) {
        let Some(thread) = self.threads.get(thread) else {
            return;
        };
        if !thread.resolved {
            return;
        }
        if !self.expanded.remove(&thread.id) {
            self.expanded.insert(thread.id.clone());
        }
        self.threads_changed += 1;
        self.relayout();
        cx.notify();
    }

    /// Whether section `ix`'s threads with no row are expanded.
    pub(crate) fn outdated_open(&self, ix: usize) -> bool {
        (self.sections.get(ix)).is_some_and(|section| self.outdated_open.contains(&section.path))
    }

    /// Expands section `ix`'s threads with no row, or collapses them.
    pub(crate) fn toggle_outdated(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some(section) = self.sections.get(ix) else {
            return;
        };
        if !self.outdated_open.remove(&section.path) {
            self.outdated_open.insert(section.path.clone());
        }
        self.threads_changed += 1;
        self.relayout();
        cx.notify();
    }

    /// How many comments section `ix`'s threads have.
    pub(crate) fn comment_count(&self, ix: usize) -> usize {
        let Some(section) = self.sections.get(ix) else {
            return 0;
        };
        (self.threads.iter())
            .filter(|thread| self.thread_path(thread) == section.path)
            .map(|thread| thread.comments.len())
            .sum()
    }

    /// The rows of section `side`'s text that a thread on several lines
    /// spans, its last included: they're tinted.
    pub(crate) fn spanned(&self, ix: usize, side: ThreadSide, row: u32) -> bool {
        let Some(section) = self.sections.get(ix) else {
            return false;
        };
        (self.threads.iter()).any(|thread| {
            let (Some(start), Some(line)) = (thread.start_line, thread.line) else {
                return false;
            };
            thread.side == side
                && thread.subject == Subject::Line
                && !thread.outdated
                && start < line
                && (start..=line).contains(&(row + 1))
                && self.thread_path(thread) == section.path
        })
    }

    /// Section `ix`'s threads with no row: how many comments they have,
    /// outdated (or on rows the diff hasn't) and on the whole file.
    fn listed_counts(&self, ix: usize) -> (usize, usize) {
        let Some(section) = self.sections.get(ix) else {
            return (0, 0);
        };
        let mine: Vec<usize> = (self.threads.iter().enumerate())
            .filter(|(_, thread)| self.thread_path(thread) == section.path)
            .map(|(at, _)| at)
            .collect();
        let (_, listed) = self.place(section, &mine);
        let (mut outdated, mut file) = (0, 0);
        for thread in listed {
            let thread = &self.threads[thread];
            match thread.subject {
                Subject::File => file += thread.comments.len(),
                Subject::Line => outdated += thread.comments.len(),
            }
        }
        (outdated, file)
    }

    /// Section `ix`'s [`Row::Outdated`]'s text: `2 outdated comments`, `1
    /// comment on this file`, or both, `·` between.
    pub(crate) fn outdated_text(&self, ix: usize) -> String {
        let (outdated, file) = self.listed_counts(ix);
        let parts = [
            (outdated > 0).then(|| tr!("workbench-pr-outdated-comments", count = outdated)),
            (file > 0).then(|| tr!("workbench-pr-file-comments", count = file)),
        ];
        let mut parts = parts.into_iter().flatten().map(|part| part.to_string());
        let first = parts.next().unwrap_or_default();
        parts.fold(first, |head, part| {
            tr!("workbench-pr-thread-joined", head = head, part = part).to_string()
        })
    }

    /// Thread `thread`'s header: see [`ThreadHeader`].
    pub(crate) fn thread_header(&self, thread: usize) -> Option<ThreadHeader> {
        let of = self.threads.get(thread)?;
        let first = of.comments.first();
        let author = first
            .map(|comment| comment.author.clone())
            .unwrap_or_default();
        if !self.thread_open(thread) {
            let text = (self.wrapped.get(thread))
                .and_then(|comments| comments.first()?.first().cloned())
                .unwrap_or_default();
            let line = tr!(
                "workbench-pr-thread-resolved-line",
                author = author,
                text = text
            );
            return Some(ThreadHeader::Collapsed(line.to_string()));
        }
        let ago = first.map_or_else(String::new, |comment| {
            commit_rows::ago(commit_rows::now() - comment.created_at)
        });
        let replies = of.comments.len().saturating_sub(1);
        let was = match (
            self.sides.contains_key(&thread),
            of.subject,
            of.original_line,
        ) {
            (false, Subject::Line, Some(line)) => {
                Some(tr!("workbench-pr-thread-was-line", line = line).to_string())
            }
            _ => None,
        };
        let rest = [
            (replies > 0).then(|| tr!("workbench-pr-thread-replies", count = replies).to_string()),
            was,
        ];
        Some(ThreadHeader::Open {
            author,
            ago,
            resolved: of.resolved,
            rest: rest.into_iter().flatten().collect(),
        })
    }

    /// Comment `comment` of thread `thread`'s author's line: its author
    /// and how long ago.
    pub(crate) fn comment_author(&self, thread: usize, comment: usize) -> Option<(String, String)> {
        let comment = self.threads.get(thread)?.comments.get(comment)?;
        let ago = commit_rows::ago(commit_rows::now() - comment.created_at);
        Some((comment.author.clone(), ago))
    }

    /// Wrapped line `line` of comment `comment` of thread `thread`.
    pub(crate) fn comment_line(&self, thread: usize, comment: usize, line: usize) -> Option<&str> {
        let lines = self.wrapped.get(thread)?.get(comment)?;
        lines.get(line).map(String::as_str)
    }

    /// Collapses section `ix`, or expands it.
    pub(crate) fn toggle(&mut self, ix: usize, cx: &mut Context<Self>) {
        let collapsed = !self.is_collapsed(ix);
        self.set_collapsed(ix, collapsed, cx);
    }

    /// Collapses section `ix` if `collapsed`, else expands it.
    pub(crate) fn set_collapsed(&mut self, ix: usize, collapsed: bool, cx: &mut Context<Self>) {
        let Some(section) = self.sections.get(ix) else {
            return;
        };
        match collapsed {
            true => self.collapsed.insert(section.path.clone()),
            false => self.collapsed.remove(&section.path),
        };
        self.collapsed_changed(cx);
    }

    /// Collapses every section.
    pub(crate) fn collapse_all(&mut self, cx: &mut Context<Self>) {
        let paths = self.sections.iter().map(|section| section.path.clone());
        self.collapsed.extend(paths);
        self.collapsed_changed(cx);
    }

    /// Expands every section.
    pub(crate) fn expand_all(&mut self, cx: &mut Context<Self>) {
        self.collapsed.clear();
        self.collapsed_changed(cx);
    }

    fn collapsed_changed(&mut self, cx: &mut Context<Self>) {
        self.relayout();
        self.schedule(cx);
        cx.notify();
    }

    pub(crate) fn is_collapsed(&self, ix: usize) -> bool {
        (self.sections.get(ix)).is_some_and(|section| self.collapsed.contains(&section.path))
    }

    /// The commit it's of and the working tree of the repository it's
    /// read from: `None` for two folders'.
    pub(crate) fn of_commit(&self) -> Option<(&LogCommit, &Path)> {
        match &self.source {
            Source::Commit { repo, commit, .. } => Some((commit, repo.workdir())),
            Source::Range { .. } | Source::Folders { .. } => None,
        }
    }

    /// A range's title: `None` for another source.
    pub(crate) fn range_title(&self) -> Option<&str> {
        match &self.source {
            Source::Range { title, .. } => Some(title),
            Source::Commit { .. } | Source::Folders { .. } => None,
        }
    }

    /// The folders it compares, left then right, as asked for: `None` for
    /// a commit's.
    pub(crate) fn folders_of(&self) -> Option<&[PathBuf; 2]> {
        match &self.source {
            Source::Folders { folders, .. } => Some(folders),
            Source::Commit { .. } | Source::Range { .. } => None,
        }
    }

    /// Two folders' differing files by kind and their identical files, once
    /// listed: `None` for a commit's.
    pub(crate) fn summary(&self) -> Option<Summary> {
        let Source::Folders { identical, .. } = &self.source else {
            return None;
        };
        if self.listing != Listing::Read {
            return None;
        }
        let mut summary = Summary {
            identical: *identical,
            ..Summary::default()
        };
        for section in &self.sections {
            match section.kind {
                ChangeKind::Added => summary.added += 1,
                ChangeKind::Deleted => summary.deleted += 1,
                _ => summary.modified += 1,
            }
        }
        Some(summary)
    }

    /// The working tree of the repository a commit's is read from.
    #[cfg(test)]
    pub(crate) fn workdir(&self) -> &Path {
        self.of_commit().expect("a commit's diff").1
    }

    #[cfg(test)]
    pub(crate) fn commit(&self) -> &LogCommit {
        self.of_commit().expect("a commit's diff").0
    }

    pub(crate) fn sections(&self) -> &[Section] {
        &self.sections
    }

    pub(crate) fn rows(&self) -> &[Row] {
        &self.rows
    }

    /// What shows in place of the rows: `Loading…` until the files are
    /// read, or why they couldn't be.
    pub(crate) fn message(&self) -> Option<SharedString> {
        match &self.listing {
            Listing::Waiting(waiting) => Some(waiting.clone().into()),
            Listing::Loading(_) => Some(loading()),
            Listing::Failed(error) => Some(error.clone().into()),
            Listing::Read => None,
        }
    }

    /// `path` from the repository's working tree; two folders' as it is,
    /// relative to both.
    pub(crate) fn display_path(&self, path: &Path) -> String {
        let relative = match &self.source {
            Source::Commit { repo, .. }
            | Source::Range {
                range: Some((repo, _)),
                ..
            } => path.strip_prefix(repo.workdir()).unwrap_or(path),
            Source::Range { range: None, .. } | Source::Folders { .. } => path,
        };
        relative.display().to_string()
    }

    /// Section `ix`'s header's text: its path, a rename's old path before
    /// it, then why it's not shown if it isn't.
    pub(crate) fn header_text(&self, ix: usize) -> Option<String> {
        let section = self.sections.get(ix)?;
        let mut text = self.display_path(&section.path);
        if let Some(from) = &section.from {
            let from = self.display_path(from);
            text = tr!("workbench-diff-renamed", from = from, path = text).to_string();
        }
        if let Texts::NotShown(why) = section.texts {
            text = tr!("workbench-diff-not-shown", path = text, why = why.text()).to_string();
        }
        Some(text)
    }

    /// The text of row `row` of the layout.
    pub(crate) fn row_text(&self, row: usize) -> Option<String> {
        match *self.rows.get(row)? {
            Row::Header(ix) => self.header_text(ix),
            Row::Loading(_) => Some(loading().to_string()),
            Row::Failed(ix) => match &self.sections[ix].texts {
                Texts::Failed(error) => Some(error.clone()),
                _ => None,
            },
            Row::Line(ix, line) => match &self.sections[ix].texts {
                Texts::Read(diffed) => Some(diffed.line_text(&diffed.lines[line])),
                _ => None,
            },
            Row::Outdated(ix) => Some(self.outdated_text(ix)),
            Row::ThreadHeader(_, thread) => Some(match self.thread_header(thread)? {
                ThreadHeader::Collapsed(line) => line,
                ThreadHeader::Open {
                    author,
                    ago,
                    resolved,
                    rest,
                } => {
                    let resolved =
                        resolved.then(|| tr!("workbench-pr-thread-resolved").to_string());
                    let parts = [Some(ago), resolved].into_iter().flatten().chain(rest);
                    parts.fold(author, |head, part| {
                        tr!("workbench-pr-thread-joined", head = head, part = part).to_string()
                    })
                }
            }),
            Row::ThreadAuthor(_, thread, comment) => {
                let (author, ago) = self.comment_author(thread, comment)?;
                Some(tr!("workbench-pr-thread-joined", head = author, part = ago).to_string())
            }
            Row::ThreadLine(_, thread, comment, line) => {
                self.comment_line(thread, comment, line).map(str::to_owned)
            }
        }
    }

    /// The sections whose reads were started, in order.
    #[cfg(test)]
    pub(crate) fn started(&self) -> &[usize] {
        &self.started
    }
}

impl Drop for CommitDiff {
    fn drop(&mut self) {
        // A walk no one will see.
        if let Source::Folders { cancel, .. } = &self.source {
            cancel.store(true, Ordering::Relaxed);
        }
    }
}

/// The row thread `thread` sits under, by its side and index: `None` for
/// one with no line, on the whole file, or outdated (even with a line).
fn thread_row(thread: &ReviewThread) -> Option<(ThreadSide, u32)> {
    match (thread.subject, thread.line) {
        // The code under it changed since: its line may be another's now.
        _ if thread.outdated => None,
        (Subject::Line, Some(line)) if line > 0 => Some((thread.side, line - 1)),
        _ => None,
    }
}

/// How much of a file is looked at for a NUL, as git looks, to take it for
/// binary.
const BINARY_PROBE: usize = 8000;

/// What a side of a folders' section reads as.
enum OnDisk {
    Text(String),
    NotShown(NotShown),
}

/// The text of file `path` under `root`, resolved, read as git reads a
/// blob: binary with a NUL in its first [`BINARY_PROBE`] bytes, else lossy
/// UTF-8 less a leading BOM. One over [`MAX_DIFF_BYTES`] isn't read.
fn read_on_disk(root: &Path, path: &Path) -> Result<OnDisk, String> {
    let error = |error: std::io::Error| error.to_string();
    let file = folder_compare::open_under(root, path).map_err(error)?;
    let limit = MAX_DIFF_BYTES as u64;
    if file.metadata().map_err(error)?.len() > limit {
        return Ok(OnDisk::NotShown(NotShown::TooLarge));
    }
    let mut bytes = Vec::new();
    // It may have grown since.
    (file.take(limit + 1).read_to_end(&mut bytes)).map_err(error)?;
    if bytes.len() > MAX_DIFF_BYTES {
        return Ok(OnDisk::NotShown(NotShown::TooLarge));
    }
    if bytes[..bytes.len().min(BINARY_PROBE)].contains(&0) {
        return Ok(OnDisk::NotShown(NotShown::Binary));
    }
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&bytes);
    Ok(OnDisk::Text(String::from_utf8_lossy(bytes).into_owned()))
}

/// `file`'s texts under the two folders `roots`, resolved, left then
/// right, and their diff, or why they aren't shown: binary if a side is,
/// else too large if a side is. Runs on the background executor.
fn read_folders(roots: &[PathBuf; 2], file: &CommitFile) -> Result<Read, String> {
    let side = |ix: usize, missing: ChangeKind| match file.kind == missing {
        true => Ok(OnDisk::Text(String::new())),
        false => read_on_disk(&roots[ix], &file.path),
    };
    match (side(0, ChangeKind::Added)?, side(1, ChangeKind::Deleted)?) {
        (OnDisk::Text(left), OnDisk::Text(right)) => {
            Ok(Read::Texts(Box::new(Diffed::new(left, right, &file.path))))
        }
        (OnDisk::NotShown(NotShown::Binary), _) | (_, OnDisk::NotShown(NotShown::Binary)) => {
            Ok(Read::NotShown(NotShown::Binary))
        }
        _ => Ok(Read::NotShown(NotShown::TooLarge)),
    }
}

/// `file`'s texts at `commit` and at `parent` (its first parent, or a
/// range's left commit), and their diff, or why they aren't shown. Runs on
/// the background executor.
fn read(
    repo: &Repo,
    commit: &str,
    parent: Option<&str>,
    file: &CommitFile,
) -> Result<Read, String> {
    let text_at = |at: &str, path: &Path| repo.text_at(at, path).map_err(|error| error.to_string());
    let before = file.from.as_deref().unwrap_or(&file.path);
    let left = match (file.kind, parent) {
        (ChangeKind::Added, _) | (_, None) => Some(String::new()),
        (_, Some(parent)) => text_at(parent, before)?,
    };
    let right = match file.kind {
        ChangeKind::Deleted => Some(String::new()),
        _ => text_at(commit, &file.path)?,
    };
    // Where a side should have a text, none is a binary blob's.
    let (Some(left), Some(right)) = (left, right) else {
        return Ok(Read::NotShown(NotShown::Binary));
    };
    if left.len() > MAX_DIFF_BYTES || right.len() > MAX_DIFF_BYTES {
        return Ok(Read::NotShown(NotShown::TooLarge));
    }
    Ok(Read::Texts(Box::new(Diffed::new(left, right, &file.path))))
}

#[cfg(test)]
#[path = "commit_diff_tests.rs"]
mod commit_diff_tests;
